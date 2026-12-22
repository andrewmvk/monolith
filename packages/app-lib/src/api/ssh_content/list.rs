//! Listing the content of a server.
use super::identify::{
    CurseForgeMeta, backfill_requires, build_item, curseforge_metadata,
    derive_sides, find_curseforge_updates, find_updates, hash_missing,
    identify, identify_curseforge, metadata,
};
use super::refresh::{
    Refreshed, commit_or_warn, foreground, lock, paths_at, refresh, store_rows,
};
use super::{ProgressCallback, SshContent, SshContentItem, SshContentModpack};
use crate::ssh::content::reconcile::inherit_from_manifest;
use crate::state::State;
use crate::state::instances::commands::ResolvedMetadata;
use crate::state::ssh_content::ContentRow;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListMode {
    /// What the server has and what is already known about it. Nothing is
    /// hashed, and Modrinth is only asked about content that is not cached.
    Local,
    /// Also hashes new and changed files, identifies them on Modrinth and
    /// checks for updates. Files that CurseForge was asked about within the
    /// last hour keep their stored answer.
    Full,
    /// Like `Full`, and asks CurseForge about every file again. This is what
    /// the refresh button does.
    Refresh,
}

/// Lists the content of the server, in a [`ListMode`]. Opening the tab runs
/// `Local` first to have something to show quickly and `Full` right after.
#[tracing::instrument(skip(progress, cancel))]
pub async fn list(
    id: &str,
    mode: ListMode,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<SshContent> {
    let state = State::get().await?;
    let mut refreshed = {
        let _guard = lock(id).await;
        let _foreground = foreground(id).await?;
        refresh(&state, id).await?
    };
    let (meta, curseforge_meta) = match mode {
        ListMode::Full | ListMode::Refresh => {
            let force = mode == ListMode::Refresh;
            learn(&state, id, &mut refreshed, progress, cancel, force).await?
        }
        ListMode::Local => {
            tokio::join!(
                metadata(&state, &refreshed.entries),
                curseforge_metadata(&refreshed.entries)
            )
        }
    };
    Ok(build(&refreshed, &meta, &curseforge_meta))
}

/// Hashes what is new, identifies it, looks for updates and records what was
/// learned. Returns what is known about the projects and versions found.
async fn learn(
    state: &State,
    id: &str,
    refreshed: &mut Refreshed,
    progress: ProgressCallback,
    cancel: &CancellationToken,
    force: bool,
) -> crate::Result<(ResolvedMetadata, CurseForgeMeta)> {
    let hashed =
        hash_missing(state, id, &mut refreshed.entries, progress, cancel)
            .await?;
    let mut inherited = Vec::new();
    if let Some(manifest) = &refreshed.manifest {
        inherited = inherit_from_manifest(&mut refreshed.entries, manifest);
    }
    let mut identified = identify(state, &mut refreshed.entries).await;
    identified.extend(inherited);
    identified.extend(refreshed.unrecorded.iter().copied());
    identified.extend(identify_curseforge(&mut refreshed.entries).await);
    let (meta, curseforge_meta) = tokio::join!(
        metadata(state, &refreshed.entries),
        curseforge_metadata(&refreshed.entries)
    );
    derive_sides(&mut refreshed.entries, &identified, &meta, &curseforge_meta);
    let mut changed = identified;
    changed.extend(hashed);
    changed.extend(
        backfill_requires(state, &mut refreshed.entries, &curseforge_meta)
            .await,
    );
    changed.extend(
        find_updates(state, &refreshed.server, &mut refreshed.entries, &meta)
            .await,
    );
    changed.extend(
        find_curseforge_updates(
            &refreshed.server,
            &mut refreshed.entries,
            &curseforge_meta,
            force,
        )
        .await,
    );
    changed.sort_unstable();
    changed.dedup();
    let changed_rows: Vec<ContentRow> = changed
        .iter()
        .map(|index| refreshed.entries[*index].row.clone())
        .collect();
    store_rows(state, id, &changed_rows).await?;

    if !changed.is_empty() {
        let _guard = lock(id).await;
        commit_or_warn(
            state,
            id,
            refreshed,
            &paths_at(&refreshed.entries, &changed),
        )
        .await;
    }
    Ok((meta, curseforge_meta))
}

fn build(
    refreshed: &Refreshed,
    meta: &ResolvedMetadata,
    curseforge_meta: &CurseForgeMeta,
) -> SshContent {
    let mut items: Vec<_> = refreshed
        .entries
        .iter()
        .map(|entry| build_item(entry, meta, curseforge_meta))
        .collect();
    items.sort_by(|a, b| {
        let name = |item: &SshContentItem| {
            item.project
                .as_ref()
                .map(|project| project.title.to_lowercase())
                .or_else(|| {
                    item.embedded_name.as_ref().map(|name| name.to_lowercase())
                })
                .unwrap_or_else(|| item.file_name.to_lowercase())
        };
        name(a).cmp(&name(b)).then_with(|| a.path.cmp(&b.path))
    });
    SshContent {
        items,
        modpack: refreshed.server.modpack.as_ref().map(|link| {
            SshContentModpack {
                name: link.name.clone(),
                version: link.version_number.clone(),
            }
        }),
    }
}
