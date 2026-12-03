//! Switching content on and off, choosing its side and deleting it.
use super::refresh::{Refreshed, commit, lock, refresh};
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::ssh::content::model::EntryState;
use crate::ssh::content::ops;
use crate::ssh::content::reconcile::{Entry, clear_parent_links};
use crate::ssh::manager::Retry;
use crate::state::State;
use crate::state::ssh_content;
use std::collections::HashSet;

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

/// Gives the entry of `path` a new state, renaming its file when the server
/// has to start or stop using it, and stores the row.
async fn apply_state(
    state: &State,
    id: &str,
    refreshed: &mut Refreshed,
    path: &str,
    new_state: EntryState,
    lock_side: bool,
) -> crate::Result<()> {
    let entry = find(refreshed, path)?;
    let new_state = new_state.for_kind(entry.file.kind);
    let file_active = new_state.file_active(entry.file.kind);
    if file_active == entry.file.disabled {
        let disabled = !file_active;
        with_client(id, Retry::Never, |client| async move {
            ops::set_disabled(&client, path, disabled).await
        })
        .await?;
        entry.file.disabled = disabled;
    }
    entry.row.set_state(new_state);
    if lock_side {
        entry.row.side_locked = true;
    }
    ssh_content::upsert(id, &entry.row, &state.pool).await
}

/// Deletes the file of the entry at `path` and forgets its row.
pub(super) async fn remove_entry(
    state: &State,
    id: &str,
    refreshed: &mut Refreshed,
    path: &str,
) -> crate::Result<()> {
    let gone: HashSet<String> = find(refreshed, path)?
        .row
        .project_id
        .iter()
        .cloned()
        .collect();
    with_client(id, Retry::Never, |client| async move {
        ops::remove(&client, path).await
    })
    .await?;
    ssh_content::delete(id, path, &state.pool).await?;
    refreshed.entries.retain(|entry| entry.file.path != path);
    for row in clear_parent_links(&mut refreshed.entries, &gone) {
        ssh_content::upsert(id, &row, &state.pool).await?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Change {
    Enabled(bool),
    Sides { server: bool, player: bool },
    Delete,
}

/// Applies `change` to each path in turn and records the revision once for
/// what was applied, even when a later path fails.
async fn apply(
    id: &str,
    paths: Vec<String>,
    change: Change,
) -> crate::Result<()> {
    let state = State::get().await?;
    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    let mut applied = false;
    let result: crate::Result<()> = async {
        for path in &paths {
            match change {
                Change::Delete => {
                    remove_entry(&state, id, &mut refreshed, path).await?;
                }
                Change::Enabled(enabled) => {
                    let side = find(&mut refreshed, path)?.row.side;
                    let new_state = EntryState { side, enabled };
                    apply_state(
                        &state,
                        id,
                        &mut refreshed,
                        path,
                        new_state,
                        false,
                    )
                    .await?;
                }
                Change::Sides { server, player } => {
                    let previous = find(&mut refreshed, path)?.row.side;
                    let new_state =
                        EntryState::from_sides(server, player, previous);
                    apply_state(
                        &state,
                        id,
                        &mut refreshed,
                        path,
                        new_state,
                        true,
                    )
                    .await?;
                }
            }
            applied = true;
        }
        Ok(())
    }
    .await;
    if applied {
        commit(&state, id, &refreshed).await;
    }
    result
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
