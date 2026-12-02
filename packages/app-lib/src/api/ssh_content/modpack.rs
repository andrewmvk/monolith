//! Setting a server up from a modpack: the Minecraft version and loader come
//! from the pack, the server jar is installed for them, and the content goes
//! onto the server the way an imported pack does, with the side each item has
//! in the pack. The server stays linked to the pack so that its content can
//! be told apart from what the user adds, and the pack can be reinstalled,
//! changed to another version or unlinked.
use super::change::remove_entry;
use super::install::{download_progress, primary_file};
use super::refresh::{commit, load_server, lock, refresh};
use super::share::{ImportRequest, import_pack_from};
use super::{ProgressCallback, TransferProgress};
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::ssh_install::{self, InstallationChange, UnsupportedReason};
use crate::curseforge::modpack::{self as curseforge_pack, ManualDownload};
use crate::curseforge::{self, ProjectKind, client as curseforge_client};
use crate::error::input_error;
use crate::ssh::content::pack::loader_of;
use crate::ssh::content::pack_io::read_index;
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::install::source::platform_for;
use crate::ssh::sftp::check_cancelled;
use crate::state::ssh_servers::{SshModpackSource, SshServerModpack};
use crate::state::{CachedEntry, State};
use crate::state::{ssh_content, ssh_servers};
use crate::util::fetch;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Where the modpack comes from.
#[derive(Debug, Clone, Deserialize)]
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
    pub version_number: Option<String>,
    pub game_version: String,
    /// `vanilla` when the pack names no loader.
    pub loader: String,
    pub loader_version: Option<String>,
    /// Pieces of content put on the server.
    pub content: usize,
    /// Other files put on the server, such as configuration.
    pub files: usize,
    pub skipped: usize,
    /// Pieces of content removed first.
    pub removed: usize,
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

struct Prepared {
    path: PathBuf,
    /// The link to the pack when it was chosen on a site. A file on this
    /// computer is linked by what its index says.
    link: Option<SshServerModpack>,
    /// Whether the pack is a CurseForge one, which `path` is the converted
    /// form of.
    curseforge: bool,
    manual: Vec<ManualDownload>,
    /// Keeps the downloaded and converted files until the install is done.
    _keep_alive: Vec<Box<dyn Send + Sync>>,
}

async fn prepare(
    state: &Arc<State>,
    source: &ModpackSourceRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Prepared> {
    let (project_id, version_id) = match source {
        ModpackSourceRequest::File { path } => {
            if curseforge_pack::is_curseforge_pack(path).await {
                return prepare_curseforge_file(
                    state, path, None, None, progress, cancel,
                )
                .await;
            }
            return Ok(Prepared {
                path: path.clone(),
                link: None,
                curseforge: false,
                manual: Vec::new(),
                _keep_alive: Vec::new(),
            });
        }
        ModpackSourceRequest::Curseforge {
            project_id,
            version_id,
        } => {
            return prepare_curseforge(
                state, project_id, version_id, progress, cancel,
            )
            .await;
        }
        ModpackSourceRequest::Modrinth {
            project_id,
            version_id,
        } => (project_id, version_id),
    };

    let version = CachedEntry::get_version(
        version_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .ok_or_else(|| input_error("this modpack version was not found"))?;
    if &version.project_id != project_id {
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
            project_id: Some(project_id.clone()),
            version_id: Some(version_id.clone()),
            name: project.title,
            version_number: Some(version.version_number),
            file_name: None,
        }),
        curseforge: false,
        manual: Vec::new(),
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
    let prepared =
        curseforge_pack::prepare(state, path, report, cancel, None).await?;
    let link = linked.map(|(project_id, version_id)| SshServerModpack {
        source: SshModpackSource::Curseforge,
        project_id: Some(project_id),
        version_id: Some(version_id),
        name: prepared.manifest.name.clone(),
        version_number: Some(prepared.manifest.version.clone())
            .filter(|version| !version.is_empty()),
        file_name: None,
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

async fn read_pack(path: &std::path::Path) -> crate::Result<PackFormat> {
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf())).await?;
    read_index(&mut reader).await
}

/// Removes content before a pack is put on the server, and says how many
/// pieces went.
async fn remove_existing(
    state: &State,
    id: &str,
    replace: ReplaceContent,
) -> crate::Result<usize> {
    let wanted: Option<HashSet<String>> = match replace {
        ReplaceContent::Keep => return Ok(0),
        ReplaceContent::Modpack => Some(
            ssh_content::modpack_paths(id, &state.pool)
                .await?
                .into_iter()
                .collect(),
        ),
        ReplaceContent::All => None,
    };
    let _guard = lock(id).await;
    let mut refreshed = refresh(state, id).await?;
    let targets: Vec<String> = refreshed
        .entries
        .iter()
        .map(|entry| entry.file.path.clone())
        .filter(|path| {
            wanted.as_ref().is_none_or(|wanted| wanted.contains(path))
        })
        .collect();
    let mut removed = 0;
    let result: crate::Result<()> = async {
        for path in &targets {
            remove_entry(state, id, &mut refreshed, path).await?;
            removed += 1;
        }
        Ok(())
    }
    .await;
    if removed > 0 {
        commit(state, id, &refreshed).await;
    }
    result.map(|()| removed)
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
    let state = State::get().await?;
    let server = load_server(&state, id).await?;

    let prepared =
        prepare(&state, &request.source, progress.clone(), cancel).await?;
    let index = read_pack(&prepared.path).await?;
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

    let change = InstallationChange {
        loader: Some(loader.clone()),
        game_version: Some(game_version.clone()),
        loader_version: loader_version.clone(),
    };
    let mut server_jar = None;
    let mut loader_unsupported = None;
    let platform_unchanged = server.loader.as_deref() == Some(loader.as_str())
        && server.game_version.as_deref() == Some(game_version.as_str())
        && server.loader_version == loader_version;
    match platform_for(&loader) {
        Ok(_) if request.install_server && !platform_unchanged => {
            let installed =
                ssh_install::install(id, change, progress.clone(), cancel)
                    .await?;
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

    let removed = remove_existing(&state, id, request.replace).await?;
    let imported = import_pack_from(
        id,
        ImportRequest {
            path: prepared.path.clone(),
            include_files: true,
        },
        prepared.curseforge,
        progress,
        cancel,
    )
    .await?;

    let link = prepared.link.unwrap_or_else(|| SshServerModpack {
        source: SshModpackSource::File,
        project_id: None,
        version_id: None,
        name: index.name.clone(),
        version_number: Some(index.version_id.clone()),
        file_name: match &request.source {
            ModpackSourceRequest::File { path } => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            _ => None,
        },
    });
    ssh_servers::set_modpack(id, Some(&link), &state.pool).await?;
    ssh_content::set_modpack_paths(id, &imported.content_paths, &state.pool)
        .await?;
    if let Err(error) = super::platform::sync_platform(&state, id).await {
        tracing::warn!("could not refresh the content of {id}: {error}");
    }

    Ok(ModpackInstallReport {
        name: link.name,
        version_number: link.version_number,
        game_version,
        loader,
        loader_version,
        content: imported.content,
        files: imported.files,
        skipped: imported.skipped,
        removed,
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
    if !ssh_servers::set_modpack(id, None, &state.pool).await? {
        return Err(crate::api::ssh_servers::not_found(id));
    }
    ssh_content::set_modpack_paths(id, &[], &state.pool).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_the_frontend_sends_is_understood() {
        let request: ModpackInstallRequest = serde_json::from_str(
            r#"{"source":{"type":"modrinth","project_id":"AANobbMI","version_id":"abc"},"replace":"all","install_server":false}"#,
        )
        .unwrap();
        assert!(matches!(
            request.source,
            ModpackSourceRequest::Modrinth { ref project_id, .. } if project_id == "AANobbMI"
        ));
        assert_eq!(request.replace, ReplaceContent::All);
        assert!(!request.install_server);

        let request: ModpackInstallRequest = serde_json::from_str(
            r#"{"source":{"type":"file","path":"C:/packs/a.mrpack"}}"#,
        )
        .unwrap();
        assert!(matches!(request.source, ModpackSourceRequest::File { .. }));
        assert_eq!(request.replace, ReplaceContent::Keep);
        assert!(request.install_server);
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
    }

    #[test]
    fn only_the_listed_replace_modes_exist() {
        for mode in ["keep", "modpack", "all"] {
            assert!(
                serde_json::from_str::<ReplaceContent>(&format!("\"{mode}\""))
                    .is_ok()
            );
        }
        assert!(
            serde_json::from_str::<ReplaceContent>("\"everything\"").is_err()
        );
    }
}
