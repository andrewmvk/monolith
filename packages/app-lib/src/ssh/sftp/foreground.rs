//! Lets long reads on the one SFTP session give way to the requests a person
//! is waiting for.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// The longest a background read waits for the requests of a person before it
/// goes on, so that it is never held back for good.
const YIELD_CAP: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Foreground {
    waiting: AtomicUsize,
    idle: Notify,
}

/// Held while a request that a person waits for is being served. Background
/// reads of the same session pause until every guard is dropped.
pub struct ForegroundGuard {
    gate: Arc<Foreground>,
}

impl Foreground {
    pub(super) fn begin(self: &Arc<Self>) -> ForegroundGuard {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        ForegroundGuard { gate: self.clone() }
    }

    /// Returns once no person waits on the session, or after [`YIELD_CAP`].
    pub(super) async fn wait_idle(
        &self,
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        if self.waiting.load(Ordering::SeqCst) == 0 {
            return Ok(());
        }
        let waiting = async {
            loop {
                let notified = self.idle.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.waiting.load(Ordering::SeqCst) == 0 {
                    return;
                }
                notified.await;
            }
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(super::cancelled()),
            _ = tokio::time::timeout(YIELD_CAP, waiting) => Ok(()),
        }
    }
}

impl Drop for ForegroundGuard {
    fn drop(&mut self) {
        if self.gate.waiting.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.gate.idle.notify_waiters();
        }
    }
}
