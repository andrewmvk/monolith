use crate::api::Result;
use std::sync::Arc;
use tauri::Runtime;
use tauri::ipc::Channel;
use tauri::webview::PageLoadEvent;
use theseus::ssh_console::{
    LogTailEvent, SshConsoleCapabilities, SshServerStatus,
};
use theseus::ssh_metrics::SshServerMetrics;

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-console")
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Started {
                theseus::ssh_console::stop_tails_of(webview.label());
            }
        })
        .on_event(|_, event| {
            if let tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } = event
            {
                theseus::ssh_console::stop_tails_of(label);
            }
        })
        .invoke_handler(tauri::generate_handler![
            ssh_console_capabilities,
            ssh_console_status,
            ssh_console_metrics,
            ssh_console_tail_start,
            ssh_console_tail_stop,
            ssh_console_send_command,
        ])
        .build()
}

/// What the console of a server can do: whether its log exists and whether
/// RCON is configured.
#[tauri::command]
pub async fn ssh_console_capabilities(
    server_id: &str,
) -> Result<SshConsoleCapabilities> {
    Ok(theseus::ssh_console::capabilities(server_id).await?)
}

/// Pings the server. `server_port` is the game port from its properties,
/// used when the server has no join address.
#[tauri::command]
pub async fn ssh_console_status(
    server_id: &str,
    server_port: Option<u16>,
) -> Result<SshServerStatus> {
    Ok(theseus::ssh_console::status(server_id, server_port).await?)
}

/// The CPU, memory and storage the server uses, read from the host's
/// `/proc`. `available` is false when the host does not offer it.
#[tauri::command]
pub async fn ssh_console_metrics(server_id: &str) -> Result<SshServerMetrics> {
    Ok(theseus::ssh_metrics::get(server_id).await?)
}

/// Starts following the server's log, replacing a tail that is running for
/// the same server. Events arrive on `on_event` until the tail is stopped,
/// the channel is dropped, or the webview that asked for it reloads or
/// closes.
#[tauri::command]
pub async fn ssh_console_tail_start<R: Runtime>(
    webview: tauri::Webview<R>,
    server_id: &str,
    on_event: Channel<LogTailEvent>,
) -> Result<()> {
    theseus::ssh_console::start_tail(
        server_id,
        webview.label(),
        Arc::new(move |event| on_event.send(event).is_ok()),
    );
    Ok(())
}

#[tauri::command]
pub async fn ssh_console_tail_stop(server_id: &str) -> Result<()> {
    theseus::ssh_console::stop_tail(server_id);
    Ok(())
}

/// Runs a command through RCON and returns its output.
#[tauri::command]
pub async fn ssh_console_send_command(
    server_id: &str,
    command: &str,
) -> Result<String> {
    Ok(theseus::ssh_console::send_command(server_id, command).await?)
}
