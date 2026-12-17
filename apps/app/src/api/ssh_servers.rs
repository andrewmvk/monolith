use crate::api::Result;
use theseus::ssh_servers::{SshConnectionTest, SshServer, SshServerDraft};

pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-servers")
        .invoke_handler(tauri::generate_handler![
            ssh_server_list,
            ssh_server_get,
            ssh_server_create,
            ssh_server_update,
            ssh_server_delete,
            ssh_server_test_connection,
            ssh_server_trust_host_key,
            ssh_server_icon,
            ssh_server_cached_icon,
        ])
        .build()
}

#[tauri::command]
pub async fn ssh_server_list() -> Result<Vec<SshServer>> {
    Ok(theseus::ssh_servers::list().await?)
}

#[tauri::command]
pub async fn ssh_server_get(id: &str) -> Result<Option<SshServer>> {
    Ok(theseus::ssh_servers::get(id).await?)
}

#[tauri::command]
pub async fn ssh_server_create(draft: SshServerDraft) -> Result<SshServer> {
    Ok(theseus::ssh_servers::create(draft).await?)
}

#[tauri::command]
pub async fn ssh_server_update(
    id: &str,
    draft: SshServerDraft,
) -> Result<SshServer> {
    Ok(theseus::ssh_servers::update(id, draft).await?)
}

#[tauri::command]
pub async fn ssh_server_delete(id: &str) -> Result<()> {
    Ok(theseus::ssh_servers::delete(id).await?)
}

/// Tests unsaved fields; `server_id` lets an edit reuse the stored secret.
#[tauri::command]
pub async fn ssh_server_test_connection(
    server_id: Option<&str>,
    draft: SshServerDraft,
) -> Result<SshConnectionTest> {
    Ok(theseus::ssh_servers::test_connection(server_id, draft).await?)
}

#[tauri::command]
pub async fn ssh_server_trust_host_key(
    id: &str,
    fingerprint: &str,
) -> Result<SshServer> {
    Ok(theseus::ssh_servers::trust_host_key(id, fingerprint).await?)
}

/// Reads the server's `server-icon.png` into the icon cache and returns the
/// cached file path, or `None` when the server has no icon.
#[tauri::command]
pub async fn ssh_server_icon(id: &str) -> Result<Option<String>> {
    Ok(theseus::ssh_servers::icon(id).await?)
}

/// The icon the server had when it was last read, without connecting to it.
#[tauri::command]
pub async fn ssh_server_cached_icon(id: &str) -> Result<Option<String>> {
    Ok(theseus::ssh_servers::cached_icon(id).await?)
}
