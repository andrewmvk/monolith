use crate::api::Result;
use anyhow::{Context, anyhow};
use dashmap::DashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeBody, Response};
use tauri::{Manager, Runtime};
use theseus::ssh_files::{
    ExtractReport, ProgressCallback, RemoteEntry, SshTextFile,
    TransferProgress, TransferSummary,
};
use tokio_util::sync::CancellationToken;

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("ssh-files")
        .setup(|app, _| {
            app.manage(Operations::default());
            Ok(())
        })
        .on_event(|app, event| {
            if let tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } = event
            {
                app.state::<Operations>().0.retain(|_, operation| {
                    if &operation.window_label == label {
                        operation.cancel.cancel();
                        false
                    } else {
                        true
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            ssh_file_list,
            ssh_file_create,
            ssh_file_create_directory,
            ssh_file_rename,
            ssh_file_delete,
            ssh_file_read_text,
            ssh_file_read_bytes,
            ssh_file_write_text,
            ssh_file_write_bytes,
            ssh_file_upload,
            ssh_file_download,
            ssh_file_extract_dry_run,
            ssh_file_extract,
            ssh_file_cancel,
        ])
        .build()
}

/// The cancellable long operations of the SSH plugins. `ssh_file_cancel`
/// stops any of them.
#[derive(Default)]
pub struct Operations(DashMap<String, Operation>);

struct Operation {
    window_label: String,
    cancel: CancellationToken,
}

/// Registers a cancellable operation for as long as it lives.
pub(crate) struct OperationGuard<'a> {
    operations: &'a Operations,
    id: String,
    pub(crate) cancel: CancellationToken,
}

impl<'a> OperationGuard<'a> {
    pub(crate) fn new<R: Runtime>(
        window: &tauri::Window<R>,
        operations: &'a Operations,
        id: String,
    ) -> Self {
        let cancel = CancellationToken::new();
        operations.0.insert(
            id.clone(),
            Operation {
                window_label: window.label().to_string(),
                cancel: cancel.clone(),
            },
        );
        Self {
            operations,
            id,
            cancel,
        }
    }
}

impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        self.operations.0.remove(&self.id);
    }
}

pub(crate) fn progress_callback(
    channel: Channel<TransferProgress>,
) -> ProgressCallback {
    Arc::new(move |progress| {
        let _ = channel.send(progress.clone());
    })
}

#[tauri::command]
pub async fn ssh_file_list(
    server_id: &str,
    path: &str,
) -> Result<Vec<RemoteEntry>> {
    Ok(theseus::ssh_files::list(server_id, path).await?)
}

#[tauri::command]
pub async fn ssh_file_create(server_id: &str, path: &str) -> Result<()> {
    Ok(theseus::ssh_files::create_file(server_id, path).await?)
}

#[tauri::command]
pub async fn ssh_file_create_directory(
    server_id: &str,
    path: &str,
) -> Result<()> {
    Ok(theseus::ssh_files::create_directory(server_id, path).await?)
}

#[tauri::command]
pub async fn ssh_file_rename(
    server_id: &str,
    source: &str,
    destination: &str,
) -> Result<()> {
    Ok(theseus::ssh_files::rename(server_id, source, destination).await?)
}

/// Deletes a file or folder and returns how many items were removed.
#[tauri::command]
pub async fn ssh_file_delete<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    path: &str,
    recursive: bool,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<u64> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_files::delete(
        server_id,
        path,
        recursive,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn ssh_file_read_text(
    server_id: &str,
    path: &str,
) -> Result<SshTextFile> {
    Ok(theseus::ssh_files::read_text(server_id, path).await?)
}

/// Reads a whole file as raw bytes, for previews.
#[tauri::command]
pub async fn ssh_file_read_bytes(
    server_id: &str,
    path: &str,
) -> Result<Response> {
    Ok(Response::new(
        theseus::ssh_files::read_bytes(server_id, path).await?,
    ))
}

#[tauri::command]
pub async fn ssh_file_write_text(
    server_id: &str,
    path: &str,
    content: &str,
) -> Result<()> {
    Ok(theseus::ssh_files::write_text(server_id, path, content).await?)
}

/// Replaces a file with the raw request body. The server id and the
/// percent-encoded path travel in the `x-server-id` and `x-path` headers.
#[tauri::command]
pub async fn ssh_file_write_bytes(
    request: tauri::ipc::Request<'_>,
) -> Result<()> {
    let header = |name: &str| -> anyhow::Result<String> {
        let value = request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .with_context(|| format!("missing the {name} header"))?;
        Ok(urlencoding::decode(value)?.into_owned())
    };
    let server_id = header("x-server-id")?;
    let path = header("x-path")?;
    let InvokeBody::Raw(contents) = request.body() else {
        return Err(
            anyhow!("the file contents must be sent as raw bytes").into()
        );
    };
    Ok(theseus::ssh_files::write_bytes(&server_id, &path, contents).await?)
}

/// Uploads local files and folders, by path, into a remote folder.
#[tauri::command]
pub async fn ssh_file_upload<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    sources: Vec<PathBuf>,
    directory: &str,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<TransferSummary> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_files::upload(
        server_id,
        sources,
        directory,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

/// Downloads a remote file to `destination`, or a remote folder into the
/// local folder `destination`.
#[tauri::command]
pub async fn ssh_file_download<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    path: &str,
    destination: PathBuf,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<TransferSummary> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_files::download(
        server_id,
        path,
        &destination,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn ssh_file_extract_dry_run(
    server_id: &str,
    path: &str,
    target: &str,
) -> Result<ExtractReport> {
    Ok(theseus::ssh_files::extract_dry_run(server_id, path, target).await?)
}

#[tauri::command]
pub async fn ssh_file_extract<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    server_id: &str,
    path: &str,
    target: &str,
    overwrite: bool,
    operation_id: String,
    on_progress: Channel<TransferProgress>,
) -> Result<ExtractReport> {
    let guard = OperationGuard::new(&window, &operations, operation_id);
    Ok(theseus::ssh_files::extract(
        server_id,
        path,
        target,
        overwrite,
        progress_callback(on_progress),
        &guard.cancel,
    )
    .await?)
}

#[tauri::command]
pub async fn ssh_file_cancel<R: Runtime>(
    window: tauri::Window<R>,
    operations: tauri::State<'_, Operations>,
    operation_id: String,
) -> Result<()> {
    if let Some((_, operation)) =
        operations.0.remove_if(&operation_id, |_, operation| {
            operation.window_label == window.label()
        })
    {
        operation.cancel.cancel();
    }
    Ok(())
}
