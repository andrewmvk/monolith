use crate::api::Result;
use crate::api::ssh_files::{OperationGuard, Operations, progress_callback};
use std::path::PathBuf;
use tauri::Runtime;
use tauri::ipc::Channel;
use theseus::server_invite::{
    ConfigChoices, ConfigPlan, ConfigReport, InviteCheck, InviteLink,
    InvitePreview,
};
use theseus::ssh_content::{
    ConfigReview, InviteState, PublishReport, TransferProgress,
};

/// Invites to a self-hosted server: joining one, updating the instance it
/// made, and the owner's side of making invites and publishing updates.
pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("server-invites")
        .invoke_handler(tauri::generate_handler![
            server_invite_read,
            server_invite_link,
            server_invite_get,
            server_invite_server_side_paths,
            server_invite_list,
            server_invite_set_auto_update,
            server_invite_check_update,
            server_invite_state,
            server_invite_create,
            server_invite_stage_own,
            server_invite_publish,
            server_invite_refresh,
            server_invite_config_candidates,
            server_invite_config_save,
            server_invite_config_plan,
            server_invite_config_apply,
        ])
        .build()
}

/// Reads the invite in a file, or says it is a plain modpack.
#[tauri::command]
pub async fn server_invite_read(
    path: PathBuf,
) -> Result<Option<InvitePreview>> {
    Ok(theseus::server_invite::read(path).await?)
}

#[tauri::command]
pub async fn server_invite_link(
    instance_id: String,
    staged_path: PathBuf,
) -> Result<InviteLink> {
    Ok(theseus::server_invite::link(instance_id, staged_path).await?)
}

#[tauri::command]
pub async fn server_invite_get(
    instance_id: &str,
) -> Result<Option<InviteLink>> {
    Ok(theseus::server_invite::get(instance_id).await?)
}

#[tauri::command]
pub async fn server_invite_list() -> Result<Vec<InviteLink>> {
    Ok(theseus::server_invite::list().await?)
}

#[tauri::command]
pub async fn server_invite_set_auto_update(
    instance_id: &str,
    auto_update: bool,
) -> Result<()> {
    Ok(
        theseus::server_invite::set_auto_update(instance_id, auto_update)
            .await?,
    )
}

#[tauri::command]
pub async fn server_invite_check_update(
    instance_id: &str,
    background: bool,
) -> Result<InviteCheck> {
    Ok(theseus::server_invite::check_update(instance_id, background).await?)
}

#[tauri::command]
pub async fn server_invite_state(server_id: &str) -> Result<InviteState> {
    Ok(theseus::ssh_content::invite_state(server_id).await?)
}

/// Writes an invite for a server to a file.
#[tauri::command]
pub async fn server_invite_create<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    destination: PathBuf,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<()> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::create_invite(
        server_id,
        destination,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Makes the owner's own copy of a server's pack and reads it as an invite.
#[tauri::command]
pub async fn server_invite_stage_own<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<InvitePreview> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::stage_own_invite(
        server_id,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Publishes the content of a server now as the update of its invite.
#[tauri::command]
pub async fn server_invite_publish<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<PublishReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::publish_update(
        server_id,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Asks the update service to keep what the server published.
#[tauri::command]
pub async fn server_invite_refresh(server_id: &str) -> Result<()> {
    Ok(theseus::ssh_content::refresh_published_update(server_id).await?)
}

#[tauri::command]
pub async fn server_invite_config_candidates(
    server_id: &str,
) -> Result<ConfigReview> {
    Ok(theseus::ssh_content::config_review(server_id).await?)
}

#[tauri::command]
pub async fn server_invite_config_save(
    server_id: &str,
    selected: Vec<String>,
) -> Result<()> {
    Ok(
        theseus::ssh_content::save_config_selection(server_id, selected)
            .await?,
    )
}

#[tauri::command]
pub async fn server_invite_config_plan(
    instance_id: &str,
) -> Result<Option<ConfigPlan>> {
    Ok(theseus::server_invite::config_plan(instance_id).await?)
}

#[tauri::command]
pub async fn server_invite_config_apply(
    instance_id: &str,
    bundle: &str,
    choices: ConfigChoices,
) -> Result<ConfigReport> {
    Ok(
        theseus::server_invite::apply_config(instance_id, bundle, choices)
            .await?,
    )
}

/// The content of an invite instance that the owner's server needs too.
#[tauri::command]
pub async fn server_invite_server_side_paths(
    instance_id: &str,
) -> Result<Vec<String>> {
    Ok(theseus::server_invite::server_side_paths(instance_id).await?)
}
