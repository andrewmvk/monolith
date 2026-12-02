//! Streaming the files of the server into a zip on this computer. The host
//! never zips anything: each file is read over SFTP and compressed here.
use super::{
    ProgressCallback, RemoteFile, SMALL_ENTRY_BYTES, SMALL_WRITE_CONCURRENCY,
    SftpClient, TRANSFER_BUFFER_BYTES, Tracker, cancelled, check_cancelled,
    io_err, is_local_failure, local_error, normalize_relative, sftp_err,
};
use crate::ErrorKind;
use chrono::{Datelike, Timelike};
use serde::Serialize;
use std::collections::VecDeque;
use std::io::{BufWriter, Write};
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Files this large are written with the zip64 extensions from the start,
/// since the size a file has when it is read may differ from the one listed.
const LARGE_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Types of file that are already compressed, so deflating them again only
/// costs time.
const COMPRESSED_EXTENSIONS: [&str; 9] = [
    "jar", "zip", "gz", "png", "jpg", "jpeg", "ogg", "mp4", "zst",
];

/// A file to put in the archive.
#[derive(Debug, Clone)]
pub struct ArchiveFile {
    /// The path relative to the server's folder, without a leading slash,
    /// which is also the name of the entry.
    pub path: String,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: u64,
    pub mode: Option<u32>,
}

/// A file or folder that is not in the archive, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct ArchiveReport {
    /// How many files were stored.
    pub files: u64,
    /// The bytes of those files before compression.
    pub bytes: u64,
    /// Files that could not be read, and were left out.
    pub skipped: Vec<SkippedFile>,
    /// Files whose size changed while they were read. They are stored as
    /// they were read, which is what a server that keeps running allows.
    pub changed: Vec<String>,
}

enum Fetch {
    /// A small file that is being read in the background.
    Small(JoinHandle<crate::Result<Vec<u8>>>),
    /// A large file, read when its turn comes.
    Stream,
}

fn is_compressed(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        COMPRESSED_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
    })
}

fn zip_time(seconds: u64) -> Option<zip::DateTime> {
    let time =
        chrono::DateTime::from_timestamp(i64::try_from(seconds).ok()?, 0)?;
    zip::DateTime::from_date_and_time(
        u16::try_from(time.year()).ok()?,
        u8::try_from(time.month()).ok()?,
        u8::try_from(time.day()).ok()?,
        u8::try_from(time.hour()).ok()?,
        u8::try_from(time.minute()).ok()?,
        u8::try_from(time.second()).ok()?,
    )
    .ok()
}

fn entry_options(file: &ArchiveFile) -> SimpleFileOptions {
    let method = if is_compressed(&file.path) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    };
    let mut options = SimpleFileOptions::default()
        .compression_method(method)
        .large_file(file.size >= LARGE_FILE_BYTES);
    if let Some(mode) = file.mode {
        options = options.unix_permissions(mode);
    }
    if let Some(time) = zip_time(file.modified) {
        options = options.last_modified_time(time);
    }
    options
}

impl SftpClient {
    /// Writes `files` and `directories` into a zip written to `output`,
    /// reading them over SFTP. A file that cannot be read is left out and
    /// reported, and the rest is still stored. Anything else, such as a lost
    /// connection or a cancellation, stops the archive.
    pub async fn write_archive(
        self: &Arc<Self>,
        files: Vec<ArchiveFile>,
        directories: Vec<String>,
        output: std::fs::File,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<ArchiveReport> {
        let tracker = Tracker::new(
            progress,
            files.iter().map(|file| file.size).sum(),
            files.len() as u64,
        );
        let archiver = Archiver {
            client: self.clone(),
            handle: Handle::current(),
            tracker,
            cancel: cancel.clone(),
        };
        tokio::task::spawn_blocking(move || {
            archiver.run(files, &directories, output)
        })
        .await?
    }

    async fn open_for_archive(
        &self,
        relative: &str,
    ) -> crate::Result<RemoteFile> {
        let display = normalize_relative(relative)?;
        let path = self.confine(relative, true).await?;
        self.sftp.open(path).await.map_err(sftp_err(&display))
    }

    async fn read_whole(&self, relative: &str) -> crate::Result<Vec<u8>> {
        let display = normalize_relative(relative)?;
        let mut file = self.open_for_archive(relative).await?;
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)
            .await
            .map_err(io_err(&display))?;
        let _ = file.close().await;
        Ok(contents)
    }
}

struct Archiver {
    client: Arc<SftpClient>,
    handle: Handle,
    tracker: Arc<Tracker>,
    cancel: CancellationToken,
}

type Zip = ZipWriter<BufWriter<std::fs::File>>;

impl Archiver {
    fn run(
        self,
        files: Vec<ArchiveFile>,
        directories: &[String],
        output: std::fs::File,
    ) -> crate::Result<ArchiveReport> {
        let mut zip = ZipWriter::new(BufWriter::with_capacity(
            TRANSFER_BUFFER_BYTES,
            output,
        ));
        let inner = self.cancel.child_token();
        let mut report = ArchiveReport::default();
        let mut window: VecDeque<(ArchiveFile, Fetch)> = VecDeque::new();

        let outcome = (|| -> crate::Result<()> {
            let options = SimpleFileOptions::default().unix_permissions(0o755);
            for directory in directories {
                zip.add_directory(format!("{directory}/"), options)
                    .map_err(local_error)?;
            }
            let mut queue = files.into_iter();
            loop {
                check_cancelled(&inner)?;
                while window.len() < SMALL_WRITE_CONCURRENCY {
                    let Some(file) = queue.next() else { break };
                    let fetch = self.fetch(&file, &inner);
                    window.push_back((file, fetch));
                }
                let Some((file, fetch)) = window.pop_front() else {
                    return Ok(());
                };
                self.store(&mut zip, &file, fetch, &inner, &mut report)?;
            }
        })();

        if outcome.is_err() {
            inner.cancel();
        }
        for (_, fetch) in window {
            if let Fetch::Small(task) = fetch {
                task.abort();
            }
        }
        outcome?;

        let writer = zip.finish().map_err(local_error)?;
        let file = writer
            .into_inner()
            .map_err(|error| local_error(error.error()))?;
        file.sync_all().map_err(local_error)?;
        self.tracker.finish();
        Ok(report)
    }

    fn fetch(&self, file: &ArchiveFile, cancel: &CancellationToken) -> Fetch {
        if file.size > SMALL_ENTRY_BYTES {
            return Fetch::Stream;
        }
        let client = self.client.clone();
        let path = file.path.clone();
        let cancel = cancel.clone();
        Fetch::Small(self.handle.spawn(async move {
            check_cancelled(&cancel)?;
            client.read_whole(&path).await
        }))
    }

    fn store(
        &self,
        zip: &mut Zip,
        file: &ArchiveFile,
        fetch: Fetch,
        cancel: &CancellationToken,
        report: &mut ArchiveReport,
    ) -> crate::Result<()> {
        self.tracker.file_started(&format!("/{}", file.path));
        let stored = match fetch {
            Fetch::Small(task) => match self.handle.block_on(task) {
                Ok(Ok(contents)) => self.write_small(zip, file, &contents),
                Ok(Err(error)) => Err(error),
                Err(error) => return Err(error.into()),
            },
            Fetch::Stream => self.stream(zip, file, cancel),
        };
        match stored {
            Ok(written) => {
                if written != file.size {
                    tracing::warn!(
                        "{} changed while it was backed up: it was {} bytes \
                         and {written} were read",
                        file.path,
                        file.size,
                    );
                    report.changed.push(file.path.clone());
                }
                report.files += 1;
                report.bytes += written;
                self.tracker.file_done();
                Ok(())
            }
            Err(error) if is_local_failure(&error) => {
                tracing::warn!("{} is not in the backup: {error}", file.path);
                report.skipped.push(SkippedFile {
                    path: file.path.clone(),
                    reason: error.to_string(),
                });
                self.tracker.add_bytes(file.size);
                self.tracker.file_done();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn write_small(
        &self,
        zip: &mut Zip,
        file: &ArchiveFile,
        contents: &[u8],
    ) -> crate::Result<u64> {
        zip.start_file(file.path.as_str(), entry_options(file))
            .map_err(local_error)?;
        zip.write_all(contents).map_err(local_error)?;
        self.tracker.add_bytes(contents.len() as u64);
        Ok(contents.len() as u64)
    }

    /// Copies a large file chunk by chunk. The entry is only started once
    /// the first chunk has been read, so a file that cannot be read leaves
    /// nothing in the archive. A failure after that stops the archive,
    /// since the entry is half written.
    fn stream(
        &self,
        zip: &mut Zip,
        file: &ArchiveFile,
        cancel: &CancellationToken,
    ) -> crate::Result<u64> {
        let display = format!("/{}", file.path);
        let mut remote = self
            .handle
            .block_on(self.client.open_for_archive(&file.path))?;
        let mut buffer = vec![0u8; TRANSFER_BUFFER_BYTES];
        let mut written = 0u64;
        let mut started = false;
        loop {
            let read = self.handle.block_on(async {
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => Err(cancelled()),
                    read = remote.read(&mut buffer) => {
                        read.map_err(io_err(&display))
                    }
                }
            });
            let read = match read {
                Ok(read) => read,
                Err(error) if started && is_local_failure(&error) => {
                    return Err(
                        ErrorKind::SshSftpFailed(error.to_string()).into()
                    );
                }
                Err(error) => return Err(error),
            };
            if !started {
                zip.start_file(file.path.as_str(), entry_options(file))
                    .map_err(local_error)?;
                started = true;
            }
            if read == 0 {
                break;
            }
            zip.write_all(&buffer[..read]).map_err(local_error)?;
            written += read as u64;
            self.tracker.add_bytes(read as u64);
        }
        let _ = self.handle.block_on(remote.close());
        Ok(written)
    }
}
