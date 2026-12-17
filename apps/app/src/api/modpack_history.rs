use crate::api::Result;
use crate::api::ssh_files::{OperationGuard, Operations, progress_callback};
use tauri::Runtime;
use tauri::ipc::Channel;
use theseus::pack_history::{
    InstanceUpdateOutcome, InstanceUpdateRequest, OwnerHistory, OwnerRef,
    ServerUpdateRequest, UndoResult, UpdateCheck, UpdateMode, UpdatePreview,
    UpdateSource,
};
use theseus::ssh_content::{ModpackInstallReport, TransferProgress};

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("modpack-history")
        .invoke_handler(tauri::generate_handler![
            modpack_history_get,
            modpack_history_refresh,
            modpack_history_set_update_mode,
            modpack_history_check_update,
            modpack_history_preview_update,
            modpack_history_apply_server_update,
            modpack_history_apply_instance_update,
            modpack_history_undo,
        ])
        .build()
}

#[tauri::command]
pub async fn modpack_history_get(owner: OwnerRef) -> Result<OwnerHistory> {
    Ok(theseus::pack_history::get(owner).await?)
}

#[tauri::command]
pub async fn modpack_history_refresh(owner: OwnerRef) -> Result<OwnerHistory> {
    Ok(theseus::pack_history::refresh(owner).await?)
}

#[tauri::command]
pub async fn modpack_history_set_update_mode(
    owner: OwnerRef,
    mode: UpdateMode,
) -> Result<()> {
    Ok(theseus::pack_history::set_update_mode(owner, mode).await?)
}

#[tauri::command]
pub async fn modpack_history_check_update(
    owner: OwnerRef,
) -> Result<UpdateCheck> {
    Ok(theseus::pack_history::check_update(owner).await?)
}

#[tauri::command]
pub async fn modpack_history_preview_update<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    owner: OwnerRef,
    source: UpdateSource,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<Option<UpdatePreview>> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::pack_history::preview_update(
        owner,
        source,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn modpack_history_apply_server_update<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    request: ServerUpdateRequest,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<ModpackInstallReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::pack_history::apply_server_update(
        server_id,
        request,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn modpack_history_apply_instance_update(
    instance_id: &str,
    request: InstanceUpdateRequest,
) -> Result<InstanceUpdateOutcome> {
    Ok(
        theseus::pack_history::apply_instance_update(instance_id, request)
            .await?,
    )
}

#[tauri::command]
pub async fn modpack_history_undo<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    owner: OwnerRef,
    record_id: String,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<UndoResult> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::pack_history::undo(
        owner,
        record_id,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}
