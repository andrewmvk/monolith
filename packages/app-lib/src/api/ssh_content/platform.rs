//! Keeping the manifest on the server in step with the loader and Minecraft
//! version recorded for it.
use super::refresh::{commit, lock, refresh};
use crate::state::State;
use crate::state::ssh_content;

/// Makes the next read of the content rewrite the manifest, without
/// reaching the server. Used when the loader or version changed while the
/// server is not connected.
pub(crate) async fn note_platform_change(
    state: &State,
    id: &str,
) -> crate::Result<()> {
    let _guard = lock(id).await;
    let (revision, synced) = ssh_content::revisions(id, &state.pool).await?;
    ssh_content::set_revisions(
        id,
        revision.max(synced) + 1,
        synced,
        &state.pool,
    )
    .await
}

/// Puts the manifest on the server back in line with the database after
/// files of the server were replaced from outside, as a restored backup
/// does. What the database holds wins over the manifest that came back: the
/// next read rewrites the manifest instead of adopting it, and the rows of
/// files that are gone are dropped.
pub(crate) async fn reassert_manifest(
    state: &State,
    id: &str,
) -> crate::Result<()> {
    note_platform_change(state, id).await?;
    sync_platform(state, id).await
}

/// Reads the content of the server and writes the manifest again, so that it
/// names the loader and version now recorded for the server. A manifest that
/// cannot be written is retried by the next read of the content.
pub(crate) async fn sync_platform(
    state: &State,
    id: &str,
) -> crate::Result<()> {
    let _guard = lock(id).await;
    let refreshed = refresh(state, id).await?;
    commit(state, id, &refreshed).await;
    Ok(())
}
