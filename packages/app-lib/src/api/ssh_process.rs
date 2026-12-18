use crate::ErrorKind;
use crate::api::pack_history::{server_exited, server_launching};
use crate::api::ssh_capabilities::{
    commands_allowed, reprobe_on_denial, require_commands,
};
use crate::api::ssh_console;
use crate::api::ssh_files::with_client;
use crate::api::ssh_properties;
use crate::ssh::manager::Retry;
use crate::ssh::process::{
    self, Signal, StartProgress, StartSearch, StopMethod, Targets,
    eula_refused, stop_method, wait_until_gone,
};
use crate::state::State;
use dashmap::{DashMap, DashSet};
use serde::Serialize;
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::time::{Instant, sleep};

const START_POLL_INTERVAL: Duration = Duration::from_millis(400);
const START_CAP: Duration = Duration::from_secs(12);
const STOP_CAP: Duration = Duration::from_secs(60);
const KILL_CAP: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(1500);

static LAST_SEEN_RUNNING: LazyLock<DashMap<String, bool>> =
    LazyLock::new(DashMap::new);

static INSTALLING: LazyLock<DashSet<String>> = LazyLock::new(DashSet::new);

/// Keeps a server marked as being set up from a modpack, which refuses
/// [`start`] until it is dropped.
pub(crate) struct InstallGuard(String);

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.remove(&self.0);
    }
}

/// Marks `id` as being set up from a modpack. Fails when it already is.
pub(crate) fn begin_install(id: &str) -> crate::Result<InstallGuard> {
    if INSTALLING.insert(id.to_owned()) {
        Ok(InstallGuard(id.to_owned()))
    } else {
        Err(crate::error::input_error(
            "this server is already being set up from a modpack",
        ))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SshProcessStatus {
    pub running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SshStopOutcome {
    Stopped,
    StillRunning,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SshRestartOutcome {
    Restarted,
    StillRunning,
}

async fn guarded<T>(
    id: &str,
    operation: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let result = operation.await;
    if let Err(error) = &result {
        reprobe_on_denial(id, error).await;
    }
    result
}

async fn note_launch(id: &str) {
    if let Ok(state) = State::get().await {
        server_launching(id, &state).await;
    }
}

async fn note_exit(id: &str) {
    if let Ok(state) = State::get().await {
        server_exited(id, &state).await;
    }
}

fn observe_running(id: &str, running: bool) {
    let previous = LAST_SEEN_RUNNING.insert(id.to_owned(), running);
    let id = id.to_owned();
    match (previous, running) {
        (Some(false), true) => {
            tokio::spawn(async move { note_launch(&id).await });
        }
        (Some(true), false) => {
            tokio::spawn(async move { note_exit(&id).await });
        }
        _ => {}
    }
}

pub(crate) async fn inspect_running(state: &State, id: &str) -> Option<bool> {
    if !commands_allowed(state, id).await.ok()? {
        return None;
    }
    let running = current_targets(id).await.ok()?.is_running();
    Some(running)
}

async fn current_targets(id: &str) -> crate::Result<Targets> {
    with_client(id, Retry::Safe, |client| async move {
        process::targets(&client).await
    })
    .await
}

async fn wait_for_exit(
    id: &str,
    cap: Duration,
) -> crate::Result<SshStopOutcome> {
    let gone = wait_until_gone(
        || async move { Ok(current_targets(id).await?.is_running()) },
        cap,
        POLL_INTERVAL,
    )
    .await?;
    Ok(if gone {
        SshStopOutcome::Stopped
    } else {
        SshStopOutcome::StillRunning
    })
}

/// Whether the server is running now: its process, or an answer to a ping.
/// Without commands only the ping can tell.
pub(crate) async fn server_running(
    state: &State,
    id: &str,
) -> crate::Result<bool> {
    if commands_allowed(state, id).await?
        && current_targets(id).await?.is_running()
    {
        return Ok(true);
    }
    Ok(ssh_console::is_online(id).await)
}

#[tracing::instrument]
pub async fn status(id: &str) -> crate::Result<SshProcessStatus> {
    guarded(id, async {
        let state = State::get().await?;
        require_commands(&state, id).await?;
        let targets = current_targets(id).await?;
        observe_running(id, targets.is_running());
        Ok(SshProcessStatus {
            running: targets.is_running(),
        })
    })
    .await
}

async fn watch_start(id: &str) -> crate::Result<()> {
    let deadline = Instant::now() + START_CAP;
    loop {
        let probe = with_client(id, Retry::Safe, |client| async move {
            process::probe_start(&client).await
        })
        .await?;
        match probe.progress() {
            StartProgress::Booted => return Ok(()),
            StartProgress::Exited { output } => {
                return Err(if eula_refused(&output) {
                    ErrorKind::SshServerEulaNotAccepted
                } else {
                    ErrorKind::SshServerStartFailed { output }
                }
                .into());
            }
            StartProgress::Booting => {}
        }
        if Instant::now() >= deadline {
            return Ok(());
        }
        sleep(START_POLL_INTERVAL).await;
    }
}

/// Starts the server with the start file in its folder, detached from the
/// SSH session. Looks every moment at the process and what it printed, and
/// returns when the server printed that it is ready, or has run for a while
/// without stopping. Fails as soon as the server stops again, with the end of
/// what it printed.
#[tracing::instrument]
pub async fn start(id: &str) -> crate::Result<()> {
    guarded(id, async {
        let state = State::get().await?;
        require_commands(&state, id).await?;
        if INSTALLING.contains(id) {
            return Err(ErrorKind::SshServerInstalling.into());
        }
        if current_targets(id).await?.is_running() {
            return Err(ErrorKind::SshServerRunning.into());
        }
        if let Err(error) = ssh_properties::ensure_rcon_on_first_start(id).await
        {
            tracing::warn!(
                "could not set an RCON password on {id} before its first start: {error}"
            );
        }
        note_launch(id).await;
        with_client(id, Retry::Never, |client| async move {
            let file = match process::find_start_file(&client).await? {
                StartSearch::Found(file) => file,
                StartSearch::InstallerOnly(installer) => {
                    return Err(
                        ErrorKind::SshStartInstallerOnly { installer }.into()
                    );
                }
                StartSearch::Nothing => {
                    return Err(ErrorKind::SshStartFileMissing.into());
                }
            };
            process::launch(&client, &file).await
        })
        .await?;

        observe_running(id, true);
        watch_start(id).await
    })
    .await
}

/// Stops the server with RCON `stop` when RCON is set up, and otherwise with
/// SIGTERM, then waits for it to exit. RCON `stop` counts only when the server
/// answered it: a connection that closed without an answer is a failure,
/// retried once on a fresh connection by the console, and then replaced by
/// SIGTERM at once. The caller offers [`kill`] when the server does not exit.
#[tracing::instrument]
pub async fn stop(id: &str) -> crate::Result<SshStopOutcome> {
    guarded(id, async {
        let state = State::get().await?;
        require_commands(&state, id).await?;
        let targets = current_targets(id).await?;
        if !targets.is_running() {
            return Ok(SshStopOutcome::Stopped);
        }
        let method = stop_method(
            ssh_console::rcon_configured(id).await.unwrap_or(false),
        );
        let stopped_by_rcon = method == StopMethod::Rcon
            && ssh_console::send_command(id, "stop").await.is_ok();
        if !stopped_by_rcon {
            with_client(id, Retry::Never, |client| {
                let targets = &targets;
                async move {
                    process::send_signal(&client, Signal::Term, targets).await
                }
            })
            .await?;
        }
        let outcome = wait_for_exit(id, STOP_CAP).await?;
        if outcome == SshStopOutcome::Stopped {
            observe_running(id, false);
        }
        Ok(outcome)
    })
    .await
}

/// Ends the server with SIGKILL. Only the processes that belong to the
/// server are signalled.
#[tracing::instrument]
pub async fn kill(id: &str) -> crate::Result<SshStopOutcome> {
    guarded(id, async {
        let state = State::get().await?;
        require_commands(&state, id).await?;
        let targets = current_targets(id).await?;
        with_client(id, Retry::Never, |client| {
            let targets = &targets;
            async move {
                process::send_signal(&client, Signal::Kill, targets).await
            }
        })
        .await?;
        let outcome = wait_for_exit(id, KILL_CAP).await?;
        if outcome == SshStopOutcome::Stopped {
            observe_running(id, false);
        }
        Ok(outcome)
    })
    .await
}

#[tracing::instrument]
pub async fn restart(id: &str) -> crate::Result<SshRestartOutcome> {
    if stop(id).await? == SshStopOutcome::StillRunning {
        return Ok(SshRestartOutcome::StillRunning);
    }
    start(id).await?;
    Ok(SshRestartOutcome::Restarted)
}
