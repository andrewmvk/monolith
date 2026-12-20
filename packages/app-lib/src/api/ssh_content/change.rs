//! Switching content on and off, choosing its side and deleting it.
use super::refresh::{Refreshed, commit, foreground, lock, refresh};
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::ssh::content::model::EntryState;
use crate::ssh::content::ops;
use crate::ssh::content::reconcile::{Entry, clear_parent_links};
use crate::ssh::manager::Retry;
use crate::ssh::sftp::SftpClient;
use crate::state::State;
use crate::state::ssh_content;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::sync::Arc;

fn find<'a>(
    refreshed: &'a mut Refreshed,
    path: &str,
) -> crate::Result<&'a mut Entry> {
    refreshed
        .entries
        .iter_mut()
        .find(|entry| entry.file.path == path)
        .ok_or_else(|| ErrorKind::SshPathNotFound(path.to_owned()).into())
}

/// Gives `entry` a new state, renaming its file when the server has to start
/// or stop using it. The manifest records it when the change is committed.
pub(super) async fn set_entry_state(
    client: &SftpClient,
    entry: &mut Entry,
    new_state: EntryState,
    lock_side: bool,
) -> crate::Result<()> {
    let new_state = new_state.for_kind(entry.file.kind);
    let file_active = new_state.file_active(entry.file.kind);
    if file_active == entry.file.disabled {
        let disabled = !file_active;
        ops::set_disabled(client, &entry.file.path, disabled).await?;
        entry.file.disabled = disabled;
    }
    entry.row.set_state(new_state);
    if lock_side {
        entry.row.side_locked = true;
    }
    Ok(())
}

/// Deletes the file at `path` and forgets its row and its entry. Returns the
/// paths whose manifest entries change: the one removed and those that lose
/// a link to it.
pub(super) async fn remove_entry_file(
    client: &SftpClient,
    pool: &SqlitePool,
    id: &str,
    entries: &mut Vec<Entry>,
    path: &str,
) -> crate::Result<Vec<String>> {
    let gone: HashSet<String> = entries
        .iter()
        .find(|entry| entry.file.path == path)
        .into_iter()
        .filter_map(|entry| entry.row.project_id.clone())
        .collect();
    ops::remove(client, path).await?;
    ssh_content::delete(id, path, pool).await?;
    entries.retain(|entry| entry.file.path != path);
    let mut touched = vec![path.to_owned()];
    for row in clear_parent_links(entries, &gone) {
        ssh_content::upsert(id, &row, pool).await?;
        touched.push(row.path);
    }
    Ok(touched)
}

async fn apply_state(
    id: &str,
    refreshed: &mut Refreshed,
    path: &str,
    new_state: EntryState,
    lock_side: bool,
) -> crate::Result<()> {
    let entry = find(refreshed, path)?;
    let client = session(id).await?;
    set_entry_state(&client, entry, new_state, lock_side).await
}

/// Deletes the file of the entry at `path` and forgets its row. Returns the
/// paths whose manifest entries change: the one removed and those that lose
/// a link to it.
pub(super) async fn remove_entry(
    state: &State,
    id: &str,
    refreshed: &mut Refreshed,
    path: &str,
) -> crate::Result<Vec<String>> {
    find(refreshed, path)?;
    let client = session(id).await?;
    remove_entry_file(&client, &state.pool, id, &mut refreshed.entries, path)
        .await
}

async fn session(id: &str) -> crate::Result<Arc<SftpClient>> {
    with_client(id, Retry::Never, |client| async move { Ok(client) }).await
}

#[derive(Clone, Copy)]
enum Change {
    Enabled(bool),
    Sides { server: bool, player: bool },
    Delete,
}

/// Applies `change` to each path in turn and records what was applied in the
/// manifest once, even when a later path fails.
async fn apply(
    id: &str,
    paths: Vec<String>,
    change: Change,
) -> crate::Result<()> {
    let state = State::get().await?;
    let _guard = lock(id).await;
    let _foreground = foreground(id).await?;
    let mut refreshed = refresh(&state, id).await?;
    let mut touched = Vec::new();
    let result: crate::Result<()> = async {
        for path in &paths {
            match change {
                Change::Delete => {
                    touched.extend(
                        remove_entry(&state, id, &mut refreshed, path).await?,
                    );
                    continue;
                }
                Change::Enabled(enabled) => {
                    let side = find(&mut refreshed, path)?.row.side;
                    let new_state = EntryState { side, enabled };
                    apply_state(id, &mut refreshed, path, new_state, false)
                        .await?;
                }
                Change::Sides { server, player } => {
                    let previous = find(&mut refreshed, path)?.row.side;
                    let new_state =
                        EntryState::from_sides(server, player, previous);
                    apply_state(id, &mut refreshed, path, new_state, true)
                        .await?;
                }
            }
            touched.push(path.clone());
        }
        Ok(())
    }
    .await;
    let committed = if touched.is_empty() {
        Ok(())
    } else {
        commit(&state, id, &refreshed, &touched).await
    };
    result.and(committed)
}

/// Switches content on or off as a whole. The side it was meant for is
/// kept, so switching it on again restores where it was used.
#[tracing::instrument]
pub async fn set_enabled(
    id: &str,
    paths: Vec<String>,
    enabled: bool,
) -> crate::Result<()> {
    apply(id, paths, Change::Enabled(enabled)).await
}

/// Chooses where content is used: active on the server, included in the
/// pack players download, or both. Turning both off switches it off. The
/// side counts as chosen by the user from now on. Resource packs and
/// shaders are only for players, so `server` has no effect on them.
#[tracing::instrument]
pub async fn set_sides(
    id: &str,
    paths: Vec<String>,
    server: bool,
    player: bool,
) -> crate::Result<()> {
    apply(id, paths, Change::Sides { server, player }).await
}

/// Deletes the files of the content.
#[tracing::instrument]
pub async fn delete(id: &str, paths: Vec<String>) -> crate::Result<()> {
    apply(id, paths, Change::Delete).await
}
