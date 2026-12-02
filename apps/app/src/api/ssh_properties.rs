use crate::api::Result;
use theseus::ssh_properties::{PropertiesPatch, ServerProperties};

pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-properties")
        .invoke_handler(tauri::generate_handler![
            ssh_properties_get,
            ssh_properties_patch,
        ])
        .build()
}

#[tauri::command]
pub async fn ssh_properties_get(server_id: &str) -> Result<ServerProperties> {
    Ok(theseus::ssh_properties::get(server_id).await?)
}

/// Changes only the given properties and returns the file's properties
/// afterwards.
#[tauri::command]
pub async fn ssh_properties_patch(
    server_id: &str,
    patch: PropertiesPatch,
) -> Result<ServerProperties> {
    Ok(theseus::ssh_properties::patch(server_id, patch).await?)
}
