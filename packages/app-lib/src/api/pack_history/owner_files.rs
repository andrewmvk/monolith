//! Keeps what the owner of a server changed apart from what the server
//! generated.
use crate::ErrorKind;
use crate::api::ssh_content::SshWorkspace;
use crate::modpack_history::MAX_TEXT_BYTES;
use crate::modpack_history::attribution::{
    OwnerFiles, attribute, undecided_since,
};
use crate::modpack_history::engine::{collect_mine, file_item};
use crate::modpack_history::model::{
    FileItem, Mine, OwnerKind, OwnerRef, Snapshot,
};
use crate::modpack_history::run_times::RunTimes;
use crate::modpack_history::workspace::{FileRead, FileStat, Workspace};
use crate::ssh::sftp::SftpClient;
use crate::state::modpack_history::{
    StoredHistory, active_history, forget_owner_files, load_baseline,
    load_owner_files, save_attribution, save_owner_files,
};
use futures::stream::{self, StreamExt};
use sqlx::SqlitePool;
use std::sync::Arc;

const READ_CONCURRENCY: usize = 8;

/// The baseline of `history` and the files its owner has now. Whatever a
/// server generated since the last look joins the baseline first, so that the
/// difference between the two is what the owner changed.
pub(crate) async fn read_changes(
    history: &StoredHistory,
    workspace: &dyn Workspace,
    pool: &SqlitePool,
) -> crate::Result<(Snapshot, Mine)> {
    let Some(mut baseline) = load_baseline(history, pool).await? else {
        return Err(ErrorKind::ModpackHistoryBaselineMissing.into());
    };
    let mine = collect_mine(workspace, &baseline).await?;
    let known = load_owner_files(&history.id, pool).await?;
    let times = match undecided_since(&baseline, &mine, &known, history.created)
    {
        Some(since) => match workspace.run_times(since).await? {
            Some(times) => times,
            None => return Ok((baseline, mine)),
        },
        None => RunTimes::never(),
    };
    let result = attribute(&baseline, &mine, &known, &times, history.created);
    save_attribution(&history.id, &known, &result, pool).await?;
    baseline.absorb(&result);
    Ok((baseline, mine))
}

/// The file as it is on the server now, or `None` when there is none. A file
/// that cannot be read is still the owner's: it is remembered without its
/// contents.
async fn read_written(
    client: &SftpClient,
    workspace: &SshWorkspace,
    path: &str,
) -> Option<FileItem> {
    let unseen = || Some(FileItem::opaque("", 0));
    let status = match client.file_status(path).await {
        Ok(status) => status?,
        Err(_) => return unseen(),
    };
    let stat = FileStat {
        path: path.to_owned(),
        size: status.size,
        modified: i64::try_from(status.modified).ok(),
    };
    match workspace.read(&stat, MAX_TEXT_BYTES as u64).await {
        Ok(FileRead::Missing) | Err(_) => unseen(),
        Ok(read) => file_item(&stat, read, None),
    }
}

async fn active_server_history(
    server_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<StoredHistory>> {
    let owner = OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    };
    active_history(&owner, pool).await
}

fn clean(path: &str) -> String {
    path.trim_matches('/').to_owned()
}

/// Remembers the files Monolith just wrote for the owner of a server, as they
/// are now: they are the owner's even when the server is running, and what
/// the server makes of them later can be told apart.
pub(crate) async fn note_server_written(
    server_id: &str,
    client: &Arc<SftpClient>,
    paths: &[String],
    pool: &SqlitePool,
) {
    let result: crate::Result<()> = async {
        let Some(history) = active_server_history(server_id, pool).await?
        else {
            return Ok(());
        };
        let workspace = SshWorkspace::new(client.clone(), Vec::new());
        let workspace = &workspace;
        let paths: Vec<String> = paths.iter().map(|path| clean(path)).collect();
        let files: OwnerFiles = stream::iter(paths)
            .map(|path| async move {
                let item = read_written(client, workspace, &path).await?;
                Some((path, item))
            })
            .buffer_unordered(READ_CONCURRENCY)
            .filter_map(std::future::ready)
            .collect()
            .await;
        save_owner_files(&history.id, &files, pool).await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            "could not note what was written on {server_id}: {error}"
        );
    }
}

/// Forgets what the owner changed in `path` and below it, once Monolith
/// removed it: what appears there later is not that file any more.
pub(crate) async fn note_server_removed(
    server_id: &str,
    path: &str,
    pool: &SqlitePool,
) {
    let result: crate::Result<()> = async {
        match active_server_history(server_id, pool).await? {
            Some(history) => {
                forget_owner_files(&history.id, &clean(path), pool).await
            }
            None => Ok(()),
        }
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            "could not note what was removed on {server_id}: {error}"
        );
    }
}
