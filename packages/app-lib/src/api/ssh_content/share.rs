//! Sharing the content of a server as a Modrinth modpack (`.mrpack`) and
//! importing one. A pack carries the side of every item as the `env` of its
//! file, so the server, player and both flags survive the trip.
use super::ProgressCallback;
use super::identify::{
    CurseForgeMeta, derive_sides, hash_missing, identify, metadata,
};
use super::install::{download_meta, download_progress};
use super::refresh::{
    commit, level_name, load_server, lock, put_entry, refresh, store_rows,
};
use crate::api::instance::ExportSelection;
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFile, PackFileHash,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::ssh_files::with_client;
use crate::curseforge::download::is_allowed_download_address;
use crate::error::input_error;
use crate::ssh::content::model::SOURCE_MODRINTH;
use crate::ssh::content::pack::{
    self, ExportMeta, HostedFile, PackPreview, dependency_of,
    pick_loader_version, select_items,
};
use crate::ssh::content::pack_io::{
    FetchedFile, ImportContext, ImportOutcome, PackDownloads, apply_import,
    collect_extras, import_bytes, list_candidates, read_index, write_pack,
};
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::reconcile::{Entry, new_row};
use crate::ssh::content::scan::ScannedFile;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::local_error;
use crate::state::State;
use crate::state::instances::commands::ResolvedMetadata;
use crate::state::ssh_content::{self, ContentRow};
use crate::state::ssh_servers::SshServer;
use crate::util::fetch::{self, DownloadMeta, FetchProgressFn};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

pub use crate::api::instance::PackExportCandidate;

const DEFAULT_VERSION_ID: &str = "1.0.0";

/// Where the files of a pack may be downloaded from, as the pack format
/// allows.
pub(crate) const ALLOWED_DOWNLOAD_PREFIXES: [&str; 4] = [
    "https://cdn.modrinth.com/",
    "https://github.com/",
    "https://raw.githubusercontent.com/",
    "https://gitlab.com/",
];

#[derive(Debug, Deserialize)]
pub struct ExportRequest {
    /// Where to write the `.mrpack` on this computer.
    pub destination: PathBuf,
    /// Paths of the pack that are shared, as the export tree lists them.
    #[serde(default)]
    pub included: Vec<String>,
    #[serde(default)]
    pub excluded: Vec<String>,
    pub name: Option<String>,
    pub version_id: Option<String>,
    pub summary: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ImportRequest {
    /// The `.mrpack` on this computer.
    pub path: PathBuf,
    /// Also copy the files of the pack that are not content, such as
    /// configuration. Files that exist on the server are replaced.
    #[serde(default)]
    pub include_files: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    /// How many pieces of content were put on the server.
    pub content: usize,
    /// How many other files were copied.
    pub files: usize,
    /// Entries of the pack that were left out because their path is not
    /// allowed.
    pub skipped: usize,
    /// The paths of the content that was put on the server, as they are when
    /// active.
    #[serde(skip)]
    pub content_paths: Vec<String>,
}

/// What the export tree shows inside `parent`, a path of the pack.
#[tracing::instrument]
pub async fn export_candidates(
    id: &str,
    parent: Option<String>,
) -> crate::Result<Vec<PackExportCandidate>> {
    let level = level_name(id).await?;
    with_client(id, Retry::Safe, |client| {
        let level = level.as_str();
        let parent = parent.as_deref();
        async move { list_candidates(&client, level, parent).await }
    })
    .await
}

fn hosted_file(
    row: &ContentRow,
    meta: &ResolvedMetadata,
) -> Option<HostedFile> {
    if row.source != SOURCE_MODRINTH {
        return None;
    }
    let sha1 = row.sha1.as_ref()?;
    let version_id = row.version_id.as_ref()?;
    row.project_id.as_ref()?;
    let version = meta
        .versions
        .iter()
        .find(|version| &version.id == version_id)?;
    let file = version
        .files
        .iter()
        .find(|file| file.hashes.get("sha1") == Some(sha1))?;
    Some(HostedFile {
        url: file.url.clone(),
        size: file.size,
        sha1: sha1.clone(),
        sha512: file.hashes.get("sha512")?.clone(),
    })
}

/// The loader and version a pack should name for the server: the version
/// saved with the server, or the newest stable one for its Minecraft
/// version. A server without a modded loader names none.
async fn pack_loader(
    server: &SshServer,
    game_version: &str,
) -> Option<(PackDependency, String)> {
    let loader = server.loader.as_deref()?;
    let dependency = dependency_of(loader)?;
    if let Some(version) = server.loader_version.clone() {
        return Some((dependency, version));
    }
    let key = if loader.eq_ignore_ascii_case("neoforge") {
        "neo"
    } else {
        loader
    };
    let manifest =
        crate::api::metadata::get_loader_versions(&key.to_ascii_lowercase())
            .await
            .ok()?;
    Some((dependency, pick_loader_version(&manifest, game_version)?))
}

/// Writes the content of the server, as chosen in the export tree, to a
/// `.mrpack`. Content Modrinth hosts is listed with its download, the rest
/// is carried in the archive.
#[tracing::instrument(skip(progress, cancel))]
pub async fn export_pack(
    id: &str,
    request: ExportRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<()> {
    let state = State::get().await?;
    let server = load_server(&state, id).await?;
    let game_version = server.game_version.clone().ok_or_else(|| {
        input_error(
            "set the Minecraft version of this server before sharing it",
        )
    })?;

    let selection = ExportSelection::new(
        request.included.clone(),
        request.excluded.clone(),
    );
    let (items, level) = {
        let _guard = lock(id).await;
        let mut refreshed = refresh(&state, id).await?;
        let hashed = hash_missing(
            &state,
            id,
            &mut refreshed.entries,
            progress.clone(),
            cancel,
        )
        .await?;
        let identified = identify(&state, &mut refreshed.entries).await;
        let meta = metadata(&state, &refreshed.entries).await;
        derive_sides(
            &mut refreshed.entries,
            &identified,
            &meta,
            &CurseForgeMeta::default(),
        );
        let rows: Vec<ContentRow> = identified
            .iter()
            .map(|index| refreshed.entries[*index].row.clone())
            .collect();
        store_rows(&state, id, &rows).await?;
        if hashed || !rows.is_empty() || refreshed.rewrite.is_some() {
            commit(&state, id, &refreshed).await;
        }
        let items = select_items(&refreshed.entries, &selection, |row| {
            hosted_file(row, &meta)
        });
        (items, refreshed.level_name)
    };

    let extras = with_client(id, Retry::Safe, |client| {
        let selection = &selection;
        let level = level.as_str();
        async move { collect_extras(&client, selection, level).await }
    })
    .await?;
    if items.is_empty() && extras.is_empty() {
        return Err(input_error("nothing is selected to share"));
    }

    let export = ExportMeta {
        name: request
            .name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| server.name.clone()),
        version_id: request
            .version_id
            .clone()
            .filter(|version| !version.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_VERSION_ID.to_owned()),
        summary: request.summary.clone(),
        loader: pack_loader(&server, &game_version).await,
        game_version,
    };
    let plan = pack::plan_export(&export, &items, &extras)?;
    let destination = request.destination.as_path();
    with_client(id, Retry::Safe, |client| {
        let plan = &plan;
        let progress = progress.clone();
        async move {
            write_pack(&client, plan, destination, progress, cancel).await
        }
    })
    .await
}

/// What a pack holds, before importing it.
#[tracing::instrument]
pub async fn preview_pack(path: PathBuf) -> crate::Result<PackPreview> {
    let mut reader = MrpackZipReader::new(&CreatePackFile::Path(path)).await?;
    let index = read_index(&mut reader).await?;
    Ok(pack::preview(&index, reader.entries()))
}

struct ModrinthDownloads<'a> {
    state: &'a State,
    meta: DownloadMeta,
    /// Also allow the hosts CurseForge serves files from, for packs made
    /// from a CurseForge modpack.
    curseforge: bool,
}

#[async_trait]
impl PackDownloads for ModrinthDownloads<'_> {
    async fn fetch(
        &self,
        file: &PackFile,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        cancel: &CancellationToken,
    ) -> crate::Result<FetchedFile> {
        let mirrors: Vec<&str> = file
            .downloads
            .iter()
            .map(String::as_str)
            .filter(|url| {
                ALLOWED_DOWNLOAD_PREFIXES
                    .iter()
                    .any(|prefix| url.starts_with(prefix))
                    || self.curseforge && is_allowed_download_address(url)
            })
            .collect();
        if mirrors.is_empty() {
            return Err(input_error(format!(
                "{} cannot be downloaded from where the pack says",
                file.path
            )));
        }
        let mut on_download = download_progress(cancel, on_bytes);
        let downloaded = fetch::fetch_content_file(
            self.state,
            &mirrors,
            file.hashes.get(&PackFileHash::Sha512).map(String::as_str),
            Some(u64::from(file.file_size)),
            Some(&self.meta),
            Some(&mut on_download as &mut FetchProgressFn<'_>),
        )
        .await?;
        Ok(FetchedFile {
            path: downloaded.path().to_path_buf(),
            keep_alive: Box::new(downloaded),
        })
    }
}

/// The sha1 of the content the server has, by active path.
fn present_hashes(entries: &[Entry]) -> HashMap<String, String> {
    entries
        .iter()
        .filter(|entry| {
            entry.row.hashes_match(entry.file.size, entry.file.modified)
        })
        .filter_map(|entry| {
            Some((entry.file.path.clone(), entry.row.sha1.clone()?))
        })
        .collect()
}

/// Puts the content of a pack on the server with the side the pack gives
/// each item: content for the server only is active, content for players
/// only is stored switched off, and it is recorded as such, as the user's
/// own choice. Content the server already has, byte for byte, is not
/// transferred again. The files the pack lists are downloaded through the
/// content cache.
#[tracing::instrument(skip(progress, cancel))]
pub async fn import_pack(
    id: &str,
    request: ImportRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ImportReport> {
    import_pack_from(id, request, false, progress, cancel).await
}

/// [`import_pack`], for a pack whose files may also be downloaded from the
/// hosts CurseForge serves files from when `curseforge` is set.
pub(super) async fn import_pack_from(
    id: &str,
    request: ImportRequest,
    curseforge: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ImportReport> {
    let state = State::get().await?;
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(request.path.clone()))
            .await?;
    let index = read_index(&mut reader).await?;
    let plan =
        pack::plan_import(&index, reader.entries(), request.include_files);
    if plan.content.is_empty() && plan.files.is_empty() {
        return Err(input_error("this pack has nothing to put on a server"));
    }

    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    let present = present_hashes(&refreshed.entries);
    let work_dir = tempfile::tempdir().map_err(local_error)?;
    let report = TransferReporter::new(
        progress,
        import_bytes(&plan, &present, &refreshed.level_name).max(1),
        (plan.content.len() + plan.files.len()) as u64,
    );
    let downloads = ModrinthDownloads {
        state: &state,
        curseforge,
        meta: download_meta(&refreshed.server),
    };

    let reader = tokio::sync::Mutex::new(reader);
    let outcome = tokio::sync::Mutex::new(ImportOutcome::default());
    let level = refreshed.level_name.clone();
    let result = with_client(id, Retry::Never, |client| {
        let (index, plan, level) = (&index, &plan, level.as_str());
        let (reader, outcome) = (&reader, &outcome);
        let (downloads, present) = (&downloads, &present);
        let (work_dir, io) = (work_dir.path(), &state.io_semaphore);
        let report = report.clone();
        async move {
            let context = ImportContext {
                client: &client,
                downloads,
                level_name: level,
                present,
                work_dir,
                io,
                progress: report,
                cancel,
            };
            let mut reader = reader.lock().await;
            let mut outcome = outcome.lock().await;
            apply_import(&context, index, &mut reader, plan, &mut outcome).await
        }
    })
    .await;

    let outcome = outcome.into_inner();
    let imported = outcome.content.len();
    let content_paths: Vec<String> = outcome
        .content
        .iter()
        .map(|item| item.path.clone())
        .collect();
    for item in outcome.content {
        let scanned = ScannedFile {
            kind: item.item.kind,
            path: item.path.clone(),
            disabled: item.disabled,
            size: item.size,
            modified: item.modified,
        };
        let existing = refreshed
            .entries
            .iter()
            .find(|entry| entry.file.path == item.path)
            .map(|entry| entry.row.clone());
        let mut row = match existing {
            Some(mut row) => {
                if row.sha1 != item.item.sha1 {
                    row.forget_contents();
                }
                row
            }
            None => new_row(&scanned),
        };
        row.kind = item.item.kind;
        row.size = scanned.size;
        row.modified = scanned.modified;
        if let (Some(sha1), Some(sha512)) =
            (item.item.sha1.clone(), item.item.sha512.clone())
        {
            row.sha1 = Some(sha1);
            row.sha512 = Some(sha512);
        }
        row.source = SOURCE_MODRINTH.to_owned();
        row.set_state(item.item.state);
        row.side_locked = true;
        ssh_content::upsert(id, &row, &state.pool).await?;
        put_entry(&mut refreshed.entries, Entry { file: scanned, row });
    }
    if imported > 0 || outcome.files > 0 {
        commit(&state, id, &refreshed).await;
    }
    result?;
    Ok(ImportReport {
        content: imported,
        files: outcome.files,
        skipped: plan.skipped,
        content_paths,
    })
}
