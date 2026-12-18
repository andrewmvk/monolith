//! Connecting to, authenticating with and probing a user-owned SSH server.
use crate::ErrorKind;
use crate::ssh::exec::{ExecLimits, ExecOutput, TailBuffer};
use crate::ssh::fingerprint::fingerprint_of;
use crate::ssh::shell::{failure_detail, in_directory};
use parking_lot::Mutex;
use russh::client::{self, KeyboardInteractiveAuthResponse};
use russh::keys::{
    PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
    decode_secret_key,
};
use russh::{
    Channel, ChannelMsg, ChannelOpenFailure, ChannelStream, Disconnect,
    MethodKind, Sig,
};
use russh_sftp::client::{Config as SftpConfig, RawSftpSession, SftpSession};
use russh_sftp::protocol::Version;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const CHANNEL_TIMEOUT: Duration = Duration::from_secs(15);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const KEEPALIVE_MAX: usize = 3;
const CHANNEL_WINDOW_SIZE: u32 = 4 * 1024 * 1024;
const KEYBOARD_INTERACTIVE_ROUNDS: usize = 4;
const EXEC_PROBE_COMMAND: &str = "sh -c 'printf monolith'";
const EXEC_PROBE_OUTPUT: &str = "monolith";
const EXEC_PROBE_MAX_BYTES: usize = 1024;
const TERMINAL_TYPE: &str = "xterm-256color";
const TERMINAL_SHELL_SCRIPT: &str = "exec \"${SHELL:-sh}\" -l";

pub enum SshAuth {
    Password(SecretString),
    KeyFile {
        path: PathBuf,
        passphrase: Option<SecretString>,
    },
}

pub struct SshConnectionParams {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuth,
    /// The trusted host-key fingerprint. When `None`, no host key is trusted
    /// and connecting fails with [`ErrorKind::SshHostKeyUnknown`] before any
    /// credential is sent.
    pub pinned_fingerprint: Option<String>,
}

/// A [`SshAuth`] with its key file already read, so a bad key fails before
/// any network traffic.
enum Credential {
    Password(SecretString),
    Key(Arc<PrivateKey>),
}

/// What a server offers, as seen by [`SshConnection::probe_capabilities`].
/// `pty` is whether an interactive shell with a terminal can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshCapabilities {
    pub sftp: bool,
    pub exec: bool,
    #[serde(default)]
    pub pty: Option<bool>,
}

/// The answer of one capability probe. `Unknown` is a probe that could not
/// finish, for example because the host was slow or the connection dropped:
/// it says nothing about the host and must not replace what is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    Yes,
    No,
    Unknown,
}

impl Probe {
    fn resolve(self, known: Option<bool>) -> Option<bool> {
        match self {
            Self::Yes => Some(true),
            Self::No => Some(false),
            Self::Unknown => known,
        }
    }
}

/// Verifies the host key against the pinned fingerprint and records the one
/// the server presented, so that a rejection can be explained to the user.
struct HostKeyVerifier {
    pinned: Option<String>,
    presented: Arc<Mutex<Option<String>>>,
}

impl client::Handler for HostKeyVerifier {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fingerprint = fingerprint_of(&server_public_key.public_key());
        let trusted = self.pinned.as_deref() == Some(fingerprint.as_str());
        *self.presented.lock() = Some(fingerprint);
        Ok(trusted)
    }
}

/// Why [`SshConnection::open_tunnel`] could not open a tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelError {
    /// The SSH host forbids port forwarding.
    Refused,
    /// The host allows forwarding but nothing accepted the connection.
    TargetUnreachable,
    /// The host did not open the tunnel for another reason, which is
    /// described.
    Failed(String),
    /// The SSH session ended.
    Disconnected,
}

impl TunnelError {
    /// What a host that rejects a `direct-tcpip` channel open says. Only a
    /// rejection that says forwarding is not allowed is [`Self::Refused`].
    fn from_open_failure(failure: ChannelOpenFailure) -> Self {
        match failure {
            ChannelOpenFailure::AdministrativelyProhibited
            | ChannelOpenFailure::UnknownChannelType => Self::Refused,
            ChannelOpenFailure::ConnectFailed => Self::TargetUnreachable,
            ChannelOpenFailure::ResourceShortage => Self::Failed(
                "the SSH host has no resources left to open it".to_owned(),
            ),
            ChannelOpenFailure::Other { code, reason } => {
                Self::Failed(if reason.is_empty() {
                    format!("the SSH host refused it with code {code}")
                } else {
                    reason
                })
            }
        }
    }
}

pub struct SshConnection {
    handle: client::Handle<HostKeyVerifier>,
    host_key_fingerprint: String,
}

fn connection_failed(error: impl std::fmt::Display) -> crate::Error {
    ErrorKind::SshConnectionFailed(error.to_string()).into()
}

fn timed_out(what: &str) -> crate::Error {
    connection_failed(format!("{what} timed out"))
}

fn host_key_error(
    pinned: Option<&str>,
    presented: Option<String>,
) -> Option<crate::Error> {
    match (pinned, presented) {
        (None, Some(fingerprint)) => {
            Some(ErrorKind::SshHostKeyUnknown { fingerprint }.into())
        }
        (Some(expected), Some(actual)) if expected != actual => Some(
            ErrorKind::SshHostKeyChanged {
                expected: expected.to_owned(),
                actual,
            }
            .into(),
        ),
        _ => None,
    }
}

async fn load_private_key(
    path: PathBuf,
    passphrase: Option<SecretString>,
) -> crate::Result<PrivateKey> {
    let contents = tokio::fs::read_to_string(&path).await.map_err(|error| {
        ErrorKind::SshKeyFileUnreadable(match error.kind() {
            std::io::ErrorKind::NotFound => "the file does not exist".into(),
            std::io::ErrorKind::PermissionDenied => "permission denied".into(),
            std::io::ErrorKind::InvalidData => {
                "the file is not a text private key".into()
            }
            _ => error.to_string(),
        })
    })?;

    let had_passphrase = passphrase.is_some();
    let decoded = tokio::task::spawn_blocking(move || {
        decode_secret_key(
            &contents,
            passphrase.as_ref().map(|value| value.expose_secret()),
        )
    })
    .await?;

    decoded.map_err(|error| match error {
        russh::keys::Error::KeyIsEncrypted if !had_passphrase => {
            ErrorKind::SshKeyPassphraseRequired.into()
        }
        _ => ErrorKind::SshKeyInvalid.into(),
    })
}

async fn wait_for_channel_reply(channel: &mut Channel<client::Msg>) -> bool {
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Success => return true,
            ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::Eof => {
                return false;
            }
            _ => {}
        }
    }
    false
}

async fn collect_exec(
    channel: &mut Channel<client::Msg>,
    command: &str,
    collected: &mut TailBuffer,
) -> crate::Result<Option<u32>> {
    channel
        .exec(true, command)
        .await
        .map_err(|_| ErrorKind::SshDisconnected)?;
    channel
        .eof()
        .await
        .map_err(|_| ErrorKind::SshDisconnected)?;

    let mut exit_code = None;
    let mut ended = false;
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data }
            | ChannelMsg::ExtendedData { data, .. } => collected.push(&data),
            ChannelMsg::ExitStatus { exit_status } => {
                exit_code = Some(exit_status);
            }
            ChannelMsg::Eof => ended = true,
            ChannelMsg::Failure => {
                return Err(ErrorKind::SshExecUnavailable.into());
            }
            ChannelMsg::Close => break,
            _ => {}
        }
        if ended && exit_code.is_some() {
            break;
        }
    }
    Ok(exit_code)
}

impl SshConnection {
    /// Connects, verifies the host key and authenticates.
    ///
    /// The host key is checked before any credential is sent. An unknown or
    /// changed key aborts the connection with [`ErrorKind::SshHostKeyUnknown`]
    /// or [`ErrorKind::SshHostKeyChanged`].
    pub async fn connect(params: SshConnectionParams) -> crate::Result<Self> {
        let SshConnectionParams {
            host,
            port,
            username,
            auth,
            pinned_fingerprint,
        } = params;

        let credential = match auth {
            SshAuth::Password(password) => Credential::Password(password),
            SshAuth::KeyFile { path, passphrase } => Credential::Key(Arc::new(
                load_private_key(path, passphrase).await?,
            )),
        };

        let presented = Arc::new(Mutex::new(None));
        let verifier = HostKeyVerifier {
            pinned: pinned_fingerprint.clone(),
            presented: presented.clone(),
        };
        let config = client::Config {
            keepalive_interval: Some(KEEPALIVE_INTERVAL),
            keepalive_max: KEEPALIVE_MAX,
            window_size: CHANNEL_WINDOW_SIZE,
            nodelay: true,
            ..client::Config::default()
        };

        let connected = timeout(
            CONNECT_TIMEOUT,
            client::connect(Arc::new(config), (host.as_str(), port), verifier),
        )
        .await
        .map_err(|_| timed_out("connecting"))?;

        let presented_fingerprint = presented.lock().clone();
        let mut handle = match connected {
            Ok(handle) => handle,
            Err(error) => {
                return Err(host_key_error(
                    pinned_fingerprint.as_deref(),
                    presented_fingerprint,
                )
                .unwrap_or_else(|| connection_failed(error)));
            }
        };
        let host_key_fingerprint = presented_fingerprint
            .ok_or_else(|| connection_failed("the server sent no host key"))?;

        let authenticated = timeout(
            AUTH_TIMEOUT,
            Self::authenticate(&mut handle, &username, &credential),
        )
        .await
        .map_err(|_| timed_out("authenticating"))??;
        if !authenticated {
            return Err(ErrorKind::SshAuthFailed.into());
        }

        Ok(Self {
            handle,
            host_key_fingerprint,
        })
    }

    async fn authenticate(
        handle: &mut client::Handle<HostKeyVerifier>,
        username: &str,
        credential: &Credential,
    ) -> crate::Result<bool> {
        match credential {
            Credential::Password(password) => {
                Self::authenticate_password(handle, username, password).await
            }
            Credential::Key(key) => {
                let hash_alg = if key.algorithm().is_rsa() {
                    handle
                        .best_supported_rsa_hash()
                        .await
                        .map_err(connection_failed)?
                        .flatten()
                } else {
                    None
                };
                let result = handle
                    .authenticate_publickey(
                        username,
                        PrivateKeyWithHashAlg::new(key.clone(), hash_alg),
                    )
                    .await
                    .map_err(connection_failed)?;
                Ok(result.success())
            }
        }
    }

    /// Tries the `password` method, then falls back to `keyboard-interactive`
    /// (answering every prompt with the password) for servers that only
    /// offer the latter.
    async fn authenticate_password(
        handle: &mut client::Handle<HostKeyVerifier>,
        username: &str,
        password: &SecretString,
    ) -> crate::Result<bool> {
        let result = handle
            .authenticate_password(username, password.expose_secret())
            .await
            .map_err(connection_failed)?;
        let client::AuthResult::Failure {
            remaining_methods, ..
        } = result
        else {
            return Ok(true);
        };
        if !remaining_methods.contains(&MethodKind::KeyboardInteractive) {
            return Ok(false);
        }

        let mut response = handle
            .authenticate_keyboard_interactive_start(username, None)
            .await
            .map_err(connection_failed)?;
        for _ in 0..KEYBOARD_INTERACTIVE_ROUNDS {
            match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(true),
                KeyboardInteractiveAuthResponse::Failure { .. } => {
                    return Ok(false);
                }
                KeyboardInteractiveAuthResponse::InfoRequest {
                    prompts,
                    ..
                } => {
                    let answers = prompts
                        .iter()
                        .map(|_| password.expose_secret().to_owned())
                        .collect();
                    response = handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(connection_failed)?;
                }
            }
        }
        Ok(false)
    }

    pub fn host_key_fingerprint(&self) -> &str {
        &self.host_key_fingerprint
    }

    /// Whether the underlying SSH session has ended, for example because the
    /// server went away or keepalives stopped being answered.
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    async fn open_sftp_stream(
        &self,
    ) -> crate::Result<ChannelStream<client::Msg>> {
        let open = async {
            let mut channel = self
                .handle
                .channel_open_session()
                .await
                .map_err(|_| ErrorKind::SshDisconnected)?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(|_| ErrorKind::SshDisconnected)?;
            if !wait_for_channel_reply(&mut channel).await {
                return Err(ErrorKind::SshSftpUnavailable.into());
            }
            Ok(channel.into_stream())
        };
        timeout(CHANNEL_TIMEOUT, open)
            .await
            .map_err(|_| timed_out("opening the SFTP channel"))?
    }

    /// Opens the SFTP subsystem on a new channel.
    pub async fn open_sftp(&self) -> crate::Result<SftpSession> {
        self.open_sftp_with_config(SftpConfig::default()).await
    }

    /// Opens the SFTP subsystem on a new channel with custom packet sizes,
    /// pipelining depth and request timeout.
    pub async fn open_sftp_with_config(
        &self,
        config: SftpConfig,
    ) -> crate::Result<SftpSession> {
        let stream = self.open_sftp_stream().await?;
        timeout(
            CHANNEL_TIMEOUT,
            SftpSession::new_with_config(stream, config),
        )
        .await
        .map_err(|_| timed_out("starting SFTP"))?
        .map_err(|_| ErrorKind::SshSftpUnavailable.into())
    }

    /// Opens the SFTP subsystem on a new channel without the high-level
    /// session, for protocol extensions it does not expose. Returns the
    /// extensions the server advertised along with the session.
    pub async fn open_raw_sftp(
        &self,
        config: SftpConfig,
    ) -> crate::Result<(RawSftpSession, Version)> {
        let stream = self.open_sftp_stream().await?;
        let session = RawSftpSession::new_with_config(stream, config);
        let version = timeout(CHANNEL_TIMEOUT, session.init())
            .await
            .map_err(|_| timed_out("starting SFTP"))?
            .map_err(|_| ErrorKind::SshSftpUnavailable)?;
        Ok((session, version))
    }

    /// Opens a `direct-tcpip` tunnel from the SSH host to `host:port`, as
    /// `ssh -L` does, and returns it as a byte stream.
    pub async fn open_tunnel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<ChannelStream<client::Msg>, TunnelError> {
        match self
            .handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0)
            .await
        {
            Ok(channel) => Ok(channel.into_stream()),
            Err(russh::Error::ChannelOpenFailure(failure)) => {
                Err(TunnelError::from_open_failure(failure))
            }
            Err(_) => Err(TunnelError::Disconnected),
        }
    }

    /// Runs `command` through the account's shell and collects what it prints.
    /// Standard output and error arrive interleaved, and only the last
    /// `max_output_bytes` are kept. Nothing is sent to its standard input.
    /// When the command does not finish in time or `cancel` fires, the server
    /// is sent a TERM signal and the channel is closed. Closing a channel
    /// without a terminal only closes the pipes of the command, so a server
    /// that ignores the signal can let it run on.
    pub async fn exec(
        &self,
        command: &str,
        limits: ExecLimits,
        cancel: &CancellationToken,
    ) -> crate::Result<ExecOutput> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|_| ErrorKind::SshDisconnected)?;
        let mut collected = TailBuffer::new(limits.max_output_bytes);
        let outcome = {
            let run = collect_exec(&mut channel, command, &mut collected);
            tokio::select! {
                biased;
                () = cancel.cancelled() => None,
                finished = timeout(limits.timeout, run) => Some(finished),
            }
        };
        if !matches!(outcome, Some(Ok(_))) {
            let _ = channel.signal(Sig::TERM).await;
        }
        let _ = channel.close().await;
        match outcome {
            None => Err(ErrorKind::SshCancelled.into()),
            Some(Ok(finished)) => Ok(collected.finish(finished?)),
            Some(Err(_)) => Err(ErrorKind::SshExecTimedOut {
                seconds: limits.timeout.as_secs(),
                output: failure_detail(&collected.finish(None)),
            }
            .into()),
        }
    }

    async fn probe_exec(&self) -> Probe {
        let limits = ExecLimits {
            timeout: PROBE_TIMEOUT,
            max_output_bytes: EXEC_PROBE_MAX_BYTES,
        };
        match self
            .exec(EXEC_PROBE_COMMAND, limits, &CancellationToken::new())
            .await
        {
            Ok(output)
                if output.exit_code.unwrap_or(0) == 0
                    && output.text().contains(EXEC_PROBE_OUTPUT) =>
            {
                Probe::Yes
            }
            Ok(_) => Probe::No,
            Err(error) => match error.downcast_ref::<ErrorKind>() {
                Some(ErrorKind::SshExecUnavailable) => Probe::No,
                _ => Probe::Unknown,
            },
        }
    }

    async fn probe_sftp(&self) -> Probe {
        match timeout(PROBE_TIMEOUT, self.open_sftp()).await {
            Ok(Ok(sftp)) => {
                let _ = sftp.close().await;
                Probe::Yes
            }
            Ok(Err(error)) => match error.downcast_ref::<ErrorKind>() {
                Some(ErrorKind::SshSftpUnavailable) => Probe::No,
                _ => Probe::Unknown,
            },
            Err(_) => Probe::Unknown,
        }
    }

    /// Asks the host for a terminal and then for `command` on it.
    async fn request_terminal(
        channel: &mut Channel<client::Msg>,
        cols: u32,
        rows: u32,
        command: &str,
    ) -> Result<(), ErrorKind> {
        channel
            .request_pty(true, TERMINAL_TYPE, cols, rows, 0, 0, &[])
            .await
            .map_err(|_| ErrorKind::SshDisconnected)?;
        if !wait_for_channel_reply(channel).await {
            return Err(ErrorKind::SshPtyUnavailable);
        }
        channel
            .exec(true, command)
            .await
            .map_err(|_| ErrorKind::SshDisconnected)?;
        if !wait_for_channel_reply(channel).await {
            return Err(ErrorKind::SshPtyUnavailable);
        }
        Ok(())
    }

    /// Opens a channel with a terminal. The channel is closed again when the
    /// host does not answer in time or refuses, so a failed attempt does not
    /// use up one of the channels the host allows per connection.
    async fn start_terminal(
        &self,
        cols: u32,
        rows: u32,
        command: &str,
    ) -> crate::Result<Channel<client::Msg>> {
        let mut channel =
            timeout(PROBE_TIMEOUT, self.handle.channel_open_session())
                .await
                .map_err(|_| timed_out("opening the terminal"))?
                .map_err(|_| ErrorKind::SshDisconnected)?;
        let requested = timeout(
            PROBE_TIMEOUT,
            Self::request_terminal(&mut channel, cols, rows, command),
        )
        .await;
        match requested {
            Ok(Ok(())) => Ok(channel),
            failed => {
                let _ = channel.close().await;
                match failed {
                    Ok(Err(error)) => Err(error.into()),
                    _ => Err(timed_out("opening the terminal")),
                }
            }
        }
    }

    /// Opens an interactive login shell on a pseudo-terminal of `cols` by
    /// `rows`, starting in `directory`.
    pub async fn open_terminal(
        &self,
        directory: &str,
        cols: u32,
        rows: u32,
    ) -> crate::Result<Channel<client::Msg>> {
        let command = in_directory(directory, TERMINAL_SHELL_SCRIPT);
        self.start_terminal(cols, rows, &command).await
    }

    /// Opens a terminal channel and closes it again. Only a refusal of the
    /// host counts as `No`.
    async fn probe_pty(&self) -> Probe {
        let command = in_directory(".", TERMINAL_SHELL_SCRIPT);
        match self.start_terminal(80, 24, &command).await {
            Ok(channel) => {
                let _ = channel.close().await;
                Probe::Yes
            }
            Err(error) => match error.downcast_ref::<ErrorKind>() {
                Some(ErrorKind::SshPtyUnavailable) => Probe::No,
                _ => Probe::Unknown,
            },
        }
    }

    /// Reports whether SFTP, command execution and a terminal are available.
    /// None of the probes changes anything on the server: the exec probe
    /// prints a word. A probe that cannot finish keeps its value from `known`
    /// instead of reporting a refusal.
    pub async fn probe_capabilities(
        &self,
        known: Option<SshCapabilities>,
    ) -> SshCapabilities {
        SshCapabilities {
            sftp: self
                .probe_sftp()
                .await
                .resolve(known.map(|known| known.sftp))
                .unwrap_or(false),
            exec: self
                .probe_exec()
                .await
                .resolve(known.map(|known| known.exec))
                .unwrap_or(false),
            pty: self
                .probe_pty()
                .await
                .resolve(known.and_then(|known| known.pty)),
        }
    }

    pub async fn disconnect(&self) {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_prohibition_is_reported_as_refused_forwarding() {
        use ChannelOpenFailure::*;
        assert_eq!(
            TunnelError::from_open_failure(AdministrativelyProhibited),
            TunnelError::Refused
        );
        assert_eq!(
            TunnelError::from_open_failure(UnknownChannelType),
            TunnelError::Refused
        );
        assert_eq!(
            TunnelError::from_open_failure(ConnectFailed),
            TunnelError::TargetUnreachable
        );
        assert!(matches!(
            TunnelError::from_open_failure(ResourceShortage),
            TunnelError::Failed(_)
        ));
        assert_eq!(
            TunnelError::from_open_failure(Other {
                code: 99,
                reason: "too many tunnels".to_owned()
            }),
            TunnelError::Failed("too many tunnels".to_owned())
        );
    }
}
