//! Changes to content files on the server.
use super::model::actual_path;
use crate::ErrorKind;
use crate::ssh::sftp::{ProgressCallback, SftpClient};
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Where a piece of content is on the server right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// The path of the file, with the disabled suffix when it has one.
    pub path: String,
    pub disabled: bool,
}

impl Located {
    pub fn new(active_path: &str, disabled: bool) -> Self {
        Self {
            path: actual_path(active_path, disabled),
            disabled,
        }
    }
}

/// Finds the file of the content whose active path is `active_path`,
/// whichever of its two names it currently has.
pub async fn locate(
    client: &SftpClient,
    active_path: &str,
) -> crate::Result<Located> {
    for disabled in [false, true] {
        let located = Located::new(active_path, disabled);
        if client.file_status(&located.path).await?.is_some() {
            return Ok(located);
        }
    }
    Err(ErrorKind::SshPathNotFound(active_path.to_owned()).into())
}

/// Gives the file its disabled name or takes it away. Doing what has
/// already been done is not an error.
pub async fn set_disabled(
    client: &SftpClient,
    active_path: &str,
    disabled: bool,
) -> crate::Result<()> {
    let located = locate(client, active_path).await?;
    if located.disabled == disabled {
        return Ok(());
    }
    client
        .rename(&located.path, &actual_path(active_path, disabled))
        .await
}

/// Deletes the file at `path`, which is not a folder.
pub async fn delete_file(client: &SftpClient, path: &str) -> crate::Result<()> {
    client
        .delete(path, false, Arc::new(|_| {}), &CancellationToken::new())
        .await?;
    Ok(())
}

/// Deletes the file. A file that is already gone is not an error.
pub async fn remove(
    client: &SftpClient,
    active_path: &str,
) -> crate::Result<()> {
    match locate(client, active_path).await {
        Ok(located) => delete_file(client, &located.path).await,
        Err(error)
            if matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::SshPathNotFound(_))
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Creates the folders above `path`, as far as they are missing.
pub async fn ensure_parents(
    client: &SftpClient,
    path: &str,
) -> crate::Result<()> {
    for (end, _) in path.match_indices('/') {
        client.ensure_dir(&path[..end]).await?;
    }
    Ok(())
}

/// Uploads `local` as the content whose active path is `active_path`,
/// replacing the file that is there. Unless `disabled` says otherwise, the
/// content keeps being disabled when it was, so that replacing it never
/// switches it on by surprise.
pub async fn put_file(
    client: &SftpClient,
    local: &Path,
    active_path: &str,
    disabled: Option<bool>,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Located> {
    ensure_parents(client, active_path).await?;
    let disabled = match disabled {
        Some(disabled) => disabled,
        None => locate(client, active_path)
            .await
            .map(|located| located.disabled)
            .unwrap_or(false),
    };
    let located = Located::new(active_path, disabled);
    client
        .upload_file_as(local, &located.path, progress, cancel)
        .await?;
    Ok(located)
}
