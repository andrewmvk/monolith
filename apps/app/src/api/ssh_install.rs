use crate::api::Result;
use crate::api::ssh_files::{OperationGuard, Operations, progress_callback};
use tauri::Runtime;
use tauri::ipc::Channel;
use theseus::ssh_install::{
    DetectedInstallation, InstallReport, InstallationChange, PlatformSupport,
    SshServer, TransferProgress,
};

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-install")
        .invoke_handler(tauri::generate_handler![
            ssh_install_platforms,
            ssh_install_detect,
            ssh_install_set_installation,
            ssh_install_server,
        ])
        .build()
}

/// Which loaders can be installed on a server, and why the others cannot.
#[tauri::command]
pub fn ssh_install_platforms() -> Vec<PlatformSupport> {
    theseus::ssh_install::platforms()
}

/// Suggests the loader and Minecraft version a server runs.
#[tauri::command]
pub async fn ssh_install_detect(
    server_id: &str,
) -> Result<DetectedInstallation> {
    Ok(theseus::ssh_install::detect(server_id).await?)
}

/// Records the loader and versions of a server without touching it.
#[tauri::command]
pub async fn ssh_install_set_installation(
    server_id: &str,
    change: InstallationChange,
) -> Result<SshServer> {
    Ok(theseus::ssh_install::set_installation(server_id, change).await?)
}

/// Downloads the server jar of a loader and version and puts it on the
/// server.
#[tauri::command]
pub async fn ssh_install_server<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    change: InstallationChange,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<InstallReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_install::install(
        server_id,
        change,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}
