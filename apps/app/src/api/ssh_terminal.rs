use crate::api::Result;
use std::sync::Arc;
use tauri::ipc::Channel;
use theseus::ssh_terminal::SshTerminalEvent;

pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-terminal")
        .invoke_handler(tauri::generate_handler![
            ssh_terminal_open,
            ssh_terminal_write,
            ssh_terminal_resize,
            ssh_terminal_detach,
            ssh_terminal_close,
        ])
        .build()
}

#[tauri::command]
pub async fn ssh_terminal_open(
    server_id: &str,
    cols: u32,
    rows: u32,
    before_prompt: Option<String>,
    on_event: Channel<SshTerminalEvent>,
) -> Result<()> {
    let listener = Arc::new(move |event| on_event.send(event).is_ok());
    Ok(theseus::ssh_terminal::open(
        server_id,
        cols,
        rows,
        before_prompt,
        listener,
    )
    .await?)
}

#[tauri::command]
pub fn ssh_terminal_write(server_id: &str, data: &str) -> Result<()> {
    Ok(theseus::ssh_terminal::write(server_id, data)?)
}

#[tauri::command]
pub fn ssh_terminal_resize(
    server_id: &str,
    cols: u32,
    rows: u32,
) -> Result<()> {
    Ok(theseus::ssh_terminal::resize(server_id, cols, rows)?)
}

#[tauri::command]
pub fn ssh_terminal_detach(server_id: &str) {
    theseus::ssh_terminal::detach(server_id);
}

#[tauri::command]
pub fn ssh_terminal_close(server_id: &str) {
    theseus::ssh_terminal::close(server_id);
}
