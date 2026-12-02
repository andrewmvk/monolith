//! Read-only views of the host over an SFTP session, for server metrics.
//!
//! Everything else in [`SftpClient`] only reaches paths below the server's
//! remote root. The metrics of a server also need a few files of the host:
//! `/proc` and the cgroup memory limit. Those reads are a deliberate
//! exception, and they are kept apart from the rest on purpose: the paths are
//! built from [`SystemFile`] and a numeric process id, never from a string
//! that came from the UI, and nothing here can write.
//!
//! Files in `/proc` report a size of 0, so they are read until the server
//! signals the end of the file, never by their size.
use super::{SftpClient, is_disconnected, map_io_error, map_sftp_error};
use crate::ssh::validation::join_remote_path;
use futures::stream::{self, StreamExt};
use russh_sftp::protocol::FileType;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;

const MAX_SYSTEM_FILE_BYTES: u64 = 256 * 1024;
const WALK_CONCURRENCY: usize = 8;
const PROC_ROOT: &str = "/proc";

/// A host file that can be read through [`SftpClient::read_system_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemFile {
    CpuStat,
    MemoryInfo,
    CgroupMemoryMax,
    CgroupMemoryLimitV1,
    ProcessCmdline(u32),
    ProcessStat(u32),
    ProcessStatus(u32),
}

impl SystemFile {
    pub fn path(self) -> String {
        match self {
            Self::CpuStat => "/proc/stat".to_owned(),
            Self::MemoryInfo => "/proc/meminfo".to_owned(),
            Self::CgroupMemoryMax => "/sys/fs/cgroup/memory.max".to_owned(),
            Self::CgroupMemoryLimitV1 => {
                "/sys/fs/cgroup/memory/memory.limit_in_bytes".to_owned()
            }
            Self::ProcessCmdline(pid) => format!("{PROC_ROOT}/{pid}/cmdline"),
            Self::ProcessStat(pid) => format!("{PROC_ROOT}/{pid}/stat"),
            Self::ProcessStatus(pid) => format!("{PROC_ROOT}/{pid}/status"),
        }
    }
}

/// The size of a folder tree, counted file by file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectorySize {
    pub bytes: u64,
    /// The whole tree was counted. When the walk hit its limits or could not
    /// read a folder, `bytes` is a lower bound.
    pub complete: bool,
}

/// Treats every failure except a lost session as "not there".
fn soft<T>(error: crate::Error) -> crate::Result<Option<T>> {
    if is_disconnected(&error) {
        Err(error)
    } else {
        Ok(None)
    }
}

impl SftpClient {
    /// The server's remote root as the host sees it.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Reads a host file up to its end. A file that does not exist, cannot
    /// be read or vanishes while it is read, such as the file of a process
    /// that just exited, gives `None`. Only a lost session is an error.
    pub async fn read_system_file(
        &self,
        file: SystemFile,
    ) -> crate::Result<Option<Vec<u8>>> {
        let path = file.path();
        let mut handle = match self.sftp.open(path.clone()).await {
            Ok(handle) => handle,
            Err(error) => return soft(map_sftp_error(error, &path)),
        };
        let mut contents = Vec::new();
        let read = (&mut handle)
            .take(MAX_SYSTEM_FILE_BYTES)
            .read_to_end(&mut contents)
            .await;
        let _ = handle.close().await;
        match read {
            Ok(_) => Ok(Some(contents)),
            Err(error) => soft(map_io_error(error, &path)),
        }
    }

    /// The ids of the host's processes, or `None` when `/proc` cannot be
    /// listed.
    pub async fn list_process_ids(&self) -> crate::Result<Option<Vec<u32>>> {
        match self.sftp.read_dir(PROC_ROOT).await {
            Ok(entries) => {
                let mut ids: Vec<u32> = entries
                    .filter_map(|entry| {
                        let name = entry.file_name();
                        name.bytes()
                            .all(|byte| byte.is_ascii_digit())
                            .then(|| name.parse().ok())
                            .flatten()
                    })
                    .collect();
                ids.sort_unstable();
                Ok(Some(ids))
            }
            Err(error) => soft(map_sftp_error(error, PROC_ROOT)),
        }
    }

    /// The working folder of a process, or `None` when it is not readable.
    pub async fn read_process_cwd(
        &self,
        pid: u32,
    ) -> crate::Result<Option<String>> {
        let path = format!("{PROC_ROOT}/{pid}/cwd");
        match self.sftp.read_link(path.clone()).await {
            Ok(target) => Ok(Some(target)),
            Err(error) => soft(map_sftp_error(error, &path)),
        }
    }

    /// Adds up the size of the regular files below the server's remote root.
    /// Symbolic links are neither followed nor counted, so the walk cannot
    /// leave the root. It stops after `max_entries` entries or `max_time`,
    /// and then reports a partial size.
    pub async fn directory_size(
        &self,
        max_entries: usize,
        max_time: Duration,
    ) -> crate::Result<DirectorySize> {
        let started = Instant::now();
        let mut bytes = 0_u64;
        let mut seen = 0_usize;
        let mut complete = true;
        let mut pending = vec![self.root.clone()];

        'levels: while !pending.is_empty() {
            if started.elapsed() > max_time {
                complete = false;
                break;
            }
            let level = std::mem::take(&mut pending);
            let listings: Vec<_> = stream::iter(level)
                .map(|directory| async move {
                    let listing = self.sftp.read_dir(directory.clone()).await;
                    (directory, listing)
                })
                .buffer_unordered(WALK_CONCURRENCY)
                .collect()
                .await;

            for (directory, listing) in listings {
                let entries = match listing {
                    Ok(entries) => entries,
                    Err(error) => {
                        let error = map_sftp_error(error, &directory);
                        if is_disconnected(&error) {
                            return Err(error);
                        }
                        complete = false;
                        continue;
                    }
                };
                for entry in entries {
                    seen += 1;
                    match entry.file_type() {
                        FileType::Dir => pending.push(join_remote_path(
                            &directory,
                            &entry.file_name(),
                        )),
                        FileType::File => bytes += entry.metadata().len(),
                        FileType::Symlink | FileType::Other => {}
                    }
                }
                if seen > max_entries {
                    complete = false;
                    break 'levels;
                }
            }
        }
        Ok(DirectorySize { bytes, complete })
    }
}
