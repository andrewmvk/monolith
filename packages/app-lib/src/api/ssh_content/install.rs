//! Adding content to a server: from Modrinth, with the dependencies it
//! needs, and from files on this computer. Updating content replaces its
//! file and keeps the flags the user set.
use super::refresh::{
    Refreshed, commit, load_server, lock, put_entry, refresh,
};
use super::{ContentKind, ProgressCallback, ResolveContentPlan};
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::curseforge;
use crate::error::input_error;
use crate::ssh::content::model::{
    EntryState, SOURCE_CURSEFORGE, SOURCE_MODRINTH, derive_side,
};
use crate::ssh::content::ops;
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::reconcile::{Entry, new_row};
use crate::ssh::content::scan::ScannedFile;
use crate::ssh::manager::Retry;
use crate::ssh::remote_path::validate_entry_name;
use crate::ssh::sftp::{check_cancelled, local_error};
use crate::state::instances::commands::{
    CachedEntryContentProvider, release_channel_to_resolver, resolver_error,
};
use crate::state::ssh_content;
use crate::state::ssh_servers::SshServer;
use crate::state::{
    CacheBehaviour, CachedEntry, DependencyType, ReleaseChannel, State,
    Version, VersionFile,
};
use crate::util::fetch::{self, DownloadMeta, DownloadReason};
use modrinth_content_management::{
    ContentType, Error as ResolveError, ResolutionPreferences,
    ResolveContentRequest,
};
use serde::Deserialize;
use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// A request to work out which versions to install for a project: the one
/// asked for, or the newest that fits the server, and what it depends on.
#[derive(Debug, Deserialize)]
pub struct ResolveRequest {
    pub project_id: String,
    pub version_id: Option<String>,
    pub content_type: ContentType,
    #[serde(default)]
    pub selected: ResolutionPreferences,
    #[serde(default)]
    pub existing_project_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct InstallItem {
    pub project_id: String,
    pub version_id: String,
    /// Install even when a file that declares the same mod id is already on
    /// the server from another project.
    #[serde(default)]
    pub allow_duplicate: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateItem {
    /// The path of the content to update.
    pub path: String,
    pub version_id: String,
}

/// What versions must match for content of `content_type` to work on the
/// server.
pub(super) fn target_preferences(
    server: &SshServer,
    content_type: ContentType,
) -> crate::Result<ResolutionPreferences> {
    let game_version = server.game_version.clone().ok_or_else(|| {
        input_error("the Minecraft version of this server is not set")
    })?;
    let loaders = match content_type {
        ContentType::Mod | ContentType::Plugin => {
            vec![server.loader.clone().ok_or_else(|| {
                input_error("the loader of this server is not set")
            })?]
        }
        ContentType::DataPack => vec!["datapack".to_owned()],
        ContentType::ResourcePack | ContentType::Shader => Vec::new(),
        _ => {
            return Err(input_error(
                "this type of content cannot be installed on a server",
            ));
        }
    };
    Ok(ResolutionPreferences {
        game_versions: vec![game_version],
        loaders,
    })
}

async fn resolve_plan(
    state: &State,
    server: &SshServer,
    request: ResolveRequest,
) -> crate::Result<ResolveContentPlan> {
    if curseforge::is_curseforge_id(&request.project_id) {
        return super::curseforge::resolve(server, request).await;
    }
    let content_type = request.content_type;
    let target = target_preferences(server, content_type)?;
    let provider = CachedEntryContentProvider {
        state,
        cache_behaviour: Some(CacheBehaviour::MustRevalidate),
    };
    let resolved = modrinth_content_management::resolve_content(
        provider,
        ResolveContentRequest {
            project_id: request.project_id,
            version_id: request.version_id,
            content_type,
            selected: request.selected,
            target,
            existing_project_ids: request.existing_project_ids,
            update_channel: Some(release_channel_to_resolver(
                ReleaseChannel::Release,
            )),
        },
    )
    .await;
    match resolved {
        Ok(plan) => Ok(plan),
        Err(ResolveError::NoCompatibleVersion(project_id)) => Err(
            no_compatible_version(state, server, content_type, &project_id)
                .await,
        ),
        Err(error) => Err(resolver_error(error)),
    }
}

/// Says which project has no version that works on the server, by name, for
/// the loader and Minecraft version the server runs.
async fn no_compatible_version(
    state: &State,
    server: &SshServer,
    content_type: ContentType,
    project_id: &str,
) -> crate::Error {
    let name = match CachedEntry::get_project(
        project_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(Some(project)) => project.title,
        _ => project_id.to_owned(),
    };
    no_version_error(
        &name,
        server,
        matches!(content_type, ContentType::Mod | ContentType::Plugin),
    )
}

/// Says that the project `name` has no version for the platform of the
/// server. The loader only counts for content that a loader reads.
pub(super) fn no_version_error(
    name: &str,
    server: &SshServer,
    uses_loader: bool,
) -> crate::Error {
    let platform = [
        uses_loader.then(|| server.loader.clone()).flatten(),
        server.game_version.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    input_error(format!("{name} has no version for {platform}"))
}

/// Works out which versions to install for a project, for the server's
/// loader and Minecraft version, together with the content it needs.
#[tracing::instrument]
pub async fn resolve(
    id: &str,
    request: ResolveRequest,
) -> crate::Result<ResolveContentPlan> {
    let state = State::get().await?;
    let server = load_server(&state, id).await?;
    resolve_plan(&state, &server, request).await
}

type DownloadFuture<'a> =
    Pin<Box<dyn Future<Output = crate::Result<()>> + Send + 'a>>;

/// A download callback that passes the bytes done on to `on_bytes` and ends
/// the download once `cancel` is set.
pub(super) fn download_progress<'a>(
    cancel: &'a CancellationToken,
    on_bytes: impl Fn(u64) + Send + 'a,
) -> impl FnMut(u64, u64) -> DownloadFuture<'a> + Send + 'a {
    move |done, _total| {
        let result = check_cancelled(cancel).map(|()| on_bytes(done));
        Box::pin(std::future::ready(result)) as DownloadFuture<'a>
    }
}

/// What the content cache is told about a download made for `server`.
pub(super) fn download_meta(server: &SshServer) -> DownloadMeta {
    DownloadMeta {
        reason: DownloadReason::Standalone,
        game_version: server.game_version.clone().unwrap_or_default(),
        loader: server.loader.clone().unwrap_or_default(),
        dependent_on: None,
    }
}

/// The file of a Modrinth version that holds the content: the primary one.
pub(super) fn primary_file(version: &Version) -> crate::Result<VersionFile> {
    version
        .files
        .iter()
        .find(|file| file.primary)
        .or_else(|| version.files.first())
        .cloned()
        .ok_or_else(|| input_error("this version has no files"))
}

struct Job {
    version_id: String,
    /// The content this version replaces, which is removed afterwards.
    replace: Option<String>,
    allow_duplicate: bool,
}

enum Origin {
    Modrinth { version: Version, file: VersionFile },
    CurseForge(super::curseforge::Item),
}

struct Prepared {
    job: Job,
    origin: Origin,
    kind: ContentKind,
    project_id: String,
    version_id: String,
    file_name: String,
    size: u64,
    /// The projects this version says it needs.
    requires: Vec<String>,
    /// The projects of the same batch that need this one, which makes it a
    /// dependency when the batch installs it.
    required_by: Vec<String>,
}

pub(super) fn curseforge_requires(
    file: &curseforge::model::File,
) -> Vec<String> {
    file.dependencies
        .iter()
        .filter(|dependency| {
            dependency.relation_type == curseforge::model::RELATION_REQUIRED
        })
        .map(|dependency| curseforge::prefixed_id(dependency.mod_id))
        .collect()
}

pub(super) fn modrinth_requires(version: &Version) -> Vec<String> {
    version
        .dependencies
        .iter()
        .filter(|dependency| {
            matches!(dependency.dependency_type, DependencyType::Required)
        })
        .filter_map(|dependency| dependency.project_id.clone())
        .collect()
}

/// For each item of a batch, the other projects of the batch that need it.
fn required_within(items: &[(String, Vec<String>)]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|(project, _)| {
            items
                .iter()
                .filter(|(other, requires)| {
                    other != project && requires.contains(project)
                })
                .map(|(other, _)| other.clone())
                .collect()
        })
        .collect()
}

fn source_label(source: &str) -> &'static str {
    if source == SOURCE_CURSEFORGE {
        "CurseForge"
    } else {
        "Modrinth"
    }
}

/// The file on the server that declares the same mod id as a file about to
/// be put there from another project, if there is one.
fn duplicate_of<'a>(
    entries: &'a [Entry],
    mod_id: &str,
    project_id: &str,
    ignored: &[&str],
) -> Option<&'a Entry> {
    entries.iter().find(|entry| {
        entry.row.declared_id() == Some(mod_id)
            && entry.row.project_id.as_deref() != Some(project_id)
            && !ignored.contains(&entry.file.path.as_str())
    })
}

async fn prepare(state: &State, job: Job) -> crate::Result<Prepared> {
    if curseforge::is_curseforge_id(&job.version_id) {
        let item = super::curseforge::prepare(&job.version_id).await?;
        return Ok(Prepared {
            kind: item.kind,
            project_id: curseforge::prefixed_id(item.file.mod_id),
            version_id: curseforge::prefixed_id(item.file.id),
            file_name: item.file.file_name.clone(),
            size: item.file.file_length,
            requires: curseforge_requires(&item.file),
            required_by: Vec::new(),
            origin: Origin::CurseForge(item),
            job,
        });
    }
    let version = CachedEntry::get_version(
        &job.version_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .ok_or_else(|| {
        input_error(format!("version {} was not found", job.version_id))
    })?;
    let project = CachedEntry::get_project(
        &version.project_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .ok_or_else(|| {
        input_error(format!("project {} was not found", version.project_id))
    })?;
    let kind =
        ContentKind::from_name(&project.project_type).ok_or_else(|| {
            input_error(format!(
                "a {} cannot be installed on a server",
                project.project_type
            ))
        })?;
    let file = primary_file(&version)?;
    validate_entry_name(&file.filename)?;
    Ok(Prepared {
        kind,
        project_id: version.project_id.clone(),
        version_id: version.id.clone(),
        file_name: file.filename.clone(),
        size: u64::from(file.size),
        requires: modrinth_requires(&version),
        required_by: Vec::new(),
        origin: Origin::Modrinth { version, file },
        job,
    })
}

/// Downloads every job and puts the files on the server one after the
/// other, keeping the flags of what they replace. Files that CurseForge only
/// lets people download from its own site are left out and reported once the
/// rest is done.
async fn run_jobs(
    state: &State,
    id: &str,
    refreshed: &mut Refreshed,
    jobs: Vec<Job>,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Vec<String>> {
    let mut prepared = Vec::new();
    for job in jobs {
        prepared.push(prepare(state, job).await?);
    }
    let batch: Vec<(String, Vec<String>)> = prepared
        .iter()
        .map(|item| (item.project_id.clone(), item.requires.clone()))
        .collect();
    for (item, parents) in prepared.iter_mut().zip(required_within(&batch)) {
        item.required_by = parents;
    }
    let bytes_total = prepared.iter().map(|item| item.size * 2).sum();
    let report =
        TransferReporter::new(progress, bytes_total, prepared.len() as u64);

    let mut installed = Vec::new();
    let mut manual = Vec::new();
    let mut duplicates = Vec::new();
    let result = async {
        for item in &prepared {
            check_cancelled(cancel)?;
            match install_one(state, id, refreshed, item, &report, cancel).await
            {
                Ok(path) => installed.push(path),
                Err(error) => match error.downcast_ref::<ErrorKind>() {
                    Some(ErrorKind::CurseForgeManualDownload { items }) => {
                        manual.push(items.clone());
                    }
                    Some(ErrorKind::SshContentDuplicate { items }) => {
                        duplicates.push(items.clone());
                    }
                    _ => return Err(error),
                },
            }
        }
        Ok::<(), crate::Error>(())
    }
    .await;
    if !installed.is_empty() {
        commit(state, id, refreshed).await;
    }
    result?;
    if !duplicates.is_empty() {
        return Err(ErrorKind::SshContentDuplicate {
            items: duplicates.join(", "),
        }
        .into());
    }
    if !manual.is_empty() {
        return Err(ErrorKind::CurseForgeManualDownload {
            items: manual.join(", "),
        }
        .into());
    }
    Ok(installed)
}

/// A downloaded file, which stays on this computer until it is dropped.
struct Downloaded {
    local: PathBuf,
    sha1: Option<String>,
    sha512: String,
    _keep_alive: Box<dyn Send + Sync>,
}

async fn download(
    state: &State,
    refreshed: &Refreshed,
    item: &Prepared,
    on_download: &mut fetch::FetchProgressFn<'_>,
) -> crate::Result<Downloaded> {
    match &item.origin {
        Origin::Modrinth { file, .. } => {
            let meta = download_meta(&refreshed.server);
            let downloaded = fetch::fetch_content_file(
                state,
                &[&file.url],
                file.hashes.get("sha512").map(String::as_str),
                Some(item.size),
                Some(&meta),
                Some(on_download),
            )
            .await?;
            Ok(Downloaded {
                local: downloaded.path().to_path_buf(),
                sha1: file.hashes.get("sha1").cloned(),
                sha512: downloaded.sha512.clone(),
                _keep_alive: Box::new(downloaded),
            })
        }
        Origin::CurseForge(source) => {
            let client = curseforge::client::shared()?;
            let downloaded = curseforge::download::download(
                &client,
                &source.file,
                &source.project,
                Some(on_download),
            )
            .await?;
            Ok(Downloaded {
                local: downloaded.path.to_path_buf(),
                sha1: Some(downloaded.sha1.clone()),
                sha512: downloaded.sha512.clone(),
                _keep_alive: Box::new(downloaded),
            })
        }
    }
}

async fn install_one(
    state: &State,
    id: &str,
    refreshed: &mut Refreshed,
    item: &Prepared,
    report: &Arc<TransferReporter>,
    cancel: &CancellationToken,
) -> crate::Result<String> {
    let size = item.size;
    report.file_started(&item.file_name);

    let mut on_download =
        download_progress(cancel, |done| report.emit(done, false));
    let downloaded = download(state, refreshed, item, &mut on_download).await?;

    let active_path = format!(
        "{}/{}",
        item.kind.folder(&refreshed.level_name),
        item.file_name
    );
    let mod_id = declared_id_of(item.kind, &downloaded.local).await;
    if let Some(mod_id) = mod_id.as_deref().filter(|id| !id.is_empty())
        && !item.job.allow_duplicate
        && let Some(found) = duplicate_of(
            &refreshed.entries,
            mod_id,
            &item.project_id,
            &[
                active_path.as_str(),
                item.job.replace.as_deref().unwrap_or_default(),
            ],
        )
    {
        return Err(ErrorKind::SshContentDuplicate {
            items: format!(
                "{} (from {})",
                item.file_name,
                source_label(&found.row.source)
            ),
        }
        .into());
    }
    let replaced: Option<Entry> = item.job.replace.as_ref().and_then(|old| {
        refreshed
            .entries
            .iter()
            .find(|entry| &entry.file.path == old)
            .cloned()
    });
    let force_disabled = replaced.as_ref().map(|entry| entry.file.disabled);

    let on_upload = report.file_callback(size);
    let local = downloaded.local.clone();
    let located = with_client(id, Retry::Never, |client| {
        let on_upload = on_upload.clone();
        let local = local.clone();
        let active_path = active_path.as_str();
        async move {
            ops::put_file(
                &client,
                &local,
                active_path,
                force_disabled,
                on_upload,
                cancel,
            )
            .await
        }
    })
    .await?;
    let status = with_client(id, Retry::Safe, |client| {
        let path = located.path.clone();
        async move { client.file_status(&path).await }
    })
    .await?;

    let scanned = ScannedFile {
        kind: item.kind,
        path: active_path.clone(),
        disabled: located.disabled,
        size: status.map_or(size, |status| status.size),
        modified: status.map_or(0, |status| status.modified),
    };
    let existing = refreshed
        .entries
        .iter()
        .find(|entry| entry.file.path == active_path)
        .map(|entry| entry.row.clone());
    let mut row = match replaced
        .as_ref()
        .map(|entry| entry.row.clone())
        .or(existing)
    {
        Some(mut row) => {
            row.forget_contents();
            if item.job.replace.is_none() && item.required_by.is_empty() {
                row.dependency_of.clear();
            }
            row
        }
        None => {
            let environment = match &item.origin {
                Origin::Modrinth { version, .. } => {
                    CachedEntry::get_version_v3(
                        &version.id,
                        None,
                        &state.pool,
                        &state.api_semaphore,
                    )
                    .await
                    .ok()
                    .flatten()
                    .and_then(|version| version.environment)
                }
                Origin::CurseForge(source) => {
                    curseforge::convert::environment_hint(&source.file)
                }
            };
            let mut row = new_row(&scanned);
            row.dependency_of = item.required_by.clone();
            row.set_state(
                EntryState {
                    side: derive_side(item.kind, environment),
                    enabled: !located.disabled,
                }
                .with_file_of(item.kind, !located.disabled),
            );
            row
        }
    };
    row.kind = item.kind;
    row.size = scanned.size;
    row.modified = scanned.modified;
    row.sha1 = downloaded.sha1.clone();
    row.sha512 = Some(downloaded.sha512.clone());
    row.project_id = Some(item.project_id.clone());
    row.version_id = Some(item.version_id.clone());
    row.mod_id = mod_id;
    row.requires = Some(item.requires.clone());
    row.source = match &item.origin {
        Origin::Modrinth { .. } => SOURCE_MODRINTH,
        Origin::CurseForge(_) => SOURCE_CURSEFORGE,
    }
    .to_owned();
    ssh_content::upsert(id, &row, &state.pool).await?;

    if let Some(old) = replaced
        && old.file.path != active_path
    {
        with_client(id, Retry::Never, |client| {
            let old_path = old.file.path.as_str();
            async move { ops::remove(&client, old_path).await }
        })
        .await?;
        ssh_content::delete(id, &old.file.path, &state.pool).await?;
        refreshed
            .entries
            .retain(|entry| entry.file.path != old.file.path);
    }
    put_entry(&mut refreshed.entries, Entry { file: scanned, row });
    report.file_done(size * 2);
    Ok(active_path)
}

/// The id the downloaded file declares for itself: empty when it was read
/// and declares none, `None` when it was not worth reading.
async fn declared_id_of(
    kind: ContentKind,
    path: &std::path::Path,
) -> Option<String> {
    if !matches!(kind, ContentKind::Mod | ContentKind::Plugin) {
        return None;
    }
    let bytes = tokio::fs::read(path).await.ok()?;
    if bytes.len() as u64 > crate::ssh::content::inspect::MAX_INSPECT_BYTES {
        return None;
    }
    tokio::task::spawn_blocking(move || {
        Some(
            crate::ssh::content::inspect::declared_id(&bytes)
                .unwrap_or_default(),
        )
    })
    .await
    .ok()?
}

/// Installs the versions, which are usually the result of [`resolve`]: the
/// project asked for and the content it needs. Returns the paths of the
/// files that were put on the server.
#[tracing::instrument(skip(progress, cancel))]
pub async fn install(
    id: &str,
    items: Vec<InstallItem>,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Vec<String>> {
    let state = State::get().await?;
    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    let jobs = items
        .into_iter()
        .map(|item| Job {
            version_id: item.version_id,
            replace: None,
            allow_duplicate: item.allow_duplicate,
        })
        .collect();
    run_jobs(&state, id, &mut refreshed, jobs, progress, cancel).await
}

/// Replaces content with other versions of its project, along with any new
/// content those versions need. The flags the user set stay, and so does
/// whether the content is switched on.
#[tracing::instrument(skip(progress, cancel))]
pub async fn update(
    id: &str,
    updates: Vec<UpdateItem>,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Vec<String>> {
    let state = State::get().await?;
    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    let existing: Vec<String> = refreshed
        .entries
        .iter()
        .filter_map(|entry| entry.row.project_id.clone())
        .collect();

    let mut jobs = Vec::new();
    let mut planned: HashSet<String> = HashSet::new();
    for update in updates {
        let entry = refreshed
            .entries
            .iter()
            .find(|entry| entry.file.path == update.path)
            .ok_or_else(|| ErrorKind::SshPathNotFound(update.path.clone()))?;
        let project_id = entry.row.project_id.clone().ok_or_else(|| {
            input_error("this content is not known to Modrinth or CurseForge")
        })?;
        let plan = resolve_plan(
            &state,
            &refreshed.server,
            ResolveRequest {
                project_id,
                version_id: Some(update.version_id),
                content_type: entry.file.kind.into(),
                selected: ResolutionPreferences::default(),
                existing_project_ids: existing.clone(),
            },
        )
        .await?;
        planned.insert(plan.primary.project_id.clone());
        jobs.push(Job {
            version_id: plan.primary.version_id,
            replace: Some(update.path),
            allow_duplicate: true,
        });
        for dependency in plan.dependencies {
            if planned.insert(dependency.project_id) {
                jobs.push(Job {
                    version_id: dependency.version_id,
                    replace: None,
                    allow_duplicate: true,
                });
            }
        }
    }
    run_jobs(&state, id, &mut refreshed, jobs, progress, cancel).await
}

/// Puts files from this computer into the folder of `kind`. The files are
/// not identified until the content is listed in full.
#[tracing::instrument(skip(progress, cancel))]
pub async fn add_files(
    id: &str,
    kind: ContentKind,
    sources: Vec<PathBuf>,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Vec<String>> {
    let extension = kind.extension();
    let mut files = Vec::new();
    let mut bytes_total = 0;
    for source in sources {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| input_error("the file has no usable name"))?
            .to_owned();
        let matches = std::path::Path::new(&name)
            .extension()
            .is_some_and(|found| found.eq_ignore_ascii_case(extension));
        if !matches {
            return Err(input_error(format!(
                "{name} is not a .{extension} file"
            )));
        }
        validate_entry_name(&name)?;
        let size = tokio::fs::metadata(&source)
            .await
            .map_err(local_error)?
            .len();
        bytes_total += size;
        files.push((source, name, size));
    }

    let state = State::get().await?;
    let _guard = lock(id).await;
    let mut refreshed = refresh(&state, id).await?;
    let report =
        TransferReporter::new(progress, bytes_total, files.len() as u64);

    let mut added = Vec::new();
    let result = async {
        for (source, name, size) in files {
            check_cancelled(cancel)?;
            report.file_started(&name);
            let path = format!("{}/{name}", kind.folder(&refreshed.level_name));
            let on_upload = report.file_callback(0);
            let located = with_client(id, Retry::Never, |client| {
                let on_upload = on_upload.clone();
                let source = source.clone();
                let path = path.as_str();
                async move {
                    ops::put_file(
                        &client, &source, path, None, on_upload, cancel,
                    )
                    .await
                }
            })
            .await?;
            let status = with_client(id, Retry::Safe, |client| {
                let path = located.path.clone();
                async move { client.file_status(&path).await }
            })
            .await?;

            let scanned = ScannedFile {
                kind,
                path: path.clone(),
                disabled: located.disabled,
                size: status.map_or(size, |status| status.size),
                modified: status.map_or(0, |status| status.modified),
            };
            let mut row = refreshed
                .entries
                .iter()
                .find(|entry| entry.file.path == path)
                .map_or_else(|| new_row(&scanned), |entry| entry.row.clone());
            row.forget_contents();
            row.size = scanned.size;
            row.modified = scanned.modified;
            ssh_content::upsert(id, &row, &state.pool).await?;
            put_entry(&mut refreshed.entries, Entry { file: scanned, row });
            report.file_done(size);
            added.push(path);
        }
        Ok::<(), crate::Error>(())
    }
    .await;
    if !added.is_empty() {
        commit(&state, id, &refreshed).await;
    }
    result.map(|()| added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ssh_servers::SshAuthMethod;
    use async_trait::async_trait;
    use chrono::{DateTime, Utc};
    use modrinth_content_management::{
        ContentMetadataProvider, Dependency, DependencyType, Error,
        Version as ResolverVersion, VersionType, resolve_content,
    };
    use std::collections::HashMap;

    fn server(loader: Option<&str>, game_version: Option<&str>) -> SshServer {
        SshServer {
            id: "id".to_owned(),
            name: "Server".to_owned(),
            host: "host".to_owned(),
            port: 22,
            username: "user".to_owned(),
            auth_method: SshAuthMethod::Password,
            private_key_path: None,
            has_secret: true,
            host_key_fingerprint: None,
            remote_root: "/".to_owned(),
            capabilities: None,
            join_address: None,
            game_version: game_version.map(str::to_owned),
            loader: loader.map(str::to_owned),
            loader_version: None,
            modpack: None,
            created: DateTime::<Utc>::default(),
            modified: DateTime::<Utc>::default(),
        }
    }

    fn message(result: crate::Result<ResolutionPreferences>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn the_target_follows_the_servers_loader_and_version() {
        let fabric = server(Some("fabric"), Some("1.21.1"));
        let target = target_preferences(&fabric, ContentType::Mod).unwrap();
        assert_eq!(target.loaders, vec!["fabric".to_owned()]);
        assert_eq!(target.game_versions, vec!["1.21.1".to_owned()]);

        let plugin = target_preferences(
            &server(Some("paper"), Some("1.21.1")),
            ContentType::Plugin,
        )
        .unwrap();
        assert_eq!(plugin.loaders, vec!["paper".to_owned()]);

        let datapack = target_preferences(
            &server(Some("vanilla"), Some("1.21.1")),
            ContentType::DataPack,
        )
        .unwrap();
        assert_eq!(datapack.loaders, vec!["datapack".to_owned()]);
    }

    #[test]
    fn a_server_needs_a_game_version_and_a_loader_for_mods() {
        assert!(
            message(target_preferences(
                &server(Some("fabric"), None),
                ContentType::Mod
            ))
            .contains("Minecraft version")
        );
        assert!(
            message(target_preferences(
                &server(None, Some("1.21.1")),
                ContentType::Mod
            ))
            .contains("loader")
        );
        assert!(
            target_preferences(
                &server(None, Some("1.21.1")),
                ContentType::DataPack
            )
            .is_ok()
        );
    }

    #[test]
    fn only_content_a_server_can_hold_is_resolved() {
        let fabric = server(Some("fabric"), Some("1.21.1"));
        assert!(target_preferences(&fabric, ContentType::ModPack).is_err());
    }

    #[test]
    fn packs_for_players_match_the_game_version_but_no_loader() {
        let unknown_loader = server(None, Some("1.21.1"));
        for content_type in [ContentType::ResourcePack, ContentType::Shader] {
            let target =
                target_preferences(&unknown_loader, content_type).unwrap();
            assert_eq!(target.game_versions, vec!["1.21.1"]);
            assert!(target.loaders.is_empty());
        }
    }

    #[test]
    fn a_batch_tells_which_items_the_others_need() {
        let batch = vec![
            ("litematica".to_owned(), vec!["malilib".to_owned()]),
            ("malilib".to_owned(), Vec::new()),
            ("other".to_owned(), vec!["not-in-batch".to_owned()]),
        ];
        assert_eq!(
            required_within(&batch),
            vec![vec![], vec!["litematica".to_owned()], vec![]]
        );
    }

    fn entry_with_mod_id(path: &str, project: &str, mod_id: &str) -> Entry {
        let file = crate::ssh::content::scan::ScannedFile {
            kind: ContentKind::Mod,
            path: path.to_owned(),
            disabled: false,
            size: 1,
            modified: 1,
        };
        let mut row = new_row(&file);
        row.project_id = Some(project.to_owned());
        row.mod_id = Some(mod_id.to_owned());
        Entry { file, row }
    }

    #[test]
    fn the_same_mod_from_another_project_is_a_duplicate() {
        let entries =
            vec![entry_with_mod_id("mods/a.jar", "modrinth-id", "litematica")];
        assert!(
            duplicate_of(&entries, "litematica", "cf:5", &["mods/new.jar"])
                .is_some()
        );
        assert!(
            duplicate_of(&entries, "litematica", "modrinth-id", &[]).is_none()
        );
        assert!(duplicate_of(&entries, "malilib", "cf:5", &[]).is_none());
        assert!(
            duplicate_of(&entries, "litematica", "cf:5", &["mods/a.jar"])
                .is_none()
        );
    }

    struct Catalog(HashMap<String, Vec<ResolverVersion>>);

    #[async_trait]
    impl ContentMetadataProvider for Catalog {
        async fn get_version(
            &mut self,
            version_id: &str,
        ) -> Result<Option<ResolverVersion>, Error> {
            Ok(self
                .0
                .values()
                .flatten()
                .find(|version| version.id == version_id)
                .cloned())
        }

        async fn get_project_versions(
            &mut self,
            project_id: &str,
        ) -> Result<Vec<ResolverVersion>, Error> {
            Ok(self.0.get(project_id).cloned().unwrap_or_default())
        }
    }

    fn version(
        id: &str,
        project: &str,
        published: i64,
        loader: &str,
        game_version: &str,
        dependencies: Vec<Dependency>,
    ) -> ResolverVersion {
        ResolverVersion {
            id: id.to_owned(),
            project_id: project.to_owned(),
            date_published: DateTime::from_timestamp(published, 0).unwrap(),
            version_type: VersionType::Release,
            dependencies,
            game_versions: vec![game_version.to_owned()],
            loaders: vec![loader.to_owned()],
        }
    }

    #[tokio::test]
    async fn resolving_picks_versions_that_fit_the_server_with_their_dependencies()
     {
        let requires_library = Dependency {
            version_id: None,
            project_id: Some("library".to_owned()),
            file_name: None,
            dependency_type: DependencyType::Required,
        };
        let catalog = Catalog(HashMap::from([
            (
                "mod".to_owned(),
                vec![
                    version("m-old", "mod", 1, "fabric", "1.20.1", vec![]),
                    version(
                        "m-fabric",
                        "mod",
                        2,
                        "fabric",
                        "1.21.1",
                        vec![requires_library],
                    ),
                    version("m-forge", "mod", 3, "forge", "1.21.1", vec![]),
                ],
            ),
            (
                "library".to_owned(),
                vec![
                    version("l-forge", "library", 5, "forge", "1.21.1", vec![]),
                    version(
                        "l-fabric",
                        "library",
                        4,
                        "fabric",
                        "1.21.1",
                        vec![],
                    ),
                ],
            ),
        ]));
        let target = target_preferences(
            &server(Some("fabric"), Some("1.21.1")),
            ContentType::Mod,
        )
        .unwrap();

        let plan = resolve_content(
            catalog,
            ResolveContentRequest {
                project_id: "mod".to_owned(),
                version_id: None,
                content_type: ContentType::Mod,
                selected: ResolutionPreferences::default(),
                target,
                existing_project_ids: Vec::new(),
                update_channel: Some(release_channel_to_resolver(
                    ReleaseChannel::Release,
                )),
            },
        )
        .await
        .unwrap();

        assert_eq!(plan.primary.version_id, "m-fabric");
        assert_eq!(plan.dependencies.len(), 1);
        assert_eq!(plan.dependencies[0].project_id, "library");
        assert_eq!(plan.dependencies[0].version_id, "l-fabric");
    }
}
