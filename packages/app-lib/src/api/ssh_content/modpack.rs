//! Setting a server up from a modpack: the Minecraft version and loader come
//! from the pack, the server jar is installed for them, and the content goes
//! onto the server the way an imported pack does, with the side each item has
//! in the pack. The server stays linked to the pack so that its content can
//! be told apart from what the user adds, and the pack can be reinstalled,
//! changed to another version or unlinked.
use super::change::remove_entry;
use super::install::{download_progress, primary_file};
use super::modpack_update::{
    SafeChange, SafetyBackup, SafetyPlan, restore_safety_backup,
    touched_by_pack, with_safety_backup,
};
use super::refresh::{
    commit, commit_or_warn, level_name, load_server, lock, refresh,
};
use super::share::import_pack_from;
use super::{ProgressCallback, TransferProgress};
use crate::ErrorKind;
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::pack_history::{
    self, Capture, CaptureDetails, Closing, LinkedPack, OpenedPack,
};
use crate::api::ssh_backups::{self, BackupTarget};
use crate::api::ssh_capabilities::can_run_commands;
use crate::api::ssh_files::with_client;
use crate::api::ssh_install::{self, InstallationChange, UnsupportedReason};
use crate::api::ssh_process::{begin_install, ensure_stopped};
use crate::api::ssh_properties;
use crate::curseforge::modpack::{self as curseforge_pack, ManualDownload};
use crate::curseforge::{self, ProjectKind, client as curseforge_client};
use crate::error::input_error;
use crate::modpack_history::model::{OwnerKind, OwnerRef, PackSourceKind};
use crate::modpack_history::snapshot::PackFileIdentity;
use crate::ssh::content::manifest::MANIFEST_PATH;
use crate::ssh::content::ops;
use crate::ssh::content::pack::loader_of;
use crate::ssh::content::pack_io::read_index;
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::reconcile::Entry;
use crate::ssh::fresh;
use crate::ssh::install::source::{InstallTarget, target_for};
use crate::ssh::manager::Retry;
use crate::ssh::process;
use crate::ssh::sftp::{ProgressPhase, check_cancelled};
use crate::state::ssh_content;
use crate::state::ssh_servers;
use crate::state::ssh_servers::{
    SshModpackSource, SshServer, SshServerModpack,
};
use crate::state::{CachedEntry, State};
use crate::util::fetch;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Where the modpack comes from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModpackSourceRequest {
    Modrinth {
        project_id: String,
        version_id: String,
    },
    /// A modpack of CurseForge, by its prefixed project and file ids.
    Curseforge {
        project_id: String,
        version_id: String,
    },
    /// A `.mrpack` or a CurseForge modpack on this computer.
    File { path: PathBuf },
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModpackInstallRequest {
    pub source: ModpackSourceRequest,
    /// Also put the server jar of the pack's loader on the server, or the
    /// installer of Forge, NeoForge and Quilt. A server that already runs the
    /// pack's loader and versions keeps its start file.
    #[serde(default = "default_true")]
    pub install_server: bool,
}

fn default_true() -> bool {
    true
}

/// How the server is prepared for the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallMode {
    /// Everything but the settings, the lists and Monolith's state is
    /// removed first, after a safety backup.
    Fresh,
    /// The server is already linked to this pack: only the content that came
    /// with the pack is replaced.
    UpdatePack,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModpackInstallReport {
    pub name: String,
    pub game_version: String,
    /// `vanilla` when the pack names no loader.
    pub loader: String,
    pub loader_version: Option<String>,
    /// Pieces of content put on the server.
    pub content: usize,
    /// Other files put on the server, such as configuration.
    pub files: usize,
    /// The server jar that was written, when one was.
    pub server_jar: Option<String>,
    /// The installer of Forge, NeoForge or Quilt that was downloaded. A
    /// `start.sh` runs it on the first start when `start_script` is set, and
    /// the owner runs it on the host otherwise.
    pub installer_jar: Option<String>,
    /// Whether a `start.sh` was written for the server jar or the installer.
    pub start_script: bool,
    /// The safety backup that was made before the server was cleared or
    /// before the pack was merged in.
    pub backup: Option<String>,
    /// Set when the pack's loader cannot be installed from here, so the user
    /// has to install it on the server.
    pub loader_unsupported: Option<UnsupportedReason>,
    /// Files of a CurseForge pack whose authors only allow downloading them
    /// from CurseForge. They are not on the server and have to be added by
    /// hand.
    pub manual_downloads: Vec<ManualDownload>,
}

pub(crate) struct Prepared {
    pub(crate) path: PathBuf,
    /// The link to the pack when it was chosen on a site. A file on this
    /// computer is linked by what its index says.
    pub(crate) link: Option<SshServerModpack>,
    /// Whether the pack is a CurseForge one, which `path` is the converted
    /// form of.
    pub(crate) curseforge: bool,
    pub(crate) manual: Vec<ManualDownload>,
    pub(crate) identities: Vec<PackFileIdentity>,
    /// Keeps the downloaded and converted files until the install is done.
    pub(crate) _keep_alive: Vec<Box<dyn Send + Sync>>,
}

pub(crate) async fn prepare(
    state: &Arc<State>,
    source: &ModpackSourceRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Prepared> {
    match source {
        ModpackSourceRequest::File { path } => {
            if curseforge_pack::is_curseforge_pack(path).await {
                return prepare_curseforge_file(
                    state, path, None, None, progress, cancel,
                )
                .await;
            }
            Ok(Prepared {
                path: path.clone(),
                link: None,
                curseforge: false,
                manual: Vec::new(),
                identities: Vec::new(),
                _keep_alive: Vec::new(),
            })
        }
        ModpackSourceRequest::Curseforge {
            project_id,
            version_id,
        } => {
            prepare_curseforge(state, project_id, version_id, progress, cancel)
                .await
        }
        ModpackSourceRequest::Modrinth {
            project_id,
            version_id,
        } => {
            prepare_modrinth(state, project_id, version_id, progress, cancel)
                .await
        }
    }
}

pub(crate) async fn prepare_modrinth(
    state: &Arc<State>,
    project_id: &str,
    version_id: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Prepared> {
    let version = CachedEntry::get_version(
        version_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .ok_or_else(|| input_error("this modpack version was not found"))?;
    if version.project_id != project_id {
        return Err(input_error("this version is not of that modpack"));
    }
    let project = CachedEntry::get_project(
        project_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .ok_or_else(|| input_error("this modpack was not found"))?;
    if project.project_type != "modpack" {
        return Err(input_error(format!("{} is not a modpack", project.title)));
    }
    let file = primary_file(&version)?;

    let size = u64::from(file.size);
    let report = TransferReporter::new(progress, size, 1);
    report.file_started(&file.filename);
    let mut on_download =
        download_progress(cancel, |done| report.emit(done, false));
    let downloaded = fetch::fetch_content_file(
        state,
        &[&file.url],
        file.hashes.get("sha512").map(String::as_str),
        Some(size),
        None,
        Some(&mut on_download),
    )
    .await?;
    report.file_done(size);

    Ok(Prepared {
        path: downloaded.path().to_path_buf(),
        link: Some(SshServerModpack {
            source: SshModpackSource::Modrinth,
            project_id: Some(project_id.to_owned()),
            version_id: Some(version_id.to_owned()),
            name: project.title,
            version_number: Some(version.version_number),
            file_name: None,
        }),
        curseforge: false,
        manual: Vec::new(),
        identities: Vec::new(),
        _keep_alive: vec![Box::new(downloaded)],
    })
}

/// Downloads the files of a CurseForge pack and writes the Modrinth pack
/// that the rest of the install reads.
async fn prepare_curseforge_file(
    state: &Arc<State>,
    path: &std::path::Path,
    linked: Option<(String, String)>,
    pack_download: Option<curseforge::download::DownloadedFile>,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Prepared> {
    let report: Arc<dyn Fn(curseforge_pack::PrepareProgress) + Send + Sync> =
        Arc::new(move |update| {
            progress(&TransferProgress::counting_files(
                update.files_done,
                update.files_total,
                update.current,
            ));
        });
    let prepared = curseforge_pack::prepare(
        state,
        path,
        linked.clone(),
        report,
        cancel,
        None,
    )
    .await?;
    let link = prepared.pack_ids.clone().map(|(project_id, version_id)| {
        SshServerModpack {
            source: SshModpackSource::Curseforge,
            project_id: Some(project_id),
            version_id: Some(version_id),
            name: prepared.manifest.name.clone(),
            version_number: Some(prepared.manifest.version.clone())
                .filter(|version| !version.is_empty()),
            file_name: None,
        }
    });
    let mrpack_path = prepared.mrpack.to_path_buf();
    let mut keep_alive: Vec<Box<dyn Send + Sync>> =
        vec![Box::new(prepared.mrpack)];
    if let Some(download) = pack_download {
        keep_alive.push(Box::new(download));
    }
    Ok(Prepared {
        path: mrpack_path,
        link,
        curseforge: true,
        manual: prepared.manual,
        identities: prepared.identities,
        _keep_alive: keep_alive,
    })
}

async fn prepare_curseforge(
    state: &Arc<State>,
    project_id: &str,
    version_id: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Prepared> {
    let client = curseforge_client::shared()?;
    let mod_id = curseforge::require_id(project_id)?;
    let file_id = curseforge::require_id(version_id)?;
    let project = client.get_mod(mod_id).await?;
    if curseforge::convert::project_kind(&project) != Some(ProjectKind::Modpack)
    {
        return Err(input_error(format!("{} is not a modpack", project.name)));
    }
    let file = client
        .get_files_by_ids(&[file_id])
        .await?
        .into_iter()
        .next()
        .filter(|file| file.mod_id == mod_id)
        .ok_or_else(|| input_error("this modpack version was not found"))?;

    let size = file.file_length;
    let report = TransferReporter::new(progress.clone(), size, 1);
    report.file_started(&file.file_name);
    let mut on_download =
        download_progress(cancel, |done| report.emit(done, false));
    let downloaded = curseforge::download::download(
        &client,
        &file,
        &project,
        Some(&mut on_download),
    )
    .await?;
    report.file_done(size);

    let path = downloaded.path.to_path_buf();
    prepare_curseforge_file(
        state,
        &path,
        Some((
            curseforge::prefixed_id(mod_id),
            curseforge::prefixed_id(file_id),
        )),
        Some(downloaded),
        progress,
        cancel,
    )
    .await
}

pub(crate) async fn fetch_linked_pack(
    state: &Arc<State>,
    pack: &LinkedPack,
) -> crate::Result<Option<OpenedPack>> {
    let source = match (pack.source, &pack.project_id, &pack.version_id) {
        (PackSourceKind::Modrinth, Some(project_id), Some(version_id)) => {
            ModpackSourceRequest::Modrinth {
                project_id: project_id.clone(),
                version_id: version_id.clone(),
            }
        }
        (PackSourceKind::Curseforge, Some(project_id), Some(version_id)) => {
            ModpackSourceRequest::Curseforge {
                project_id: project_id.clone(),
                version_id: version_id.clone(),
            }
        }
        _ => return Ok(None),
    };
    let progress: ProgressCallback = Arc::new(|_| {});
    let prepared =
        Box::pin(prepare(state, &source, progress, &CancellationToken::new()))
            .await?;
    Ok(Some(OpenedPack {
        path: prepared.path,
        identities: prepared.identities,
        _keep_alive: prepared._keep_alive,
    }))
}

pub(crate) async fn read_pack(
    path: &std::path::Path,
) -> crate::Result<PackFormat> {
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf())).await?;
    read_index(&mut reader).await
}

/// Removes the content that came with the linked modpack, except what is in
/// `keep`.
async fn remove_pack_content(
    state: &State,
    id: &str,
    keep: &[String],
) -> crate::Result<()> {
    let _guard = lock(id).await;
    let mut refreshed = refresh(state, id).await?;
    let targets: Vec<String> = refreshed
        .entries
        .iter()
        .filter(|entry| entry.row.from_modpack)
        .map(|entry| entry.file.path.clone())
        .filter(|path| !keep.contains(path))
        .collect();
    let mut touched = Vec::new();
    let result: crate::Result<()> = async {
        for path in &targets {
            touched
                .extend(remove_entry(state, id, &mut refreshed, path).await?);
        }
        Ok(())
    }
    .await;
    let committed = if touched.is_empty() {
        Ok(())
    } else {
        commit(state, id, &refreshed, &touched).await
    };
    result.and(committed)
}

/// The paths of the content that came with the linked modpack.
async fn pack_content_paths(
    state: &State,
    id: &str,
) -> crate::Result<Vec<String>> {
    let _guard = lock(id).await;
    let refreshed = refresh(state, id).await?;
    Ok(refreshed
        .entries
        .iter()
        .filter(|entry| entry.row.from_modpack)
        .map(|entry| entry.file.path.clone())
        .collect())
}

/// Marks the content at `paths`, and only that, as having come with the
/// linked modpack. Returns the paths whose mark changed.
fn mark_modpack_content(
    entries: &mut [Entry],
    paths: &[String],
) -> Vec<String> {
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let mut touched = Vec::new();
    for entry in entries {
        let from_modpack = wanted.contains(entry.file.path.as_str());
        if entry.row.from_modpack != from_modpack {
            entry.row.from_modpack = from_modpack;
            touched.push(entry.file.path.clone());
        }
    }
    touched
}

/// The icon of the modpack a server is linked to, when the pack host has one:
/// the project icon on Modrinth, the logo on CurseForge. A pack from a file
/// has none.
pub(crate) async fn modpack_icon_url(
    state: &State,
    link: &SshServerModpack,
) -> Option<String> {
    let project_id = link.project_id.as_deref()?;
    match link.source {
        SshModpackSource::Modrinth => {
            CachedEntry::get_project(
                project_id,
                None,
                &state.pool,
                &state.api_semaphore,
            )
            .await
            .ok()??
            .icon_url
        }
        SshModpackSource::Curseforge => {
            let mod_id = curseforge::require_id(project_id).ok()?;
            let project = curseforge_client::shared()
                .ok()?
                .get_mod(mod_id)
                .await
                .ok()?;
            let logo = project.logo?;
            logo.thumbnail_url.or(logo.url)
        }
        SshModpackSource::File => None,
    }
}

pub(crate) fn linked_modpack(
    link: Option<SshServerModpack>,
    index: &PackFormat,
    source: &ModpackSourceRequest,
) -> SshServerModpack {
    link.unwrap_or_else(|| SshServerModpack {
        source: SshModpackSource::File,
        project_id: None,
        version_id: None,
        name: index.name.clone(),
        version_number: Some(index.version_id.clone()),
        file_name: match source {
            ModpackSourceRequest::File { path } => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            _ => None,
        },
    })
}

pub(crate) struct PlatformOutcome {
    pub game_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub server_jar: Option<String>,
    pub installer_jar: Option<String>,
    pub start_script: bool,
    pub loader_unsupported: Option<UnsupportedReason>,
}

/// The Minecraft version and loader a pack asks the server to run.
struct PlatformGoal {
    game_version: String,
    loader: String,
    loader_version: Option<String>,
}

impl PlatformGoal {
    fn of(index: &PackFormat) -> crate::Result<Self> {
        let game_version = index
            .dependencies
            .get(&PackDependency::Minecraft)
            .cloned()
            .ok_or_else(|| {
                input_error(
                    "this modpack does not say which Minecraft version it is for",
                )
            })?;
        let (loader, loader_version) = match loader_of(&index.dependencies) {
            Some((name, version)) => (name.to_owned(), Some(version)),
            None => ("vanilla".to_owned(), None),
        };
        Ok(Self {
            game_version,
            loader,
            loader_version,
        })
    }

    fn is_recorded_for(&self, server: &SshServer) -> bool {
        server.loader.as_deref() == Some(self.loader.as_str())
            && server.game_version.as_deref()
                == Some(self.game_version.as_str())
            && server.loader_version == self.loader_version
    }
}

/// The server jar that putting `index` on `server` writes over, if any.
pub(crate) fn server_jar_replaced(
    server: &SshServer,
    index: &PackFormat,
    install_server: bool,
) -> Option<&'static str> {
    let goal = PlatformGoal::of(index).ok()?;
    if !install_server || goal.is_recorded_for(server) {
        return None;
    }
    match target_for(&goal.loader) {
        Ok(InstallTarget::Jar(platform)) => Some(platform.jar_name()),
        _ => None,
    }
}

pub(crate) async fn apply_platform(
    state: &State,
    id: &str,
    index: &PackFormat,
    install_server: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<PlatformOutcome> {
    let server = load_server(state, id).await?;
    let goal = PlatformGoal::of(index)?;
    let platform_unchanged = goal.is_recorded_for(&server);
    let PlatformGoal {
        game_version,
        loader,
        loader_version,
    } = goal;

    let change = InstallationChange {
        loader: Some(loader.clone()),
        game_version: Some(game_version.clone()),
        loader_version: loader_version.clone(),
    };
    let mut server_jar = None;
    let mut installer_jar = None;
    let mut start_script = false;
    let mut loader_unsupported = None;
    match target_for(&loader) {
        Ok(target) => {
            let needs_install = install_server
                && !(platform_unchanged
                    && ssh_install::start_file_present(id, target).await?);
            if needs_install {
                let installed =
                    ssh_install::install(id, change, progress, cancel).await?;
                start_script = installed.start_script;
                if installed.installer_only {
                    installer_jar = Some(installed.file_name);
                } else {
                    server_jar = Some(installed.file_name);
                }
            } else {
                ssh_install::set_installation(id, change).await?;
            }
        }
        Err(reason) => {
            loader_unsupported = Some(reason);
            ssh_install::set_installation(id, change).await?;
        }
    }
    check_cancelled(cancel)?;
    Ok(PlatformOutcome {
        game_version,
        loader,
        loader_version,
        server_jar,
        installer_jar,
        start_script,
        loader_unsupported,
    })
}

/// The safety backup of the files a fresh install clears.
struct FreshBackup {
    id: String,
    name: String,
}

async fn clear_server(
    state: &State,
    id: &str,
    pack_name: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Option<FreshBackup>> {
    let folder = ssh_backups::server_folder(state, id);
    let can_scan = can_run_commands(load_server(state, id).await?.capabilities);
    let backup = parking_lot::Mutex::new(None);
    with_client(id, Retry::Never, |client| {
        let (folder, backup) = (&folder, &backup);
        let progress = progress.clone();
        async move {
            fresh::wipe(
                &client,
                |_| async {
                    let target = BackupTarget {
                        pool: &state.pool,
                        folder,
                        server_id: id,
                    };
                    let created = ssh_backups::create_on(
                        &client,
                        target,
                        format!("Before installing {pack_name}"),
                        false,
                        progress.clone(),
                        cancel,
                    )
                    .await?;
                    if !created.skipped.is_empty() {
                        ssh_backups::discard(target, &created.backup.id).await;
                        return Err(input_error(
                            "some files could not be read for the safety backup, so nothing was deleted",
                        ));
                    }
                    let running = if can_scan {
                        process::targets(&client)
                            .await
                            .map(|targets| targets.is_running())
                    } else {
                        Ok(false)
                    };
                    if let Err(error) = running.and_then(fresh::refuse_when_running)
                    {
                        ssh_backups::discard(target, &created.backup.id).await;
                        return Err(error);
                    }
                    *backup.lock() = Some(FreshBackup {
                        id: created.backup.id,
                        name: created.backup.name,
                    });
                    Ok(())
                },
                progress.clone(),
                cancel,
            )
            .await
        }
    })
    .await?;
    with_client(id, Retry::Never, |client| async move {
        if client.file_status(MANIFEST_PATH).await?.is_some() {
            ops::delete_file(&client, MANIFEST_PATH).await?;
        }
        Ok(())
    })
    .await?;

    let _guard = lock(id).await;
    let refreshed = refresh(state, id).await?;
    commit_or_warn(state, id, &refreshed, &[]).await;
    Ok(backup.into_inner())
}

/// Puts the files of the server back from the safety backup of a fresh
/// install that failed, and brings the records of the server back to match.
/// Returns whether the files were restored.
async fn restore_cleared_server(
    state: &Arc<State>,
    id: &str,
    before: &ssh_servers::SshServer,
    saved_rows: &[ssh_content::ContentRow],
    backup: &FreshBackup,
) -> bool {
    let folder = ssh_backups::server_folder(state, id);
    let touched = BTreeSet::new();
    let never = CancellationToken::new();
    let plan = SafetyPlan {
        server_id: id,
        pool: &state.pool,
        folder: &folder,
        name: backup.name.clone(),
        touched: &touched,
        progress: Arc::new(|_: &TransferProgress| {}),
        cancel: &never,
    };
    let safety = SafetyBackup {
        id: backup.id.clone(),
        name: backup.name.clone(),
        saved_rows: saved_rows.to_vec(),
    };
    let restored = with_client(id, Retry::Never, |client| {
        let (plan, safety) = (&plan, &safety);
        async move { Ok(restore_safety_backup(&client, plan, safety).await) }
    })
    .await
    .unwrap_or(false);
    if !restored {
        return false;
    }
    if let Err(error) = ssh_servers::set_installation(
        id,
        before.loader.as_deref(),
        before.game_version.as_deref(),
        before.loader_version.as_deref(),
        &state.pool,
    )
    .await
    {
        tracing::warn!(
            "could not bring the installation of {id} back: {error}"
        );
    }
    if let Err(error) =
        ssh_servers::set_modpack(id, before.modpack.as_ref(), &state.pool).await
    {
        tracing::warn!(
            "could not bring the modpack link of {id} back: {error}"
        );
    }
    let _guard = lock(id).await;
    match refresh(state, id).await {
        Ok(refreshed) => commit_or_warn(state, id, &refreshed, &[]).await,
        Err(error) => {
            tracing::warn!("could not read the content of {id} again: {error}");
        }
    }
    true
}

/// Turns the failure of a fresh install after the server was cleared into an
/// error that names the safety backup, once the backup has been put back.
/// A cancel stays a cancel.
async fn roll_back(
    state: &Arc<State>,
    id: &str,
    before: &ssh_servers::SshServer,
    saved_rows: &[ssh_content::ContentRow],
    backup: Option<FreshBackup>,
    error: crate::Error,
) -> crate::Error {
    let Some(backup) = backup else {
        return error;
    };
    let restored =
        restore_cleared_server(state, id, before, saved_rows, &backup).await;
    if matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::SshCancelled)
    ) {
        return error;
    }
    ErrorKind::ModpackHistoryApplyFailed {
        reason: error.to_string(),
        backup: Some(backup.name),
        restored,
    }
    .into()
}

/// Sets the server up from a modpack, from scratch. The pack is fetched
/// first, and the server must not be running. Then a safety backup is made
/// and everything but the settings, the lists of operators, whitelist and
/// bans, and Monolith's own state is removed; if the backup fails, nothing is
/// deleted. The server jar (or the installer) is put on the server, the
/// pack's content and files follow, and the server is linked to the pack. If
/// that fails or is cancelled, the safety backup is put back.
#[tracing::instrument(skip(progress, cancel))]
pub async fn install_modpack(
    id: &str,
    request: ModpackInstallRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ModpackInstallReport> {
    install_modpack_as(id, request, InstallMode::Fresh, progress, cancel).await
}

/// Puts a new version of the linked modpack on the server without clearing
/// it: only the content that came with the pack is replaced.
#[tracing::instrument(skip(progress, cancel))]
pub async fn update_modpack(
    id: &str,
    request: ModpackInstallRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ModpackInstallReport> {
    install_modpack_as(id, request, InstallMode::UpdatePack, progress, cancel)
        .await
}

pub(crate) async fn install_modpack_as(
    id: &str,
    request: ModpackInstallRequest,
    mode: InstallMode,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ModpackInstallReport> {
    let state = State::get().await?;
    let _installing = match mode {
        InstallMode::Fresh => Some(begin_install(id)?),
        InstallMode::UpdatePack => None,
    };

    let prepared =
        prepare(&state, &request.source, progress.clone(), cancel).await?;
    let index = read_pack(&prepared.path).await?;
    let link = linked_modpack(prepared.link.clone(), &index, &request.source);
    let run = PackInstall {
        state: &state,
        id,
        install_server: request.install_server,
        prepared,
        index: &index,
        link,
        mode,
        progress: progress.clone(),
        cancel,
    };

    match mode {
        InstallMode::Fresh => {
            ensure_stopped(&state, id).await?;
            let before = load_server(&state, id).await?;
            let saved_rows = ssh_content::list(id, &state.pool).await?;
            let backup = clear_server(
                &state,
                id,
                &run.link.name,
                progress.clone(),
                cancel,
            )
            .await?;
            match put_pack_on_server(run).await {
                Ok(report) => Ok(ModpackInstallReport {
                    backup: backup.map(|backup| backup.name),
                    ..report
                }),
                Err(error) => Err(roll_back(
                    &state,
                    id,
                    &before,
                    &saved_rows,
                    backup,
                    error,
                )
                .await),
            }
        }
        InstallMode::UpdatePack => put_pack_on_server(run).await,
    }
}

struct PackInstall<'a> {
    state: &'a Arc<State>,
    id: &'a str,
    install_server: bool,
    prepared: Prepared,
    index: &'a PackFormat,
    link: SshServerModpack,
    mode: InstallMode,
    progress: ProgressCallback,
    cancel: &'a CancellationToken,
}

/// Puts the loader, the content and the files of the pack on the server and
/// links the server to the pack.
async fn put_pack_on_server(
    run: PackInstall<'_>,
) -> crate::Result<ModpackInstallReport> {
    let PackInstall {
        state,
        id,
        install_server,
        prepared,
        index,
        link,
        mode,
        progress,
        cancel,
    } = run;
    let platform = apply_platform(
        state,
        id,
        index,
        install_server,
        progress.clone(),
        cancel,
    )
    .await?;
    let PlatformOutcome {
        game_version,
        loader,
        loader_version,
        server_jar,
        installer_jar,
        start_script,
        loader_unsupported,
    } = platform;

    let (imported, backup) = match mode {
        InstallMode::Fresh => {
            let imported = import_pack_from(
                id,
                prepared.path.clone(),
                prepared.curseforge,
                progress.clone(),
                cancel,
            )
            .await?;
            if let Err(error) = ssh_properties::ensure_rcon_password(id).await {
                tracing::warn!(
                    "could not set an RCON password on {id}: {error}"
                );
            }
            (imported, None)
        }
        InstallMode::UpdatePack => {
            let work = async {
                let imported = import_pack_from(
                    id,
                    prepared.path.clone(),
                    prepared.curseforge,
                    progress.clone(),
                    cancel,
                )
                .await?;
                remove_pack_content(state, id, &imported.content_paths).await?;
                Ok::<_, crate::Error>(imported)
            };
            let replaced = pack_content_paths(state, id).await?;
            let level_name = level_name(id).await?;
            let touched =
                touched_by_pack(&prepared.path, &level_name, &replaced).await?;
            with_safety_backup(
                SafeChange {
                    state,
                    server_id: id,
                    backup_name: format!("Before modpack {}", index.name),
                    progress: progress.clone(),
                    cancel,
                    touched,
                },
                work,
            )
            .await?
        }
    };

    ssh_servers::set_modpack(id, Some(&link), &state.pool).await?;
    progress(&TransferProgress::in_phase(
        ProgressPhase::RecordingContent,
        0,
        0,
    ));
    {
        let _guard = lock(id).await;
        let mut refreshed = refresh(state, id).await?;
        let touched = mark_modpack_content(
            &mut refreshed.entries,
            &imported.content_paths,
        );
        commit(state, id, &refreshed, &touched).await?;
    }
    let capture = match mode {
        InstallMode::Fresh => Capture::Fresh,
        InstallMode::UpdatePack => Capture::Continue,
    };
    let on_pack_files = progress.clone();
    pack_history::capture_server(
        id,
        &link,
        &prepared.path,
        prepared.identities,
        capture,
        CaptureDetails {
            progress: Some(Arc::new(move |done, total| {
                on_pack_files(&TransferProgress::in_phase(
                    ProgressPhase::RecordingPackFiles,
                    done,
                    total,
                ));
            })),
            written: imported.written,
        },
    )
    .await;

    Ok(ModpackInstallReport {
        name: link.name,
        game_version,
        loader,
        loader_version,
        content: imported.content,
        files: imported.files,
        server_jar,
        installer_jar,
        start_script,
        backup,
        loader_unsupported,
        manual_downloads: prepared.manual,
    })
}

/// Disconnects the server from its modpack. Nothing on the server changes:
/// the content stays and is from now on treated as the user's own.
#[tracing::instrument]
pub async fn unlink_modpack(id: &str) -> crate::Result<()> {
    let state = State::get().await?;
    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    if !ssh_servers::set_modpack(id, None, &state.pool).await? {
        return Err(crate::api::ssh_servers::not_found(id));
    }
    let touched = mark_modpack_content(&mut refreshed.entries, &[]);
    commit(&state, id, &refreshed, &touched).await?;
    pack_history::finish_owner(
        &OwnerRef {
            kind: OwnerKind::SshServer,
            id: id.to_owned(),
        },
        Closing::WithFinalReconcile,
    )
    .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_the_frontend_sends_is_understood() {
        let request: ModpackInstallRequest = serde_json::from_str(
            r#"{"source":{"type":"modrinth","project_id":"AANobbMI","version_id":"abc"},"install_server":false}"#,
        )
        .unwrap();
        assert!(matches!(
            request.source,
            ModpackSourceRequest::Modrinth { ref project_id, .. } if project_id == "AANobbMI"
        ));
        assert!(!request.install_server);

        let request: ModpackInstallRequest = serde_json::from_str(
            r#"{"source":{"type":"file","path":"C:/packs/a.mrpack"}}"#,
        )
        .unwrap();
        assert!(matches!(request.source, ModpackSourceRequest::File { .. }));
        assert!(request.install_server);
    }

    #[test]
    fn fetching_the_files_of_a_pack_is_counted_in_files() {
        let progress =
            TransferProgress::counting_files(321, 498, Some("a".to_owned()));
        let sent = serde_json::to_value(&progress).unwrap();
        assert_eq!(sent["unit"], "files");
        assert_eq!(sent["files_done"], 321);
        assert_eq!(sent["files_total"], 498);
        assert_eq!(sent["bytes_done"], 321);
        assert_eq!(sent["bytes_total"], 498);

        let empty = TransferProgress::counting_files(0, 0, None);
        assert_eq!(empty.bytes_total, 1);

        let transfer =
            serde_json::to_value(TransferProgress::default()).unwrap();
        assert_eq!(transfer["unit"], "bytes");
    }

    #[test]
    fn a_phase_without_a_count_is_reported_by_its_name() {
        let sent = serde_json::to_value(TransferProgress::in_phase(
            ProgressPhase::RecordingPackFiles,
            0,
            0,
        ))
        .unwrap();
        assert_eq!(sent["phase"], "recording_pack_files");
        assert_eq!(sent["unit"], "files");
        assert_eq!(sent["files_total"], 0);
        assert_eq!(sent["bytes_total"], 1);
        assert!(
            serde_json::to_value(TransferProgress::default()).unwrap()["phase"]
                .is_null()
        );
    }

    #[test]
    fn a_curseforge_modpack_is_understood() {
        let request: ModpackInstallRequest = serde_json::from_str(
            r#"{"source":{"type":"curseforge","project_id":"cf:1","version_id":"cf:2"}}"#,
        )
        .unwrap();
        assert!(matches!(
            request.source,
            ModpackSourceRequest::Curseforge { ref version_id, .. } if version_id == "cf:2"
        ));
        assert!(request.install_server);
    }
}
