//! One live SFTP session per saved server.
//!
//! A session is opened on first use and shared by every file operation until
//! it dies or the server's connection details change. The server's log tail
//! and RCON connection are tied to the same lifetime.
use crate::ssh::metrics::MetricsState;
use crate::ssh::rcon::{BoxedStream, RconClient};
use crate::ssh::sftp::{SftpClient, is_disconnected};
use dashmap::DashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);

static SESSIONS: LazyLock<SshSessions> = LazyLock::new(SshSessions::default);
static TAIL_GENERATION: AtomicU64 = AtomicU64::new(0);

/// An authenticated RCON connection to a server.
pub type RconSession = RconClient<BoxedStream>;

/// Whether repeating an operation after the session died is harmless.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    Safe,
    Never,
}

#[derive(Default)]
struct Entry {
    client: Mutex<Option<Arc<SftpClient>>>,
    rcon: Arc<Mutex<Option<RconSession>>>,
    metrics: Arc<Mutex<MetricsState>>,
    tail: parking_lot::Mutex<Option<TailSlot>>,
}

struct TailSlot {
    generation: u64,
    /// Whoever asked for the tail, so it can be stopped when that goes away.
    owner: String,
    token: CancellationToken,
}

impl Entry {
    fn cancel_tail(&self) {
        if let Some(slot) = self.tail.lock().take() {
            slot.token.cancel();
        }
    }

    fn cancel_tail_of(&self, owner: &str) {
        if let Some(slot) = self.tail.lock().take_if(|slot| slot.owner == owner)
        {
            slot.token.cancel();
        }
    }
}

/// The right to run the log tail of one server. Registering a new tail
/// cancels the previous one, so at most one runs per server.
pub struct TailRegistration {
    id: String,
    generation: u64,
    token: CancellationToken,
}

impl TailRegistration {
    pub fn token(&self) -> &CancellationToken {
        &self.token
    }
}

impl Drop for TailRegistration {
    fn drop(&mut self) {
        if let Some(entry) = SshSessions::global().entries.get(&self.id) {
            entry
                .tail
                .lock()
                .take_if(|slot| slot.generation == self.generation);
        }
        self.token.cancel();
    }
}

#[derive(Default)]
pub struct SshSessions {
    entries: DashMap<String, Arc<Entry>>,
}

impl SshSessions {
    pub fn global() -> &'static Self {
        &SESSIONS
    }

    fn entry(&self, id: &str) -> Arc<Entry> {
        self.entries.entry(id.to_owned()).or_default().clone()
    }

    /// The RCON connection slot of `id`. It is emptied when the server's
    /// session is forgotten.
    pub fn rcon(&self, id: &str) -> Arc<Mutex<Option<RconSession>>> {
        self.entry(id).rcon.clone()
    }

    /// What is remembered between the metrics polls of `id`. It is dropped
    /// when the server's session is forgotten.
    pub fn metrics(&self, id: &str) -> Arc<Mutex<MetricsState>> {
        self.entry(id).metrics.clone()
    }

    /// Registers the log tail of `id` for `owner`, cancelling the one that
    /// was running.
    pub fn begin_tail(&self, id: &str, owner: &str) -> TailRegistration {
        let entry = self.entry(id);
        let token = CancellationToken::new();
        let generation = TAIL_GENERATION.fetch_add(1, Ordering::Relaxed);
        let previous = entry.tail.lock().replace(TailSlot {
            generation,
            owner: owner.to_owned(),
            token: token.clone(),
        });
        if let Some(previous) = previous {
            previous.token.cancel();
        }
        TailRegistration {
            id: id.to_owned(),
            generation,
            token,
        }
    }

    /// Cancels the log tail of `id`, if one is running.
    pub fn stop_tail(&self, id: &str) {
        if let Some(entry) = self.entries.get(id) {
            entry.cancel_tail();
        }
    }

    /// Cancels every log tail that `owner` started.
    pub fn stop_tails_of(&self, owner: &str) {
        for entry in &self.entries {
            entry.cancel_tail_of(owner);
        }
    }

    /// The live session of `id`. A session that has ended is replaced by
    /// `connect`, which runs at most once at a time per server.
    pub async fn client<F, Fut>(
        &self,
        id: &str,
        connect: F,
    ) -> crate::Result<Arc<SftpClient>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = crate::Result<SftpClient>>,
    {
        let entry = self.entry(id);
        let mut slot = entry.client.lock().await;
        if let Some(client) = slot.as_ref()
            && !client.is_closed()
        {
            return Ok(client.clone());
        }
        if let Some(stale) = slot.take() {
            close(stale).await;
        }
        let client = Arc::new(connect().await?);
        *slot = Some(client.clone());
        Ok(client)
    }

    /// Runs `operation` on the live session of `id`. A dead session is
    /// replaced by `connect` before the operation starts; when it dies
    /// during a [`Retry::Safe`] operation, the operation runs once more on
    /// a fresh session. Reconnecting verifies the host key again.
    pub async fn run<T, C, CFut, F, Fut>(
        &self,
        id: &str,
        retry: Retry,
        connect: C,
        operation: F,
    ) -> crate::Result<T>
    where
        C: Fn() -> CFut,
        CFut: Future<Output = crate::Result<SftpClient>>,
        F: Fn(Arc<SftpClient>) -> Fut,
        Fut: Future<Output = crate::Result<T>>,
    {
        let mut retried = false;
        loop {
            let client = self.client(id, &connect).await?;
            match operation(client.clone()).await {
                Err(error) if is_disconnected(&error) => {
                    self.evict(id, &client).await;
                    if retry == Retry::Safe && !retried {
                        retried = true;
                        continue;
                    }
                    return Err(error);
                }
                result => return result,
            }
        }
    }

    /// Drops `client` if it is still the session of `id`, so that the next
    /// operation reconnects.
    async fn evict(&self, id: &str, client: &Arc<SftpClient>) {
        let entry = self.entry(id);
        let mut slot = entry.client.lock().await;
        if slot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, client))
            && let Some(stale) = slot.take()
        {
            close(stale).await;
        }
    }

    /// Ends the session of `id`, for example because its connection details
    /// changed or the server was deleted.
    pub async fn forget(&self, id: &str) {
        let Some((_, entry)) = self.entries.remove(id) else {
            return;
        };
        entry.cancel_tail();
        entry.rcon.lock().await.take();
        if let Some(client) = entry.client.lock().await.take() {
            close(client).await;
        }
    }

    pub async fn close_all(&self) {
        let ids: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        for id in ids {
            self.forget(&id).await;
        }
    }
}

async fn close(client: Arc<SftpClient>) {
    let _ = timeout(CLOSE_TIMEOUT, client.close()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_only_the_tails_of_the_owner() {
        let sessions = SshSessions::default();
        let mine = sessions.begin_tail("a", "main");
        let other = sessions.begin_tail("b", "popout");

        sessions.stop_tails_of("main");

        assert!(mine.token().is_cancelled());
        assert!(!other.token().is_cancelled());
    }

    #[test]
    fn a_replaced_tail_belongs_to_its_new_owner() {
        let sessions = SshSessions::default();
        let old = sessions.begin_tail("a", "old");
        let new = sessions.begin_tail("a", "new");
        assert!(old.token().is_cancelled());

        sessions.stop_tails_of("old");

        assert!(!new.token().is_cancelled());
    }
}
