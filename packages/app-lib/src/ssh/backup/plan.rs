//! Finding what a backup holds: the tree of the server walked over SFTP and
//! filtered by [`includes`].
use super::rules::includes;
use crate::error::input_error;
use crate::ssh::remote_path::join;
use crate::ssh::sftp::{
    ArchiveFile, EntryKind, RemoteEntry, SftpClient, SkippedFile,
    is_local_failure,
};
use futures::stream::{self, StreamExt};

/// The most folders one backup walks, so that a runaway tree fails instead
/// of listing forever.
const MAX_FOLDERS: usize = 100_000;
/// How many folders of one level are listed at the same time.
const LIST_CONCURRENCY: usize = 8;

/// What a walk found.
#[derive(Debug, Default)]
pub struct Plan {
    pub files: Vec<ArchiveFile>,
    /// The folders that are part of the backup, so that empty ones are
    /// restored too.
    pub directories: Vec<String>,
    /// Folders and files that could not be listed or stored.
    pub skipped: Vec<SkippedFile>,
}

/// Names a zip cannot carry the same way on every platform.
fn storable(name: &str) -> bool {
    !name.contains('\\') && !name.chars().any(char::is_control)
}

/// Walks the server's tree, listing the folders of each level at the same
/// time. Symlinks are never followed, nor stored: a backup holds only what is
/// inside the server's folder. A folder that cannot be listed is skipped and
/// reported, and does not stop the walk.
pub async fn walk(client: &SftpClient) -> crate::Result<Plan> {
    let mut plan = Plan::default();
    let mut level = vec![String::new()];
    let mut visited = 0;
    while !level.is_empty() {
        visited += level.len();
        if visited > MAX_FOLDERS {
            return Err(input_error(
                "the server has too many folders to back up",
            ));
        }
        let listings: Vec<_> = stream::iter(level)
            .map(|folder| async move {
                let listing = client.list(&folder).await;
                (folder, listing)
            })
            .buffered(LIST_CONCURRENCY)
            .collect()
            .await;

        let mut next = Vec::new();
        for (folder, listing) in listings {
            let entries = match listing {
                Ok(entries) => entries,
                Err(error)
                    if is_local_failure(&error) && !folder.is_empty() =>
                {
                    plan.skipped.push(SkippedFile {
                        path: folder,
                        reason: error.to_string(),
                    });
                    continue;
                }
                Err(error) => return Err(error),
            };
            for entry in entries {
                visit(&mut plan, &mut next, &folder, entry);
            }
        }
        level = next;
    }
    plan.files.sort_by(|a, b| a.path.cmp(&b.path));
    plan.directories.sort();
    Ok(plan)
}

fn is_link(entry: &RemoteEntry) -> bool {
    entry.target.is_some() || entry.kind == EntryKind::Symlink
}

fn visit(
    plan: &mut Plan,
    pending: &mut Vec<String>,
    folder: &str,
    entry: RemoteEntry,
) {
    let path = join(folder, &entry.name);
    if is_link(&entry) {
        tracing::debug!("backup leaves out the symlink {path}");
        return;
    }
    if entry.kind == EntryKind::Directory {
        if includes(&path) {
            plan.directories.push(path.clone());
            pending.push(path);
        }
        return;
    }
    if !includes(&path) {
        return;
    }
    if !storable(&entry.name) {
        plan.skipped.push(SkippedFile {
            path,
            reason: "its name cannot be stored in a zip".to_owned(),
        });
        return;
    }
    plan.files.push(ArchiveFile {
        path,
        size: entry.size.unwrap_or(0),
        modified: entry.modified,
        mode: entry.permissions.map(|mode| mode & 0o777),
    });
}
