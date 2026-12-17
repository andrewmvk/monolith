use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::api::ssh_servers::load_record;
use crate::ssh::connection::SshCapabilities;
use crate::ssh::manager::Retry;
use crate::state::{State, ssh_servers};

pub(crate) fn can_run_commands(capabilities: Option<SshCapabilities>) -> bool {
    capabilities.is_some_and(|capabilities| capabilities.exec)
}

pub(crate) fn can_open_terminal(capabilities: Option<SshCapabilities>) -> bool {
    capabilities.is_some_and(|capabilities| capabilities.pty == Some(true))
}

pub(crate) async fn require_commands(
    state: &State,
    id: &str,
) -> crate::Result<()> {
    let record = load_record(state, id).await?;
    if can_run_commands(record.server.capabilities) {
        Ok(())
    } else {
        Err(ErrorKind::SshShellUnavailable.into())
    }
}

pub(crate) async fn require_terminal(
    state: &State,
    id: &str,
) -> crate::Result<()> {
    let record = load_record(state, id).await?;
    if can_open_terminal(record.server.capabilities) {
        Ok(())
    } else {
        Err(ErrorKind::SshShellUnavailable.into())
    }
}

pub(crate) async fn commands_allowed(
    state: &State,
    id: &str,
) -> crate::Result<bool> {
    let record = load_record(state, id).await?;
    Ok(can_run_commands(record.server.capabilities))
}

pub(crate) async fn store_capabilities(
    state: &State,
    id: &str,
    stored: Option<SshCapabilities>,
    probed: SshCapabilities,
) -> crate::Result<()> {
    if stored != Some(probed) {
        ssh_servers::set_capabilities(id, probed, &state.pool).await?;
    }
    Ok(())
}

async fn reprobe(id: &str) -> crate::Result<()> {
    let state = State::get().await?;
    let record = load_record(&state, id).await?;
    let known = record.server.capabilities;
    let probed = with_client(id, Retry::Safe, |client| async move {
        Ok(client.probe_capabilities(known).await)
    })
    .await?;
    store_capabilities(&state, id, record.server.capabilities, probed).await
}

pub(crate) async fn reprobe_on_denial(id: &str, error: &crate::Error) {
    let denied = matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::SshExecUnavailable | ErrorKind::SshPtyUnavailable)
    );
    if !denied {
        return;
    }
    if let Err(error) = reprobe(id).await {
        tracing::warn!("could not check what {id} allows again: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities(exec: bool, pty: Option<bool>) -> Option<SshCapabilities> {
        Some(SshCapabilities {
            sftp: true,
            exec,
            pty,
        })
    }

    #[test]
    fn commands_need_exec_and_the_terminal_needs_a_pty() {
        assert!(can_run_commands(capabilities(true, Some(false))));
        assert!(can_run_commands(capabilities(true, None)));
        assert!(!can_run_commands(capabilities(false, Some(true))));
        assert!(!can_run_commands(None));
        assert!(can_open_terminal(capabilities(false, Some(true))));
        assert!(!can_open_terminal(capabilities(true, Some(false))));
        assert!(!can_open_terminal(None));
    }

    #[test]
    fn capabilities_stored_before_the_terminal_probe_have_an_unknown_terminal()
    {
        let stored: SshCapabilities =
            serde_json::from_str(r#"{"sftp":true,"exec":true}"#).unwrap();
        assert_eq!(stored.pty, None);
        assert!(can_run_commands(Some(stored)));
        assert!(!can_open_terminal(Some(stored)));
    }

    #[test]
    fn a_probe_result_round_trips_with_its_terminal() {
        let probed = SshCapabilities {
            sftp: true,
            exec: true,
            pty: Some(true),
        };
        let json = serde_json::to_string(&probed).unwrap();
        let back: SshCapabilities = serde_json::from_str(&json).unwrap();
        assert_eq!(back, probed);
        assert!(can_open_terminal(Some(back)));
    }
}
