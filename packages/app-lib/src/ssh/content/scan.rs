//! Finds the content files in the folders of a server.
use super::model::{ContentKind, actual_path, file_name};
use crate::ErrorKind;
use crate::ssh::sftp::SftpClient;
use crate::state::ssh_content::ContentRow;
use std::collections::HashMap;

/// A content file on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedFile {
    pub kind: ContentKind,
    /// The path the file has when it is active, relative to the remote root.
    /// This identifies the content whether or not it is disabled.
    pub path: String,
    pub disabled: bool,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: u64,
}

impl ScannedFile {
    /// The path of the file as it is on the server now.
    pub fn actual_path(&self) -> String {
        actual_path(&self.path, self.disabled)
    }

    /// The file's name when it is active.
    pub fn active_name(&self) -> &str {
        file_name(&self.path)
    }
}

/// Lists the content of every folder. A folder that does not exist is empty.
/// A folder that exists but that the host cannot list does not stop the scan:
/// the files that were recorded for it are reported as they were, so that
/// nothing recorded about them is lost, and the reason is logged.
/// When a file exists both active and disabled, the active one is listed.
pub async fn scan(
    client: &SftpClient,
    level_name: &str,
    recorded: &[ContentRow],
) -> crate::Result<Vec<ScannedFile>> {
    let mut found: HashMap<String, ScannedFile> = HashMap::new();
    for kind in ContentKind::ALL {
        let folder = kind.folder(level_name);
        let entries = match client.list_if_exists(&folder).await {
            Ok(entries) => entries,
            Err(error)
                if matches!(
                    error.downcast_ref::<ErrorKind>(),
                    Some(ErrorKind::SshSftpFailed(_))
                ) =>
            {
                tracing::warn!(
                    folder,
                    %error,
                    "the host could not list a content folder, so the recorded files are kept as they are"
                );
                for row in recorded.iter().filter(|row| row.kind == kind) {
                    found.insert(
                        row.path.clone(),
                        ScannedFile {
                            kind,
                            path: row.path.clone(),
                            disabled: !row.enabled,
                            size: row.size,
                            modified: row.modified,
                        },
                    );
                }
                continue;
            }
            Err(error) => return Err(error),
        };
        for entry in entries {
            if !entry.is_file() {
                continue;
            }
            let Some((active_name, disabled)) =
                kind.split_file_name(&entry.name)
            else {
                continue;
            };
            let path = format!("{folder}/{active_name}");
            if found.get(&path).is_some_and(|existing| !existing.disabled) {
                continue;
            }
            found.insert(
                path.clone(),
                ScannedFile {
                    kind,
                    path,
                    disabled,
                    size: entry.size.unwrap_or(0),
                    modified: entry.modified,
                },
            );
        }
    }
    let mut files: Vec<ScannedFile> = found.into_values().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}
