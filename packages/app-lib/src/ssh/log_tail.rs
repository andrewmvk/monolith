//! Following a server's log file over SFTP.
//!
//! SFTP has no way to wait for a file to grow, so the file is polled: its
//! size and modification time say whether anything may have changed, and new
//! bytes are read from where the last poll stopped. Rotation is detected
//! when the file shrinks or when the bytes just before the read position are
//! no longer the ones that were read, which also catches a replacement that
//! has already grown past the old size.
use crate::ssh::sftp::{FileStatus, SftpClient};

/// The log of a running server, relative to the server's root.
pub const LOG_FILE: &str = "logs/latest.log";

const INITIAL_BYTES: u64 = 64 * 1024;
const SNAPSHOT_BYTES: u64 = 16 * 1024;
const ANCHOR_BYTES: usize = 64;
const MAX_READ_PER_POLL: u64 = 4 * 1024 * 1024;
const MAX_PARTIAL_LINE: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TailUpdate {
    /// The log file does not exist (yet).
    Missing,
    /// New lines. With `reset`, they replace everything shown so far: the
    /// tail has just started, or the file was rotated or truncated.
    Lines { lines: Vec<String>, reset: bool },
}

#[derive(Debug, Clone, Default)]
pub struct LogTailer {
    present: Option<bool>,
    offset: u64,
    size: u64,
    modified: u64,
    anchor: Vec<u8>,
    partial: Vec<u8>,
}

impl LogTailer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether more of the file is waiting to be read, so that the next poll
    /// should not wait.
    pub fn has_backlog(&self) -> bool {
        self.offset < self.size
    }

    /// Checks the log file and returns what changed since the last poll.
    pub async fn poll(
        &mut self,
        client: &SftpClient,
    ) -> crate::Result<Option<TailUpdate>> {
        let Some(status) = client.file_status(LOG_FILE).await? else {
            return Ok(self.mark_missing());
        };
        if self.present != Some(true) {
            return self.restart(client, status).await.map(Some);
        }
        if status.size < self.offset {
            return self.restart(client, status).await.map(Some);
        }
        if status.size == self.offset && status.modified == self.modified {
            return Ok(None);
        }
        self.read_new(client, status).await
    }

    fn mark_missing(&mut self) -> Option<TailUpdate> {
        let report = self.present != Some(false);
        *self = Self {
            present: Some(false),
            ..Self::default()
        };
        report.then_some(TailUpdate::Missing)
    }

    /// Starts over from the end of the file, showing its last lines.
    async fn restart(
        &mut self,
        client: &SftpClient,
        status: FileStatus,
    ) -> crate::Result<TailUpdate> {
        let start = status.size.saturating_sub(INITIAL_BYTES);
        let data = client
            .read_range(LOG_FILE, start, status.size - start)
            .await?;

        *self = Self {
            present: Some(true),
            offset: start,
            size: status.size,
            modified: status.modified,
            ..Self::default()
        };
        let lines = match data.iter().position(|byte| *byte == b'\n') {
            Some(newline) if start > 0 => {
                self.skip(&data[..=newline]);
                self.consume(&data[newline + 1..])
            }
            _ => self.consume(&data),
        };
        Ok(TailUpdate::Lines { lines, reset: true })
    }

    async fn read_new(
        &mut self,
        client: &SftpClient,
        status: FileStatus,
    ) -> crate::Result<Option<TailUpdate>> {
        let anchor_len = self.anchor.len();
        let from = self.offset - anchor_len as u64;
        let wanted = (status.size - from).min(MAX_READ_PER_POLL);
        let data = client.read_range(LOG_FILE, from, wanted).await?;

        if data.len() < anchor_len || data[..anchor_len] != self.anchor[..] {
            return self.restart(client, status).await.map(Some);
        }
        self.size = status.size;
        self.modified = status.modified;
        let lines = self.consume(&data[anchor_len..]);
        Ok((!lines.is_empty()).then_some(TailUpdate::Lines {
            lines,
            reset: false,
        }))
    }

    /// Moves past bytes that are not shown.
    fn skip(&mut self, data: &[u8]) {
        self.offset += data.len() as u64;
        self.remember(data);
    }

    /// Moves past `data` and returns the lines it completes. A trailing
    /// line without a newline is kept until the rest of it arrives.
    fn consume(&mut self, data: &[u8]) -> Vec<String> {
        self.offset += data.len() as u64;
        self.remember(data);
        self.partial.extend_from_slice(data);

        let mut lines = Vec::new();
        if let Some(end) = self.partial.iter().rposition(|byte| *byte == b'\n')
        {
            let rest = self.partial.split_off(end + 1);
            let complete = std::mem::replace(&mut self.partial, rest);
            lines.extend(
                complete[..end]
                    .split(|byte| *byte == b'\n')
                    .map(decode_line),
            );
        }
        if self.partial.len() > MAX_PARTIAL_LINE {
            lines.push(decode_line(&std::mem::take(&mut self.partial)));
        }
        lines
    }

    fn remember(&mut self, data: &[u8]) {
        self.anchor.extend_from_slice(data);
        let excess = self.anchor.len().saturating_sub(ANCHOR_BYTES);
        self.anchor.drain(..excess);
    }
}

/// The last `max_lines` lines of the log, or `None` when the file does not
/// exist. It reads the file once and does not follow it.
pub async fn last_lines(
    client: &SftpClient,
    max_lines: usize,
) -> crate::Result<Option<Vec<String>>> {
    let Some(status) = client.file_status(LOG_FILE).await? else {
        return Ok(None);
    };
    let start = status.size.saturating_sub(SNAPSHOT_BYTES);
    let data = client
        .read_range(LOG_FILE, start, status.size - start)
        .await?;
    Ok(Some(tail_lines(&data, start > 0, max_lines)))
}

/// The last `max_lines` lines of `data`. A cut start means the first line
/// may be incomplete, so it is dropped.
fn tail_lines(data: &[u8], cut_start: bool, max_lines: usize) -> Vec<String> {
    let data: &[u8] = match data.iter().position(|byte| *byte == b'\n') {
        Some(newline) if cut_start => &data[newline + 1..],
        None if cut_start => &[],
        _ => data,
    };
    let data = data.strip_suffix(b"\n").unwrap_or(data);
    if data.is_empty() {
        return Vec::new();
    }
    let lines: Vec<String> =
        data.split(|byte| *byte == b'\n').map(decode_line).collect();
    let skipped = lines.len().saturating_sub(max_lines);
    lines.into_iter().skip(skipped).collect()
}

fn decode_line(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::test_sftp::CWD;
    use crate::ssh::tests::{
        Behavior, TestServer, connected_client, start_server,
    };
    use std::path::PathBuf;

    struct Fixture {
        server: TestServer,
        client: SftpClient,
    }

    impl Fixture {
        async fn new() -> Self {
            let server = start_server(Behavior::default()).await;
            let client = connected_client(&server).await.unwrap();
            Self { server, client }
        }

        fn log(&self) -> PathBuf {
            self.server.fs.host_path(&format!("{CWD}/{LOG_FILE}"))
        }

        fn write(&self, contents: &[u8]) {
            let path = self.log();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }

        fn append(&self, contents: &[u8]) {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .append(true)
                .open(self.log())
                .unwrap()
                .write_all(contents)
                .unwrap();
        }

        async fn poll(&self, tailer: &mut LogTailer) -> Option<TailUpdate> {
            tailer.poll(&self.client).await.unwrap()
        }
    }

    fn lines(update: Option<TailUpdate>) -> (Vec<String>, bool) {
        match update {
            Some(TailUpdate::Lines { lines, reset }) => (lines, reset),
            other => panic!("expected lines, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_missing_log_is_reported_once_and_a_rotation_through_it_restarts()
    {
        let fixture = Fixture::new().await;
        let mut tailer = LogTailer::new();

        assert_eq!(fixture.poll(&mut tailer).await, Some(TailUpdate::Missing));
        assert_eq!(fixture.poll(&mut tailer).await, None);

        fixture.write(b"first\n");
        assert_eq!(
            lines(fixture.poll(&mut tailer).await),
            (vec!["first".to_owned()], true)
        );
    }

    #[tokio::test]
    async fn follows_appended_lines_and_buffers_partial_ones() {
        let fixture = Fixture::new().await;
        fixture.write(b"one\ntw");
        let mut tailer = LogTailer::new();

        assert_eq!(
            lines(fixture.poll(&mut tailer).await),
            (vec!["one".to_owned()], true)
        );
        assert_eq!(fixture.poll(&mut tailer).await, None);

        fixture.append(b"o\nthree\nfo");
        assert_eq!(
            lines(fixture.poll(&mut tailer).await),
            (vec!["two".to_owned(), "three".to_owned()], false)
        );

        fixture.append(b"ur\r\n");
        assert_eq!(
            lines(fixture.poll(&mut tailer).await),
            (vec!["four".to_owned()], false)
        );
        assert_eq!(fixture.poll(&mut tailer).await, None);
    }

    #[tokio::test]
    async fn the_first_read_is_limited_and_starts_on_a_line() {
        let fixture = Fixture::new().await;
        let line = format!("{}\n", "x".repeat(99));
        let total = 2000;
        fixture.write(line.repeat(total).as_bytes());

        let mut tailer = LogTailer::new();
        let (shown, reset) = lines(fixture.poll(&mut tailer).await);
        assert!(reset);
        assert!(shown.len() < total);
        assert!(shown.len() >= INITIAL_BYTES as usize / 100 - 2);
        assert!(shown.iter().all(|line| line.len() == 99));
    }

    #[tokio::test]
    async fn a_replaced_file_starts_over_even_when_it_outgrew_the_old_one() {
        let cases: [(&[u8], &[u8], &[&str]); 2] = [
            (
                b"old line one
old line two
",
                b"new
",
                &["new"],
            ),
            (
                b"aaaaaaaa
bbbbbbbb
",
                b"cccccccccccc
dddddddddddd
eeeeeeeeeeee
",
                &["cccccccccccc", "dddddddddddd", "eeeeeeeeeeee"],
            ),
        ];
        for (old, new, expected) in cases {
            let fixture = Fixture::new().await;
            fixture.write(old);
            let mut tailer = LogTailer::new();
            fixture.poll(&mut tailer).await;

            fixture.write(new);
            assert_eq!(
                lines(fixture.poll(&mut tailer).await),
                (
                    expected.iter().map(|line| (*line).to_owned()).collect(),
                    true
                )
            );
            fixture.append(
                b"more
",
            );
            assert_eq!(
                lines(fixture.poll(&mut tailer).await),
                (vec!["more".to_owned()], false)
            );
        }
    }

    #[tokio::test]
    async fn catches_up_on_a_large_backlog_over_several_polls() {
        let fixture = Fixture::new().await;
        fixture.write(b"start\n");
        let mut tailer = LogTailer::new();
        fixture.poll(&mut tailer).await;

        let line = format!("{}\n", "y".repeat(1023));
        let total = 6 * 1024;
        fixture.append(line.repeat(total).as_bytes());

        let mut received = 0;
        let mut polls = 0;
        loop {
            let (shown, reset) = lines(fixture.poll(&mut tailer).await);
            assert!(!reset);
            received += shown.len();
            polls += 1;
            if !tailer.has_backlog() {
                break;
            }
        }
        assert_eq!(received, total);
        assert!(polls > 1);
    }

    #[test]
    fn the_last_lines_are_kept() {
        let log = b"one\r\ntwo\nthree\nfour\n";
        assert_eq!(tail_lines(log, false, 2), ["three", "four"]);
        assert_eq!(tail_lines(log, false, 10), ["one", "two", "three", "four"]);
        assert!(tail_lines(b"", false, 5).is_empty());
    }

    #[test]
    fn a_line_cut_at_the_start_is_dropped() {
        assert_eq!(tail_lines(b"rt of a line\nnext\n", true, 5), ["next"]);
        assert!(tail_lines(b"no newline at all", true, 5).is_empty());
        assert_eq!(tail_lines(b"whole\nlines\n", false, 5), ["whole", "lines"]);
    }

    #[tokio::test]
    async fn the_last_lines_of_a_log_are_read_once() {
        let fixture = Fixture::new().await;
        assert_eq!(last_lines(&fixture.client, 5).await.unwrap(), None);

        fixture.write(b"a\nb\nc\n");
        assert_eq!(
            last_lines(&fixture.client, 2).await.unwrap(),
            Some(vec!["b".to_owned(), "c".to_owned()])
        );
    }

    #[tokio::test]
    async fn the_log_path_stays_inside_the_server_folder() {
        let fixture = Fixture::new().await;
        let outside = fixture.server.fs.host_path("/outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("latest.log"), "secret\n").unwrap();
        fixture
            .server
            .fs
            .add_symlink(&format!("{CWD}/logs"), "/outside");

        let mut tailer = LogTailer::new();
        let error = tailer.poll(&fixture.client).await.unwrap_err();
        assert!(matches!(
            error.downcast_ref::<crate::ErrorKind>(),
            Some(crate::ErrorKind::SshInvalidPath(_))
        ));
    }
}
