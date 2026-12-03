//! Backups of saved SSH servers.
//!
//! A backup is a zip on this computer, in a folder per server below the app's
//! data. There is no shell on the host, so the files are streamed over SFTP
//! into the zip, and restoring streams its entries back. The zip is written
//! to a temporary file and moved into place once complete, so a failed or
//! cancelled backup leaves nothing behind.
use crate::api::instance::PackExportCandidate;
use crate::api::ssh_console;
use crate::api::ssh_content::{level_name, reassert_manifest};
use crate::api::ssh_files::with_client;
use crate::api::ssh_servers::load_record;
use crate::error::input_error;
use crate::ssh::backup::plan::{self, Plan};
use crate::ssh::backup::restore;
use crate::ssh::backup::rules::Rules;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::{PART_SUFFIX, SftpClient, local_error};
use crate::state::State;
use crate::state::ssh_backups::{self, BackupRow};
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub use crate::ssh::backup::rules::BackupSelection;
pub use crate::ssh::sftp::{ProgressCallback, SkippedFile, TransferProgress};

const MAX_NAME_CHARS: usize = 120;
const ARCHIVE_EXTENSION: &str = "zip";
const PARTIAL_PREFIX: &str = ".creating-";
const PARTIAL_SUFFIX: &str = ".part";
const STALE_PARTIAL_AGE: Duration = Duration::from_secs(24 * 60 * 60);

static OPERATIONS: LazyLock<DashMap<String, Arc<Mutex<()>>>> =
    LazyLock::new(DashMap::new);

/// A backup of a server, as the backups tab lists it.
#[derive(Debug, Clone, Serialize)]
pub struct SshBackup {
    pub id: String,
    pub name: String,
    pub created: DateTime<Utc>,
    /// The size of the zip on this computer.
    pub size: u64,
    pub selection: BackupSelection,
}

#[derive(Debug, Deserialize)]
pub struct CreateRequest {
    pub name: String,
    pub selection: BackupSelection,
}

#[derive(Debug, Serialize)]
pub struct CreateReport {
    pub backup: SshBackup,
    /// Files that could not be read and were left out.
    pub skipped: Vec<SkippedFile>,
    /// Files whose size changed while they were read.
    pub changed: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RestoreRequest {
    /// Also remove the files of the backup's part of the server that are not
    /// in the backup.
    #[serde(default)]
    pub delete_extra: bool,
}

#[derive(Debug, Serialize)]
pub struct RestoreReport {
    pub files: u64,
    pub bytes: u64,
    /// Files and folders removed because the backup does not have them.
    pub deleted: u64,
}

/// Lets one backup operation at a time run for a server, so that a restore
/// never races a backup or a deletion.
fn begin_operation(id: &str) -> crate::Result<OwnedMutexGuard<()>> {
    let mutex = OPERATIONS.entry(id.to_owned()).or_default().clone();
    mutex.try_lock_owned().map_err(|_| {
        input_error("another backup of this server is still running")
    })
}

fn validate_name(name: &str) -> crate::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(input_error("a backup needs a name"));
    }
    if name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(input_error("the name of the backup is not valid"));
    }
    Ok(name.to_owned())
}

fn server_folder(state: &State, id: &str) -> PathBuf {
    state.directories.ssh_backups_dir().join(id)
}

fn archive_path(folder: &Path, backup_id: &str) -> PathBuf {
    folder.join(format!("{backup_id}.{ARCHIVE_EXTENSION}"))
}

fn describe(row: BackupRow, size: u64) -> SshBackup {
    SshBackup {
        id: row.id,
        name: row.name,
        created: row.created,
        size,
        selection: row.selection,
    }
}

async fn archive_size(path: &Path) -> Option<u64> {
    tokio::fs::metadata(path)
        .await
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
}

/// The backup and its zip, which must both exist. A row whose zip is gone is
/// removed.
async fn find_backup(
    state: &State,
    id: &str,
    backup_id: &str,
) -> crate::Result<(BackupRow, PathBuf)> {
    let row = ssh_backups::get(id, backup_id, &state.pool)
        .await?
        .ok_or_else(|| input_error("this backup no longer exists"))?;
    let path = archive_path(&server_folder(state, id), &row.id);
    if archive_size(&path).await.is_none() {
        ssh_backups::delete(id, &row.id, &state.pool).await?;
        return Err(input_error("the file of this backup is missing"));
    }
    Ok((row, path))
}

/// Removes what a backup that was interrupted by the app closing left
/// behind: its temporary file, which nothing else would ever remove.
async fn remove_stale_partials(folder: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(folder).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(PARTIAL_PREFIX) && name.ends_with(PARTIAL_SUFFIX))
        {
            continue;
        }
        let age = entry
            .metadata()
            .await
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.elapsed().ok());
        if age.is_some_and(|age| age > STALE_PARTIAL_AGE) {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

/// The backups of a server, newest first. Backups whose zip no longer
/// exists on this computer are forgotten.
#[tracing::instrument]
pub async fn list(id: &str) -> crate::Result<Vec<SshBackup>> {
    let state = State::get().await?;
    load_record(&state, id).await?;
    let folder = server_folder(&state, id);
    remove_stale_partials(&folder).await;
    let mut backups = Vec::new();
    for row in ssh_backups::list(id, &state.pool).await? {
        match archive_size(&archive_path(&folder, &row.id)).await {
            Some(size) => backups.push(describe(row, size)),
            None => {
                tracing::warn!(
                    "the zip of backup {} is gone, so it is forgotten",
                    row.id
                );
                ssh_backups::delete(id, &row.id, &state.pool).await?;
            }
        }
    }
    Ok(backups)
}

/// What the file tree of the create dialog shows inside `parent`, a path
/// relative to the server's folder, or at its top for `None`.
#[tracing::instrument]
pub async fn candidates(
    id: &str,
    parent: Option<String>,
) -> crate::Result<Vec<PackExportCandidate>> {
    with_client(id, Retry::Safe, |client| {
        let parent = parent.as_deref();
        async move { plan::list_candidates(&client, parent).await }
    })
    .await
}

/// Stops a running server from writing its world while it is read, so the
/// zip holds no file that is half old and half new. This needs RCON; without
/// it, nothing is paused. Returns whether saving has to be turned back on.
async fn pause_world_saving(id: &str) -> bool {
    if ssh_console::send_command(id, "save-off").await.is_err() {
        return false;
    }
    if let Err(error) = ssh_console::send_command(id, "save-all flush").await {
        tracing::warn!("could not flush the world of {id}: {error}");
    }
    true
}

async fn resume_world_saving(id: &str) {
    if let Err(error) = ssh_console::send_command(id, "save-on").await {
        tracing::warn!("could not turn world saving back on for {id}: {error}");
    }
}

/// Streams the files of the server's selection over SFTP into a new zip.
/// A file that cannot be read is left out and reported, and the rest is
/// still backed up. A running server whose RCON works stops saving while its
/// files are read.
#[tracing::instrument(skip(progress, cancel))]
pub async fn create(
    id: &str,
    request: CreateRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<CreateReport> {
    let state = State::get().await?;
    load_record(&state, id).await?;
    let name = validate_name(&request.name)?;
    let _operation = begin_operation(id)?;

    let level = level_name(id).await?;
    let rules = Rules::new(&request.selection, &level);
    let folder = server_folder(&state, id);
    tokio::fs::create_dir_all(&folder)
        .await
        .map_err(local_error)?;
    let temp = tempfile::Builder::new()
        .prefix(PARTIAL_PREFIX)
        .suffix(PARTIAL_SUFFIX)
        .tempfile_in(&folder)
        .map_err(local_error)?;

    let paused = pause_world_saving(id).await;
    let archived = with_client(id, Retry::Never, |client| {
        let rules = &rules;
        let progress = progress.clone();
        let output = temp.as_file().try_clone();
        async move {
            let output = output.map_err(local_error)?;
            archive_selection(&client, rules, output, progress, cancel).await
        }
    })
    .await;
    if paused {
        resume_world_saving(id).await;
    }
    let archived = archived?;

    let backup_id = Uuid::new_v4().to_string();
    let path = archive_path(&folder, &backup_id);
    temp.persist(&path)
        .map_err(|error| local_error(error.error))?;
    let size = archive_size(&path).await.unwrap_or(0);

    let row = BackupRow {
        id: backup_id,
        name,
        created: Utc::now(),
        selection: request.selection,
    };
    if let Err(error) = ssh_backups::insert(id, &row, &state.pool).await {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(error);
    }
    Ok(CreateReport {
        backup: describe(row, size),
        skipped: archived.skipped,
        changed: archived.report.changed,
    })
}

struct Archived {
    report: crate::ssh::sftp::ArchiveReport,
    skipped: Vec<SkippedFile>,
}

async fn archive_selection(
    client: &Arc<SftpClient>,
    rules: &Rules,
    output: std::fs::File,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Archived> {
    let Plan {
        files,
        directories,
        mut skipped,
    } = plan::walk(client, rules).await?;
    if files.is_empty() && directories.is_empty() {
        return Err(input_error("there is nothing to back up"));
    }
    let report = client
        .write_archive(files, directories, output, progress, cancel)
        .await?;
    skipped.extend(report.skipped.iter().cloned());
    Ok(Archived { report, skipped })
}

/// Renames a backup. Its zip keeps its name on disk.
#[tracing::instrument]
pub async fn rename(
    id: &str,
    backup_id: &str,
    name: &str,
) -> crate::Result<()> {
    let state = State::get().await?;
    let name = validate_name(name)?;
    if !ssh_backups::rename(id, backup_id, &name, &state.pool).await? {
        return Err(input_error("this backup no longer exists"));
    }
    Ok(())
}

/// Deletes backups and their zips, and returns how many were removed.
#[tracing::instrument]
pub async fn delete(id: &str, backup_ids: Vec<String>) -> crate::Result<u64> {
    let state = State::get().await?;
    let _operation = begin_operation(id)?;
    let folder = server_folder(&state, id);
    let mut removed = 0;
    for backup_id in backup_ids {
        let Some(row) = ssh_backups::get(id, &backup_id, &state.pool).await?
        else {
            continue;
        };
        match tokio::fs::remove_file(archive_path(&folder, &row.id)).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(local_error(error)),
        }
        ssh_backups::delete(id, &row.id, &state.pool).await?;
        removed += 1;
    }
    Ok(removed)
}

/// Copies the zip of a backup to `destination`, written under a temporary
/// name first.
#[tracing::instrument]
pub async fn export(
    id: &str,
    backup_id: &str,
    destination: PathBuf,
) -> crate::Result<()> {
    let state = State::get().await?;
    let (_, source) = find_backup(&state, id, backup_id).await?;
    let name = destination
        .file_name()
        .ok_or_else(|| input_error("the destination is not valid"))?
        .to_os_string();
    let mut part_name = name;
    part_name.push(PART_SUFFIX);
    let part = destination.with_file_name(part_name);

    let copied = async {
        tokio::fs::copy(&source, &part).await.map_err(local_error)?;
        tokio::fs::rename(&part, &destination)
            .await
            .map_err(local_error)
    }
    .await;
    if copied.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    copied
}

/// Streams the entries of a backup back over SFTP, each through a temporary
/// name. Archives with unsafe paths are refused before anything is written.
/// With `delete_extra`, what the backup's part of the server holds beyond
/// the backup is removed afterwards.
#[tracing::instrument(skip(progress, cancel))]
pub async fn restore(
    id: &str,
    backup_id: &str,
    request: RestoreRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<RestoreReport> {
    let state = State::get().await?;
    load_record(&state, id).await?;
    let (row, path) = find_backup(&state, id, backup_id).await?;
    let _operation = begin_operation(id)?;
    let level = level_name(id).await?;
    let rules = Rules::new(&row.selection, &level);

    let restored = with_client(id, Retry::Never, |client| {
        let (path, rules) = (&path, &rules);
        let progress = progress.clone();
        async move {
            let outcome =
                client.restore_archive(path, progress, cancel).await?;
            let deleted = if request.delete_extra {
                restore::remove_extra(&client, rules, &outcome, cancel).await?
            } else {
                0
            };
            Ok(RestoreReport {
                files: outcome.files,
                bytes: outcome.bytes,
                deleted,
            })
        }
    })
    .await;
    if let Err(error) = reassert_manifest(&state, id).await {
        tracing::warn!(
            "could not reconcile the content manifest of {id} after a restore: {error}"
        );
    }
    restored
}

/// Removes the zips of every backup of a server, when the server itself is
/// deleted.
pub(crate) async fn remove_files(state: &State, id: &str) {
    let folder = server_folder(state, id);
    if let Err(error) = tokio::fs::remove_dir_all(&folder).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("could not remove {}: {error}", folder.display());
    }
}
