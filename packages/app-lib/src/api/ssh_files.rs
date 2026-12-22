//! Files of saved SSH servers, over SFTP.
//!
//! Paths are POSIX paths relative to the server's remote root, as the files
//! tab shows them. Every operation reuses the server's live session and
//! reconnects when it has died. The host key must already be trusted.
use crate::api::pack_history::{note_server_removed, note_server_written};
use crate::api::ssh_content::SshWorkspace;
use crate::api::ssh_servers::connect_sftp;
use crate::ssh::manager::{Retry, SshSessions};
use crate::ssh::sftp::{SftpClient, upload_targets};
use crate::ssh::shell::with_script_line_endings;
use crate::state::State;
use serde::Serialize;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub use crate::ssh::sftp::{
    EntryKind, ExtractReport, ProgressCallback, RemoteEntry, TransferProgress,
    TransferSummary,
};

/// The largest file the editor opens.
pub const MAX_TEXT_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// The largest file read whole for previews such as images.
pub const MAX_PREVIEW_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// A file read for the editor. Invalid UTF-8 is replaced and reported through
/// `lossy`, so the editor can refuse to save the damaged text over the
/// original.
#[derive(Debug, Serialize)]
pub struct SshTextFile {
    pub content: String,
    pub lossy: bool,
    pub size: u64,
}

/// Tells the history of the server's modpack that Monolith wrote `paths`.
pub(crate) async fn note_written(id: &str, paths: &[String]) {
    let Ok(state) = State::get().await else {
        return;
    };
    let noted = with_client(id, Retry::Safe, |client| {
        let state = &state;
        async move {
            note_server_written(id, &client, paths, &state.pool).await;
            Ok(())
        }
    })
    .await;
    if let Err(error) = noted {
        tracing::warn!("could not note what was written on {id}: {error}");
    }
}

async fn note_removed(id: &str, path: &str) {
    if let Ok(state) = State::get().await {
        note_server_removed(id, path, &state.pool).await;
    }
}

/// Runs `operation` on the live session of `id`, connecting when needed.
pub(crate) async fn with_client<T, F, Fut>(
    id: &str,
    retry: Retry,
    operation: F,
) -> crate::Result<T>
where
    F: Fn(Arc<SftpClient>) -> Fut,
    Fut: Future<Output = crate::Result<T>>,
{
    SshSessions::global()
        .run(id, retry, || connect_sftp(id), operation)
        .await
}

#[tracing::instrument]
pub async fn list(id: &str, path: &str) -> crate::Result<Vec<RemoteEntry>> {
    with_client(
        id,
        Retry::Safe,
        |client| async move { client.list(path).await },
    )
    .await
}

#[tracing::instrument]
pub async fn create_file(id: &str, path: &str) -> crate::Result<()> {
    with_client(id, Retry::Never, |client| async move {
        client.create_file(path).await
    })
    .await?;
    note_written(id, &[path.to_owned()]).await;
    Ok(())
}

#[tracing::instrument]
pub async fn create_directory(id: &str, path: &str) -> crate::Result<()> {
    with_client(id, Retry::Never, |client| async move {
        client.create_dir(path).await
    })
    .await
}

/// Renames or moves an item. An existing destination is never replaced.
#[tracing::instrument]
pub async fn rename(
    id: &str,
    source: &str,
    destination: &str,
) -> crate::Result<()> {
    with_client(id, Retry::Never, |client| async move {
        client.rename(source, destination).await
    })
    .await?;
    note_removed(id, source).await;
    let moved = with_client(id, Retry::Safe, |client| async move {
        SshWorkspace::new(client, Vec::new())
            .files_at(destination)
            .await
    })
    .await
    .unwrap_or_else(|_| vec![destination.to_owned()]);
    note_written(id, &moved).await;
    Ok(())
}

/// Deletes a file or folder and returns how many items were removed.
#[tracing::instrument(skip(progress, cancel))]
pub async fn delete(
    id: &str,
    path: &str,
    recursive: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<u64> {
    let removed = with_client(id, Retry::Never, |client| {
        let progress = progress.clone();
        async move { client.delete(path, recursive, progress, cancel).await }
    })
    .await?;
    note_removed(id, path).await;
    Ok(removed)
}

/// Reads a file for the editor, up to [`MAX_TEXT_FILE_BYTES`].
#[tracing::instrument]
pub async fn read_text(id: &str, path: &str) -> crate::Result<SshTextFile> {
    let bytes = read_bytes_limited(id, path, MAX_TEXT_FILE_BYTES).await?;
    Ok(decode_text(bytes))
}

/// Decodes UTF-8 without touching line endings or a byte order mark.
fn decode_text(bytes: Vec<u8>) -> SshTextFile {
    let size = bytes.len() as u64;
    match String::from_utf8(bytes) {
        Ok(content) => SshTextFile {
            content,
            lossy: false,
            size,
        },
        Err(error) => SshTextFile {
            content: String::from_utf8_lossy(error.as_bytes()).into_owned(),
            lossy: true,
            size,
        },
    }
}

/// Reads a whole file for a preview, up to [`MAX_PREVIEW_FILE_BYTES`].
#[tracing::instrument]
pub async fn read_bytes(id: &str, path: &str) -> crate::Result<Vec<u8>> {
    read_bytes_limited(id, path, MAX_PREVIEW_FILE_BYTES).await
}

pub(crate) async fn read_bytes_limited(
    id: &str,
    path: &str,
    max_len: u64,
) -> crate::Result<Vec<u8>> {
    with_client(id, Retry::Safe, |client| async move {
        client.read_limited(path, max_len).await
    })
    .await
}

/// Replaces a file's text. The write is atomic and keeps the permissions. A
/// `.sh` file is saved with Unix line endings, whatever the editor sent.
#[tracing::instrument(skip(content))]
pub async fn write_text(
    id: &str,
    path: &str,
    content: &str,
) -> crate::Result<()> {
    write_bytes(id, path, content.as_bytes()).await
}

#[tracing::instrument(skip(contents))]
pub async fn write_bytes(
    id: &str,
    path: &str,
    contents: &[u8],
) -> crate::Result<()> {
    let contents = with_script_line_endings(path, contents);
    with_client(id, Retry::Safe, |client| {
        let contents = &contents;
        async move { client.write_file(path, contents).await }
    })
    .await?;
    note_written(id, &[path.to_owned()]).await;
    Ok(())
}

/// Uploads local files and folders into the remote folder `directory`.
#[tracing::instrument(skip(progress, cancel))]
pub async fn upload(
    id: &str,
    sources: Vec<PathBuf>,
    directory: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<TransferSummary> {
    let written = upload_targets(sources.clone(), directory).await?;
    let summary = with_client(id, Retry::Never, |client| {
        let sources = sources.clone();
        let progress = progress.clone();
        async move { client.upload(sources, directory, progress, cancel).await }
    })
    .await?;
    note_written(id, &written).await;
    Ok(summary)
}

/// Downloads a remote file to the local path `destination`, or a remote
/// folder into the local folder `destination`.
#[tracing::instrument(skip(progress, cancel))]
pub async fn download(
    id: &str,
    path: &str,
    destination: &Path,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<TransferSummary> {
    with_client(id, Retry::Safe, |client| {
        let progress = progress.clone();
        async move {
            client.download(path, destination, progress, cancel).await
        }
    })
    .await
}

/// Lists which entries of a remote zip archive already exist in `target`.
#[tracing::instrument]
pub async fn extract_dry_run(
    id: &str,
    path: &str,
    target: &str,
) -> crate::Result<ExtractReport> {
    with_client(id, Retry::Safe, |client| async move {
        client.extract_dry_run(path, target).await
    })
    .await
}

/// Extracts a remote zip archive into the remote folder `target`.
#[tracing::instrument(skip(progress, cancel))]
pub async fn extract(
    id: &str,
    path: &str,
    target: &str,
    overwrite: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ExtractReport> {
    let report = with_client(id, Retry::Never, |client| {
        let progress = progress.clone();
        async move {
            client
                .extract(path, target, overwrite, progress, cancel)
                .await
        }
    })
    .await?;
    note_written(id, &report.written).await;
    Ok(report)
}

/// Ends the live session of every server. The next operation reconnects.
pub async fn disconnect_all() {
    SshSessions::global().close_all().await;
}

#[cfg(test)]
mod tests {
    use super::decode_text;

    #[test]
    fn keeps_line_endings_and_byte_order_marks() {
        let text = decode_text(b"\xEF\xBB\xBFa\r\nb\nc\r".to_vec());
        assert!(!text.lossy);
        assert_eq!(text.content, "\u{feff}a\r\nb\nc\r");
        assert_eq!(text.size, 10);
    }

    #[test]
    fn flags_invalid_utf8_as_lossy() {
        let text = decode_text(b"ok \xFF\xFE end".to_vec());
        assert!(text.lossy);
        assert_eq!(text.content, "ok \u{fffd}\u{fffd} end");
        assert_eq!(text.size, 9);
    }
}
