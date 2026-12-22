//! Finds out when a server ran from the logs in its folder, which any host
//! that offers SFTP shows.
use super::modpack_history::is_session_failure;
use crate::modpack_history::run_times::{LogScan, RunLog, RunTimes, scan_log};
use crate::ssh::log_tail::LOG_FILE;
use crate::ssh::sftp::{EntryKind, RemoteEntry, SftpClient};
use chrono::NaiveDate;
use flate2::read::MultiGzDecoder;
use futures::stream::{self, StreamExt};
use std::io::{BufReader, Cursor, Read};

const LOGS_FOLDER: &str = "logs";
const LATEST: &str = "latest.log";
const HEAD_BYTES: u64 = 16 * 1024;
const TAIL_BYTES: u64 = 512 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ARCHIVES: usize = 200;
const READ_CONCURRENCY: usize = 8;

struct Archive {
    path: String,
    date: NaiveDate,
    archived: i64,
    /// When the archive before this one was made.
    after: i64,
}

/// The date an archived log is named after, as in `2026-12-21-1.log.gz`.
fn archive_date(name: &str) -> Option<NaiveDate> {
    let stem = name
        .strip_suffix(".log.gz")
        .or_else(|| name.strip_suffix(".log"))?;
    let (date, index) = stem.rsplit_once('-')?;
    index.parse::<u32>().ok()?;
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

fn archives(listing: &[RemoteEntry]) -> Vec<Archive> {
    let mut archives: Vec<Archive> = listing
        .iter()
        .filter(|entry| entry.kind == EntryKind::File)
        .filter_map(|entry| {
            Some(Archive {
                path: format!("{LOGS_FOLDER}/{}", entry.name),
                date: archive_date(&entry.name)?,
                archived: i64::try_from(entry.modified).ok()?,
                after: i64::MIN,
            })
        })
        .collect();
    archives.sort_by_key(|archive| archive.archived);
    for position in 1..archives.len() {
        archives[position].after = archives[position - 1].archived;
    }
    archives
}

/// The times of a log that may be long and still growing: only its first and
/// last lines are read.
async fn scan_latest(
    client: &SftpClient,
    size: u64,
) -> crate::Result<Option<LogScan>> {
    let mut bytes = client.read_range(LOG_FILE, 0, HEAD_BYTES).await?;
    if size > HEAD_BYTES {
        let from = HEAD_BYTES.max(size.saturating_sub(TAIL_BYTES));
        if from > HEAD_BYTES {
            bytes.push(b'\n');
        }
        bytes.extend(client.read_range(LOG_FILE, from, size - from).await?);
    }
    Ok(scan_log(bytes.as_slice())?)
}

async fn scan_archive(
    client: &SftpClient,
    path: &str,
) -> crate::Result<Option<LogScan>> {
    let bytes = client.read_limited(path, MAX_ARCHIVE_BYTES).await?;
    let packed = path.ends_with(".gz");
    tokio::task::spawn_blocking(move || {
        let bytes = Cursor::new(bytes);
        let log: Box<dyn Read> = if packed {
            Box::new(MultiGzDecoder::new(bytes))
        } else {
            Box::new(bytes)
        };
        Ok(scan_log(BufReader::new(log.take(MAX_UNPACKED_BYTES)))?)
    })
    .await?
}

async fn read_archive(
    client: &SftpClient,
    archive: Archive,
    zone: i64,
) -> crate::Result<RunLog> {
    let scan = match scan_archive(client, &archive.path).await {
        Ok(scan) => scan,
        Err(error) if is_session_failure(&error) => return Err(error),
        Err(error) => {
            tracing::warn!("could not read {}: {error}", archive.path);
            None
        }
    };
    Ok(match scan {
        Some(scan) => {
            RunLog::archived(scan, archive.date, zone, archive.archived)
        }
        None => RunLog::unreadable(archive.after, archive.archived),
    })
}

/// When the server ran, for the runs that ended at or after `since`.
pub(super) async fn read_run_times(
    client: &SftpClient,
    since: i64,
) -> crate::Result<RunTimes> {
    let listing = match client.list_if_exists(LOGS_FOLDER).await {
        Ok(listing) => listing,
        Err(error) if is_session_failure(&error) => return Err(error),
        Err(error) => {
            tracing::warn!("could not list the logs of the server: {error}");
            return Ok(RunTimes::unknown());
        }
    };
    let mut archives = archives(&listing);
    let latest = listing
        .iter()
        .find(|entry| entry.name == LATEST && entry.kind == EntryKind::File);
    let Some(latest) = latest else {
        return Ok(if archives.is_empty() {
            RunTimes::never()
        } else {
            RunTimes::unknown()
        });
    };
    let scan = scan_latest(client, latest.size.unwrap_or(0)).await?;
    let (Some(scan), Ok(modified)) = (scan, i64::try_from(latest.modified))
    else {
        return Ok(RunTimes::unknown());
    };
    let zone = scan.zone(modified);
    let mut logs = vec![RunLog::latest(scan, modified)];

    archives.retain(|archive| archive.archived >= since);
    let skipped = archives.len().saturating_sub(MAX_ARCHIVES);
    if let Some(last) = archives.drain(..skipped).next_back() {
        logs.push(RunLog::unreadable(i64::MIN, last.archived));
    }
    let mut reads = stream::iter(archives)
        .map(|archive| read_archive(client, archive, zone))
        .buffer_unordered(READ_CONCURRENCY);
    while let Some(log) = reads.next().await {
        logs.push(log?);
    }
    Ok(RunTimes::from_logs(logs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_archives_of_the_main_log_are_read() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 21);
        assert_eq!(archive_date("2026-12-21-1.log.gz"), date);
        assert_eq!(archive_date("2026-12-21-12.log"), date);
        for other in ["debug-1.log.gz", "latest.log", "2026-12-21.log.gz"] {
            assert_eq!(archive_date(other), None, "{other}");
        }
    }
}
