use super::refresh::{lock, refresh};
use crate::ErrorKind;
use crate::State;
use crate::api::ssh_files::with_client;
use crate::modpack_history::model::{ContentItem, ContentSource};
use crate::modpack_history::text::mergeable_text;
use crate::modpack_history::workspace::{
    FileRead, FileScope, FileStat, Workspace,
};
use crate::modpack_history::{
    MAX_TEXT_BYTES, MAX_TRACKED_FILES, MAX_WALK_DEPTH,
};
use crate::ssh::content::model::{SOURCE_CURSEFORGE, file_name};
use crate::ssh::content::pack::{pack_path, valid_entry_path};
use crate::ssh::content::reconcile::Entry;
use crate::ssh::manager::Retry;
use crate::ssh::remote_path::join;
use crate::ssh::sftp::{EntryKind, SftpClient};
use async_trait::async_trait;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) struct SshWorkspace {
    client: Arc<SftpClient>,
    content: Vec<ContentItem>,
}

pub(crate) fn content_items(entries: &[Entry]) -> Vec<ContentItem> {
    entries
        .iter()
        .map(|entry| {
            let row = &entry.row;
            let mut item = ContentItem::new(
                pack_path(row.kind, file_name(&row.path)),
                row.kind,
            );
            item.side = row.side;
            item.enabled = row.enabled;
            item.project_id.clone_from(&row.project_id);
            item.version_id.clone_from(&row.version_id);
            item.source = row.project_id.as_ref().map(|_| {
                if row.source == SOURCE_CURSEFORGE {
                    ContentSource::Curseforge
                } else {
                    ContentSource::Modrinth
                }
            });
            item.sha1.clone_from(&row.sha1);
            item.sha512.clone_from(&row.sha512);
            item.size = entry.file.size;
            item.dependency = !row.dependency_of.is_empty();
            item
        })
        .collect()
}

impl SshWorkspace {
    pub(crate) fn new(
        client: Arc<SftpClient>,
        content: Vec<ContentItem>,
    ) -> Self {
        Self { client, content }
    }

    pub(crate) async fn open(
        server_id: &str,
        state: &State,
    ) -> crate::Result<Self> {
        let refreshed = {
            let _guard = lock(server_id).await;
            refresh(state, server_id).await?
        };
        let client =
            with_client(
                server_id,
                Retry::Safe,
                |client| async move { Ok(client) },
            )
            .await?;
        Ok(Self::new(client, content_items(&refreshed.entries)))
    }

    async fn walk(
        &self,
        root: &str,
        found: &mut Vec<FileStat>,
    ) -> crate::Result<()> {
        let mut pending = vec![(root.to_owned(), 0_usize)];
        while let Some((folder, depth)) = pending.pop() {
            for entry in skip_unreachable(
                self.client.list_if_exists(&folder).await,
                Vec::new(),
            )? {
                if found.len() >= MAX_TRACKED_FILES {
                    return Ok(());
                }
                if entry.name.starts_with('.') || entry.target.is_some() {
                    continue;
                }
                let path = join(&folder, &entry.name);
                match entry.kind {
                    EntryKind::File => found.push(FileStat {
                        path,
                        size: entry.size.unwrap_or(0),
                        modified: i64::try_from(entry.modified).ok(),
                    }),
                    EntryKind::Directory if depth < MAX_WALK_DEPTH => {
                        pending.push((path, depth + 1));
                    }
                    EntryKind::Directory | EntryKind::Symlink => {}
                }
            }
        }
        Ok(())
    }
}

fn is_session_failure(error: &crate::Error) -> bool {
    matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::SshDisconnected | ErrorKind::SshCancelled)
    )
}

fn skip_unreachable<T>(
    result: crate::Result<T>,
    fallback: T,
) -> crate::Result<T> {
    match result {
        Err(error) if !is_session_failure(&error) => {
            tracing::warn!("skipped something on the server: {error}");
            Ok(fallback)
        }
        other => other,
    }
}

#[async_trait]
impl Workspace for SshWorkspace {
    async fn files(&self, scope: &FileScope) -> crate::Result<Vec<FileStat>> {
        let mut found = Vec::new();
        for root in scope.roots.iter().filter(|root| valid_entry_path(root)) {
            self.walk(root, &mut found).await?;
        }
        for path in scope.paths.iter().filter(|path| valid_entry_path(path)) {
            let status =
                skip_unreachable(self.client.file_status(path).await, None)?;
            if let Some(status) = status {
                found.push(FileStat {
                    path: path.clone(),
                    size: status.size,
                    modified: i64::try_from(status.modified).ok(),
                });
            }
        }
        Ok(found)
    }

    async fn read(&self, path: &str, limit: u64) -> crate::Result<FileRead> {
        let Some(status) =
            skip_unreachable(self.client.file_status(path).await, None)?
        else {
            return Ok(FileRead::Missing);
        };
        if status.size > limit {
            return Ok(FileRead::TooLarge { size: status.size });
        }
        let digest = skip_unreachable(
            self.client
                .digest_file(
                    path,
                    MAX_TEXT_BYTES as u64,
                    &CancellationToken::new(),
                    &|_| {},
                )
                .await
                .map(Some),
            None,
        )?;
        let Some(digest) = digest else {
            return Ok(FileRead::Missing);
        };
        Ok(match digest.contents.as_deref().and_then(mergeable_text) {
            Some(text) => FileRead::Text(text.to_owned()),
            None => FileRead::Binary {
                sha512: digest.sha512,
                size: status.size,
            },
        })
    }

    async fn content(&self) -> crate::Result<Vec<ContentItem>> {
        Ok(self.content.clone())
    }
}
