//! Reading the server's content and keeping the manifest in step.
use crate::api::ssh_files::with_client;
use crate::api::ssh_properties;
use crate::api::ssh_servers::load_record;
use crate::ssh::content::manifest::{self, Manifest, RemoteManifest};
use crate::ssh::content::model::safe_level_name;
use crate::ssh::content::reconcile::{
    Entry, ManifestServer, build_manifest, merge_scan, sync_with_remote,
};
use crate::ssh::content::scan;
use crate::ssh::content::sync::{LocalRevisions, SyncAction};
use crate::ssh::manager::Retry;
use crate::state::State;
use crate::state::ssh_content::{self, ContentRow};
use crate::state::ssh_servers::{self, SshServer, SshServerModpack};
use chrono::Utc;
use dashmap::DashMap;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use tokio::sync::{Mutex, OwnedMutexGuard};

static LOCKS: LazyLock<DashMap<String, Arc<Mutex<()>>>> =
    LazyLock::new(DashMap::new);

/// Serializes the changes made to the content of one server, so that two
/// of them never race on its flags and manifest revision.
pub(super) async fn lock(id: &str) -> OwnedMutexGuard<()> {
    let mutex = LOCKS.entry(id.to_owned()).or_default().clone();
    mutex.lock_owned().await
}

/// The content of a server as it is now, with the stored flags merged in.
pub(super) struct Refreshed {
    pub server: SshServer,
    pub level_name: String,
    pub entries: Vec<Entry>,
    pub revisions: LocalRevisions,
    /// The revision to write the manifest with, when it has to be rewritten
    /// even if nothing changes.
    pub rewrite: Option<u64>,
    /// The generation of the numbering, from the manifest, or a new one when
    /// the numbering starts again.
    pub generation: Option<String>,
    /// False when the manifest was written by a newer Monolith.
    pub writable: bool,
    /// What the server's manifest said, when it could be read and trusted.
    pub manifest: Option<Manifest>,
}

pub(super) async fn load_server(
    state: &State,
    id: &str,
) -> crate::Result<SshServer> {
    Ok(load_record(state, id).await?.server)
}

pub(crate) async fn level_name(id: &str) -> crate::Result<String> {
    let file = ssh_properties::load(id).await?;
    Ok(safe_level_name(
        file.as_ref().and_then(|file| file.get("level-name")),
    ))
}

/// Scans the server, merges the result with the stored rows and applies the
/// manifest when another computer changed it. Everything is stored.
pub(super) async fn refresh(
    state: &State,
    id: &str,
) -> crate::Result<Refreshed> {
    let mut server = load_server(state, id).await?;
    let level_name = level_name(id).await?;
    let (files, remote) = with_client(id, Retry::Safe, |client| {
        let level = level_name.as_str();
        async move {
            let files = scan::scan(&client, level).await?;
            let remote = manifest::read(&client).await?;
            Ok((files, remote))
        }
    })
    .await?;

    let rows = ssh_content::list(id, &state.pool).await?;
    let mut merged = merge_scan(files, rows);
    let (revision, synced_revision) =
        ssh_content::revisions(id, &state.pool).await?;
    let synced = sync_with_remote(
        &mut merged.entries,
        std::mem::take(&mut merged.changed),
        LocalRevisions {
            revision,
            synced: synced_revision,
        },
        &remote,
        &merged.created,
    );

    let mut transaction = state.pool.begin().await?;
    for row in &synced.changed {
        ssh_content::upsert(id, row, &mut *transaction).await?;
    }
    for path in &merged.removed {
        ssh_content::delete(id, path, &mut *transaction).await?;
    }
    if synced.action == SyncAction::Adopt {
        ssh_content::set_revisions(
            id,
            synced.revisions.revision,
            synced.revisions.synced,
            &mut *transaction,
        )
        .await?;
    }
    transaction.commit().await?;

    let writable = remote != RemoteManifest::Unsupported;
    let manifest = match remote {
        RemoteManifest::Present(manifest) => Some(manifest),
        _ => None,
    };
    let restarted = synced.action == SyncAction::Restart;
    let generation = if restarted {
        Some(uuid::Uuid::new_v4().simple().to_string())
    } else {
        manifest
            .as_ref()
            .and_then(|manifest| manifest.generation.clone())
    };
    if synced.action == SyncAction::Adopt
        && server.modpack.is_none()
        && let Some(link) = manifest
            .as_ref()
            .and_then(|manifest| manifest.modpack.clone())
    {
        let link = SshServerModpack::from(link);
        match ssh_servers::set_modpack(id, Some(&link), &state.pool).await {
            Ok(_) => server.modpack = Some(link),
            Err(error) => tracing::warn!(
                "could not link {id} to the modpack its manifest names: {error}"
            ),
        }
    }

    Ok(Refreshed {
        server,
        level_name,
        entries: merged.entries,
        revisions: synced.revisions,
        rewrite: synced.rewrite,
        generation,
        writable,
        manifest,
    })
}

/// Stores the rows of `entries` that changed.
pub(super) async fn store_rows(
    state: &State,
    id: &str,
    rows: &[ContentRow],
) -> crate::Result<()> {
    let mut transaction = state.pool.begin().await?;
    for row in rows {
        ssh_content::upsert(id, row, &mut *transaction).await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Records a change: bumps the revision and mirrors the rows to the
/// server. The rows themselves are already stored. A manifest that cannot
/// be written is not a failure of the change; it is written the next time
/// the content is read.
pub(super) async fn commit(state: &State, id: &str, refreshed: &Refreshed) {
    if !refreshed.writable {
        return;
    }
    let revision = refreshed.rewrite.unwrap_or(
        refreshed.revisions.revision.max(refreshed.revisions.synced) + 1,
    );
    let synced = refreshed.revisions.synced;
    if let Err(error) =
        ssh_content::set_revisions(id, revision, synced, &state.pool).await
    {
        tracing::warn!(
            "could not record the content revision of {id}: {error}"
        );
        return;
    }
    let modpack = match load_server(state, id).await {
        Ok(server) => server.modpack,
        Err(_) => refreshed.server.modpack.clone(),
    };
    let modpack_paths: HashSet<String> =
        ssh_content::modpack_paths(id, &state.pool)
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();
    let mut manifest = build_manifest(
        refreshed.entries.iter().map(|entry| &entry.row),
        revision,
        ManifestServer {
            loader: refreshed.server.loader.as_deref(),
            loader_version: refreshed.server.loader_version.as_deref(),
            game_version: refreshed.server.game_version.as_deref(),
            modpack: modpack.as_ref(),
            modpack_paths: &modpack_paths,
        },
        Utc::now(),
    );
    manifest.generation.clone_from(&refreshed.generation);
    let written = with_client(id, Retry::Safe, |client| {
        let manifest = &manifest;
        async move { manifest::write(&client, manifest).await }
    })
    .await;
    match written {
        Ok(()) => {
            if let Err(error) =
                ssh_content::set_revisions(id, revision, revision, &state.pool)
                    .await
            {
                tracing::warn!(
                    "could not record the content revision of {id}: {error}"
                );
            }
        }
        Err(error) => tracing::warn!(
            "could not write the content manifest of {id}: {error}"
        ),
    }
}

/// Replaces or adds the entry of `entry.file.path`.
pub(super) fn put_entry(entries: &mut Vec<Entry>, entry: Entry) {
    match entries
        .iter_mut()
        .find(|existing| existing.file.path == entry.file.path)
    {
        Some(existing) => *existing = entry,
        None => entries.push(entry),
    }
}
