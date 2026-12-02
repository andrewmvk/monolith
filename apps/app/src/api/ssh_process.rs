use crate::api::Result;
use theseus::ssh_process::{
    SshProcessStatus, SshRestartOutcome, SshStartReport, SshStopOutcome,
};

pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-process")
        .invoke_handler(tauri::generate_handler![
            ssh_process_status,
            ssh_process_start,
            ssh_process_stop,
            ssh_process_kill,
            ssh_process_restart,
        ])
        .build()
}

#[tauri::command]
pub async fn ssh_process_status(server_id: &str) -> Result<SshProcessStatus> {
    Ok(theseus::ssh_process::status(server_id).await?)
}

#[tauri::command]
pub async fn ssh_process_start(server_id: &str) -> Result<SshStartReport> {
    Ok(theseus::ssh_process::start(server_id).await?)
}

#[tauri::command]
pub async fn ssh_process_stop(server_id: &str) -> Result<SshStopOutcome> {
    Ok(theseus::ssh_process::stop(server_id).await?)
}

#[tauri::command]
pub async fn ssh_process_kill(server_id: &str) -> Result<SshStopOutcome> {
    Ok(theseus::ssh_process::kill(server_id).await?)
}

#[tauri::command]
pub async fn ssh_process_restart(server_id: &str) -> Result<SshRestartOutcome> {
    Ok(theseus::ssh_process::restart(server_id).await?)
}
