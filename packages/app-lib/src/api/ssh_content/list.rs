//! Listing the content of a server.
use super::identify::{
    CurseForgeMeta, backfill_requires, build_item, curseforge_metadata,
    derive_sides, find_curseforge_updates, find_updates, hash_missing,
    identify, identify_curseforge, metadata,
};
use super::refresh::{Refreshed, commit, lock, refresh, store_rows};
use super::{ProgressCallback, SshContent, SshContentItem};
use crate::ssh::content::manifest::Manifest;
use crate::ssh::content::reconcile::{
    inherit_from_manifest, modpack_paths_from_manifest,
};
use crate::state::State;
use crate::state::instances::commands::ResolvedMetadata;
use crate::state::ssh_content::{self, ContentRow};
use serde::Deserialize;
use std::collections::HashSet;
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
    Ok(build(&state, id, &refreshed, &meta, &curseforge_meta).await)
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
    let mut learned =
        hash_missing(state, id, &mut refreshed.entries, progress, cancel)
            .await?;
    let mut inherited = Vec::new();
    if let Some(manifest) = &refreshed.manifest {
        inherited = inherit_from_manifest(&mut refreshed.entries, manifest);
        restore_modpack_paths(state, id, refreshed, manifest).await;
    }
    let mut identified = identify(state, &mut refreshed.entries).await;
    identified.extend(inherited);
    identified.extend(identify_curseforge(&mut refreshed.entries).await);
    let (meta, curseforge_meta) = tokio::join!(
        metadata(state, &refreshed.entries),
        curseforge_metadata(&refreshed.entries)
    );
    derive_sides(&mut refreshed.entries, &identified, &meta, &curseforge_meta);
    let mut changed = identified;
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
    learned |= !changed.is_empty();
    let changed_rows: Vec<ContentRow> = changed
        .iter()
        .map(|index| refreshed.entries[*index].row.clone())
        .collect();
    store_rows(state, id, &changed_rows).await?;

    if learned || refreshed.rewrite.is_some() {
        let _guard = lock(id).await;
        commit(state, id, refreshed).await;
    }
    Ok((meta, curseforge_meta))
}

/// Records which files came with the linked modpack, from the manifest,
/// for a server whose database does not know yet. Only files that are the
/// ones the manifest recorded count, and only for the same link.
async fn restore_modpack_paths(
    state: &State,
    id: &str,
    refreshed: &Refreshed,
    manifest: &Manifest,
) {
    let (Some(local), Some(remote)) =
        (&refreshed.server.modpack, &manifest.modpack)
    else {
        return;
    };
    if local.source != remote.source
        || local.project_id != remote.project_id
        || local.version_id != remote.version_id
    {
        return;
    }
    let known = ssh_content::modpack_paths(id, &state.pool).await;
    if !known.is_ok_and(|paths| paths.is_empty()) {
        return;
    }
    let paths = modpack_paths_from_manifest(&refreshed.entries, manifest);
    if paths.is_empty() {
        return;
    }
    if let Err(error) =
        ssh_content::set_modpack_paths(id, &paths, &state.pool).await
    {
        tracing::warn!(
            "could not restore the modpack content of {id}: {error}"
        );
    }
}

async fn build(
    state: &State,
    id: &str,
    refreshed: &Refreshed,
    meta: &ResolvedMetadata,
    curseforge_meta: &CurseForgeMeta,
) -> SshContent {
    let from_modpack: HashSet<String> =
        ssh_content::modpack_paths(id, &state.pool)
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();
    let mut items: Vec<_> = refreshed
        .entries
        .iter()
        .map(|entry| {
            let mut item = build_item(entry, meta, curseforge_meta);
            item.from_modpack = from_modpack.contains(&item.path);
            item
        })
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
    let revision = ssh_content::revisions(id, &state.pool)
        .await
        .map_or(refreshed.revisions.revision, |(revision, _)| revision);
    SshContent {
        items,
        level_name: refreshed.level_name.clone(),
        revision,
    }
}
