//! Sharing the content of a server as a Modrinth modpack (`.mrpack`) and
//! putting the content of one on a server. A pack carries the side of every
//! item as the `env` of its file, so the server, player and both flags
//! survive the trip.
use super::identify::{
    CurseForgeMeta, curseforge_metadata, derive_sides, hash_missing, identify,
    identify_curseforge, metadata,
};
use super::install::{download_meta, download_progress};
use super::invite;
use super::invite_base;
use super::invite_config::load_publication;
use super::refresh::{
    commit, commit_or_warn, level_name, load_server, lock, paths_at, put_entry,
    refresh, store_rows,
};
use super::{ProgressCallback, TransferProgress};
use crate::api::instance::ExportSelection;
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFile, PackFileHash,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::ssh_files::with_client;
use crate::curseforge::download::is_allowed_download_address;
use crate::error::input_error;
use crate::invite::update::UpdateDescriptor;
use crate::ssh::content::model::SOURCE_MODRINTH;
use crate::ssh::content::pack::{
    self, ExportMeta, HostedFile, LeftOut, PackPreview, pack_dependency_for,
    pack_path, select_items,
};
use crate::ssh::content::pack_io::{
    FetchedFile, ImportContext, ImportOutcome, ImportedContent, PackDownloads,
    apply_import, collect_extras, import_bytes, list_candidates, read_index,
    write_pack,
};
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::reconcile::{
    Entry, imported_entry, inherit_from_manifest,
};
use crate::ssh::install::resolve::default_loader_version;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::{FileStatus, ProgressPhase, local_error};
use crate::state::State;
use crate::state::instances::commands::ResolvedMetadata;
use crate::state::ssh_content::{self, ContentRow};
use crate::state::ssh_servers::SshServer;
use crate::util::fetch::{self, DownloadMeta, FetchProgressFn};
use async_trait::async_trait;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

pub use crate::api::instance::PackExportCandidate;

const DEFAULT_VERSION_ID: &str = "1.0.0";
const PROGRESS_EVERY_ROWS: u64 = 10;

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
    /// Where to write the `.mrpack` on this computer. An invite may leave it
    /// out to only work out what the pack holds, as a publication needs.
    pub destination: Option<PathBuf>,
    /// Paths of the pack that are shared, as the export tree lists them.
    #[serde(default)]
    pub included: Vec<String>,
    #[serde(default)]
    pub excluded: Vec<String>,
    pub name: Option<String>,
    pub version_id: Option<String>,
    pub summary: Option<String>,
    /// Leaves out what players do not use, so the pack has no
    /// `server-overrides`.
    #[serde(default)]
    pub player_only: bool,
    /// Makes the pack an invite to this server: player only, with the
    /// `monolith-server.json` entry, and CurseForge content linked.
    #[serde(default)]
    pub invite: bool,
    /// Makes sure the content revision is newer than the one published
    /// last, so that an update can be published even when nothing that is
    /// tracked changed.
    #[serde(default)]
    pub new_revision: bool,
}

/// What an export made, for the invites that need to know it.
#[derive(Debug, Clone)]
pub struct ExportedPack {
    pub revision: u64,
    /// What the pack holds as an `update.json`, for invites.
    pub descriptor: Option<UpdateDescriptor>,
    /// The files an invite is for that the owner changed against the modpack
    /// of the server. `None` when there is no modpack to compare with.
    pub changed_files: Option<BTreeSet<String>>,
    /// What an invite does not carry that its owner may want to know of.
    pub left_out: Vec<LeftOut>,
}

pub(super) struct ImportReport {
    /// How many pieces of content were put on the server.
    pub content: usize,
    /// How many other files were copied.
    pub files: usize,
    /// The paths of the content that was put on the server, as they are when
    /// active.
    pub content_paths: Vec<String>,
    /// The size and time the server has for the other files that were put on
    /// it, by path.
    pub written: HashMap<String, FileStatus>,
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
    let dependency = pack_dependency_for(loader)?;
    if let Some(version) = server.loader_version.clone() {
        return Some((dependency, version));
    }
    let version = default_loader_version(loader, game_version).await.ok()??;
    Some((dependency, version))
}

/// Writes the content of the server, as chosen in the export tree, to a
/// `.mrpack`. Content Modrinth hosts is listed with its download, the rest
/// is carried in the archive. An invite is a pack for players only whose
/// CurseForge content is linked instead of carried.
#[tracing::instrument(skip(progress, cancel))]
pub async fn export_pack(
    id: &str,
    request: ExportRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ExportedPack> {
    let state = State::get().await?;
    let server = load_server(&state, id).await?;
    let game_version = server.game_version.clone().ok_or_else(|| {
        input_error(
            "set the Minecraft version of this server before sharing it",
        )
    })?;
    if request.destination.is_none() && !request.invite {
        return Err(input_error("choose where to write the modpack"));
    }

    let selection = ExportSelection::new(
        request.included.clone(),
        request.excluded.clone(),
    );
    let (items, linked, stored, base, changed_files, revision, level) = {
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
        let mut identified = identify(&state, &mut refreshed.entries).await;
        let mut curseforge_meta = CurseForgeMeta::default();
        if request.invite {
            if let Some(manifest) = &refreshed.manifest {
                identified.extend(inherit_from_manifest(
                    &mut refreshed.entries,
                    manifest,
                ));
            }
            identified
                .extend(identify_curseforge(&mut refreshed.entries).await);
            identified.sort_unstable();
            identified.dedup();
            curseforge_meta = curseforge_metadata(&refreshed.entries).await;
        }
        let meta = metadata(&state, &refreshed.entries).await;
        derive_sides(
            &mut refreshed.entries,
            &identified,
            &meta,
            &curseforge_meta,
        );
        let rows: Vec<ContentRow> = identified
            .iter()
            .map(|index| refreshed.entries[*index].row.clone())
            .collect();
        store_rows(&state, id, &rows).await?;
        let mut learned = hashed;
        learned.extend(identified.iter().copied());
        if !learned.is_empty() {
            commit_or_warn(
                &state,
                id,
                &refreshed,
                &paths_at(&refreshed.entries, &learned),
            )
            .await;
        }
        let (revision, linked, stored, base) = if request.invite {
            (
                invite::settle_revision(&server, request.new_revision).await?,
                invite::curseforge_entries(&refreshed.entries).await,
                invite::stored_links(&refreshed.entries),
                invite_base::resolve(
                    &state,
                    &refreshed.server,
                    &refreshed.entries,
                )
                .await?,
            )
        } else {
            (0, HashMap::new(), HashMap::new(), None)
        };
        let mut items = select_items(&refreshed.entries, &selection, |row| {
            hosted_file(row, &meta)
                .or_else(|| linked.get(&row.path).and_then(invite::hosted))
        });
        if let Some(base) = &base {
            items.retain(|item| {
                base.changes
                    .content
                    .contains(&pack_path(item.kind, &item.path))
            });
        }
        let changed_files = match &base {
            Some(base) => Some(base.changes.files.clone()),
            None if request.invite => {
                invite_base::changed_files(
                    &state,
                    &refreshed.server,
                    &refreshed.entries,
                )
                .await?
            }
            None => None,
        };
        (
            items,
            linked,
            stored,
            base,
            changed_files,
            revision,
            refreshed.level_name,
        )
    };

    let (items, manual) = invite::split_manual(items, &linked);
    let private = if request.invite {
        load_publication(&state.pool, id).await?.private
    } else {
        BTreeSet::new()
    };
    let extras = if request.destination.is_some() {
        with_client(id, Retry::Safe, |client| {
            let selection = &selection;
            let level = level.as_str();
            let base = base.as_ref();
            let private = &private;
            async move {
                let mut extras =
                    collect_extras(&client, selection, level).await?;
                extras.retain(|extra| !private.contains(&extra.path));
                if let Some(base) = base {
                    extras.retain(|extra| {
                        base.changes.files.contains(&extra.path)
                    });
                }
                Ok(extras)
            }
        })
        .await?
    } else {
        Vec::new()
    };
    if items.is_empty()
        && extras.is_empty()
        && manual.is_empty()
        && base.is_none()
    {
        return Err(input_error("nothing is selected to share"));
    }

    let player_only = request.player_only || request.invite;
    let export = ExportMeta {
        name: request
            .name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| server.name.clone()),
        version_id: if request.invite {
            format!("r{revision}")
        } else {
            request
                .version_id
                .clone()
                .filter(|version| !version.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_VERSION_ID.to_owned())
        },
        summary: request.summary.clone(),
        loader: pack_loader(&server, &game_version).await,
        game_version,
        player_only,
        invite: request.invite,
    };
    let mut plan = pack::plan_export(&export, &items, &extras)?;
    let mut descriptor = None;
    if request.invite {
        let (manifest, update) = invite::describe(
            &state,
            &server,
            &plan,
            &linked,
            &stored,
            manual,
            base.as_ref(),
            revision,
        )
        .await?;
        plan.invite = Some(manifest);
        descriptor = Some(update);
    }
    if let Some(destination) = request.destination.as_deref() {
        with_client(id, Retry::Safe, |client| {
            let plan = &plan;
            let progress = progress.clone();
            async move {
                write_pack(&client, plan, destination, progress, cancel).await
            }
        })
        .await?;
    }
    Ok(ExportedPack {
        revision,
        descriptor,
        changed_files,
        left_out: plan.left_out,
    })
}

/// What a pack holds, before importing it.
#[tracing::instrument]
pub async fn preview_pack(path: PathBuf) -> crate::Result<PackPreview> {
    let mut reader = MrpackZipReader::new(&CreatePackFile::Path(path)).await?;
    let index = read_index(&mut reader).await?;
    Ok(pack::preview(&index, reader.entries()))
}

pub(super) struct ModrinthDownloads<'a> {
    pub(super) state: &'a State,
    pub(super) meta: DownloadMeta,
    /// Also allow the hosts CurseForge serves files from, for packs made
    /// from a CurseForge modpack.
    pub(super) curseforge: bool,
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

pub(super) async fn store_imported(
    id: &str,
    pool: &sqlx::SqlitePool,
    content: Vec<ImportedContent>,
    entries: &mut Vec<Entry>,
    progress: Option<&ProgressCallback>,
) -> crate::Result<()> {
    let total = content.len() as u64;
    for (position, item) in content.into_iter().enumerate() {
        let existing = entries
            .iter()
            .find(|entry| entry.file.path == item.path)
            .map(|entry| entry.row.clone());
        let entry = imported_entry(existing, &item);
        ssh_content::upsert(id, &entry.row, pool).await?;
        put_entry(entries, entry);
        let stored = position as u64 + 1;
        if let Some(progress) = progress
            && (stored.is_multiple_of(PROGRESS_EVERY_ROWS) || stored == total)
        {
            progress(&TransferProgress::in_phase(
                ProgressPhase::RecordingContent,
                stored,
                total,
            ));
        }
    }
    Ok(())
}

/// The sha1 of the content the server has, by active path.
pub(super) fn present_hashes(entries: &[Entry]) -> HashMap<String, String> {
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

/// Puts the content and the other files of the pack at `path` on the server
/// with the side the pack gives each item: content for the server only is
/// active, content for players only is stored switched off, and it is
/// recorded as such, as the user's own choice. Content the server already
/// has, byte for byte, is not transferred again. The files the pack lists are
/// downloaded through the content cache, and also from the hosts CurseForge
/// serves files from when `curseforge` is set.
#[tracing::instrument(skip(progress, cancel))]
pub(super) async fn import_pack_from(
    id: &str,
    path: PathBuf,
    curseforge: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ImportReport> {
    let state = State::get().await?;
    let mut reader = MrpackZipReader::new(&CreatePackFile::Path(path)).await?;
    let index = read_index(&mut reader).await?;
    let plan = pack::plan_import(&index, reader.entries(), true);
    if plan.content.is_empty() && plan.files.is_empty() {
        return Err(input_error("this pack has nothing to put on a server"));
    }

    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    let present = present_hashes(&refreshed.entries);
    let work_dir = tempfile::tempdir().map_err(local_error)?;
    let report = TransferReporter::new(
        progress.clone(),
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
    progress(&TransferProgress::in_phase(
        ProgressPhase::RecordingContent,
        0,
        imported as u64,
    ));
    store_imported(
        id,
        &state.pool,
        outcome.content,
        &mut refreshed.entries,
        Some(&progress),
    )
    .await?;
    let committed = if content_paths.is_empty() {
        Ok(())
    } else {
        commit(&state, id, &refreshed, &content_paths).await
    };
    result?;
    committed?;
    Ok(ImportReport {
        content: imported,
        files: outcome.files,
        content_paths,
        written: outcome.written,
    })
}
