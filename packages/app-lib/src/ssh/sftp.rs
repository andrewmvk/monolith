//! File operations on a user-owned server over SFTP.
//!
//! A [`SftpClient`] owns one SFTP session and the server's remote root. Every
//! path it accepts is a UI path: POSIX, relative to that root, never leaving
//! it. Paths are resolved through the server's `realpath` so that symlinks
//! pointing outside the root are refused where they can be detected.
use crate::ErrorKind;
use crate::ssh::connection::SshConnection;
use crate::ssh::remote_path::{
    invalid, is_within, join_relative, normalize_relative, resolve, segments,
    split_parent, validate_entry_name,
};
use crate::ssh::validation::join_remote_path;
use futures::future::BoxFuture;
use futures::stream::{self, StreamExt, TryStreamExt};
use parking_lot::Mutex;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::File as RemoteFile;
use russh_sftp::client::{Config as SftpConfig, RawSftpSession, SftpSession};
use russh_sftp::protocol::{
    FileAttributes, FileType, OpenFlags, Packet, StatusCode,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{
    AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt,
};
use tokio::runtime::Handle;
use tokio::sync::{OnceCell, Semaphore};
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

mod archive;
mod foreground;
mod restore;
mod system;

pub use archive::{ArchiveFile, ArchiveReport, SkippedFile};
pub use foreground::ForegroundGuard;
pub use restore::RestoreOutcome;
pub use system::SystemFile;

const REQUEST_TIMEOUT_SECS: u64 = 60;
const MAX_CONCURRENT_REQUESTS: usize = 32;
const TRANSFER_BUFFER_BYTES: usize = 256 * 1024;
const FILE_CONCURRENCY: usize = 4;
const DELETE_CONCURRENCY: usize = 16;
const LOOKUP_CONCURRENCY: usize = 16;
const SMALL_ENTRY_BYTES: u64 = 256 * 1024;
const SMALL_WRITE_CONCURRENCY: usize = 8;
pub(crate) const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
pub(crate) const TEMP_MARKER: &str = ".monolith-tmp-";
pub(crate) const PART_SUFFIX: &str = ".monolith-part";
const MAX_TEMP_BASE_BYTES: usize = 200;
const POSIX_RENAME: &str = "posix-rename@openssh.com";

/// Folders at the top of the server that never go in a backup, and are never
/// written or removed by a restore: the credentials of the host account. The
/// state Monolith keeps in `.monolith` is part of a backup, and restoring it
/// is reconciled with the local database afterwards.
const PROTECTED_ROOTS: [&str; 1] = [".ssh"];

/// Whether a path, relative to the server's folder, belongs to the host
/// account or is a temporary file of an unfinished transfer. Such paths are
/// neither backed up nor touched by a restore.
pub(crate) fn is_protected_path(path: &str) -> bool {
    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    if segments
        .next()
        .is_some_and(|first| PROTECTED_ROOTS.contains(&first))
    {
        return true;
    }
    path.split('/').any(|segment| {
        segment.contains(TEMP_MARKER) || segment.ends_with(PART_SUFFIX)
    })
}

/// Whether listing or reading failed for a reason that only concerns that
/// one path, as opposed to a lost connection or a cancellation.
pub(crate) fn is_local_failure(error: &crate::Error) -> bool {
    matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(
            ErrorKind::SshPermissionDenied(_)
                | ErrorKind::SshPathNotFound(_)
                | ErrorKind::SshNotADirectory(_)
        )
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
}

/// One item of a remote folder, shaped like the files tab's `FileItem`.
#[derive(Debug, Clone, Serialize)]
pub struct RemoteEntry {
    pub name: String,
    /// The UI path, such as `/mods/a.jar`.
    pub path: String,
    #[serde(rename = "type")]
    pub kind: EntryKind,
    pub size: Option<u64>,
    pub modified: u64,
    pub created: u64,
    /// The Unix permission bits, when the server reports them.
    pub permissions: Option<u32>,
    /// Where a symlink points.
    pub target: Option<String>,
}

/// What the main counters of a [`TransferProgress`] count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressUnit {
    #[default]
    Bytes,
    Files,
}

/// The step of a longer operation that moves no bytes, which the download
/// manager names instead of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressPhase {
    /// What was put on the server is being recorded in the content list.
    RecordingContent,
    /// The files of the modpack are being recorded as the reference for the
    /// changes made to the server.
    RecordingPackFiles,
}

/// How far a transfer is. `bytes_done` and `bytes_total` are the counters to
/// draw a bar from, in the `unit` the transfer counts in: for a phase that
/// counts files they hold file counts, which `files_done` and `files_total`
/// repeat for display.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TransferProgress {
    pub unit: ProgressUnit,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: u64,
    pub files_total: u64,
    pub current_file: Option<String>,
    pub phase: Option<ProgressPhase>,
}

impl TransferProgress {
    /// The progress of a phase that is counted in files, as the files of a
    /// modpack are fetched.
    pub fn counting_files(
        files_done: u64,
        files_total: u64,
        current_file: Option<String>,
    ) -> Self {
        Self {
            unit: ProgressUnit::Files,
            bytes_done: files_done,
            bytes_total: files_total.max(1),
            files_done,
            files_total,
            current_file,
            phase: None,
        }
    }

    /// The progress of a phase that is counted in files and has a name of
    /// its own. `files_total` may be zero while the count is not known.
    pub fn in_phase(
        phase: ProgressPhase,
        files_done: u64,
        files_total: u64,
    ) -> Self {
        Self {
            phase: Some(phase),
            ..Self::counting_files(files_done, files_total, None)
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TransferSummary {
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExtractReport {
    /// Archive entries whose target already exists, as UI paths.
    pub conflicting_files: Vec<String>,
    pub files: u64,
    pub bytes: u64,
    /// The files an extraction wrote, as UI paths.
    #[serde(skip)]
    pub written: Vec<String>,
}

pub type ProgressCallback = Arc<dyn Fn(&TransferProgress) + Send + Sync>;

/// Collects progress from concurrent tasks and reports it at most every
/// [`PROGRESS_INTERVAL`], plus whenever a file starts or finishes.
struct Tracker {
    state: Mutex<TransferProgress>,
    last_report: Mutex<Option<Instant>>,
    callback: ProgressCallback,
}

impl Tracker {
    fn new(
        callback: ProgressCallback,
        bytes_total: u64,
        files_total: u64,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(TransferProgress {
                bytes_total,
                files_total,
                ..TransferProgress::default()
            }),
            last_report: Mutex::new(None),
            callback,
        })
    }

    fn report(&self, force: bool) {
        {
            let mut last = self.last_report.lock();
            let now = Instant::now();
            if !force
                && last.is_some_and(|last| {
                    now.duration_since(last) < PROGRESS_INTERVAL
                })
            {
                return;
            }
            *last = Some(now);
        }
        (self.callback)(&self.state.lock());
    }

    fn add_bytes(&self, bytes: u64) {
        self.state.lock().bytes_done += bytes;
        self.report(false);
    }

    fn file_started(&self, name: &str) {
        self.state.lock().current_file = Some(name.to_owned());
        self.report(true);
    }

    fn file_done(&self) {
        self.state.lock().files_done += 1;
        self.report(false);
    }

    fn finish(&self) -> TransferSummary {
        self.report(true);
        let state = self.state.lock();
        TransferSummary {
            files: state.files_done,
            bytes: state.bytes_done,
        }
    }
}

pub(crate) fn cancelled() -> crate::Error {
    ErrorKind::SshCancelled.into()
}

pub(crate) fn check_cancelled(cancel: &CancellationToken) -> crate::Result<()> {
    if cancel.is_cancelled() {
        Err(cancelled())
    } else {
        Ok(())
    }
}

fn outside_root() -> crate::Error {
    invalid("the path leads outside the server folder")
}

pub(crate) fn local_error(error: impl std::fmt::Display) -> crate::Error {
    ErrorKind::SshLocalFile(error.to_string()).into()
}

fn message_error(message: &str, path: &str) -> Option<crate::Error> {
    let message = message.to_ascii_lowercase();
    if message.contains("no space left")
        || message.contains("quota")
        || message.contains("disk full")
    {
        Some(ErrorKind::SshNoSpace.into())
    } else if message.contains("permission denied") {
        Some(ErrorKind::SshPermissionDenied(path.to_owned()).into())
    } else if message.contains("no such file") {
        Some(ErrorKind::SshPathNotFound(path.to_owned()).into())
    } else if message.contains("not a directory") {
        Some(ErrorKind::SshNotADirectory(path.to_owned()).into())
    } else if message.contains("file exists")
        || message.contains("already exists")
    {
        Some(ErrorKind::SshPathExists(path.to_owned()).into())
    } else {
        None
    }
}

/// Maps an SFTP failure to a distinct error. `path` is the UI path of the
/// item the operation was about.
fn map_sftp_error(error: SftpError, path: &str) -> crate::Error {
    classify_sftp_error(error, path, true)
}

/// [`map_sftp_error`], which logs a status it does not know only when
/// `log_unexpected` is set.
fn classify_sftp_error(
    error: SftpError,
    path: &str,
    log_unexpected: bool,
) -> crate::Error {
    match error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => {
                ErrorKind::SshPathNotFound(path.to_owned()).into()
            }
            StatusCode::PermissionDenied => {
                ErrorKind::SshPermissionDenied(path.to_owned()).into()
            }
            StatusCode::NoConnection | StatusCode::ConnectionLost => {
                ErrorKind::SshDisconnected.into()
            }
            _ => message_error(&status.error_message, path).unwrap_or_else(
                || {
                    if log_unexpected {
                        tracing::warn!(
                            path,
                            code = %status.status_code,
                            message = %status.error_message,
                            "the SFTP server answered with an unexpected status"
                        );
                    }
                    ErrorKind::SshSftpFailed(format!(
                        "{}: {} (at '{path}')",
                        status.status_code, status.error_message
                    ))
                    .into()
                },
            ),
        },
        SftpError::IO(message) => message_error(&message, path)
            .unwrap_or_else(|| sftp_failed(&message, path)),
        SftpError::Timeout => ErrorKind::SshDisconnected.into(),
        SftpError::UnexpectedBehavior(message) => {
            let transport = ["session closed", "sender dropped", "SendError"]
                .iter()
                .any(|needle| message.contains(needle));
            if transport {
                ErrorKind::SshDisconnected.into()
            } else {
                sftp_failed(&message, path)
            }
        }
        other => sftp_failed(&other.to_string(), path),
    }
}

/// An SFTP failure with no cause the app knows, with the path it was about.
fn sftp_failed(detail: &str, path: &str) -> crate::Error {
    if path.is_empty() {
        ErrorKind::SshSftpFailed(detail.to_owned()).into()
    } else {
        ErrorKind::SshSftpFailed(format!("{detail} (at '{path}')")).into()
    }
}

/// Errors from the file handles come back as `io::Error`s; the original
/// SFTP error is recovered when it was wrapped, and the message inspected
/// otherwise.
fn map_io_error(error: std::io::Error, path: &str) -> crate::Error {
    if let Some(inner) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<SftpError>())
    {
        return map_sftp_error(inner.clone(), path);
    }
    match error.kind() {
        std::io::ErrorKind::TimedOut
        | std::io::ErrorKind::BrokenPipe
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::ConnectionAborted
        | std::io::ErrorKind::UnexpectedEof => {
            ErrorKind::SshDisconnected.into()
        }
        _ => {
            let message = error.to_string();
            message_error(&message, path)
                .unwrap_or_else(|| sftp_failed(&message, path))
        }
    }
}

fn sftp_err(path: &str) -> impl Fn(SftpError) -> crate::Error + '_ {
    move |error| map_sftp_error(error, path)
}

fn io_err(path: &str) -> impl Fn(std::io::Error) -> crate::Error + '_ {
    move |error| map_io_error(error, path)
}

fn is_not_found(error: &SftpError) -> bool {
    matches!(
        error,
        SftpError::Status(status) if status.status_code == StatusCode::NoSuchFile
    )
}

fn encode_strings(strings: &[&str]) -> Vec<u8> {
    let mut data = Vec::new();
    for string in strings {
        data.extend_from_slice(&(string.len() as u32).to_be_bytes());
        data.extend_from_slice(string.as_bytes());
    }
    data
}

fn temp_path(target: &str) -> String {
    let suffix = format!("{TEMP_MARKER}{:016x}", rand::random::<u64>());
    let (parent, name) = split_parent(target).unwrap_or(("/", target));
    let mut base = name;
    while base.len() > MAX_TEMP_BASE_BYTES {
        let mut end = MAX_TEMP_BASE_BYTES;
        while !base.is_char_boundary(end) {
            end -= 1;
        }
        base = &base[..end];
    }
    join_remote_path(parent, &format!("{base}{suffix}"))
}

const WINDOWS_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6",
    "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9",
];

/// The name a file of the server gets on this computer. A name this system
/// cannot store is renamed: its unsafe characters become `_`, so that one
/// odd name never blocks a download.
fn local_safe_name(name: &str) -> String {
    let unsafe_char = |c: char| {
        matches!(c, '/' | '\\' | '\0')
            || (cfg!(windows)
                && (matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')
                    || c.is_control()))
    };
    let mut safe: String = name
        .chars()
        .map(|c| if unsafe_char(c) { '_' } else { c })
        .collect();
    if cfg!(windows) {
        let kept = safe.trim_end_matches(['.', ' ']).len();
        let trailing = safe.len() - kept;
        safe.replace_range(kept.., &"_".repeat(trailing));
        let stem = safe.split('.').next().unwrap_or_default();
        if WINDOWS_DEVICE_NAMES
            .iter()
            .any(|device| device.eq_ignore_ascii_case(stem))
        {
            safe.insert(0, '_');
        }
    }
    if safe.is_empty() || safe == "." || safe == ".." {
        safe = "_".to_owned();
    }
    safe
}

/// Gives `name` a local name that no name in `taken` has, adding ` (2)`,
/// ` (3)` and so on to a name that two names of the server would share
/// after renaming.
fn unique_local_name(name: &str, taken: &mut HashSet<String>) -> String {
    let key = |name: &str| {
        if cfg!(windows) {
            name.to_lowercase()
        } else {
            name.to_owned()
        }
    };
    let base = local_safe_name(name);
    let mut candidate = base.clone();
    let mut number = 2;
    while !taken.insert(key(&candidate)) {
        candidate = format!("{base} ({number})");
        number += 1;
    }
    candidate
}

fn file_kind(attributes: &FileAttributes) -> EntryKind {
    match attributes.file_type() {
        FileType::Dir => EntryKind::Directory,
        FileType::Symlink => EntryKind::Symlink,
        FileType::File | FileType::Other => EntryKind::File,
    }
}

fn is_directory(attributes: &FileAttributes) -> bool {
    attributes.file_type() == FileType::Dir
}

struct Extensions {
    raw: Option<RawSftpSession>,
    posix_rename: bool,
}

/// The size and modification time of a remote file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStatus {
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: u64,
}

pub(crate) fn is_disconnected(error: &crate::Error) -> bool {
    matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::SshDisconnected)
    )
}

fn is_missing(error: &crate::Error) -> bool {
    matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::SshPathNotFound(_))
    )
}

/// A temporary file next to its future target, written first and renamed over
/// the target once complete.
struct PendingReplace {
    temp: String,
    target: String,
    mode: Option<u32>,
    file: RemoteFile,
}

/// The folders that uploads of many files have already checked or created,
/// with the absolute path each one has on the server.
#[derive(Default)]
pub struct UploadFolders {
    known: tokio::sync::Mutex<HashMap<String, String>>,
}

/// The hashes of a file read in full.
#[derive(Debug, Clone)]
pub struct FileDigest {
    pub sha1: String,
    pub sha512: String,
    /// The file's bytes, when it was small enough to keep.
    pub contents: Option<Vec<u8>>,
}

pub struct SftpClient {
    connection: Arc<SshConnection>,
    sftp: SftpSession,
    root: String,
    extensions: OnceCell<Extensions>,
    foreground: Arc<foreground::Foreground>,
}

impl RemoteEntry {
    pub fn is_file(&self) -> bool {
        matches!(self.kind, EntryKind::File | EntryKind::Symlink)
    }
}

impl SftpClient {
    fn sftp_config() -> SftpConfig {
        SftpConfig {
            request_timeout_secs: REQUEST_TIMEOUT_SECS,
            max_concurrent_reads: MAX_CONCURRENT_REQUESTS / 2,
            max_concurrent_writes: MAX_CONCURRENT_REQUESTS,
            ..SftpConfig::default()
        }
    }

    /// Opens SFTP on an authenticated connection and resolves `remote_root`,
    /// which must be an existing folder.
    pub async fn open(
        connection: Arc<SshConnection>,
        remote_root: &str,
    ) -> crate::Result<Self> {
        let sftp = connection
            .open_sftp_with_config(Self::sftp_config())
            .await?;
        let root = sftp
            .canonicalize(remote_root)
            .await
            .map_err(sftp_err(remote_root))?;
        let attributes = sftp
            .metadata(root.clone())
            .await
            .map_err(sftp_err(remote_root))?;
        if !is_directory(&attributes) {
            return Err(
                ErrorKind::SshNotADirectory(remote_root.to_owned()).into()
            );
        }
        Ok(Self {
            connection,
            sftp,
            root,
            extensions: OnceCell::new(),
            foreground: Arc::default(),
        })
    }

    /// Marks the session as serving a request a person waits for until the
    /// guard is dropped. Reads for digests pause meanwhile, so that the
    /// request is not queued behind them.
    pub fn foreground(&self) -> ForegroundGuard {
        self.foreground.begin()
    }

    pub fn is_closed(&self) -> bool {
        self.connection.is_closed()
    }

    /// Opens a tunnel from the SSH host to `host:port` over this session.
    pub async fn open_tunnel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<
        russh::ChannelStream<russh::client::Msg>,
        crate::ssh::connection::TunnelError,
    > {
        self.connection.open_tunnel(host, port).await
    }

    /// Runs a command on the host over this session.
    pub async fn exec(
        &self,
        command: &str,
        limits: crate::ssh::exec::ExecLimits,
        cancel: &CancellationToken,
    ) -> crate::Result<crate::ssh::exec::ExecOutput> {
        self.connection.exec(command, limits, cancel).await
    }

    /// Opens an interactive shell with a terminal on this session, starting in
    /// the server folder.
    pub async fn open_terminal(
        &self,
        cols: u32,
        rows: u32,
    ) -> crate::Result<russh::Channel<russh::client::Msg>> {
        self.connection.open_terminal(&self.root, cols, rows).await
    }

    /// Asks the host again what it offers. Answers that could not be found
    /// out keep their value from `known`.
    pub async fn probe_capabilities(
        &self,
        known: Option<crate::ssh::connection::SshCapabilities>,
    ) -> crate::ssh::connection::SshCapabilities {
        self.connection.probe_capabilities(known).await
    }

    pub async fn close(&self) {
        let _ = self.sftp.close().await;
        self.connection.disconnect().await;
    }

    async fn extensions(&self) -> &Extensions {
        self.extensions
            .get_or_init(|| async {
                match self.connection.open_raw_sftp(Self::sftp_config()).await {
                    Ok((raw, version)) => Extensions {
                        posix_rename: version
                            .extensions
                            .get(POSIX_RENAME)
                            .is_some_and(|value| value == "1"),
                        raw: Some(raw),
                    },
                    Err(_) => Extensions {
                        raw: None,
                        posix_rename: false,
                    },
                }
            })
            .await
    }

    /// Resolves a UI path to an absolute remote path, refusing anything that
    /// leaves the root. With `follow_last`, a final symlink is resolved too.
    async fn confine(
        &self,
        relative: &str,
        follow_last: bool,
    ) -> crate::Result<String> {
        let display = normalize_relative(relative)?;
        let absolute = resolve(&self.root, relative)?;
        if absolute == self.root {
            return Ok(absolute);
        }
        let Some((parent, name)) = split_parent(&absolute) else {
            return Ok(absolute);
        };
        let parent_display = split_parent(&display)
            .map_or("/", |(parent, _)| parent)
            .to_owned();

        let canonical_parent = match self.sftp.canonicalize(parent).await {
            Ok(canonical) => canonical,
            Err(error) => {
                let error = classify_sftp_error(error, &parent_display, false);
                return Err(self
                    .if_absent(error, parent, &parent_display)
                    .await);
            }
        };
        if !is_within(&self.root, &canonical_parent) {
            return Err(outside_root());
        }
        let path = join_remote_path(&canonical_parent, name);

        if follow_last
            && let Ok(attributes) = self.sftp.symlink_metadata(&path).await
            && attributes.file_type() == FileType::Symlink
        {
            let target = self
                .sftp
                .canonicalize(path.clone())
                .await
                .map_err(sftp_err(&display))?;
            if !is_within(&self.root, &target) {
                return Err(outside_root());
            }
            return Ok(target);
        }
        Ok(path)
    }

    /// Like [`Self::confine`] for an item that is about to be created: its
    /// name is validated and it must not be the root.
    async fn confine_new(&self, relative: &str) -> crate::Result<String> {
        let display = normalize_relative(relative)?;
        let Some((_, name)) = split_parent(&display) else {
            return Err(invalid("the server folder itself cannot be changed"));
        };
        validate_entry_name(name)?;
        self.confine(relative, false).await
    }

    async fn lstat_opt(
        &self,
        path: &str,
        display: &str,
    ) -> crate::Result<Option<FileAttributes>> {
        match self.sftp.symlink_metadata(path).await {
            Ok(attributes) => Ok(Some(attributes)),
            Err(error) if is_not_found(&error) => Ok(None),
            Err(error) => {
                let error = classify_sftp_error(error, display, false);
                let error = self.if_absent(error, path, display).await;
                if is_missing(&error) {
                    Ok(None)
                } else {
                    Err(error)
                }
            }
        }
    }

    /// Some hosts answer a request about a path that does not exist with a
    /// plain failure instead of "no such file". This turns such an `error`
    /// into [`ErrorKind::SshPathNotFound`] when `path` is not in the listing
    /// of its folder, and returns it as it is otherwise, so that a failure
    /// that has another cause is not taken for a missing path.
    async fn if_absent(
        &self,
        error: crate::Error,
        path: &str,
        display: &str,
    ) -> crate::Error {
        let plain_failure = matches!(
            error.downcast_ref::<ErrorKind>(),
            Some(ErrorKind::SshSftpFailed(_))
        );
        if !plain_failure {
            return error;
        }
        if self.is_absent(path).await {
            return ErrorKind::SshPathNotFound(display.to_owned()).into();
        }
        let shown = display;
        tracing::debug!(
            "the SFTP server answered with a plain failure for '{}', which exists: {}",
            shown,
            error
        );
        error
    }

    /// Whether `path` is missing from the listing of its folder, or the
    /// folder itself is missing from its own. Only listings of folders that
    /// can be read are trusted.
    async fn is_absent(&self, path: &str) -> bool {
        let mut current = path.to_owned();
        while let Some((parent, name)) = split_parent(&current) {
            if let Ok(entries) = self.sftp.read_dir(parent.to_owned()).await {
                return !entries
                    .into_iter()
                    .any(|entry| entry.file_name() == name);
            }
            current = parent.to_owned();
        }
        false
    }

    async fn ensure_absent(
        &self,
        path: &str,
        display: &str,
    ) -> crate::Result<()> {
        if self.lstat_opt(path, display).await?.is_some() {
            return Err(ErrorKind::SshPathExists(display.to_owned()).into());
        }
        Ok(())
    }

    async fn describe(
        &self,
        directory_display: &str,
        directory: &str,
        name: String,
        attributes: FileAttributes,
    ) -> RemoteEntry {
        let mut kind = file_kind(&attributes);
        let mut target = None;
        if kind == EntryKind::Symlink {
            let path = join_remote_path(directory, &name);
            target = self.sftp.read_link(path.clone()).await.ok();
            if let Ok(resolved) = self.sftp.canonicalize(path).await
                && is_within(&self.root, &resolved)
                && let Ok(resolved_attributes) =
                    self.sftp.metadata(resolved).await
                && is_directory(&resolved_attributes)
            {
                kind = EntryKind::Directory;
            }
        }
        let modified = u64::from(attributes.mtime.unwrap_or(0));
        RemoteEntry {
            path: join_remote_path(directory_display, &name),
            size: (kind != EntryKind::Directory).then(|| attributes.len()),
            modified,
            created: modified,
            permissions: attributes.permissions.map(|mode| mode & 0o7777),
            target,
            kind,
            name,
        }
    }

    /// Lists a folder: folders first, then files, each by name.
    pub async fn list(
        &self,
        relative: &str,
    ) -> crate::Result<Vec<RemoteEntry>> {
        let display = normalize_relative(relative)?;
        let directory = self.confine(relative, true).await?;
        let entries = match self.sftp.read_dir(directory.clone()).await {
            Ok(entries) => entries,
            Err(error) => {
                let error = classify_sftp_error(error, &display, false);
                return Err(self.if_absent(error, &directory, &display).await);
            }
        };

        let mut items: Vec<RemoteEntry> = stream::iter(entries)
            .map(|entry| {
                let name = entry.file_name();
                let attributes = entry.metadata();
                self.describe(&display, &directory, name, attributes)
            })
            .buffered(LOOKUP_CONCURRENCY)
            .collect()
            .await;
        items.sort_by(|a, b| {
            let a_dir = a.kind == EntryKind::Directory;
            let b_dir = b.kind == EntryKind::Directory;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(items)
    }

    /// Like [`Self::list`], but a folder that does not exist is empty.
    pub async fn list_if_exists(
        &self,
        relative: &str,
    ) -> crate::Result<Vec<RemoteEntry>> {
        match self.list(relative).await {
            Err(error)
                if matches!(
                    error.downcast_ref::<ErrorKind>(),
                    Some(
                        ErrorKind::SshPathNotFound(_)
                            | ErrorKind::SshNotADirectory(_)
                    )
                ) =>
            {
                Ok(Vec::new())
            }
            result => result,
        }
    }

    pub async fn create_file(&self, relative: &str) -> crate::Result<()> {
        let display = normalize_relative(relative)?;
        let path = self.confine_new(relative).await?;
        self.ensure_absent(&path, &display).await?;
        let file = self
            .sftp
            .open_with_flags(
                path,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
            )
            .await
            .map_err(sftp_err(&display))?;
        file.close().await.map_err(io_err(&display))
    }

    pub async fn create_dir(&self, relative: &str) -> crate::Result<()> {
        let display = normalize_relative(relative)?;
        let path = self.confine_new(relative).await?;
        self.ensure_absent(&path, &display).await?;
        self.sftp.create_dir(path).await.map_err(sftp_err(&display))
    }

    /// Creates `relative` as a folder unless a folder is already there.
    pub async fn ensure_dir(&self, relative: &str) -> crate::Result<String> {
        let display = normalize_relative(relative)?;
        let path = self.confine(relative, true).await?;
        match self.lstat_opt(&path, &display).await? {
            Some(attributes) if is_directory(&attributes) => Ok(path),
            Some(_) => Err(ErrorKind::SshNotADirectory(display).into()),
            None => {
                self.sftp
                    .create_dir(path.clone())
                    .await
                    .map_err(sftp_err(&display))?;
                Ok(path)
            }
        }
    }

    /// Renames or moves an item. An existing destination is never replaced.
    pub async fn rename(
        &self,
        source: &str,
        destination: &str,
    ) -> crate::Result<()> {
        let source_display = normalize_relative(source)?;
        let destination_display = normalize_relative(destination)?;
        if source_display == "/" {
            return Err(invalid(
                "the server folder itself cannot be renamed or moved",
            ));
        }
        if is_within(&source_display, &destination_display) {
            return Err(invalid("an item cannot be moved into itself"));
        }
        let source_path = self.confine(source, false).await?;
        let destination_path = self.confine_new(destination).await?;
        self.ensure_absent(&destination_path, &destination_display)
            .await?;
        self.sftp
            .rename(source_path, destination_path)
            .await
            .map_err(sftp_err(&source_display))
    }

    /// Deletes a file, or a folder with everything in it when `recursive`.
    /// Symlinks are removed themselves, never followed. Returns how many
    /// items were removed.
    pub async fn delete(
        &self,
        relative: &str,
        recursive: bool,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<u64> {
        let display = normalize_relative(relative)?;
        if display == "/" {
            return Err(invalid("the server folder itself cannot be deleted"));
        }
        let path = self.confine(relative, false).await?;
        let attributes = self
            .sftp
            .symlink_metadata(path.clone())
            .await
            .map_err(sftp_err(&display))?;
        let tracker = Tracker::new(progress, 0, 0);

        if is_directory(&attributes) {
            if recursive {
                self.delete_tree(path, display, &tracker, cancel).await?;
            } else {
                let entries = self
                    .sftp
                    .read_dir(path.clone())
                    .await
                    .map_err(sftp_err(&display))?;
                if entries.count() > 0 {
                    return Err(ErrorKind::SshSftpFailed(format!(
                        "{display} is not empty"
                    ))
                    .into());
                }
                self.sftp
                    .remove_dir(path)
                    .await
                    .map_err(sftp_err(&display))?;
                tracker.file_done();
            }
        } else {
            self.sftp
                .remove_file(path)
                .await
                .map_err(sftp_err(&display))?;
            tracker.file_done();
        }
        Ok(tracker.finish().files)
    }

    fn delete_tree<'a>(
        &'a self,
        path: String,
        display: String,
        tracker: &'a Arc<Tracker>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, crate::Result<()>> {
        Box::pin(async move {
            check_cancelled(cancel)?;
            tracker.file_started(&display);
            let entries = self
                .sftp
                .read_dir(path.clone())
                .await
                .map_err(sftp_err(&display))?;

            let mut files = Vec::new();
            let mut directories = Vec::new();
            for entry in entries {
                let name = entry.file_name();
                let child = (
                    join_remote_path(&path, &name),
                    join_remote_path(&display, &name),
                );
                if entry.file_type() == FileType::Dir {
                    directories.push(child);
                } else {
                    files.push(child);
                }
            }

            stream::iter(files)
                .map(|(child, child_display)| async move {
                    check_cancelled(cancel)?;
                    self.sftp
                        .remove_file(child)
                        .await
                        .map_err(sftp_err(&child_display))?;
                    tracker.file_done();
                    Ok::<_, crate::Error>(())
                })
                .buffer_unordered(DELETE_CONCURRENCY)
                .try_collect::<()>()
                .await?;

            for (child, child_display) in directories {
                self.delete_tree(child, child_display, tracker, cancel)
                    .await?;
            }

            self.sftp
                .remove_dir(path)
                .await
                .map_err(sftp_err(&display))?;
            tracker.file_done();
            Ok(())
        })
    }

    /// Resolves a file to read, following a final symlink, and refuses a
    /// folder. Returns the UI path, the remote path and the attributes.
    async fn stat_regular(
        &self,
        relative: &str,
    ) -> crate::Result<(String, String, FileAttributes)> {
        let display = normalize_relative(relative)?;
        let path = self.confine(relative, true).await?;
        let attributes = match self.sftp.metadata(path.clone()).await {
            Ok(attributes) => attributes,
            Err(error) => {
                let error = classify_sftp_error(error, &display, false);
                return Err(self.if_absent(error, &path, &display).await);
            }
        };
        if is_directory(&attributes) {
            return Err(invalid("a folder cannot be opened as a file"));
        }
        Ok((display, path, attributes))
    }

    async fn open_for_read(&self, relative: &str) -> crate::Result<RemoteFile> {
        let display = normalize_relative(relative)?;
        let path = self.confine(relative, true).await?;
        self.sftp.open(path).await.map_err(sftp_err(&display))
    }

    /// Reads a file for the editor. Files over `max_len` bytes are refused
    /// with [`ErrorKind::SshFileTooLarge`].
    pub async fn read_limited(
        &self,
        relative: &str,
        max_len: u64,
    ) -> crate::Result<Vec<u8>> {
        let (display, path, attributes) = self.stat_regular(relative).await?;
        let size = attributes.len();
        if size > max_len {
            return Err(
                ErrorKind::SshFileTooLarge { size, max: max_len }.into()
            );
        }
        let mut file =
            self.sftp.open(path).await.map_err(sftp_err(&display))?;

        let mut contents = Vec::with_capacity(size as usize);
        (&mut file)
            .take(max_len.saturating_add(1))
            .read_to_end(&mut contents)
            .await
            .map_err(io_err(&display))?;
        let _ = file.close().await;
        if contents.len() as u64 > max_len {
            return Err(ErrorKind::SshFileTooLarge {
                size: contents.len() as u64,
                max: max_len,
            }
            .into());
        }
        Ok(contents)
    }

    /// The size and modification time of a file, or `None` when it does not
    /// exist.
    pub async fn file_status(
        &self,
        relative: &str,
    ) -> crate::Result<Option<FileStatus>> {
        let display = normalize_relative(relative)?;
        let path = match self.confine(relative, true).await {
            Ok(path) => path,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let attributes = match self.sftp.metadata(path.clone()).await {
            Ok(attributes) => attributes,
            Err(error) if is_not_found(&error) => return Ok(None),
            Err(error) => {
                let error = classify_sftp_error(error, &display, false);
                let error = self.if_absent(error, &path, &display).await;
                return if is_missing(&error) {
                    Ok(None)
                } else {
                    Err(error)
                };
            }
        };
        if is_directory(&attributes) {
            return Err(invalid("a folder cannot be opened as a file"));
        }
        Ok(Some(FileStatus {
            size: attributes.len(),
            modified: u64::from(attributes.mtime.unwrap_or(0)),
        }))
    }

    /// Reads up to `len` bytes of a file starting at `offset`. Reading past
    /// the end returns fewer bytes, or none.
    pub async fn read_range(
        &self,
        relative: &str,
        offset: u64,
        len: u64,
    ) -> crate::Result<Vec<u8>> {
        let display = normalize_relative(relative)?;
        let mut file = self.open_for_read(relative).await?;
        file.seek(SeekFrom::Start(offset))
            .await
            .map_err(io_err(&display))?;

        let mut contents = Vec::with_capacity(len.min(1024 * 1024) as usize);
        (&mut file)
            .take(len)
            .read_to_end(&mut contents)
            .await
            .map_err(io_err(&display))?;
        let _ = file.close().await;
        Ok(contents)
    }

    /// Reads a whole file once to compute its SHA-1 and SHA-512, reporting
    /// the bytes read so far through `on_bytes`. Files up to `keep_up_to`
    /// bytes are also returned, so that the caller can inspect them without
    /// reading them again.
    pub async fn digest_file(
        &self,
        relative: &str,
        keep_up_to: u64,
        cancel: &CancellationToken,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
    ) -> crate::Result<FileDigest> {
        self.foreground.wait_idle(cancel).await?;
        let (display, path, attributes) = self.stat_regular(relative).await?;
        let keep = attributes.len() <= keep_up_to;
        let mut file =
            self.sftp.open(path).await.map_err(sftp_err(&display))?;

        let mut sha1 = sha1_smol::Sha1::new();
        let mut sha512 = <sha2::Sha512 as sha2::Digest>::new();
        let mut kept = Vec::new();
        let mut buffer = vec![0u8; TRANSFER_BUFFER_BYTES];
        loop {
            self.foreground.wait_idle(cancel).await?;
            let read = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(cancelled()),
                read = file.read(&mut buffer) => read.map_err(io_err(&display))?,
            };
            if read == 0 {
                break;
            }
            sha1.update(&buffer[..read]);
            sha2::Digest::update(&mut sha512, &buffer[..read]);
            if keep {
                kept.extend_from_slice(&buffer[..read]);
            }
            on_bytes(read as u64);
        }
        let _ = file.close().await;
        Ok(FileDigest {
            sha1: sha1.digest().to_string(),
            sha512: crate::util::content_hash::encode_hex(
                sha2::Digest::finalize(sha512).as_slice(),
            ),
            contents: keep.then_some(kept),
        })
    }

    /// Replaces the contents of a file without ever leaving it half
    /// written: the data goes to a temporary file in the same folder, which
    /// is renamed over the target once complete. The target keeps its
    /// permissions.
    pub async fn write_file(
        &self,
        relative: &str,
        contents: &[u8],
    ) -> crate::Result<()> {
        self.write_file_with_mode(relative, contents, None).await
    }

    /// Like [`Self::write_file`], giving the file `mode` when it is created.
    /// Without a mode the file keeps the permissions of the one it replaces.
    pub async fn write_file_with_mode(
        &self,
        relative: &str,
        contents: &[u8],
        mode: Option<u32>,
    ) -> crate::Result<()> {
        let display = normalize_relative(relative)?;
        validate_new_target(&display)?;
        let target = self.confine(relative, true).await?;
        self.write_replacing(&target, &display, mode, contents)
            .await
    }

    /// Starts replacing `target`, giving the new file `mode` when it is set.
    /// Without it the file keeps the permissions of the one it replaces. A
    /// symlink in the way is replaced itself, never followed, and its
    /// permissions are not taken over.
    async fn begin_replace(
        &self,
        target: &str,
        display: &str,
        mode: Option<u32>,
    ) -> crate::Result<PendingReplace> {
        let existing = self.lstat_opt(target, display).await?;
        self.begin_replace_over(target, display, mode, existing)
            .await
    }

    /// Like [`Self::begin_replace`], for a caller that has already looked at
    /// what is at `target`.
    async fn begin_replace_over(
        &self,
        target: &str,
        display: &str,
        mode: Option<u32>,
        existing: Option<FileAttributes>,
    ) -> crate::Result<PendingReplace> {
        let kept = match &existing {
            Some(attributes) if is_directory(attributes) => {
                return Err(ErrorKind::SshPathExists(display.to_owned()).into());
            }
            Some(attributes) if attributes.file_type() == FileType::Symlink => {
                None
            }
            Some(attributes) => {
                attributes.permissions.map(|mode| mode & 0o7777)
            }
            None => None,
        };
        let mode = mode.or(kept);

        let temp = temp_path(target);
        let attributes = FileAttributes {
            permissions: mode,
            ..FileAttributes::empty()
        };
        let file = self
            .sftp
            .open_with_flags_and_attributes(
                temp.clone(),
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                attributes,
            )
            .await
            .map_err(sftp_err(display))?;
        Ok(PendingReplace {
            temp,
            target: target.to_owned(),
            mode,
            file,
        })
    }

    /// Writes a file through a temporary name, so that the file on the server
    /// is never left half written. See [`Self::begin_replace`] for `mode`.
    async fn write_replacing(
        &self,
        path: &str,
        display: &str,
        mode: Option<u32>,
        contents: &[u8],
    ) -> crate::Result<()> {
        let mut pending = self.begin_replace(path, display, mode).await?;
        let written = pending
            .file
            .write_all(contents)
            .await
            .map_err(io_err(display));
        match written {
            Ok(()) => self.finish_replace(pending, display).await,
            Err(error) => {
                self.abort_replace(pending).await;
                Err(error)
            }
        }
    }

    async fn abort_replace(&self, pending: PendingReplace) {
        let PendingReplace { temp, file, .. } = pending;
        drop(file);
        let _ = self.sftp.remove_file(temp).await;
    }

    async fn finish_replace(
        &self,
        pending: PendingReplace,
        display: &str,
    ) -> crate::Result<()> {
        let PendingReplace {
            temp,
            target,
            mode,
            mut file,
        } = pending;

        let synced = async {
            file.flush().await.map_err(io_err(display))?;
            if let Some(mode) = mode {
                let attributes = FileAttributes {
                    permissions: Some(mode),
                    ..FileAttributes::empty()
                };
                let _ = file.set_metadata(attributes).await;
            }
            file.close().await.map_err(io_err(display))
        }
        .await;
        if let Err(error) = synced {
            let _ = self.sftp.remove_file(temp).await;
            return Err(error);
        }

        match self.rename_over(&temp, &target, display).await {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.sftp.remove_file(temp).await;
                Err(error)
            }
        }
    }

    /// Moves `temp` over `target`, atomically when the server offers
    /// `posix-rename@openssh.com`, otherwise by removing the target first.
    async fn rename_over(
        &self,
        temp: &str,
        target: &str,
        display: &str,
    ) -> crate::Result<()> {
        let extensions = self.extensions().await;
        if extensions.posix_rename
            && let Some(raw) = &extensions.raw
        {
            let reply = raw
                .extended(POSIX_RENAME, encode_strings(&[temp, target]))
                .await
                .map_err(sftp_err(display))?;
            return match reply {
                Packet::Status(status)
                    if status.status_code == StatusCode::Ok =>
                {
                    Ok(())
                }
                Packet::Status(status) => {
                    Err(map_sftp_error(SftpError::Status(status), display))
                }
                _ => Err(ErrorKind::SshSftpFailed(
                    "unexpected reply to a rename".into(),
                )
                .into()),
            };
        }

        match self.sftp.rename(temp.to_owned(), target.to_owned()).await {
            Ok(()) => Ok(()),
            Err(first_error) => {
                if self.lstat_opt(target, display).await?.is_none() {
                    return Err(map_sftp_error(first_error, display));
                }
                self.sftp
                    .remove_file(target.to_owned())
                    .await
                    .map_err(sftp_err(display))?;
                self.sftp
                    .rename(temp.to_owned(), target.to_owned())
                    .await
                    .map_err(|error| {
                        let error = map_sftp_error(error, display);
                        ErrorKind::SshSftpFailed(format!(
                            "{error}; the new contents were kept as {temp}"
                        ))
                        .into()
                    })
            }
        }
    }

    /// Uploads local files and folders into the remote folder
    /// `remote_directory`. Folders are copied with their contents; local
    /// symlinks are skipped. Each file is written to a temporary name first,
    /// so a failed or cancelled upload never leaves a partial file.
    pub async fn upload(
        &self,
        sources: Vec<PathBuf>,
        remote_directory: &str,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<TransferSummary> {
        let remote_directory = normalize_relative(remote_directory)?;
        let target_directory = remote_directory.clone();
        let plan = tokio::task::spawn_blocking(move || {
            plan_upload(&sources, &target_directory)
        })
        .await??;

        self.ensure_dir(&remote_directory).await?;
        let tracker =
            Tracker::new(progress, plan.bytes, plan.files.len() as u64);
        for directory in &plan.directories {
            check_cancelled(cancel)?;
            self.ensure_dir(directory).await?;
        }

        let tracker_ref = &tracker;
        run_concurrently(plan.files, cancel, |job, cancel| async move {
            self.upload_file(&job, tracker_ref, &cancel).await
        })
        .await?;
        Ok(tracker.finish())
    }

    async fn upload_file(
        &self,
        job: &UploadFile,
        tracker: &Tracker,
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        check_cancelled(cancel)?;
        let display = &job.remote;
        tracker.file_started(display);
        let target = self.confine(display, true).await?;
        let existing = self.lstat_opt(&target, display).await?;
        self.upload_over(job, &target, existing, tracker, cancel)
            .await
    }

    /// Copies `job.local` over `target`, which is the confined path of
    /// `job.remote` and holds `existing`.
    async fn upload_over(
        &self,
        job: &UploadFile,
        target: &str,
        existing: Option<FileAttributes>,
        tracker: &Tracker,
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        let display = &job.remote;
        let mut local = tokio::fs::File::open(&job.local)
            .await
            .map_err(local_error)?;
        let mut pending = self
            .begin_replace_over(target, display, None, existing)
            .await?;

        let copied = copy_cancellable(
            &mut local,
            &mut pending.file,
            local_error,
            io_err(display),
            tracker,
            cancel,
        )
        .await;
        match copied {
            Ok(()) => self.finish_replace(pending, display).await?,
            Err(error) => {
                self.abort_replace(pending).await;
                return Err(error);
            }
        }
        tracker.file_done();
        Ok(())
    }

    /// Uploads the local file `local` to the exact remote path `remote`,
    /// replacing a file that is there. The data goes to a temporary name
    /// first, so a failed or cancelled upload never leaves a partial file.
    /// The folder of `remote` must exist.
    pub async fn upload_file_as(
        &self,
        local: &Path,
        remote: &str,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<u64> {
        let display = normalize_relative(remote)?;
        validate_new_target(&display)?;
        let size = tokio::fs::metadata(local).await.map_err(local_error)?.len();
        let tracker = Tracker::new(progress, size, 1);
        let job = UploadFile {
            local: local.to_path_buf(),
            remote: display,
        };
        self.upload_file(&job, &tracker, cancel).await?;
        tracker.finish();
        Ok(size)
    }

    /// Like [`Self::upload_file_as`], for putting many files on the server at
    /// once: the folder of the file is created when it is missing and checked
    /// only the first time `folders` sees it, so a file costs the requests
    /// that write it and nothing else. Uploads may run side by side.
    pub async fn upload_file_into(
        &self,
        folders: &UploadFolders,
        local: &Path,
        remote: &str,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<u64> {
        check_cancelled(cancel)?;
        let display = normalize_relative(remote)?;
        validate_new_target(&display)?;
        let (parent, name) = split_parent(&display).ok_or_else(|| {
            invalid("the server folder itself cannot be changed")
        })?;
        let size = tokio::fs::metadata(local).await.map_err(local_error)?.len();
        let tracker = Tracker::new(progress, size, 1);
        tracker.file_started(&display);

        let directory = self.known_folder(folders, parent).await?;
        let mut target = join_remote_path(&directory, name);
        let mut existing = self.lstat_opt(&target, &display).await?;
        if existing.as_ref().is_some_and(|attributes| {
            attributes.file_type() == FileType::Symlink
        }) {
            target = self.confine(&display, true).await?;
            existing = self.lstat_opt(&target, &display).await?;
        }
        let job = UploadFile {
            local: local.to_path_buf(),
            remote: display.clone(),
        };
        self.upload_over(&job, &target, existing, &tracker, cancel)
            .await?;
        tracker.finish();
        Ok(size)
    }

    /// The absolute path of the folder `display`, creating it and the folders
    /// above it when they are missing. What was checked or created once is
    /// remembered in `folders`.
    async fn known_folder(
        &self,
        folders: &UploadFolders,
        display: &str,
    ) -> crate::Result<String> {
        let mut known = folders.known.lock().await;
        let mut current = String::new();
        let mut resolved = self.root.clone();
        for segment in segments(display)? {
            current = format!("{current}/{segment}");
            resolved = match known.get(&current) {
                Some(path) => path.clone(),
                None => {
                    let path = self.ensure_dir(&current).await?;
                    known.insert(current.clone(), path.clone());
                    path
                }
            };
        }
        Ok(resolved)
    }

    /// Downloads a file to the local path `destination`, or a folder with
    /// everything in it into the local folder `destination`. Remote symlinks
    /// inside a folder are skipped.
    pub async fn download(
        &self,
        relative: &str,
        destination: &Path,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<TransferSummary> {
        let display = normalize_relative(relative)?;
        let path = self.confine(relative, true).await?;
        let attributes = self
            .sftp
            .metadata(path.clone())
            .await
            .map_err(sftp_err(&display))?;

        if !is_directory(&attributes) {
            let tracker = Tracker::new(progress, attributes.len(), 1);
            self.download_file(&path, &display, destination, &tracker, cancel)
                .await?;
            return Ok(tracker.finish());
        }

        let plan = self.plan_download(path, display).await?;
        tokio::fs::create_dir_all(destination)
            .await
            .map_err(local_error)?;
        let tracker = Tracker::new(
            progress,
            plan.files.iter().map(|file| file.size).sum(),
            plan.files.len() as u64,
        );
        for components in &plan.directories {
            check_cancelled(cancel)?;
            tokio::fs::create_dir_all(join_local(destination, components))
                .await
                .map_err(local_error)?;
        }

        let tracker_ref = &tracker;
        run_concurrently(plan.files, cancel, |file, cancel| async move {
            let local = join_local(destination, &file.components);
            self.download_file(
                &file.remote,
                &file.display,
                &local,
                tracker_ref,
                &cancel,
            )
            .await
        })
        .await?;
        Ok(tracker.finish())
    }

    async fn plan_download(
        &self,
        root: String,
        root_display: String,
    ) -> crate::Result<DownloadPlan> {
        let mut plan = DownloadPlan::default();
        let mut pending = vec![(root, root_display, Vec::<String>::new())];
        while let Some((path, display, components)) = pending.pop() {
            let entries = self
                .sftp
                .read_dir(path.clone())
                .await
                .map_err(sftp_err(&display))?;
            let mut taken = HashSet::new();
            for entry in entries {
                let name = entry.file_name();
                let mut child_components = components.clone();
                child_components.push(unique_local_name(&name, &mut taken));
                let child = join_remote_path(&path, &name);
                let child_display = join_remote_path(&display, &name);
                match entry.file_type() {
                    FileType::Dir => {
                        plan.directories.push(child_components.clone());
                        pending.push((child, child_display, child_components));
                    }
                    FileType::File => plan.files.push(DownloadFile {
                        size: entry.metadata().len(),
                        remote: child,
                        display: child_display,
                        components: child_components,
                    }),
                    FileType::Symlink | FileType::Other => {}
                }
            }
        }
        Ok(plan)
    }

    async fn download_file(
        &self,
        remote_path: &str,
        display: &str,
        local_path: &Path,
        tracker: &Tracker,
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        check_cancelled(cancel)?;
        tracker.file_started(display);
        let mut remote = self
            .sftp
            .open(remote_path.to_owned())
            .await
            .map_err(sftp_err(display))?;
        let part = part_path(local_path);
        let mut local =
            tokio::fs::File::create(&part).await.map_err(local_error)?;

        let copied = copy_cancellable(
            &mut remote,
            &mut local,
            io_err(display),
            local_error,
            tracker,
            cancel,
        )
        .await;
        let finished = match copied {
            Ok(()) => {
                async {
                    local.flush().await.map_err(local_error)?;
                    drop(local);
                    tokio::fs::rename(&part, local_path)
                        .await
                        .map_err(local_error)
                }
                .await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = finished {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(error);
        }
        let _ = remote.close().await;
        tracker.file_done();
        Ok(())
    }

    /// Lists the entries of a remote zip archive and which of them already
    /// exist below `target_directory`, without downloading the archive.
    pub async fn extract_dry_run(
        &self,
        zip: &str,
        target_directory: &str,
    ) -> crate::Result<ExtractReport> {
        let (_, plan) = self.plan_extraction(zip).await?;
        let conflicts =
            self.find_conflicts(target_directory, &plan.entries).await?;
        Ok(ExtractReport {
            conflicting_files: conflicts,
            files: plan.files,
            bytes: plan.bytes,
            written: Vec::new(),
        })
    }

    /// Extracts a remote zip archive into `target_directory`, which is
    /// created when missing. The archive is fetched to a temporary local file
    /// first, so reading it costs one sequential download instead of a
    /// round trip per entry.
    pub async fn extract(
        self: &Arc<Self>,
        zip: &str,
        target_directory: &str,
        overwrite: bool,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<ExtractReport> {
        let zip_display = normalize_relative(zip)?;
        let (archive_size, plan) = self.plan_extraction(zip).await?;
        let conflicts = if overwrite {
            Vec::new()
        } else {
            self.find_conflicts(target_directory, &plan.entries).await?
        };

        let tracker =
            Tracker::new(progress, archive_size + plan.bytes, plan.files);
        let local = self
            .fetch_to_temp(zip, &zip_display, &tracker, cancel)
            .await?;

        let target = self.ensure_dir(target_directory).await?;
        let target_display = normalize_relative(target_directory)?;
        let this = self.clone();
        let handle = Handle::current();
        let cancel = cancel.clone();
        let skip: HashSet<String> = conflicts.into_iter().collect();
        let written = plan
            .entries
            .iter()
            .filter(|entry| !entry.is_directory)
            .map(|entry| entry.path_in(&target_display))
            .filter(|path| !skip.contains(path))
            .collect();
        let extraction = Extraction {
            client: this,
            handle,
            tracker: tracker.clone(),
            cancel,
            target,
            target_display,
            skip,
            restore: false,
        };
        tokio::task::spawn_blocking(move || extraction.run(local)).await??;
        let summary = tracker.finish();
        Ok(ExtractReport {
            conflicting_files: Vec::new(),
            files: plan.files,
            bytes: summary.bytes.saturating_sub(archive_size),
            written,
        })
    }

    async fn plan_extraction(
        &self,
        zip: &str,
    ) -> crate::Result<(u64, ArchivePlan)> {
        let display = normalize_relative(zip)?;
        let file = self.open_for_read(zip).await?;
        let size = file.metadata().await.map_err(sftp_err(&display))?.len();
        let reader = BlockingRemoteFile {
            handle: Handle::current(),
            file,
        };
        let plan = tokio::task::spawn_blocking(move || {
            let mut archive =
                ZipArchive::new(std::io::BufReader::with_capacity(
                    TRANSFER_BUFFER_BYTES,
                    reader,
                ))
                .map_err(archive_error)?;
            plan_archive(&mut archive, false)
        })
        .await??;
        Ok((size, plan))
    }

    async fn fetch_to_temp(
        &self,
        zip: &str,
        display: &str,
        tracker: &Tracker,
        cancel: &CancellationToken,
    ) -> crate::Result<std::fs::File> {
        let mut remote = self.open_for_read(zip).await?;
        tracker.file_started(display);
        let mut local = tokio::fs::File::from_std(
            tempfile::tempfile().map_err(local_error)?,
        );
        copy_cancellable(
            &mut remote,
            &mut local,
            io_err(display),
            local_error,
            tracker,
            cancel,
        )
        .await?;
        let _ = remote.close().await;
        local.flush().await.map_err(local_error)?;
        local.rewind().await.map_err(local_error)?;
        Ok(local.into_std().await)
    }

    async fn find_conflicts(
        &self,
        target_directory: &str,
        entries: &[ArchiveEntry],
    ) -> crate::Result<Vec<String>> {
        let target_display = normalize_relative(target_directory)?;
        let Ok(target) = self.confine(target_directory, true).await else {
            return Ok(Vec::new());
        };
        if self
            .lstat_opt(&target, &target_display)
            .await?
            .is_none_or(|attributes| !is_directory(&attributes))
        {
            return Ok(Vec::new());
        }

        let candidates: Vec<(String, String)> = entries
            .iter()
            .filter(|entry| !entry.is_directory)
            .map(|entry| {
                let display = entry
                    .components
                    .iter()
                    .fold(target_display.clone(), |path, part| {
                        join_remote_path(&path, part)
                    });
                let path = entry
                    .components
                    .iter()
                    .fold(target.clone(), |path, part| {
                        join_remote_path(&path, part)
                    });
                (display, path)
            })
            .collect();
        let existing: Vec<Option<String>> = stream::iter(candidates)
            .map(|(display, path)| async move {
                match self.sftp.symlink_metadata(path).await {
                    Ok(_) => Ok(Some(display)),
                    Err(error) if is_not_found(&error) => Ok(None),
                    Err(error) => Err(map_sftp_error(error, &display)),
                }
            })
            .buffered(LOOKUP_CONCURRENCY)
            .try_collect()
            .await?;
        Ok(existing.into_iter().flatten().collect())
    }
}

fn validate_new_target(display: &str) -> crate::Result<()> {
    match split_parent(display) {
        Some((_, name)) => validate_entry_name(name).map(|_| ()),
        None => Err(invalid("the server folder itself cannot be changed")),
    }
}

/// Runs `work` for every item, [`FILE_CONCURRENCY`] at a time. The first
/// failure cancels the others; a real error wins over the cancellations it
/// caused.
async fn run_concurrently<T, F, Fut>(
    items: Vec<T>,
    cancel: &CancellationToken,
    work: F,
) -> crate::Result<()>
where
    F: Fn(T, CancellationToken) -> Fut,
    Fut: Future<Output = crate::Result<()>>,
{
    run_bounded(items, FILE_CONCURRENCY, cancel, work).await.1
}

/// Runs `work` for every item, `limit` at a time, and returns what finished
/// along with how the whole run ended. The first failure cancels the items
/// still running, which are waited for; a real error wins over the
/// cancellations it caused.
pub(crate) async fn run_bounded<T, R, F, Fut>(
    items: Vec<T>,
    limit: usize,
    cancel: &CancellationToken,
    work: F,
) -> (Vec<R>, crate::Result<()>)
where
    F: Fn(T, CancellationToken) -> Fut,
    Fut: Future<Output = crate::Result<R>>,
{
    let inner = cancel.child_token();
    let results: Vec<crate::Result<R>> = stream::iter(items)
        .map(|item| {
            let inner = inner.clone();
            let task = work(item, inner.clone());
            async move {
                let result = task.await;
                if result.is_err() {
                    inner.cancel();
                }
                result
            }
        })
        .buffer_unordered(limit.max(1))
        .collect()
        .await;
    let mut finished = Vec::new();
    let mut failures = Vec::new();
    for result in results {
        match result {
            Ok(value) => finished.push(value),
            Err(error) => failures.push(Err(error)),
        }
    }
    (finished, first_error(failures))
}

fn first_error(results: Vec<crate::Result<()>>) -> crate::Result<()> {
    let mut was_cancelled = false;
    for result in results {
        if let Err(error) = result {
            if matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::SshCancelled)
            ) {
                was_cancelled = true;
            } else {
                return Err(error);
            }
        }
    }
    if was_cancelled {
        Err(cancelled())
    } else {
        Ok(())
    }
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    path.with_file_name(name)
}

fn join_local(base: &Path, components: &[String]) -> PathBuf {
    components
        .iter()
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

async fn copy_cancellable<R, W>(
    from: &mut R,
    to: &mut W,
    from_error: impl Fn(std::io::Error) -> crate::Error,
    to_error: impl Fn(std::io::Error) -> crate::Error,
    tracker: &Tracker,
    cancel: &CancellationToken,
) -> crate::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0u8; TRANSFER_BUFFER_BYTES];
    loop {
        let read = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(cancelled()),
            read = from.read(&mut buffer) => read.map_err(&from_error)?,
        };
        if read == 0 {
            return Ok(());
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(cancelled()),
            written = to.write_all(&buffer[..read]) => {
                written.map_err(&to_error)?;
            }
        }
        tracker.add_bytes(read as u64);
    }
}

struct UploadFile {
    local: PathBuf,
    remote: String,
}

#[derive(Default)]
struct UploadPlan {
    directories: Vec<String>,
    files: Vec<UploadFile>,
    bytes: u64,
}

fn local_name(path: &Path) -> crate::Result<String> {
    let name = path
        .file_name()
        .ok_or_else(|| local_error("the path has no name"))?
        .to_str()
        .ok_or_else(|| {
            local_error(format!("{} is not a valid UTF-8 name", path.display()))
        })?;
    Ok(validate_entry_name(name)?.to_owned())
}

/// The remote paths that uploading `sources` into `remote_directory` writes.
pub(crate) async fn upload_targets(
    sources: Vec<PathBuf>,
    remote_directory: &str,
) -> crate::Result<Vec<String>> {
    let directory = normalize_relative(remote_directory)?;
    let plan =
        tokio::task::spawn_blocking(move || plan_upload(&sources, &directory))
            .await??;
    Ok(plan.files.into_iter().map(|file| file.remote).collect())
}

fn plan_upload(
    sources: &[PathBuf],
    remote_directory: &str,
) -> crate::Result<UploadPlan> {
    let mut plan = UploadPlan::default();
    for source in sources {
        let metadata = std::fs::metadata(source).map_err(local_error)?;
        let remote = join_relative(remote_directory, &local_name(source)?)?;
        if !metadata.is_dir() {
            plan.bytes += metadata.len();
            plan.files.push(UploadFile {
                local: source.clone(),
                remote,
            });
            continue;
        }

        plan.directories.push(remote.clone());
        let mut pending = vec![(source.clone(), remote)];
        while let Some((directory, remote_directory)) = pending.pop() {
            for entry in std::fs::read_dir(&directory).map_err(local_error)? {
                let entry = entry.map_err(local_error)?;
                let file_type = entry.file_type().map_err(local_error)?;
                let path = entry.path();
                let remote =
                    join_relative(&remote_directory, &local_name(&path)?)?;
                if file_type.is_dir() {
                    plan.directories.push(remote.clone());
                    pending.push((path, remote));
                } else if file_type.is_file() {
                    plan.bytes += entry.metadata().map_err(local_error)?.len();
                    plan.files.push(UploadFile {
                        local: path,
                        remote,
                    });
                }
            }
        }
    }
    Ok(plan)
}

#[derive(Default)]
struct DownloadPlan {
    directories: Vec<Vec<String>>,
    files: Vec<DownloadFile>,
}

struct DownloadFile {
    remote: String,
    display: String,
    components: Vec<String>,
    size: u64,
}

fn archive_error(error: impl std::fmt::Display) -> crate::Error {
    ErrorKind::SshArchiveInvalid(error.to_string()).into()
}

struct ArchiveEntry {
    index: usize,
    components: Vec<String>,
    is_directory: bool,
    size: u64,
    mode: Option<u32>,
}

impl ArchiveEntry {
    fn path_in(&self, folder: &str) -> String {
        self.components
            .iter()
            .fold(folder.to_owned(), |path, part| {
                join_remote_path(&path, part)
            })
    }
}

#[derive(Default)]
struct ArchivePlan {
    entries: Vec<ArchiveEntry>,
    files: u64,
    bytes: u64,
}

/// Whether an entry name starts at the root or a drive, or climbs out with
/// `..`. Reading an archive normally turns such names into relative ones,
/// but a restore refuses the archive instead.
fn is_absolute_or_climbing(name: &str) -> bool {
    let separators = ['/', '\\'];
    let drive = matches!(
        name.as_bytes(),
        [letter, b':', ..] if letter.is_ascii_alphabetic()
    );
    name.starts_with(separators)
        || drive
        || name.split(separators).any(|part| part == "..")
}

/// Reads the archive's central directory. Entries with unsafe paths make
/// the whole archive invalid. Symlink entries are skipped, or make the
/// archive invalid for a `restore`, which also leaves out the entries that
/// belong to Monolith and to the host account.
fn plan_archive<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    restore: bool,
) -> crate::Result<ArchivePlan> {
    let mut plan = ArchivePlan::default();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(archive_error)?;
        if entry.is_symlink() {
            if restore {
                return Err(archive_error("it contains a symbolic link"));
            }
            continue;
        }
        if restore
            && is_absolute_or_climbing(&entry.name().map_err(archive_error)?)
        {
            return Err(archive_error("it contains an unsafe path"));
        }
        let path = entry
            .enclosed_name()
            .ok_or_else(|| archive_error("it contains an unsafe path"))?;
        let mut components = Vec::new();
        for component in path.components() {
            if let std::path::Component::Normal(part) = component {
                let part = part.to_str().ok_or_else(|| {
                    archive_error("it contains a name that is not valid UTF-8")
                })?;
                components.push(
                    validate_entry_name(part)
                        .map_err(|_| {
                            archive_error("it contains an invalid name")
                        })?
                        .to_owned(),
                );
            }
        }
        if components.is_empty()
            || (restore && is_protected_path(&components.join("/")))
        {
            continue;
        }
        let is_directory = entry.is_dir();
        if !is_directory {
            plan.files += 1;
            plan.bytes += entry.size();
        }
        plan.entries.push(ArchiveEntry {
            index,
            components,
            is_directory,
            size: entry.size(),
            mode: entry.unix_mode(),
        });
    }
    Ok(plan)
}

/// A remote file read synchronously, for the blocking zip reader. It must
/// only be used from a blocking thread of the runtime in `handle`.
struct BlockingRemoteFile {
    handle: Handle,
    file: RemoteFile,
}

impl Read for BlockingRemoteFile {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.handle.block_on(self.file.read(buffer))
    }
}

impl Seek for BlockingRemoteFile {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.handle.block_on(self.file.seek(position))
    }
}

/// Writes archive entries to the server from a blocking thread. Small files
/// are written by concurrent tasks so that many tiny files do not each wait
/// for a round trip.
struct Extraction {
    client: Arc<SftpClient>,
    handle: Handle,
    tracker: Arc<Tracker>,
    cancel: CancellationToken,
    target: String,
    target_display: String,
    skip: HashSet<String>,
    /// Restoring a backup: the archive is held to the stricter rules of
    /// [`plan_archive`].
    restore: bool,
}

impl Extraction {
    fn run(self, local: std::fs::File) -> crate::Result<()> {
        let mut archive = ZipArchive::new(std::io::BufReader::with_capacity(
            TRANSFER_BUFFER_BYTES,
            local,
        ))
        .map_err(archive_error)?;
        let plan = plan_archive(&mut archive, self.restore)?;

        let inner = self.cancel.child_token();
        let permits = Arc::new(Semaphore::new(SMALL_WRITE_CONCURRENCY));
        let mut directories: HashMap<Vec<String>, String> = HashMap::new();
        directories.insert(Vec::new(), self.target.clone());
        let mut tasks: Vec<tokio::task::JoinHandle<crate::Result<()>>> =
            Vec::new();

        let outcome = (|| -> crate::Result<()> {
            for entry in &plan.entries {
                check_cancelled(&inner)?;
                let display = entry
                    .components
                    .iter()
                    .fold(self.target_display.clone(), |path, part| {
                        join_remote_path(&path, part)
                    });
                if entry.is_directory {
                    self.resolve_dir(&mut directories, &entry.components)?;
                    continue;
                }
                if self.skip.contains(&display) {
                    self.tracker.add_bytes(entry.size);
                    self.tracker.file_done();
                    continue;
                }

                let (name, parents) =
                    entry.components.split_last().ok_or_else(|| {
                        archive_error("it contains an empty name")
                    })?;
                let directory = self.resolve_dir(&mut directories, parents)?;
                let path = join_remote_path(&directory, name);
                let mode = entry.mode.map(|mode| mode & 0o777);
                self.tracker.file_started(&display);

                if entry.size <= SMALL_ENTRY_BYTES {
                    let mut contents = Vec::with_capacity(entry.size as usize);
                    archive
                        .by_index(entry.index)
                        .map_err(archive_error)?
                        .read_to_end(&mut contents)
                        .map_err(archive_error)?;
                    let permit = self
                        .handle
                        .block_on(permits.clone().acquire_owned())
                        .map_err(|_| cancelled())?;
                    let client = self.client.clone();
                    let tracker = self.tracker.clone();
                    let task_cancel = inner.clone();
                    tasks.push(self.handle.spawn(async move {
                        let _permit = permit;
                        check_cancelled(&task_cancel)?;
                        let size = contents.len() as u64;
                        let result = client
                            .write_replacing(&path, &display, mode, &contents)
                            .await;
                        if result.is_err() {
                            task_cancel.cancel();
                        } else {
                            tracker.add_bytes(size);
                            tracker.file_done();
                        }
                        result
                    }));
                    self.collect_finished(&mut tasks)?;
                } else {
                    let mut reader =
                        archive.by_index(entry.index).map_err(archive_error)?;
                    self.stream_entry(
                        &mut reader,
                        &path,
                        &display,
                        mode,
                        &inner,
                    )?;
                    self.tracker.file_done();
                }
            }
            Ok(())
        })();

        if outcome.is_err() {
            inner.cancel();
        }
        let mut results = vec![outcome];
        for task in tasks {
            results.push(
                self.handle
                    .block_on(task)
                    .unwrap_or_else(|error| Err(error.into())),
            );
        }
        let result = first_error(results);
        if result.is_ok() && self.cancel.is_cancelled() {
            return Err(cancelled());
        }
        result
    }

    fn collect_finished(
        &self,
        tasks: &mut Vec<tokio::task::JoinHandle<crate::Result<()>>>,
    ) -> crate::Result<()> {
        let mut index = 0;
        while index < tasks.len() {
            if tasks[index].is_finished() {
                let task = tasks.swap_remove(index);
                self.handle.block_on(task)??;
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    fn copy_entry(
        &self,
        reader: &mut impl Read,
        remote: &mut RemoteFile,
        display: &str,
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        let mut buffer = vec![0u8; TRANSFER_BUFFER_BYTES];
        loop {
            check_cancelled(cancel)?;
            let read = reader.read(&mut buffer).map_err(archive_error)?;
            if read == 0 {
                return Ok(());
            }
            self.handle
                .block_on(remote.write_all(&buffer[..read]))
                .map_err(io_err(display))?;
            self.tracker.add_bytes(read as u64);
        }
    }

    /// Writes one archive entry through a temporary name that is renamed
    /// over its target, so a failed or cancelled extraction never leaves a
    /// cut-off file.
    fn stream_entry(
        &self,
        reader: &mut impl Read,
        path: &str,
        display: &str,
        mode: Option<u32>,
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        let client = &self.client;
        let mut pending = self
            .handle
            .block_on(client.begin_replace(path, display, mode))?;

        let copied =
            self.copy_entry(reader, &mut pending.file, display, cancel);
        match copied {
            Ok(()) => self
                .handle
                .block_on(client.finish_replace(pending, display)),
            Err(error) => {
                self.handle.block_on(client.abort_replace(pending));
                Err(error)
            }
        }
    }

    /// Creates the folders along `components` below the extraction target and
    /// returns the absolute path of the last one. A symlink on the way must
    /// stay inside the root.
    fn resolve_dir(
        &self,
        cache: &mut HashMap<Vec<String>, String>,
        components: &[String],
    ) -> crate::Result<String> {
        if let Some(path) = cache.get(components) {
            return Ok(path.clone());
        }
        let Some((name, parents)) = components.split_last() else {
            return Ok(self.target.clone());
        };
        let parent = self.resolve_dir(cache, parents)?;
        let path = join_remote_path(&parent, name);
        let display = components
            .iter()
            .fold(self.target_display.clone(), |path, part| {
                join_remote_path(&path, part)
            });
        let client = &self.client;
        let resolved = self.handle.block_on(async {
            match client.lstat_opt(&path, &display).await? {
                None => {
                    client
                        .sftp
                        .create_dir(path.clone())
                        .await
                        .map_err(sftp_err(&display))?;
                    Ok(path)
                }
                Some(attributes) if is_directory(&attributes) => Ok(path),
                Some(attributes)
                    if attributes.file_type() == FileType::Symlink =>
                {
                    let resolved = client
                        .sftp
                        .canonicalize(path)
                        .await
                        .map_err(sftp_err(&display))?;
                    if !is_within(&client.root, &resolved) {
                        return Err(outside_root());
                    }
                    Ok(resolved)
                }
                Some(_) => Err(ErrorKind::SshNotADirectory(display).into()),
            }
        })?;
        cache.insert(components.to_vec(), resolved.clone());
        Ok(resolved)
    }
}
