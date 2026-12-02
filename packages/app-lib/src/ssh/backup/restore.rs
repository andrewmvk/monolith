//! After a backup is restored: removing what the backup does not have.
use super::plan;
use super::rules::Rules;
use crate::ErrorKind;
use crate::ssh::sftp::{ProgressCallback, RestoreOutcome, SftpClient};
use std::collections::HashSet;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Removes the files and folders in the part of the server the rules cover
/// that the restored archive does not have. Symlinks, and what the rules
/// leave out, such as logs and the credentials of the host account, are
/// never touched. Returns how many items were removed.
pub async fn remove_extra(
    client: &SftpClient,
    rules: &Rules,
    outcome: &RestoreOutcome,
    cancel: &CancellationToken,
) -> crate::Result<u64> {
    let mut kept: HashSet<&str> =
        outcome.paths.iter().map(String::as_str).collect();
    kept.extend(outcome.directories.iter().map(String::as_str));
    let mut kept_folders: HashSet<String> =
        outcome.directories.iter().cloned().collect();
    for path in &outcome.paths {
        let mut parent = path.as_str();
        while let Some((folder, _)) = parent.rsplit_once('/') {
            kept_folders.insert(folder.to_owned());
            parent = folder;
        }
    }

    let found = plan::walk(client, rules).await?;
    let silent: ProgressCallback = Arc::new(|_| {});
    let mut deleted = 0;
    for file in &found.files {
        if kept.contains(file.path.as_str()) {
            continue;
        }
        if cancel.is_cancelled() {
            return Err(ErrorKind::SshCancelled.into());
        }
        client
            .delete(&file.path, false, silent.clone(), cancel)
            .await?;
        deleted += 1;
    }

    let mut folders = found.directories;
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.len()));
    for folder in folders {
        if kept_folders.contains(&folder) {
            continue;
        }
        if cancel.is_cancelled() {
            return Err(ErrorKind::SshCancelled.into());
        }
        if client
            .delete(&folder, false, silent.clone(), cancel)
            .await
            .is_ok()
        {
            deleted += 1;
        }
    }
    Ok(deleted)
}
