//! Console, status and RCON of saved SSH servers.
//!
//! The log is followed over SFTP. Commands go through RCON, which the
//! Minecraft server offers on a TCP port; RCON is not encrypted, so it is
//! reached through an SSH tunnel to the server's own loopback. A host that
//! forbids forwarding is only used when its RCON port is on a local network,
//! so the password is never sent over the internet in the clear. The RCON
//! password is read from `server.properties` when a connection is made and is
//! never stored, logged or returned.
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::api::ssh_properties;
use crate::api::ssh_servers;
use crate::api::worlds::get_server_status;
use crate::ssh::log_tail::{LOG_FILE, LogTailer, TailUpdate, last_lines};
use crate::ssh::manager::{Retry, SshSessions, TailRegistration};
use crate::ssh::properties::PropertiesFile;
use crate::ssh::rcon::{
    self, BoxedStream, MAX_COMMAND_BYTES, RconClient, RconError,
};
use crate::ssh::validation::invalid;
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const SNAPSHOT_LINES: usize = 40;
const RETRY_DELAYS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];
const DEFAULT_RCON_PORT: u16 = 25575;
const DEFAULT_SERVER_PORT: u16 = 25565;
const LOOPBACK: &str = "127.0.0.1";

/// What the console of a server can do, from its `server.properties` and
/// log file.
#[derive(Debug, Serialize)]
pub struct SshConsoleCapabilities {
    /// The log file exists, so it can be followed.
    pub logs: bool,
    /// RCON is enabled and has a password, so commands can be sent. Whether
    /// the server is running is a separate question: see [`status`].
    pub rcon_configured: bool,
    /// The game port the server listens on.
    pub server_port: u16,
}

/// The result of pinging a server. An offline server is a result, not an
/// error.
#[derive(Debug, Serialize)]
pub struct SshServerStatus {
    pub online: bool,
    pub players_online: Option<i32>,
    pub players_max: Option<i32>,
    pub version: Option<String>,
    pub latency_ms: Option<i64>,
}

/// An error in a form that can be shown without the rest of the app's
/// error handling.
#[derive(Debug, Clone, Serialize)]
pub struct SshEventError {
    pub code: &'static str,
    pub message: String,
}

impl SshEventError {
    fn new(error: &crate::Error) -> Self {
        Self {
            code: crate::error_code(error),
            message: format!("{error:#}"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LogTailEvent {
    /// The server can be reached and the tail is running.
    Live,
    /// New lines. With `reset`, they replace everything shown so far.
    Lines { lines: Vec<String>, reset: bool },
    /// The server has no log file (yet).
    Missing,
    /// The server cannot be reached right now; the tail keeps trying.
    Reconnecting { error: SshEventError },
    /// The tail stopped because retrying cannot help, for example because
    /// the host key changed.
    Failed { error: SshEventError },
}

/// Receives the events of a log tail. Returning `false` ends the tail.
pub type LogTailSink = Arc<dyn Fn(LogTailEvent) -> bool + Send + Sync>;

struct RconSettings {
    port: u16,
    password: SecretString,
    /// Where the tunnel leads. This is the server's loopback unless
    /// `server-ip` binds the server to one address.
    target: String,
}

impl RconSettings {
    fn from_properties(file: Option<&PropertiesFile>) -> crate::Result<Self> {
        let value = |key: &str| file.and_then(|file| file.get(key));
        let enabled = value("enable-rcon").is_some_and(|v| v.trim() == "true");
        let password = value("rcon.password").unwrap_or_default();
        if !enabled || password.is_empty() {
            return Err(ErrorKind::SshRconDisabled.into());
        }
        let bound = value("server-ip")
            .map(str::trim)
            .filter(|ip| !ip.is_empty() && *ip != "0.0.0.0" && *ip != "::");
        Ok(Self {
            port: parse_port(value("rcon.port"), DEFAULT_RCON_PORT),
            password: SecretString::from(password.to_owned()),
            target: bound.unwrap_or(LOOPBACK).to_owned(),
        })
    }
}

fn parse_port(value: Option<&str>, default: u16) -> u16 {
    value
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or(default)
}

fn game_port(file: Option<&PropertiesFile>) -> u16 {
    parse_port(
        file.and_then(|file| file.get("server-port")),
        DEFAULT_SERVER_PORT,
    )
}

#[tracing::instrument]
pub async fn capabilities(id: &str) -> crate::Result<SshConsoleCapabilities> {
    let file = ssh_properties::load(id).await?;
    let server_port = game_port(file.as_ref());
    let logs = with_client(id, Retry::Safe, |client| async move {
        Ok(client.file_status(LOG_FILE).await?.is_some())
    })
    .await?;
    Ok(SshConsoleCapabilities {
        logs,
        rcon_configured: RconSettings::from_properties(file.as_ref()).is_ok(),
        server_port,
    })
}

/// Whether the server can be stopped with the RCON `stop` command.
pub(crate) async fn rcon_configured(id: &str) -> crate::Result<bool> {
    let file = ssh_properties::load(id).await?;
    Ok(RconSettings::from_properties(file.as_ref()).is_ok())
}

/// Whether the server answers a status ping.
pub(crate) async fn is_online(id: &str) -> bool {
    let port = match ssh_properties::load(id).await {
        Ok(file) => Some(parse_port(
            file.as_ref().and_then(|file| file.get("server-port")),
            DEFAULT_SERVER_PORT,
        )),
        Err(_) => None,
    };
    status(id, port)
        .await
        .map(|status| status.online)
        .unwrap_or(false)
}

/// Pings the server at its join address and, when that does not answer, at
/// its SSH host on `server_port`, since a join address can be unreachable
/// from this computer while the server runs. `server_port` is the game port;
/// without it, the one in `server.properties` is used.
#[tracing::instrument]
pub async fn status(
    id: &str,
    server_port: Option<u16>,
) -> crate::Result<SshServerStatus> {
    let server = ssh_servers::require(id).await?;
    let port = match server_port {
        Some(port) => port,
        None => {
            game_port(ssh_properties::load(id).await.ok().flatten().as_ref())
        }
    };
    let host_address = if server.host.contains(':') {
        format!("[{}]:{port}", server.host)
    } else {
        format!("{}:{port}", server.host)
    };
    let mut addresses = Vec::from_iter(server.join_address);
    if !addresses.contains(&host_address) {
        addresses.push(host_address);
    }

    for address in &addresses {
        if let Ok(status) = get_server_status(address, None).await {
            return Ok(SshServerStatus {
                online: true,
                players_online: status.players.as_ref().map(|p| p.online),
                players_max: status.players.as_ref().map(|p| p.max),
                version: status.version.map(|version| version.name),
                latency_ms: status.ping,
            });
        }
    }
    Ok(SshServerStatus {
        online: false,
        players_online: None,
        players_max: None,
        version: None,
        latency_ms: None,
    })
}

/// The last lines of a server's log, read once. It is empty when the log does
/// not exist. The console uses it to show why a server stopped, which does
/// not depend on a tail that was running at the time.
#[tracing::instrument]
pub async fn log_snapshot(id: &str) -> crate::Result<Vec<String>> {
    let lines = with_client(id, Retry::Safe, |client| async move {
        last_lines(&client, SNAPSHOT_LINES).await
    })
    .await?;
    Ok(lines.unwrap_or_default())
}

/// Starts following the log of a server for `owner` and reports through
/// `sink`. A tail that is already running for the server is replaced. It
/// runs until [`stop_tail`] or [`stop_tails_of`], until the server is edited
/// or deleted, or until it fails in a way that retrying cannot fix.
pub fn start_tail(id: &str, owner: &str, sink: LogTailSink) {
    let registration = SshSessions::global().begin_tail(id, owner);
    let id = id.to_owned();
    tokio::spawn(run_tail(id, registration, sink));
}

pub fn stop_tail(id: &str) {
    SshSessions::global().stop_tail(id);
}

/// Stops every tail that `owner` started, for when whoever listens to them
/// is gone, such as a webview that reloaded.
pub fn stop_tails_of(owner: &str) {
    SshSessions::global().stop_tails_of(owner);
}

fn is_fatal(error: &crate::Error) -> bool {
    error
        .downcast_ref::<ErrorKind>()
        .is_some_and(ErrorKind::is_permanent_ssh_failure)
}

async fn poll_once(
    id: &str,
    tailer: &LogTailer,
) -> crate::Result<(LogTailer, Option<TailUpdate>)> {
    with_client(id, Retry::Safe, |client| {
        let mut tailer = tailer.clone();
        async move {
            let update = tailer.poll(&client).await?;
            Ok((tailer, update))
        }
    })
    .await
}

/// Waits for `delay`. Returns `false` when the tail was cancelled meanwhile.
async fn sleep_unless_cancelled(
    token: &CancellationToken,
    delay: Duration,
) -> bool {
    tokio::select! {
        () = token.cancelled() => false,
        () = sleep(delay) => true,
    }
}

async fn run_tail(
    id: String,
    registration: TailRegistration,
    sink: LogTailSink,
) {
    let token = registration.token().clone();
    let mut tailer = LogTailer::new();
    let mut failures = 0_usize;
    let mut live = false;

    loop {
        let polled = tokio::select! {
            () = token.cancelled() => return,
            polled = poll_once(&id, &tailer) => polled,
        };

        match polled {
            Ok((next, update)) => {
                tailer = next;
                failures = 0;
                if !live {
                    live = true;
                    if !sink(LogTailEvent::Live) {
                        return;
                    }
                }
                let event = update.map(|update| match update {
                    TailUpdate::Missing => LogTailEvent::Missing,
                    TailUpdate::Lines { lines, reset } => {
                        LogTailEvent::Lines { lines, reset }
                    }
                });
                if let Some(event) = event
                    && !sink(event)
                {
                    return;
                }
            }
            Err(error) if is_fatal(&error) => {
                sink(LogTailEvent::Failed {
                    error: SshEventError::new(&error),
                });
                return;
            }
            Err(error) => {
                if live || failures == 0 {
                    live = false;
                    let event = LogTailEvent::Reconnecting {
                        error: SshEventError::new(&error),
                    };
                    if !sink(event) {
                        return;
                    }
                }
                let delay = RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)];
                failures += 1;
                if !sleep_unless_cancelled(&token, delay).await {
                    return;
                }
                continue;
            }
        }

        if !tailer.has_backlog()
            && !sleep_unless_cancelled(&token, POLL_INTERVAL).await
        {
            return;
        }
    }
}

fn rcon_error(error: RconError) -> crate::Error {
    match error {
        RconError::AuthFailed => ErrorKind::SshRconAuthFailed.into(),
        RconError::Closed => {
            ErrorKind::SshRconUnreachable("the connection was closed".into())
                .into()
        }
        RconError::TimedOut => {
            ErrorKind::SshRconFailed("the server did not answer in time".into())
                .into()
        }
        RconError::CommandTooLong => command_too_long(),
        RconError::Protocol(message) => {
            ErrorKind::SshRconFailed(message).into()
        }
    }
}

fn command_too_long() -> crate::Error {
    ErrorKind::SshRconFailed(format!(
        "the command is longer than {MAX_COMMAND_BYTES} bytes"
    ))
    .into()
}

async fn connect_rcon(id: &str) -> crate::Result<RconClient<BoxedStream>> {
    let server = ssh_servers::require(id).await?;
    let file = ssh_properties::load(id).await?;
    let settings = RconSettings::from_properties(file.as_ref())?;
    drop(file);

    let stream = with_client(id, Retry::Safe, |client| {
        let (host, settings) = (&server.host, &settings);
        async move {
            rcon::open_stream(&client, host, &settings.target, settings.port)
                .await
        }
    })
    .await?;
    RconClient::login(stream, settings.password.expose_secret())
        .await
        .map_err(rcon_error)
}

/// Runs a command through RCON and returns its output.
///
/// The connection is opened on first use and reused. A connection that is
/// closed without an answer is a failure, never a success: the command is
/// sent once more on a fresh connection, so a server that restarted is picked
/// up again, and when that fails too the error is returned.
#[tracing::instrument(skip(command))]
pub async fn send_command(id: &str, command: &str) -> crate::Result<String> {
    let command = command.trim();
    if command.is_empty() {
        return Err(invalid("command", "must not be empty"));
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(command_too_long());
    }

    let slot = SshSessions::global().rcon(id);
    let mut session = slot.lock().await;
    let mut retries = 1;
    loop {
        if session.is_none() {
            *session = Some(connect_rcon(id).await?);
        }
        let client = session.as_mut().expect("the session was just opened");
        match client.command(command).await {
            Ok(output) => return Ok(output),
            Err(error @ RconError::Closed) => {
                *session = None;
                if retries == 0 {
                    return Err(rcon_error(error));
                }
                retries -= 1;
            }
            Err(error) => {
                *session = None;
                return Err(rcon_error(error));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(properties: &str) -> crate::Result<RconSettings> {
        RconSettings::from_properties(Some(&PropertiesFile::parse(properties)))
    }

    fn kind(error: crate::Error) -> ErrorKind {
        error.downcast::<ErrorKind>().expect("an ErrorKind")
    }

    #[test]
    fn rcon_needs_to_be_enabled_and_have_a_password() {
        for properties in [
            "",
            "enable-rcon=false\nrcon.password=secret\n",
            "enable-rcon=true\n",
            "enable-rcon=true\nrcon.password=\n",
        ] {
            let error = settings(properties).err().expect("not configured");
            assert!(
                matches!(kind(error), ErrorKind::SshRconDisabled),
                "{properties:?}"
            );
        }
        assert!(RconSettings::from_properties(None).is_err());
    }

    #[test]
    fn reads_the_rcon_settings() {
        let configured = settings(
            "enable-rcon=true\nrcon.port=25600\nrcon.password=p\\:w\n",
        )
        .unwrap();
        assert_eq!(configured.port, 25600);
        assert_eq!(configured.password.expose_secret(), "p:w");
        assert_eq!(configured.target, LOOPBACK);

        let defaults = settings("enable-rcon=true\nrcon.password=x\n").unwrap();
        assert_eq!(defaults.port, DEFAULT_RCON_PORT);

        let bound = settings(
            "enable-rcon=true\nrcon.password=x\nserver-ip=192.168.1.5\n",
        )
        .unwrap();
        assert_eq!(bound.target, "192.168.1.5");

        let wildcard =
            settings("enable-rcon=true\nrcon.password=x\nserver-ip=0.0.0.0\n")
                .unwrap();
        assert_eq!(wildcard.target, LOOPBACK);
    }

    #[test]
    fn falls_back_to_the_default_port_for_bad_values() {
        assert_eq!(parse_port(Some("abc"), 1), 1);
        assert_eq!(parse_port(Some("0"), 1), 1);
        assert_eq!(parse_port(Some("70000"), 1), 1);
        assert_eq!(parse_port(Some(" 25566 "), 1), 25566);
        assert_eq!(parse_port(None, 7), 7);
    }
}
