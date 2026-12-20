//! Backups of saved SSH servers.
//!
//! A backup is a zip on this computer, in a folder per server below the app's
//! data. There is no shell on the host, so the files are streamed over SFTP
//! into the zip, and restoring streams its entries back. The zip is written
//! to a temporary file and moved into place once complete, so a failed or
//! cancelled backup leaves nothing behind.
use crate::api::ssh_console;
use crate::api::ssh_files::with_client;
use crate::api::ssh_servers::load_record;
use crate::error::input_error;
use crate::ssh::backup::plan::{self, Plan};
use crate::ssh::backup::restore;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::{ArchiveReport, PART_SUFFIX, SftpClient, local_error};
use crate::state::State;
use crate::state::ssh_backups::{self, BackupRow};
use crate::util::keyed_locks::KeyedLocks;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub use crate::ssh::sftp::{ProgressCallback, SkippedFile, TransferProgress};

const MAX_NAME_CHARS: usize = 120;
const ARCHIVE_EXTENSION: &str = "zip";
const PARTIAL_PREFIX: &str = ".creating-";
const PARTIAL_SUFFIX: &str = ".part";
const STALE_PARTIAL_AGE: Duration = Duration::from_secs(24 * 60 * 60);

static OPERATIONS: LazyLock<KeyedLocks> = LazyLock::new(KeyedLocks::default);

/// A backup of a server, as the backups tab lists it.
#[derive(Debug, Clone, Serialize)]
pub struct SshBackup {
    pub id: String,
    pub name: String,
    pub created: DateTime<Utc>,
    /// The size of the zip on this computer.
    pub size: u64,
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
    OPERATIONS.try_lock(id).ok_or_else(|| {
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

pub(crate) fn server_folder(state: &State, id: &str) -> PathBuf {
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
    }
}

async fn archive_size(path: &Path) -> Option<u64> {
    tokio::fs::metadata(path)
        .await
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
}

/// The zip of a backup, which must exist together with its row. A row whose
/// zip is gone is removed.
async fn find_backup(
    pool: &SqlitePool,
    folder: &Path,
    id: &str,
    backup_id: &str,
) -> crate::Result<PathBuf> {
    let row = ssh_backups::get(id, backup_id, pool)
        .await?
        .ok_or_else(|| input_error("this backup no longer exists"))?;
    let path = archive_path(folder, &row.id);
    if archive_size(&path).await.is_none() {
        ssh_backups::delete(id, &row.id, pool).await?;
        return Err(input_error("the file of this backup is missing"));
    }
    Ok(path)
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

/// Stops a running server from writing its world while it is read, so the
/// zip holds no file that is half old and half new. A server that does not
/// answer a status ping is not running and is left alone. This needs RCON;
/// without it, nothing is paused. Returns whether saving has to be turned
/// back on.
async fn pause_world_saving(id: &str) -> bool {
    if !ssh_console::is_online(id).await {
        return false;
    }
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

/// Streams the files of the server over SFTP into a new zip.
/// A file that cannot be read is left out and reported, and the rest is
/// still backed up. A running server whose RCON works stops saving while its
/// files are read.
#[tracing::instrument(skip(progress, cancel))]
pub async fn create(
    id: &str,
    name: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<CreateReport> {
    let state = State::get().await?;
    load_record(&state, id).await?;
    let name = validate_name(name)?;
    let folder = server_folder(&state, id);
    with_client(id, Retry::Never, |client| {
        let (name, folder) = (name.clone(), &folder);
        let progress = progress.clone();
        let pool = &state.pool;
        async move {
            create_on(
                &client,
                BackupTarget {
                    pool,
                    folder,
                    server_id: id,
                },
                name,
                true,
                progress,
                cancel,
            )
            .await
        }
    })
    .await
}

#[derive(Clone, Copy)]
pub(crate) struct BackupTarget<'a> {
    pub pool: &'a SqlitePool,
    pub folder: &'a Path,
    pub server_id: &'a str,
}

/// Backs up the server over `client`. With `pause_saving`, a server that is
/// running stops writing its world while the files are read.
pub(crate) async fn create_on(
    client: &Arc<SftpClient>,
    target: BackupTarget<'_>,
    name: String,
    pause_saving: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<CreateReport> {
    let _operation = begin_operation(target.server_id)?;
    tokio::fs::create_dir_all(target.folder)
        .await
        .map_err(local_error)?;
    let temp = tempfile::Builder::new()
        .prefix(PARTIAL_PREFIX)
        .suffix(PARTIAL_SUFFIX)
        .tempfile_in(target.folder)
        .map_err(local_error)?;
    let output = temp.as_file().try_clone().map_err(local_error)?;

    let paused = pause_saving && pause_world_saving(target.server_id).await;
    let archived = archive_server(client, output, progress, cancel).await;
    if paused {
        resume_world_saving(target.server_id).await;
    }
    let archived = archived?;

    let backup_id = Uuid::new_v4().to_string();
    let path = archive_path(target.folder, &backup_id);
    temp.persist(&path)
        .map_err(|error| local_error(error.error))?;
    let size = archive_size(&path).await.unwrap_or(0);

    let row = BackupRow {
        id: backup_id,
        name,
        created: Utc::now(),
    };
    if let Err(error) =
        ssh_backups::insert(target.server_id, &row, target.pool).await
    {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(error);
    }
    Ok(CreateReport {
        backup: describe(row, size),
        skipped: archived.skipped,
        changed: archived.changed,
    })
}

async fn archive_server(
    client: &Arc<SftpClient>,
    output: std::fs::File,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ArchiveReport> {
    let Plan {
        files,
        directories,
        mut skipped,
    } = plan::walk(client).await?;
    if files.is_empty() && directories.is_empty() {
        return Err(input_error("there is nothing to back up"));
    }
    let mut report = client
        .write_archive(files, directories, output, progress, cancel)
        .await?;
    skipped.append(&mut report.skipped);
    report.skipped = skipped;
    Ok(report)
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

/// Deletes a backup that was made for a step that then did not go ahead.
pub(crate) async fn discard(target: BackupTarget<'_>, backup_id: &str) {
    if let Err(error) =
        tokio::fs::remove_file(archive_path(target.folder, backup_id)).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("could not delete the unused backup file: {error}");
    }
    if let Err(error) =
        ssh_backups::delete(target.server_id, backup_id, target.pool).await
    {
        tracing::warn!("could not delete the unused backup: {error}");
    }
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
    let source =
        find_backup(&state.pool, &server_folder(&state, id), id, backup_id)
            .await?;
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
/// With `delete_extra`, what the server holds beyond the backup, apart from
/// what a backup leaves out, is removed afterwards.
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
    let folder = server_folder(&state, id);

    let restored = with_client(id, Retry::Never, |client| {
        let folder = &folder;
        let progress = progress.clone();
        let pool = &state.pool;
        async move {
            restore_on(
                &client,
                BackupTarget {
                    pool,
                    folder,
                    server_id: id,
                },
                backup_id,
                request.delete_extra,
                progress,
                cancel,
            )
            .await
        }
    })
    .await;
    crate::api::pack_history::after_restore(id).await;
    restored
}

pub(crate) async fn restore_on(
    client: &Arc<SftpClient>,
    target: BackupTarget<'_>,
    backup_id: &str,
    delete_extra: bool,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<RestoreReport> {
    let path =
        find_backup(target.pool, target.folder, target.server_id, backup_id)
            .await?;
    let _operation = begin_operation(target.server_id)?;
    let outcome = client.restore_archive(&path, progress, cancel).await?;
    let deleted = if delete_extra {
        restore::remove_extra(client, &outcome, cancel).await?
    } else {
        0
    };
    Ok(RestoreReport {
        files: outcome.files,
        bytes: outcome.bytes,
        deleted,
    })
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
