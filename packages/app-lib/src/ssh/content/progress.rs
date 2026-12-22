//! Progress of an operation that puts several files on a server.
use crate::ssh::sftp::{
    PROGRESS_INTERVAL, ProgressCallback, ProgressUnit, TransferProgress,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Counts the bytes and files an operation has handled and reports them
/// through a [`ProgressCallback`], at most every [`PROGRESS_INTERVAL`]
/// except when forced.
pub struct TransferReporter {
    callback: ProgressCallback,
    bytes_total: u64,
    files_total: u64,
    done: AtomicU64,
    files_done: AtomicU64,
    current: Mutex<Option<String>>,
    last_report: Mutex<Option<Instant>>,
}

impl TransferReporter {
    pub fn new(
        callback: ProgressCallback,
        bytes_total: u64,
        files_total: u64,
    ) -> Arc<Self> {
        Arc::new(Self {
            callback,
            bytes_total,
            files_total,
            done: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            current: Mutex::new(None),
            last_report: Mutex::new(None),
        })
    }

    /// `in_flight` is how many bytes of the file being handled are done.
    pub fn emit(&self, in_flight: u64, force: bool) {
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
        (self.callback)(&TransferProgress {
            unit: ProgressUnit::Bytes,
            bytes_done: self.done.load(Ordering::Relaxed) + in_flight,
            bytes_total: self.bytes_total,
            files_done: self.files_done.load(Ordering::Relaxed),
            files_total: self.files_total,
            current_file: self.current.lock().clone(),
            phase: None,
        });
    }

    /// A callback for the transfer of one file, whose bytes count on top of
    /// the `offset` bytes already accounted for it.
    pub fn file_callback(self: &Arc<Self>, offset: u64) -> ProgressCallback {
        let progress = self.clone();
        Arc::new(move |transfer| {
            progress.emit(offset + transfer.bytes_done, false)
        })
    }

    pub fn file_started(&self, name: &str) {
        *self.current.lock() = Some(name.to_owned());
        self.emit(0, true);
    }

    /// For work that runs on several files at once and reports bytes as they
    /// go by.
    pub fn add_bytes(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        self.emit(0, false);
    }

    /// `consumed` is how many of the total bytes the file accounted for.
    pub fn file_done(&self, consumed: u64) {
        self.done.fetch_add(consumed, Ordering::Relaxed);
        self.files_done.fetch_add(1, Ordering::Relaxed);
        self.emit(0, true);
    }

    /// Starts counting a file that is handled while other files are. The
    /// file accounts for `consumed` of the total bytes.
    pub fn begin_file(
        self: &Arc<Self>,
        name: &str,
        consumed: u64,
    ) -> Arc<FileProgress> {
        self.file_started(name);
        Arc::new(FileProgress {
            reporter: self.clone(),
            consumed,
            counted: AtomicU64::new(0),
        })
    }
}

/// The share of a [`TransferReporter`] that one file of several handled at
/// once has counted so far.
pub struct FileProgress {
    reporter: Arc<TransferReporter>,
    consumed: u64,
    counted: AtomicU64,
}

impl FileProgress {
    /// Counts the file as done up to `bytes` of what it accounts for. Going
    /// back, or past the whole, changes nothing.
    pub fn advance_to(&self, bytes: u64) {
        let bytes = bytes.min(self.consumed);
        let before = self.counted.fetch_max(bytes, Ordering::Relaxed);
        if bytes > before {
            self.reporter.add_bytes(bytes - before);
        }
    }

    /// A callback for a transfer of the file whose bytes count on top of the
    /// `offset` bytes already accounted for.
    pub fn callback(self: &Arc<Self>, offset: u64) -> ProgressCallback {
        let progress = self.clone();
        Arc::new(move |transfer| {
            progress.advance_to(offset + transfer.bytes_done)
        })
    }

    /// Counts what is left of the file and the file itself as done.
    pub fn finish(&self) {
        self.advance_to(self.consumed);
        self.reporter.file_done(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::sftp::run_bounded;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    async fn handle(
        reporter: &Arc<TransferReporter>,
        name: &str,
        steps: u64,
        pause: Duration,
    ) -> crate::Result<()> {
        let file = reporter.begin_file(name, 100);
        for step in 1..=steps {
            tokio::time::sleep(pause).await;
            file.advance_to(100 * step / steps);
        }
        file.finish();
        Ok(())
    }

    #[tokio::test]
    async fn a_slow_file_at_the_end_of_the_pool_keeps_the_progress_moving() {
        let seen = Arc::new(Mutex::new(Vec::<u64>::new()));
        let sink = seen.clone();
        let reporter = TransferReporter::new(
            Arc::new(move |progress: &TransferProgress| {
                sink.lock().push(progress.bytes_done);
            }),
            900,
            9,
        );
        let items: Vec<(&str, u64, Duration)> = (0..8)
            .map(|_| ("fast", 1, Duration::from_millis(1)))
            .chain([("slow", 12, Duration::from_millis(40))])
            .collect();

        let (finished, result) = run_bounded(
            items,
            4,
            &CancellationToken::new(),
            |(name, steps, pause), _| {
                let reporter = reporter.clone();
                async move { handle(&reporter, name, steps, pause).await }
            },
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(finished.len(), 9);
        let seen = seen.lock();
        let mut while_slow: Vec<u64> = seen
            .iter()
            .copied()
            .filter(|done| *done > 800 && *done < 900)
            .collect();
        while_slow.dedup();
        assert!(
            while_slow.len() >= 3,
            "the bar moved only {while_slow:?} during the last file"
        );
        assert!(while_slow.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(seen.last().copied(), Some(900));
    }
}
