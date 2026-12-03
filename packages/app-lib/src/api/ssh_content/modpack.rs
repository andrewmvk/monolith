//! Setting a server up from a modpack: the Minecraft version and loader come
//! from the pack, the server jar is installed for them, and the content goes
//! onto the server the way an imported pack does, with the side each item has
//! in the pack. The server stays linked to the pack so that its content can
//! be told apart from what the user adds, and the pack can be reinstalled,
//! changed to another version or unlinked.
use super::change::remove_entry;
use super::install::{download_progress, primary_file};
use super::modpack_update::{SafeChange, touched_by_pack, with_safety_backup};
use super::refresh::{commit, level_name, load_server, lock, refresh};
use super::share::import_pack_from;
use super::{ProgressCallback, TransferProgress};
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::pack_history::{
    self, Capture, Closing, LinkedPack, OpenedPack,
};
use crate::api::ssh_install::{self, InstallationChange, UnsupportedReason};
use crate::curseforge::modpack::{self as curseforge_pack, ManualDownload};
use crate::curseforge::{self, ProjectKind, client as curseforge_client};
use crate::error::input_error;
use crate::modpack_history::model::{OwnerKind, OwnerRef, PackSourceKind};
use crate::modpack_history::snapshot::PackFileIdentity;
use crate::ssh::content::pack::loader_of;
use crate::ssh::content::pack_io::read_index;
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::reconcile::Entry;
use crate::ssh::install::source::platform_for;
use crate::ssh::sftp::check_cancelled;
use crate::state::ssh_servers;
use crate::state::ssh_servers::{
    SshModpackSource, SshServer, SshServerModpack,
};
use crate::state::{CachedEntry, State};
use crate::util::fetch;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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

/// What happens to the content the server has before the pack is put on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceContent {
    /// Everything stays; the pack is added on top.
    #[default]
    Keep,
    /// The content that came with the linked modpack is removed, and what
    /// the user added stays.
    Modpack,
    /// All mods, plugins, data packs, resource packs and shaders are
    /// removed. Worlds and configuration are not touched.
    All,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModpackInstallRequest {
    pub source: ModpackSourceRequest,
    #[serde(default)]
    pub replace: ReplaceContent,
    /// Also put the server jar of the pack's loader on the server, when that
    /// can be done without running anything on it. A server that already
    /// runs the pack's loader and versions keeps its jar.
    #[serde(default = "default_true")]
    pub install_server: bool,
}

fn default_true() -> bool {
    true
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
            progress(&TransferProgress {
                bytes_done: update.files_done,
                bytes_total: update.files_total.max(1),
                files_done: update.files_done,
                files_total: update.files_total,
                current_file: update.current,
            });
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

/// Removes content before a pack is put on the server.
async fn remove_existing(
    state: &State,
    id: &str,
    replace: ReplaceContent,
    keep: &[String],
) -> crate::Result<()> {
    if replace == ReplaceContent::Keep {
        return Ok(());
    }
    let _guard = lock(id).await;
    let mut refreshed = refresh(state, id).await?;
    let targets: Vec<String> = refreshed
        .entries
        .iter()
        .filter(|entry| {
            replace == ReplaceContent::All || entry.row.from_modpack
        })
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

/// The paths of the content that `replace` removes, as they are before the
/// pack is put on the server.
async fn replaced_paths(
    state: &State,
    id: &str,
    replace: ReplaceContent,
) -> crate::Result<Vec<String>> {
    if replace == ReplaceContent::Keep {
        return Ok(Vec::new());
    }
    let _guard = lock(id).await;
    let refreshed = refresh(state, id).await?;
    Ok(refreshed
        .entries
        .iter()
        .filter(|entry| {
            replace == ReplaceContent::All || entry.row.from_modpack
        })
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
    platform_for(&goal.loader)
        .ok()
        .map(|platform| platform.jar_name())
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
    let mut loader_unsupported = None;
    match platform_for(&loader) {
        Ok(_) if install_server && !platform_unchanged => {
            let installed =
                ssh_install::install(id, change, progress, cancel).await?;
            server_jar = Some(installed.file_name);
        }
        Ok(_) => {
            ssh_install::set_installation(id, change).await?;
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
        loader_unsupported,
    })
}

/// Sets the server up from a modpack. The pack is fetched first and the server
/// jar is downloaded and checked before anything on the server is replaced.
/// Then the content that is to be replaced is removed, the pack's content and
/// files are put on the server, and the server is linked to the pack.
#[tracing::instrument(skip(progress, cancel))]
pub async fn install_modpack(
    id: &str,
    request: ModpackInstallRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ModpackInstallReport> {
    install_modpack_as(id, request, Capture::Fresh, progress, cancel).await
}

pub(crate) async fn install_modpack_as(
    id: &str,
    request: ModpackInstallRequest,
    capture: Capture,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ModpackInstallReport> {
    let state = State::get().await?;

    let prepared =
        prepare(&state, &request.source, progress.clone(), cancel).await?;
    let index = read_pack(&prepared.path).await?;
    let platform = apply_platform(
        &state,
        id,
        &index,
        request.install_server,
        progress.clone(),
        cancel,
    )
    .await?;
    let PlatformOutcome {
        game_version,
        loader,
        loader_version,
        server_jar,
        loader_unsupported,
    } = platform;

    let replaced = replaced_paths(&state, id, request.replace).await?;
    let work = async {
        let imported = import_pack_from(
            id,
            prepared.path.clone(),
            prepared.curseforge,
            progress.clone(),
            cancel,
        )
        .await?;
        remove_existing(&state, id, request.replace, &imported.content_paths)
            .await?;
        Ok::<_, crate::Error>(imported)
    };
    let imported = if request.replace == ReplaceContent::Keep {
        work.await?
    } else {
        let level_name = level_name(id).await?;
        let touched =
            touched_by_pack(&prepared.path, &level_name, &replaced).await?;
        with_safety_backup(
            SafeChange {
                state: &state,
                server_id: id,
                backup_name: format!("Before modpack {}", index.name),
                progress: progress.clone(),
                cancel,
                touched,
            },
            work,
        )
        .await?
    };

    let link = linked_modpack(prepared.link.clone(), &index, &request.source);
    ssh_servers::set_modpack(id, Some(&link), &state.pool).await?;
    {
        let _guard = lock(id).await;
        let mut refreshed = refresh(&state, id).await?;
        let touched = mark_modpack_content(
            &mut refreshed.entries,
            &imported.content_paths,
        );
        commit(&state, id, &refreshed, &touched).await?;
    }
    pack_history::capture_server(
        id,
        &link,
        &prepared.path,
        prepared.identities,
        capture,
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
