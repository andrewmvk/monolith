//! Moving the files of a pack between a server and this computer: listing
//! what can be shared, writing the archive, and putting an imported pack's
//! files on the server.
use super::inspect::{Fingerprint, fingerprint_local};
use super::model::ContentKind;
use super::ops::{self, Located};
use super::pack::{
    ExportPlan, ExtraFile, INDEX_ENTRY, INVITE_CARRY_LIMIT, ImportContent,
    ImportFile, ImportPlan, ImportSource, check_invite_carry,
    is_shareable_file, is_shareable_folder,
};
use super::progress::{FileProgress, TransferReporter};
use crate::api::instance::{
    ExportSelection, PackExportCandidate, PackExportCandidateType,
    ensure_standard_zip_file_size, write_mrpack_archive,
};
use crate::api::pack::install_from::{PackFile, PackFormat};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::error::input_error;
use crate::invite::manifest::{InviteManifest, MANIFEST_ENTRY};
use crate::ssh::remote_path::join;
use crate::ssh::sftp::{
    EntryKind, FileStatus, ProgressCallback, RemoteEntry, SftpClient,
    UploadFolders, check_cancelled, local_error, run_bounded,
};
use crate::state::content_store::ReadableContent;
use crate::util::content_hash::hash_file;
use crate::util::fetch::IoSemaphore;
use async_trait::async_trait;
use futures::StreamExt;
use path_util::SafeRelativeUtf8UnixPathBuf;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Most extra files one pack may carry, so that a stray selection of a huge
/// folder fails early instead of filling the disk.
const MAX_EXTRA_FILES: usize = 20_000;
const MAX_FOLDERS: usize = 5_000;
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
const STATUS_CONCURRENCY: usize = 8;
/// Files of an import that are in flight at once on the one SFTP session.
const IMPORT_CONCURRENCY: usize = 8;

/// Folders chosen by default in the export tree.
const DEFAULT_SELECTED: [&str; 6] = [
    "mods",
    "plugins",
    "datapacks",
    "resourcepacks",
    "shaderpacks",
    "config",
];

fn candidate(
    path: &str,
    kind: PackExportCandidateType,
    entry: Option<&RemoteEntry>,
    default_selected: bool,
) -> Option<PackExportCandidate> {
    Some(PackExportCandidate {
        path: SafeRelativeUtf8UnixPathBuf::try_from(path.to_owned()).ok()?,
        kind,
        size: entry
            .filter(|entry| entry.kind != EntryKind::Directory)
            .and_then(|entry| entry.size),
        modified: entry.map(|entry| entry.modified).filter(|time| *time > 0),
        count: None,
        disabled: false,
        default_selected,
    })
}

/// Whether a folder at the top of the server holds the world or one kind of
/// content, which the pack carries as content instead of as extra files.
fn is_content_root(name: &str, level_name: &str) -> bool {
    name == level_name
        || ContentKind::ALL
            .iter()
            .any(|kind| kind.pack_folder() == name)
}

/// The content files of one folder, under the name they have when active.
async fn content_candidates(
    client: &SftpClient,
    kind: ContentKind,
    level_name: &str,
) -> crate::Result<Vec<PackExportCandidate>> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for entry in client.list_if_exists(&kind.folder(level_name)).await? {
        if !entry.is_file() {
            continue;
        }
        let Some((name, _)) = kind.split_file_name(&entry.name) else {
            continue;
        };
        if !seen.insert(name.to_owned()) {
            continue;
        }
        found.extend(candidate(
            &join(kind.pack_folder(), name),
            PackExportCandidateType::File,
            Some(&entry),
            false,
        ));
    }
    Ok(found)
}

/// What the export tree shows inside `parent`, which is a path of the pack
/// and `None` for its top. The tree follows the layout of the pack: the
/// content folders hold only content, `datapacks` stands for the folder of
/// data packs in the world, and the world itself is not offered.
pub async fn list_candidates(
    client: &SftpClient,
    level_name: &str,
    parent: Option<&str>,
) -> crate::Result<Vec<PackExportCandidate>> {
    let parent = parent.unwrap_or_default().trim_matches('/');
    if let Some(kind) = ContentKind::ALL
        .into_iter()
        .find(|kind| kind.pack_folder() == parent)
    {
        return content_candidates(client, kind, level_name).await;
    }
    let at_top = parent.is_empty();
    if !at_top {
        let first = parent.split('/').next().unwrap_or(parent);
        if is_content_root(first, level_name) || !is_shareable_folder(parent) {
            return Ok(Vec::new());
        }
    }

    let mut found = Vec::new();
    for entry in client.list_if_exists(parent).await? {
        if at_top && (entry.name == level_name || entry.name == "datapacks") {
            continue;
        }
        let path = join(parent, &entry.name);
        let (kind, default_selected) = match entry.kind {
            EntryKind::Directory if is_shareable_folder(&path) => (
                PackExportCandidateType::Directory,
                at_top && DEFAULT_SELECTED.contains(&entry.name.as_str()),
            ),
            EntryKind::File if is_shareable_file(&path) => {
                (PackExportCandidateType::File, false)
            }
            _ => continue,
        };
        found.extend(candidate(&path, kind, Some(&entry), default_selected));
    }
    if at_top
        && !content_candidates(client, ContentKind::Datapack, level_name)
            .await?
            .is_empty()
    {
        found.extend(candidate(
            "datapacks",
            PackExportCandidateType::Directory,
            None,
            true,
        ));
    }
    Ok(found)
}

/// The files that are not content which the selection includes. The content
/// folders and the world are left to the content itself.
pub async fn collect_extras(
    client: &SftpClient,
    selection: &ExportSelection,
    level_name: &str,
) -> crate::Result<Vec<ExtraFile>> {
    let mut extras = Vec::new();
    let mut folders = vec![String::new()];
    let mut visited = 0;
    while let Some(folder) = folders.pop() {
        visited += 1;
        if visited > MAX_FOLDERS {
            return Err(input_error("too many folders were selected to share"));
        }
        for entry in client.list_if_exists(&folder).await? {
            if folder.is_empty() && is_content_root(&entry.name, level_name) {
                continue;
            }
            let path = join(&folder, &entry.name);
            let Ok(logical) =
                SafeRelativeUtf8UnixPathBuf::try_from(path.clone())
            else {
                continue;
            };
            match entry.kind {
                EntryKind::Directory => {
                    if is_shareable_folder(&path)
                        && selection.should_visit_directory(&logical)
                    {
                        folders.push(path);
                    }
                }
                EntryKind::File => {
                    if is_shareable_file(&path)
                        && selection.is_included(&logical)
                    {
                        if extras.len() >= MAX_EXTRA_FILES {
                            return Err(input_error(
                                "too many files were selected to share",
                            ));
                        }
                        extras.push(ExtraFile {
                            path,
                            size: entry.size.unwrap_or(0),
                        });
                    }
                }
                EntryKind::Symlink => {}
            }
        }
    }
    extras.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(extras)
}

/// Copies the files the pack carries from the server, then writes the
/// archive at `destination` in one step, so a failed or cancelled export
/// leaves nothing behind.
pub async fn write_pack(
    client: &SftpClient,
    plan: &ExportPlan,
    destination: &Path,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| input_error("the export destination is not valid"))?;
    if plan.invite.is_some()
        && plan
            .overrides
            .iter()
            .any(|file| file.entry_name.starts_with("server-overrides/"))
    {
        return Err(input_error(
            "an invite must not carry files for the server",
        ));
    }
    if plan.invite.is_some() {
        check_invite_carry(plan)?;
    }
    let staging = tempfile::tempdir().map_err(local_error)?;
    let total: u64 = plan.overrides.iter().map(|file| file.size).sum();
    let report = TransferReporter::new(
        progress,
        total.max(1),
        plan.overrides.len() as u64,
    );

    let mut staged = Vec::new();
    let mut embedded = BTreeMap::new();
    let mut carried = 0_u64;
    for (position, file) in plan.overrides.iter().enumerate() {
        check_cancelled(cancel)?;
        report.file_started(&file.entry_name);
        let local = staging.path().join(position.to_string());
        client
            .download(
                &file.remote_path,
                &local,
                report.file_callback(0),
                cancel,
            )
            .await?;
        let size = tokio::fs::metadata(&local)
            .await
            .map_err(local_error)?
            .len();
        ensure_standard_zip_file_size(size)?;
        carried = carried.saturating_add(size);
        if plan.invite.is_some() && carried > INVITE_CARRY_LIMIT {
            return Err(input_error(
                "the files of the invite grew past what an invite may carry, make it again",
            ));
        }
        report.file_done(file.size);
        if plan.invite.is_some() {
            embedded.insert(
                file.entry_name.clone(),
                hash_file(&local).await?.sha512,
            );
        }
        staged.push((
            ReadableContent::Local(local),
            file.entry_name.clone(),
            size,
        ));
    }

    check_cancelled(cancel)?;
    let data = serde_json::to_vec_pretty(&plan.index)?;
    let extra_entries = match &plan.invite {
        Some(invite) => {
            let invite = InviteManifest {
                embedded,
                ..invite.clone()
            };
            invite.validate()?;
            vec![(MANIFEST_ENTRY.to_owned(), invite.to_bytes()?)]
        }
        None => Vec::new(),
    };
    let parent = parent.to_path_buf();
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || -> crate::Result<()> {
        let mut file =
            tempfile::NamedTempFile::new_in(&parent).map_err(local_error)?;
        write_mrpack_archive(
            file.as_file_mut(),
            staged,
            &extra_entries,
            &data,
            |_| Ok(()),
        )?;
        file.persist(&destination)
            .map_err(|error| local_error(error.error))?;
        Ok(())
    })
    .await??;
    Ok(())
}

/// A file of a pack that is fetched instead of read from the archive.
pub struct FetchedFile {
    pub path: PathBuf,
    /// Keeps the file at `path` alive until it has been put on the server.
    pub keep_alive: Box<dyn Send + Sync>,
}

/// Where the files an index lists are fetched from. The app downloads them
/// through its content cache.
#[async_trait]
pub trait PackDownloads: Send + Sync {
    async fn fetch(
        &self,
        file: &PackFile,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        cancel: &CancellationToken,
    ) -> crate::Result<FetchedFile>;
}

/// A piece of content that is now on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedContent {
    pub item: ImportContent,
    /// The path of the file when active, relative to the server's root.
    pub path: String,
    /// Whether the file on the server has the disabled name.
    pub disabled: bool,
    pub size: u64,
    pub modified: u64,
    /// What was read from the file while it was put on the server, when the
    /// server confirmed its size and time.
    pub fingerprint: Option<Fingerprint>,
}

#[derive(Debug, Default)]
pub struct ImportOutcome {
    pub content: Vec<ImportedContent>,
    pub files: usize,
    /// The size and time the server has for the extra files that were put on
    /// it, by path.
    pub written: HashMap<String, FileStatus>,
}

pub struct ImportContext<'a> {
    pub client: &'a SftpClient,
    pub downloads: &'a dyn PackDownloads,
    pub level_name: &'a str,
    /// The sha1 of the content the server already has, by active path. It
    /// is not transferred again.
    pub present: &'a HashMap<String, String>,
    /// A folder for the files taken out of the archive.
    pub work_dir: &'a Path,
    pub io: &'a IoSemaphore,
    pub progress: Arc<TransferReporter>,
    pub cancel: &'a CancellationToken,
}

struct Local {
    path: PathBuf,
    keep_alive: Option<Box<dyn Send + Sync>>,
}

type SharedReader<'a> = tokio::sync::Mutex<&'a mut MrpackZipReader>;

async fn obtain(
    ctx: &ImportContext<'_>,
    index: &PackFormat,
    reader: &SharedReader<'_>,
    source: ImportSource,
    slot: usize,
    size: u64,
    progress: &Arc<FileProgress>,
    cancel: &CancellationToken,
) -> crate::Result<Local> {
    match source {
        ImportSource::Download(position) => {
            let file = index
                .files
                .get(position)
                .ok_or_else(|| input_error("the pack is damaged"))?;
            let counting = progress.clone();
            let fetched = ctx
                .downloads
                .fetch(file, &move |bytes| counting.advance_to(bytes), cancel)
                .await?;
            Ok(Local {
                path: fetched.path,
                keep_alive: Some(fetched.keep_alive),
            })
        }
        ImportSource::Entry(position) => {
            let path = ctx.work_dir.join(slot.to_string());
            reader
                .lock()
                .await
                .extract_entry(position, &path, ctx.io, None)
                .await?;
            progress.advance_to(size);
            Ok(Local {
                path,
                keep_alive: None,
            })
        }
    }
}

/// Removes a file taken out of the archive. Fetched files belong to their
/// `keep_alive`.
async fn remove_extracted(local: &Local) {
    if local.keep_alive.is_none() {
        let _ = tokio::fs::remove_file(&local.path).await;
    }
}

/// A piece of an import that is put on the server on its own.
enum Job<'a> {
    Content {
        slot: usize,
        item: &'a ImportContent,
    },
    File {
        slot: usize,
        file: &'a ImportFile,
    },
}

enum Finished {
    Content {
        slot: usize,
        located: Located,
        fingerprint: Option<Fingerprint>,
    },
    File {
        slot: usize,
    },
}

impl Finished {
    fn slot(&self) -> usize {
        match self {
            Self::Content { slot, .. } | Self::File { slot } => *slot,
        }
    }
}

/// Files and size of everything in `folders`, by path from the server's root.
async fn list_files(
    client: &SftpClient,
    folders: &BTreeSet<String>,
) -> crate::Result<HashMap<String, FileStatus>> {
    let mut found = HashMap::new();
    for folder in folders {
        for entry in client.list_if_exists(folder).await? {
            if entry.kind == EntryKind::Directory {
                continue;
            }
            found.insert(
                format!("{folder}/{}", entry.name),
                FileStatus {
                    size: entry.size.unwrap_or(0),
                    modified: entry.modified,
                },
            );
        }
    }
    Ok(found)
}

/// The size and time the server has for each of `paths`, which are files it was
/// just given, by path. A folder that cannot be listed leaves its files out.
async fn written_status(
    client: &SftpClient,
    paths: &[&str],
) -> HashMap<String, FileStatus> {
    let mut by_folder: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for path in paths {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        by_folder
            .entry(folder.to_owned())
            .or_default()
            .insert(name.to_owned());
    }
    let listed: Vec<Vec<(String, FileStatus)>> =
        futures::stream::iter(by_folder)
            .map(|(folder, names)| folder_status(client, folder, names))
            .buffered(STATUS_CONCURRENCY)
            .collect()
            .await;
    listed.into_iter().flatten().collect()
}

/// The size and time of the files called `names` in `folder`. A folder that
/// cannot be listed has none.
async fn folder_status(
    client: &SftpClient,
    folder: String,
    names: HashSet<String>,
) -> Vec<(String, FileStatus)> {
    let Ok(entries) = client.list_if_exists(&folder).await else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter(|entry| {
            entry.kind == EntryKind::File && names.contains(&entry.name)
        })
        .map(|entry| {
            (
                join(&folder, &entry.name),
                FileStatus {
                    size: entry.size.unwrap_or(0),
                    modified: entry.modified,
                },
            )
        })
        .collect()
}

struct Shared<'a, 'b> {
    ctx: &'a ImportContext<'b>,
    index: &'a PackFormat,
    reader: &'a SharedReader<'a>,
    folders: &'a UploadFolders,
    before: &'a HashMap<String, FileStatus>,
}

async fn put_one(
    shared: &Shared<'_, '_>,
    job: Job<'_>,
    cancel: &CancellationToken,
) -> crate::Result<Finished> {
    let Shared {
        ctx,
        index,
        reader,
        folders,
        before,
    } = shared;
    check_cancelled(cancel)?;
    match job {
        Job::Content { slot, item } => {
            let path = content_path(item, ctx.level_name);
            let disabled = !item.state.file_active(item.kind);
            let present = is_present(item, ctx.level_name, ctx.present);
            let progress = ctx.progress.begin_file(
                &item.file_name,
                if present { 0 } else { item.size * 2 },
            );
            let mut fingerprint = None;
            let located = if present {
                ops::set_disabled(ctx.client, &path, disabled).await?;
                Located::new(&path, disabled)
            } else {
                let local = obtain(
                    ctx,
                    index,
                    reader,
                    item.source,
                    slot,
                    item.size,
                    &progress,
                    cancel,
                )
                .await?;
                let located = Located::new(&path, disabled);
                let uploaded = ctx
                    .client
                    .upload_file_into(
                        folders,
                        &local.path,
                        &located.path,
                        progress.callback(item.size),
                        cancel,
                    )
                    .await;
                if uploaded.is_ok() {
                    fingerprint =
                        fingerprint_local(item.kind, &local.path).await.ok();
                }
                remove_extracted(&local).await;
                uploaded?;
                let other = Located::new(&path, !disabled);
                if before.contains_key(&other.path) {
                    ops::delete_file(ctx.client, &other.path).await?;
                }
                located
            };
            progress.finish();
            Ok(Finished::Content {
                slot,
                located,
                fingerprint,
            })
        }
        Job::File { slot, file } => {
            let progress = ctx.progress.begin_file(&file.path, file.size * 2);
            let local = obtain(
                ctx,
                index,
                reader,
                file.source,
                slot,
                file.size,
                &progress,
                cancel,
            )
            .await?;
            let uploaded = ctx
                .client
                .upload_file_into(
                    folders,
                    &local.path,
                    &file.path,
                    progress.callback(file.size),
                    cancel,
                )
                .await;
            remove_extracted(&local).await;
            uploaded?;
            progress.finish();
            Ok(Finished::File { slot })
        }
    }
}

/// Puts the content of the plan on the server, and the extra files, up to
/// [`IMPORT_CONCURRENCY`] files at a time over the one connection. Content
/// keeps the name state its side asks for: content the server does not use is
/// stored with the disabled name. What was finished stays recorded in
/// `outcome` when another file fails.
pub async fn apply_import(
    ctx: &ImportContext<'_>,
    index: &PackFormat,
    reader: &mut MrpackZipReader,
    plan: &ImportPlan,
    outcome: &mut ImportOutcome,
) -> crate::Result<()> {
    let content_folders: BTreeSet<String> = plan
        .content
        .iter()
        .map(|item| item.kind.folder(ctx.level_name))
        .collect();
    let needs_listing = plan
        .content
        .iter()
        .any(|item| !is_present(item, ctx.level_name, ctx.present));
    let before = if needs_listing {
        list_files(ctx.client, &content_folders).await?
    } else {
        HashMap::new()
    };

    let reader = tokio::sync::Mutex::new(reader);
    let folders = UploadFolders::default();
    let shared = Shared {
        ctx,
        index,
        reader: &reader,
        folders: &folders,
        before: &before,
    };
    let content = plan
        .content
        .iter()
        .enumerate()
        .map(|(slot, item)| Job::Content { slot, item });
    let files =
        plan.files
            .iter()
            .enumerate()
            .map(|(position, file)| Job::File {
                slot: plan.content.len() + position,
                file,
            });
    let jobs: Vec<Job<'_>> = content.chain(files).collect();
    let (mut finished, result) =
        run_bounded(jobs, IMPORT_CONCURRENCY, ctx.cancel, |job, cancel| {
            let shared = &shared;
            async move { put_one(shared, job, &cancel).await }
        })
        .await;

    let after = if content_folders.is_empty() {
        HashMap::new()
    } else {
        list_files(ctx.client, &content_folders)
            .await
            .unwrap_or_default()
    };
    finished.sort_by_key(Finished::slot);
    let mut uploaded_files = Vec::new();
    for done in finished {
        match done {
            Finished::Content {
                slot,
                located,
                fingerprint,
            } => {
                let item = &plan.content[slot];
                let status = after.get(&located.path);
                outcome.content.push(ImportedContent {
                    item: item.clone(),
                    path: content_path(item, ctx.level_name),
                    disabled: located.disabled,
                    size: status.map_or(item.size, |status| status.size),
                    modified: status.map_or(0, |status| status.modified),
                    fingerprint: fingerprint.filter(|_| status.is_some()),
                });
            }
            Finished::File { slot } => {
                outcome.files += 1;
                uploaded_files
                    .push(plan.files[slot - plan.content.len()].path.as_str());
            }
        }
    }
    if !ctx.cancel.is_cancelled() {
        outcome.written = written_status(ctx.client, &uploaded_files).await;
    }
    result
}

fn content_path(item: &ImportContent, level_name: &str) -> String {
    format!("{}/{}", item.kind.folder(level_name), item.file_name)
}

/// Whether the server already has this very file, so it need not be sent.
fn is_present(
    item: &ImportContent,
    level_name: &str,
    present: &HashMap<String, String>,
) -> bool {
    item.sha1.as_ref().is_some_and(|sha1| {
        present.get(&content_path(item, level_name)) == Some(sha1)
    })
}

/// The total bytes an import transfers, counting each file twice: once to
/// get it and once to put it on the server.
pub fn import_bytes(
    plan: &ImportPlan,
    present: &HashMap<String, String>,
    level_name: &str,
) -> u64 {
    let content: u64 = plan
        .content
        .iter()
        .filter(|item| !is_present(item, level_name, present))
        .map(|item| item.size * 2)
        .sum();
    let files: u64 = plan.files.iter().map(|file| file.size * 2).sum();
    content + files
}

/// Reads the index of a pack, which every pack must have.
pub async fn read_index(
    reader: &mut MrpackZipReader,
) -> crate::Result<PackFormat> {
    let position = reader
        .entries()
        .iter()
        .position(|entry| entry.name == INDEX_ENTRY)
        .ok_or_else(|| input_error("this file is not a modpack"))?;
    if reader.entries()[position].size > MAX_INDEX_BYTES {
        return Err(input_error("this modpack is damaged"));
    }
    let text = reader.read_entry_to_string(position).await?;
    let index: PackFormat = serde_json::from_str(&text)
        .map_err(|_| input_error("this modpack is damaged"))?;
    if index.game != "minecraft" {
        return Err(input_error("this modpack is not for Minecraft"));
    }
    Ok(index)
}
