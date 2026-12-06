//! Keeping the manifest on the server in step with the loader and Minecraft
//! version recorded for it.
use super::refresh::{commit, lock, refresh};
use crate::state::State;

/// Reads the content of the server and writes the manifest again, so that it
/// names the loader and version now recorded for the server. A manifest that
/// cannot be written is written by the next change to the content.
pub(crate) async fn sync_platform(
    state: &State,
    id: &str,
) -> crate::Result<()> {
    let _guard = lock(id).await;
    let refreshed = refresh(state, id).await?;
    commit(state, id, &refreshed, &[]).await
}
