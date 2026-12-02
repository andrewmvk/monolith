use crate::api::Result;
use crate::api::ssh_files::{OperationGuard, Operations, progress_callback};
use std::path::PathBuf;
use tauri::Runtime;
use tauri::ipc::Channel;
use theseus::ssh_content::{
    ContentKind, ExportRequest, InstallItem, ListMode, ModpackInstallReport,
    ModpackInstallRequest, PackExportCandidate, PackPreview,
    ResolveContentPlan, ResolveRequest, SshContent, TransferProgress,
    UpdateItem,
};

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-content")
        .invoke_handler(tauri::generate_handler![
            ssh_content_list,
            ssh_content_set_enabled,
            ssh_content_set_sides,
            ssh_content_delete,
            ssh_content_resolve,
            ssh_content_install,
            ssh_content_update,
            ssh_content_add_files,
            ssh_content_export_candidates,
            ssh_content_export_pack,
            ssh_content_preview_pack,
            ssh_content_install_modpack,
            ssh_content_update_modpack,
            ssh_content_unlink_modpack,
        ])
        .build()
}

/// Lists the content of a server. Hashing the files that are new reports
/// its progress.
#[tauri::command]
pub async fn ssh_content_list<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    mode: ListMode,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<SshContent> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::list(
        server_id,
        mode,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn ssh_content_set_enabled(
    server_id: &str,
    paths: Vec<String>,
    enabled: bool,
) -> Result<()> {
    Ok(theseus::ssh_content::set_enabled(server_id, paths, enabled).await?)
}

#[tauri::command]
pub async fn ssh_content_set_sides(
    server_id: &str,
    paths: Vec<String>,
    server: bool,
    player: bool,
) -> Result<()> {
    Ok(
        theseus::ssh_content::set_sides(server_id, paths, server, player)
            .await?,
    )
}

#[tauri::command]
pub async fn ssh_content_delete(
    server_id: &str,
    paths: Vec<String>,
) -> Result<()> {
    Ok(theseus::ssh_content::delete(server_id, paths).await?)
}

/// Works out which versions to install for a project, with its dependencies.
#[tauri::command]
pub async fn ssh_content_resolve(
    server_id: &str,
    request: ResolveRequest,
) -> Result<ResolveContentPlan> {
    Ok(theseus::ssh_content::resolve(server_id, request).await?)
}

/// Installs versions from Modrinth and returns the paths of the new files.
#[tauri::command]
pub async fn ssh_content_install<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    items: Vec<InstallItem>,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<Vec<String>> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::install(
        server_id,
        items,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Replaces content with other versions of its project.
#[tauri::command]
pub async fn ssh_content_update<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    updates: Vec<UpdateItem>,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<Vec<String>> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::update(
        server_id,
        updates,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Puts files from this computer into the folder of a kind of content.
#[tauri::command]
pub async fn ssh_content_add_files<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    kind: ContentKind,
    sources: Vec<PathBuf>,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<Vec<String>> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::add_files(
        server_id,
        kind,
        sources,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Lists what the export tree shows inside a folder of the pack.
#[tauri::command]
pub async fn ssh_content_export_candidates(
    server_id: &str,
    parent: Option<String>,
) -> Result<Vec<PackExportCandidate>> {
    Ok(theseus::ssh_content::export_candidates(server_id, parent).await?)
}

/// Writes the content of a server to a `.mrpack` on this computer.
#[tauri::command]
pub async fn ssh_content_export_pack<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    request: ExportRequest,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<()> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    theseus::ssh_content::export_pack(
        server_id,
        request,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?;
    Ok(())
}

/// Reads what a `.mrpack` on this computer holds.
#[tauri::command]
pub async fn ssh_content_preview_pack(path: PathBuf) -> Result<PackPreview> {
    Ok(theseus::ssh_content::preview_pack(path).await?)
}

/// Sets a server up from a Modrinth modpack or a `.mrpack` file, from
/// scratch: the server is cleared after a safety backup, then its loader and
/// Minecraft version, the server jar when it can be installed, and the
/// content are put on it.
#[tauri::command]
pub async fn ssh_content_install_modpack<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    request: ModpackInstallRequest,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<ModpackInstallReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::install_modpack(
        server_id,
        request,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Puts a new version of the linked modpack on a server without clearing it.
#[tauri::command]
pub async fn ssh_content_update_modpack<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    request: ModpackInstallRequest,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<ModpackInstallReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_content::update_modpack(
        server_id,
        request,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Disconnects a server from its modpack, leaving its content as it is.
#[tauri::command]
pub async fn ssh_content_unlink_modpack(server_id: &str) -> Result<()> {
    Ok(theseus::ssh_content::unlink_modpack(server_id).await?)
}
