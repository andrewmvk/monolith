use crate::api::Result;
use crate::api::ssh_files::{OperationGuard, Operations, progress_callback};
use std::path::PathBuf;
use tauri::Runtime;
use tauri::ipc::Channel;
use theseus::ssh_backups::{
    CreateReport, RestoreReport, RestoreRequest, SshBackup, TransferProgress,
};

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-backups")
        .invoke_handler(tauri::generate_handler![
            ssh_backup_list,
            ssh_backup_create,
            ssh_backup_rename,
            ssh_backup_delete,
            ssh_backup_restore,
            ssh_backup_export,
        ])
        .build()
}

#[tauri::command]
pub async fn ssh_backup_list(server_id: &str) -> Result<Vec<SshBackup>> {
    Ok(theseus::ssh_backups::list(server_id).await?)
}

#[tauri::command]
pub async fn ssh_backup_create<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    name: &str,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<CreateReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_backups::create(
        server_id,
        name,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn ssh_backup_rename(
    server_id: &str,
    backup_id: &str,
    name: &str,
) -> Result<()> {
    Ok(theseus::ssh_backups::rename(server_id, backup_id, name).await?)
}

#[tauri::command]
pub async fn ssh_backup_delete(
    server_id: &str,
    backup_ids: Vec<String>,
) -> Result<u64> {
    Ok(theseus::ssh_backups::delete(server_id, backup_ids).await?)
}

#[tauri::command]
pub async fn ssh_backup_restore<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    backup_id: &str,
    request: RestoreRequest,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<RestoreReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_backups::restore(
        server_id,
        backup_id,
        request,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn ssh_backup_export(
    server_id: &str,
    backup_id: &str,
    destination: PathBuf,
) -> Result<()> {
    Ok(theseus::ssh_backups::export(server_id, backup_id, destination).await?)
}
