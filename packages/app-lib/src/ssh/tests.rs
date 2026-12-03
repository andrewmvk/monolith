//! Integration tests against an in-process `russh` server.
use super::connection::{
    SshAuth, SshCapabilities, SshConnection, SshConnectionParams,
};
use super::fingerprint::fingerprint_of;
use super::sftp::{PART_SUFFIX, ProgressCallback, SftpClient, TEMP_MARKER};
use super::test_sftp::{CWD, SftpFsHandler, SftpFsState};
use crate::ErrorKind;
use russh::keys::ssh_key::{Algorithm, LineEnding};
use russh::keys::{PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, ChannelOpenFailure, MethodKind, MethodSet};
use secrecy::SecretString;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

pub(super) const USER: &str = "alice";
pub(super) const PASSWORD: &str = "correct horse battery staple";
const PASSPHRASE: &str = "key passphrase";

#[derive(Clone)]
pub(super) struct ExecReply {
    pub output: Vec<u8>,
    pub exit_status: u32,
    pub hang: bool,
}

impl ExecReply {
    pub fn ok(output: &str) -> Self {
        Self::exiting(0, output)
    }

    pub fn exiting(exit_status: u32, output: &str) -> Self {
        Self {
            output: output.as_bytes().to_vec(),
            exit_status,
            hang: false,
        }
    }

    pub fn hanging() -> Self {
        Self::hanging_after("")
    }

    pub fn hanging_after(output: &str) -> Self {
        Self {
            output: output.as_bytes().to_vec(),
            exit_status: 0,
            hang: true,
        }
    }
}

pub(super) type ExecScript = Arc<dyn Fn(&str) -> ExecReply + Send + Sync>;

#[derive(Clone)]
pub(super) struct Behavior {
    pub authorized_key: Option<PublicKey>,
    pub keyboard_interactive_only: bool,
    pub allow_exec: bool,
    pub allow_pty: bool,
    pub allow_sftp: bool,
    pub advertise_posix_rename: bool,
    pub allow_tcpip: bool,
    pub exec_script: Option<ExecScript>,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            authorized_key: None,
            keyboard_interactive_only: false,
            allow_exec: true,
            allow_pty: true,
            allow_sftp: true,
            advertise_posix_rename: true,
            allow_tcpip: true,
            exec_script: None,
        }
    }
}

pub(super) struct TestServer {
    pub port: u16,
    pub fingerprint: String,
    pub fs: Arc<SftpFsState>,
    /// The targets of the tunnels that were requested, in order.
    pub tunnels: Arc<parking_lot::Mutex<Vec<(String, u16)>>>,
    /// The commands that were executed, in order.
    pub executed: Arc<parking_lot::Mutex<Vec<String>>>,
    /// The last size of the terminal that the client asked for.
    pub terminal_size: Arc<parking_lot::Mutex<Option<(u32, u32)>>>,
    /// What the client typed into the terminal.
    pub typed: Arc<parking_lot::Mutex<Vec<u8>>>,
    kill: Arc<parking_lot::Mutex<CancellationToken>>,
    _directory: tempfile::TempDir,
}

impl TestServer {
    /// Drops every connection that is open now. New connections are accepted.
    pub fn kill_connections(&self) {
        let mut token = self.kill.lock();
        token.cancel();
        *token = CancellationToken::new();
    }
}

struct TestHandler {
    behavior: Behavior,
    fs: Arc<SftpFsState>,
    tunnels: Arc<parking_lot::Mutex<Vec<(String, u16)>>>,
    executed: Arc<parking_lot::Mutex<Vec<String>>>,
    terminal_size: Arc<parking_lot::Mutex<Option<(u32, u32)>>>,
    typed: Arc<parking_lot::Mutex<Vec<u8>>>,
    shells: std::collections::HashSet<ChannelId>,
    terminals: std::collections::HashSet<ChannelId>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl server::Handler for TestHandler {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> Result<Auth, Self::Error> {
        if self.behavior.keyboard_interactive_only {
            return Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::from(
                    &[MethodKind::KeyboardInteractive][..],
                )),
                partial_success: false,
            });
        }
        Ok(if user == USER && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_keyboard_interactive(
        &mut self,
        user: &str,
        _submethods: &str,
        response: Option<server::Response<'_>>,
    ) -> Result<Auth, Self::Error> {
        let Some(mut response) = response else {
            return Ok(Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            });
        };
        let answer = response.next();
        Ok(
            if user == USER && answer.as_deref() == Some(PASSWORD.as_bytes()) {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        let authorized =
            self.behavior
                .authorized_key
                .as_ref()
                .is_some_and(|authorized| {
                    authorized.key_data() == key.public_key.key_data()
                });
        Ok(if user == USER && authorized {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    /// Forwards the tunnel to the requested TCP target, like `sshd` does.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let port = port_to_connect as u16;
        self.tunnels.lock().push((host_to_connect.to_owned(), port));
        if !self.behavior.allow_tcpip {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        let Ok(mut upstream) =
            TcpStream::connect((host_to_connect, port)).await
        else {
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ =
                tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
        });
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.behavior.allow_exec {
            session.channel_failure(channel)?;
            return Ok(());
        }
        session.channel_success(channel)?;
        let command = String::from_utf8_lossy(data).into_owned();
        if self.terminals.contains(&channel) {
            self.executed.lock().push(command);
            self.shells.insert(channel);
            session.data(channel, "$ ".as_bytes().to_vec())?;
            return Ok(());
        }
        let reply = match &self.behavior.exec_script {
            Some(script) => script(&command),
            None if command.contains("printf monolith") => {
                ExecReply::ok("monolith")
            }
            None => return Ok(()),
        };
        self.executed.lock().push(command);
        if !reply.output.is_empty() {
            session.data(channel, reply.output)?;
        }
        if reply.hang {
            return Ok(());
        }
        session.exit_status_request(channel, reply.exit_status)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.behavior.allow_pty {
            self.terminals.insert(channel);
            *self.terminal_size.lock() = Some((col_width, row_height));
            session.channel_success(channel)?;
        } else {
            session.channel_failure(channel)?;
        }
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.behavior.allow_pty {
            self.shells.insert(channel);
            session.channel_success(channel)?;
            session.data(channel, "$ ".as_bytes().to_vec())?;
        } else {
            session.channel_failure(channel)?;
        }
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        *self.terminal_size.lock() = Some((col_width, row_height));
        session.channel_success(channel)?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.shells.contains(&channel) {
            self.typed.lock().extend_from_slice(data);
            session.data(channel, data.to_vec())?;
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let channel = self.channels.remove(&channel_id);
        match channel {
            Some(channel) if name == "sftp" && self.behavior.allow_sftp => {
                session.channel_success(channel_id)?;
                russh_sftp::server::run(
                    channel.into_stream(),
                    SftpFsHandler::new(self.fs.clone()),
                )
                .await;
            }
            _ => session.channel_failure(channel_id)?,
        }
        Ok(())
    }
}

pub(super) async fn start_server(behavior: Behavior) -> TestServer {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join(CWD.trim_start_matches('/')))
        .unwrap();
    let mut fs = SftpFsState::new(directory.path().to_path_buf());
    fs.advertise_posix_rename = behavior.advertise_posix_rename;
    let fs = Arc::new(fs);
    let tunnels = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let executed = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let terminal_size = Arc::new(parking_lot::Mutex::new(None));
    let typed = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let kill = Arc::new(parking_lot::Mutex::new(CancellationToken::new()));

    let host_key =
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let fingerprint = fingerprint_of(host_key.public_key());

    let config = Arc::new(server::Config {
        auth_rejection_time: Duration::from_millis(1),
        auth_rejection_time_initial: Some(Duration::from_millis(1)),
        keys: vec![host_key],
        ..server::Config::default()
    });

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept_fs = fs.clone();
    let accept_tunnels = tunnels.clone();
    let accept_executed = executed.clone();
    let accept_size = terminal_size.clone();
    let accept_typed = typed.clone();
    let accept_kill = kill.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let config = config.clone();
            let handler = TestHandler {
                behavior: behavior.clone(),
                fs: accept_fs.clone(),
                tunnels: accept_tunnels.clone(),
                executed: accept_executed.clone(),
                terminal_size: accept_size.clone(),
                typed: accept_typed.clone(),
                shells: std::collections::HashSet::new(),
                terminals: std::collections::HashSet::new(),
                channels: HashMap::new(),
            };
            let kill = accept_kill.lock().clone();
            tokio::spawn(async move {
                if let Ok(session) =
                    server::run_stream(config, socket, handler).await
                {
                    let handle = session.handle();
                    tokio::select! {
                        _ = session => {}
                        () = kill.cancelled() => {
                            let _ = handle
                                .disconnect(
                                    russh::Disconnect::ByApplication,
                                    String::new(),
                                    String::new(),
                                )
                                .await;
                        }
                    }
                }
            });
        }
    });

    TestServer {
        port,
        fingerprint,
        fs,
        tunnels,
        executed,
        terminal_size,
        typed,
        kill,
        _directory: directory,
    }
}

pub(super) fn silent() -> ProgressCallback {
    Arc::new(|_| {})
}

pub(super) fn pseudo_random(length: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u8
        })
        .collect()
}

pub(super) fn leftover_files(directory: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(TEMP_MARKER) || name.contains(PART_SUFFIX) {
            found.push(name);
        }
        if entry.file_type().unwrap().is_dir() {
            found.extend(leftover_files(&entry.path()));
        }
    }
    found
}

pub(super) fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_owned())
}

pub(super) fn password_params(
    server: &TestServer,
    password: &str,
    pinned: Option<&str>,
) -> SshConnectionParams {
    SshConnectionParams {
        host: "127.0.0.1".into(),
        port: server.port,
        username: USER.into(),
        auth: SshAuth::Password(secret(password)),
        pinned_fingerprint: pinned.map(str::to_owned),
    }
}

pub(super) async fn connected_client(
    server: &TestServer,
) -> crate::Result<SftpClient> {
    let connection = SshConnection::connect(password_params(
        server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await?;
    SftpClient::open(Arc::new(connection), CWD).await
}

fn key_params(
    server: &TestServer,
    path: PathBuf,
    passphrase: Option<&str>,
) -> SshConnectionParams {
    SshConnectionParams {
        host: "127.0.0.1".into(),
        port: server.port,
        username: USER.into(),
        auth: SshAuth::KeyFile {
            path,
            passphrase: passphrase.map(secret),
        },
        pinned_fingerprint: Some(server.fingerprint.clone()),
    }
}

fn write_key(dir: &Path, name: &str, key: &PrivateKey) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, key.to_openssh(LineEnding::LF).unwrap()).unwrap();
    path
}

pub(super) fn error_kind(error: crate::Error) -> ErrorKind {
    match error.downcast::<ErrorKind>() {
        Ok(kind) => kind,
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

async fn connect_error(params: SshConnectionParams) -> ErrorKind {
    let Err(error) = SshConnection::connect(params).await else {
        panic!("expected the connection to fail");
    };
    error_kind(error)
}

#[tokio::test]
async fn password_auth_with_a_pinned_host_key() {
    let server = start_server(Behavior::default()).await;

    let connection = SshConnection::connect(password_params(
        &server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await
    .unwrap();
    assert_eq!(connection.host_key_fingerprint(), server.fingerprint);

    let sftp = connection.open_sftp().await.unwrap();
    assert_eq!(sftp.canonicalize(".").await.unwrap(), "/srv/minecraft");
    drop(sftp);

    assert_eq!(
        connection.probe_capabilities(None).await,
        SshCapabilities {
            sftp: true,
            exec: true,
            pty: Some(true)
        }
    );
    connection.disconnect().await;
}

#[tokio::test]
async fn an_unknown_host_key_is_reported_before_authenticating() {
    let server = start_server(Behavior::default()).await;

    let kind = connect_error(password_params(&server, "wrong", None)).await;
    match kind {
        ErrorKind::SshHostKeyUnknown { fingerprint } => {
            assert_eq!(fingerprint, server.fingerprint);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn a_changed_host_key_is_a_hard_failure() {
    let server = start_server(Behavior::default()).await;
    let other = start_server(Behavior::default()).await;

    let kind = connect_error(password_params(
        &server,
        PASSWORD,
        Some(&other.fingerprint),
    ))
    .await;
    match kind {
        ErrorKind::SshHostKeyChanged { expected, actual } => {
            assert_eq!(expected, other.fingerprint);
            assert_eq!(actual, server.fingerprint);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn a_wrong_password_is_rejected() {
    let server = start_server(Behavior::default()).await;

    let kind = connect_error(password_params(
        &server,
        "wrong",
        Some(&server.fingerprint),
    ))
    .await;
    assert!(matches!(kind, ErrorKind::SshAuthFailed), "{kind:?}");
}

#[tokio::test]
async fn password_auth_falls_back_to_keyboard_interactive() {
    let server = start_server(Behavior {
        keyboard_interactive_only: true,
        ..Behavior::default()
    })
    .await;

    SshConnection::connect(password_params(
        &server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await
    .unwrap()
    .disconnect()
    .await;

    let kind = connect_error(password_params(
        &server,
        "wrong",
        Some(&server.fingerprint),
    ))
    .await;
    assert!(matches!(kind, ErrorKind::SshAuthFailed), "{kind:?}");
}

#[tokio::test]
async fn key_file_auth_with_and_without_a_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let mut rng = rand::rng();
    let plain = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let encrypted = PrivateKey::random(&mut rng, Algorithm::Ed25519)
        .unwrap()
        .encrypt(&mut rng, PASSPHRASE)
        .unwrap();

    let plain_path = write_key(dir.path(), "plain", &plain);
    let encrypted_path = write_key(dir.path(), "encrypted", &encrypted);

    let plain_server = start_server(Behavior {
        authorized_key: Some(plain.public_key().clone()),
        ..Behavior::default()
    })
    .await;
    SshConnection::connect(key_params(&plain_server, plain_path.clone(), None))
        .await
        .unwrap()
        .disconnect()
        .await;

    let encrypted_server = start_server(Behavior {
        authorized_key: Some(encrypted.public_key().clone()),
        ..Behavior::default()
    })
    .await;
    SshConnection::connect(key_params(
        &encrypted_server,
        encrypted_path.clone(),
        Some(PASSPHRASE),
    ))
    .await
    .unwrap()
    .disconnect()
    .await;

    let kind = connect_error(key_params(
        &encrypted_server,
        encrypted_path.clone(),
        None,
    ))
    .await;
    assert!(
        matches!(kind, ErrorKind::SshKeyPassphraseRequired),
        "{kind:?}"
    );

    let kind = connect_error(key_params(
        &encrypted_server,
        encrypted_path,
        Some("wrong passphrase"),
    ))
    .await;
    assert!(matches!(kind, ErrorKind::SshKeyInvalid), "{kind:?}");

    let kind = connect_error(key_params(
        &plain_server,
        dir.path().join("does-not-exist"),
        None,
    ))
    .await;
    assert!(
        matches!(kind, ErrorKind::SshKeyFileUnreadable(_)),
        "{kind:?}"
    );

    let garbage = dir.path().join("garbage");
    std::fs::write(&garbage, "not a key").unwrap();
    let kind = connect_error(key_params(&plain_server, garbage, None)).await;
    assert!(matches!(kind, ErrorKind::SshKeyInvalid), "{kind:?}");
}

#[tokio::test]
async fn a_key_the_server_does_not_know_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut rng = rand::rng();
    let known = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let stranger = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let path = write_key(dir.path(), "stranger", &stranger);

    let server = start_server(Behavior {
        authorized_key: Some(known.public_key().clone()),
        ..Behavior::default()
    })
    .await;
    let kind = connect_error(key_params(&server, path, None)).await;
    assert!(matches!(kind, ErrorKind::SshAuthFailed), "{kind:?}");
}

#[tokio::test]
async fn rsa_key_file_auth() {
    let dir = tempfile::tempdir().unwrap();
    let key =
        PrivateKey::random(&mut rand::rng(), Algorithm::Rsa { hash: None })
            .unwrap();
    let path = write_key(dir.path(), "rsa", &key);

    let server = start_server(Behavior {
        authorized_key: Some(key.public_key().clone()),
        ..Behavior::default()
    })
    .await;
    SshConnection::connect(key_params(&server, path, None))
        .await
        .unwrap()
        .disconnect()
        .await;
}

#[tokio::test]
async fn probes_report_missing_capabilities() {
    for (allow_sftp, allow_exec) in
        [(true, false), (false, true), (false, false)]
    {
        let server = start_server(Behavior {
            allow_sftp,
            allow_exec,
            ..Behavior::default()
        })
        .await;
        let connection = SshConnection::connect(password_params(
            &server,
            PASSWORD,
            Some(&server.fingerprint),
        ))
        .await
        .unwrap();

        assert_eq!(
            connection.probe_capabilities(None).await,
            SshCapabilities {
                sftp: allow_sftp,
                exec: allow_exec,
                pty: Some(allow_exec)
            }
        );
        if !allow_sftp {
            assert!(connection.open_sftp().await.is_err());
        }
        connection.disconnect().await;
    }
}

#[tokio::test]
async fn a_refused_connection_is_a_connection_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let kind = connect_error(SshConnectionParams {
        host: "127.0.0.1".into(),
        port,
        username: USER.into(),
        auth: SshAuth::Password(secret(PASSWORD)),
        pinned_fingerprint: None,
    })
    .await;
    assert!(
        matches!(kind, ErrorKind::SshConnectionFailed(_)),
        "{kind:?}"
    );
}

/// A server in a temporary folder, a client connected to it and a scratch
/// folder on this computer, with helpers to look at what is on the server.
pub(super) struct Fixture {
    pub server: TestServer,
    pub client: Arc<SftpClient>,
    pub local: tempfile::TempDir,
}

impl Fixture {
    pub async fn new() -> Self {
        Self::with(Behavior::default()).await
    }

    pub async fn with(behavior: Behavior) -> Self {
        let server = start_server(behavior).await;
        let client = Arc::new(connected_client(&server).await.unwrap());
        Self {
            server,
            client,
            local: tempfile::tempdir().unwrap(),
        }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.server
            .fs
            .host_path(&format!("{CWD}/{}", relative.trim_start_matches('/')))
    }

    pub fn write(&self, relative: &str, contents: &[u8]) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub fn read(&self, relative: &str) -> Vec<u8> {
        std::fs::read(self.path(relative)).unwrap()
    }

    pub fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    pub fn make_dir(&self, relative: &str) {
        std::fs::create_dir_all(self.path(relative)).unwrap();
    }

    pub fn leftovers(&self) -> Vec<String> {
        leftover_files(&self.server.fs.root)
    }
}

/// The kind of the error a result failed with.
pub(super) fn kind<T>(result: crate::Result<T>) -> ErrorKind {
    error_kind(result.err().expect("expected an error"))
}

/// A zip with the given entries, as the bytes of a jar or a pack.
pub(super) fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, contents) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[tokio::test]
async fn the_probe_reports_a_missing_terminal() {
    let server = start_server(Behavior {
        allow_pty: false,
        ..Behavior::default()
    })
    .await;
    let connection = SshConnection::connect(password_params(
        &server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await
    .unwrap();

    assert_eq!(
        connection.probe_capabilities(None).await,
        SshCapabilities {
            sftp: true,
            exec: true,
            pty: Some(false)
        }
    );
    let error = connection.open_terminal("/", 80, 24).await.unwrap_err();
    assert!(matches!(error_kind(error), ErrorKind::SshPtyUnavailable));
    connection.disconnect().await;
}

#[tokio::test]
async fn a_host_without_sh_does_not_run_commands() {
    let server = start_server(Behavior {
        exec_script: Some(Arc::new(|_| {
            ExecReply::exiting(127, "sh: command not found")
        })),
        ..Behavior::default()
    })
    .await;
    let connection = SshConnection::connect(password_params(
        &server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await
    .unwrap();

    assert!(!connection.probe_capabilities(None).await.exec);
    connection.disconnect().await;
}

#[tokio::test]
async fn a_probe_that_cannot_finish_keeps_what_was_known() {
    let server = start_server(Behavior::default()).await;
    let connection = SshConnection::connect(password_params(
        &server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await
    .unwrap();
    server.kill_connections();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let known = SshCapabilities {
        sftp: true,
        exec: true,
        pty: Some(true),
    };
    assert_eq!(connection.probe_capabilities(Some(known)).await, known);
    assert_eq!(
        connection.probe_capabilities(None).await,
        SshCapabilities {
            sftp: false,
            exec: false,
            pty: None
        }
    );
}

#[tokio::test]
async fn a_terminal_opens_in_the_given_folder_through_the_login_shell() {
    let server = start_server(Behavior::default()).await;
    let connection = SshConnection::connect(password_params(
        &server,
        PASSWORD,
        Some(&server.fingerprint),
    ))
    .await
    .unwrap();

    let channel = connection
        .open_terminal("/srv/o'neil", 90, 30)
        .await
        .unwrap();
    let executed = server.executed.lock().clone();

    assert_eq!(
        executed,
        [super::shell::in_directory(
            "/srv/o'neil",
            "exec \"${SHELL:-sh}\" -l"
        )]
    );
    assert_eq!(*server.terminal_size.lock(), Some((90, 30)));
    let _ = channel.close().await;
    connection.disconnect().await;
}
