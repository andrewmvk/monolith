//! Reading the server's content and keeping the manifest in step.
use crate::api::ssh_files::with_client;
use crate::api::ssh_properties;
use crate::api::ssh_servers::load_record;
use crate::ssh::content::manifest::{self, Manifest, RemoteManifest};
use crate::ssh::content::model::safe_level_name;
use crate::ssh::content::publish::{ManifestServer, publish};
use crate::ssh::content::reconcile::{Entry, merge_scan};
use crate::ssh::content::scan;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::ForegroundGuard;
use crate::state::State;
use crate::state::ssh_content::{self, ContentRow};
use crate::state::ssh_servers::{self, SshServer, SshServerModpack};
use dashmap::DashMap;
use std::sync::{Arc, LazyLock};
use tokio::sync::{Mutex, OwnedMutexGuard};

static LOCKS: LazyLock<DashMap<String, Arc<Mutex<()>>>> =
    LazyLock::new(DashMap::new);

/// Serializes the changes this computer makes to the content of one server,
/// so that two of them never race on the manifest.
pub(super) async fn lock(id: &str) -> OwnedMutexGuard<()> {
    let mutex = LOCKS.entry(id.to_owned()).or_default().clone();
    mutex.lock_owned().await
}

/// Marks the session of the server as serving a request a person waits for
/// until the guard is dropped, so that long reads in the background pause.
/// It is taken after [`lock`], which background reads can hold.
pub(super) async fn foreground(id: &str) -> crate::Result<ForegroundGuard> {
    with_client(
        id,
        Retry::Safe,
        |client| async move { Ok(client.foreground()) },
    )
    .await
}

/// The content of a server as it is now, with the flags of the manifest.
pub(super) struct Refreshed {
    pub server: SshServer,
    pub level_name: String,
    pub entries: Vec<Entry>,
    /// Positions in `entries` of the files the manifest has no entry for.
    pub unrecorded: Vec<usize>,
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

/// Scans the server, reads its manifest and gives each file the flags the
/// manifest records for it. What is remembered about the files is stored. A
/// missing or damaged manifest is written again from the file names, and the
/// manifest forgets the files that were deleted from outside.
pub(super) async fn refresh(
    state: &State,
    id: &str,
) -> crate::Result<Refreshed> {
    let mut server = load_server(state, id).await?;
    let level_name = level_name(id).await?;
    let rows = ssh_content::list(id, &state.pool).await?;
    let (files, remote) = with_client(id, Retry::Safe, |client| {
        let level = level_name.as_str();
        let recorded = rows.as_slice();
        async move {
            let files = scan::scan(&client, level, recorded).await?;
            let remote = manifest::read(&client).await?;
            Ok((files, remote))
        }
    })
    .await?;

    let unwritable = remote == RemoteManifest::Unsupported;
    let rewrite =
        matches!(remote, RemoteManifest::Missing | RemoteManifest::Corrupt);
    let manifest = match remote {
        RemoteManifest::Present(manifest) => Some(manifest),
        _ => None,
    };
    let merged = merge_scan(files, rows, manifest.as_ref());

    let mut transaction = state.pool.begin().await?;
    for row in &merged.changed {
        ssh_content::upsert(id, row, &mut *transaction).await?;
    }
    for path in &merged.removed {
        ssh_content::delete(id, path, &mut *transaction).await?;
    }
    transaction.commit().await?;

    if server.modpack.is_none()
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

    let refreshed = Refreshed {
        server,
        level_name,
        entries: merged.entries,
        unrecorded: merged.unrecorded,
        manifest,
    };
    if !unwritable && (rewrite || !merged.removed.is_empty()) {
        let mut touched = merged.removed;
        touched.extend(merged.changed.into_iter().map(|row| row.path));
        commit_or_warn(state, id, &refreshed, &touched).await;
    }
    Ok(refreshed)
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

/// Records a change on the server: the entries of the `touched` paths, and
/// the loader, versions and modpack link of the server, go on top of the
/// manifest as it is on the server right now. A manifest that a newer
/// Monolith wrote is left alone.
pub(super) async fn commit(
    state: &State,
    id: &str,
    refreshed: &Refreshed,
    touched: &[String],
) -> crate::Result<()> {
    let server = load_server(state, id).await?;
    let header = ManifestServer {
        loader: server.loader.as_deref(),
        loader_version: server.loader_version.as_deref(),
        game_version: server.game_version.as_deref(),
        modpack: server.modpack.as_ref(),
    };
    let entries = &refreshed.entries;
    with_client(id, Retry::Safe, |client| async move {
        publish(&client, header, entries, touched).await
    })
    .await?;
    Ok(())
}

/// [`commit`] for changes that are not the point of the call, such as what
/// was learned about files. A manifest that cannot be written is tried again
/// by the next change.
pub(super) async fn commit_or_warn(
    state: &State,
    id: &str,
    refreshed: &Refreshed,
    touched: &[String],
) {
    if let Err(error) = commit(state, id, refreshed, touched).await {
        tracing::warn!("could not write the content manifest of {id}: {error}");
    }
}

/// The paths of the entries at `indexes`.
pub(super) fn paths_at(entries: &[Entry], indexes: &[usize]) -> Vec<String> {
    indexes
        .iter()
        .map(|index| entries[*index].file.path.clone())
        .collect()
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
