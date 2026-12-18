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
}
