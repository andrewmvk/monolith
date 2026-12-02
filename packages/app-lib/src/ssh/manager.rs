//! One live SFTP session per saved server.
//!
//! A session is opened on first use and shared by every file operation until
//! it dies or the server's connection details change. The server's log tail
//! and RCON connection are tied to the same lifetime.
use crate::ErrorKind;
use crate::ssh::metrics::MetricsState;
use crate::ssh::rcon::{BoxedStream, RconClient};
use crate::ssh::sftp::{SftpClient, is_disconnected};
use crate::ssh::terminal::TerminalSession;
use dashmap::DashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_AND_OPEN_TIMEOUT: Duration = Duration::from_secs(60);
const FAILURE_MEMORY: Duration = Duration::from_secs(10);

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

/// The live client of a server, or why the last attempt to get one failed.
#[derive(Default)]
struct Connection {
    client: Option<Arc<SftpClient>>,
    failure: Option<ConnectFailure>,
}

/// A failed connect that later calls get back instead of trying again.
/// Failures that only the user can fix, such as wrong credentials, are
/// kept until the server is edited or its host key is trusted; others only
/// for a short time, so a host that is down is not contacted by every call.
struct ConnectFailure {
    at: Instant,
    kind: ErrorKind,
}

impl ConnectFailure {
    fn remember(error: &crate::Error) -> Option<Self> {
        Some(Self {
            at: Instant::now(),
            kind: duplicate(error.downcast_ref::<ErrorKind>()?)?,
        })
    }

    fn applies(&self) -> bool {
        self.is_until_edited() || self.at.elapsed() < FAILURE_MEMORY
    }

    fn is_until_edited(&self) -> bool {
        self.kind.is_permanent_ssh_failure()
            && !matches!(
                self.kind,
                ErrorKind::SshSftpUnavailable
                    | ErrorKind::SshKeyFileUnreadable(_)
            )
    }

    fn replay(&self) -> crate::Error {
        duplicate(&self.kind)
            .expect("only duplicable kinds are remembered")
            .into()
    }
}

/// A copy of the errors a connect can end with, which are not `Clone`.
fn duplicate(kind: &ErrorKind) -> Option<ErrorKind> {
    Some(match kind {
        ErrorKind::SshConnectionFailed(message) => {
            ErrorKind::SshConnectionFailed(message.clone())
        }
        ErrorKind::SshHostKeyUnknown { fingerprint } => {
            ErrorKind::SshHostKeyUnknown {
                fingerprint: fingerprint.clone(),
            }
        }
        ErrorKind::SshHostKeyChanged { expected, actual } => {
            ErrorKind::SshHostKeyChanged {
                expected: expected.clone(),
                actual: actual.clone(),
            }
        }
        ErrorKind::SshKeyFileUnreadable(reason) => {
            ErrorKind::SshKeyFileUnreadable(reason.clone())
        }
        ErrorKind::SshAuthFailed => ErrorKind::SshAuthFailed,
        ErrorKind::SshSecretMissing => ErrorKind::SshSecretMissing,
        ErrorKind::SshSecretUnreadable => ErrorKind::SshSecretUnreadable,
        ErrorKind::SshKeyPassphraseRequired => {
            ErrorKind::SshKeyPassphraseRequired
        }
        ErrorKind::SshKeyInvalid => ErrorKind::SshKeyInvalid,
        ErrorKind::SshSftpUnavailable => ErrorKind::SshSftpUnavailable,
        _ => return None,
    })
}

#[derive(Default)]
struct Entry {
    client: Mutex<Connection>,
    rcon: Arc<Mutex<Option<RconSession>>>,
    metrics: Arc<Mutex<MetricsState>>,
    tail: parking_lot::Mutex<Option<TailSlot>>,
    terminal: parking_lot::Mutex<Option<Arc<TerminalSession>>>,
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

    /// The terminal session of `id`, while it is alive.
    pub fn terminal(&self, id: &str) -> Option<Arc<TerminalSession>> {
        let entry = self.entries.get(id)?;
        let session = entry.terminal.lock().clone()?;
        (!session.is_closed()).then_some(session)
    }

    /// Keeps `session` as the terminal of `id`, closing the one it replaces.
    pub fn set_terminal(&self, id: &str, session: Arc<TerminalSession>) {
        if let Some(previous) = self.entry(id).terminal.lock().replace(session)
        {
            previous.close();
        }
    }

    pub fn close_terminal(&self, id: &str) {
        if let Some(entry) = self.entries.get(id)
            && let Some(session) = entry.terminal.lock().take()
        {
            session.close();
        }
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
        if let Some(client) = slot.client.as_ref()
            && !client.is_closed()
        {
            return Ok(client.clone());
        }
        if let Some(stale) = slot.client.take() {
            close(stale).await;
        }
        if let Some(failure) = &slot.failure {
            if failure.applies() {
                return Err(failure.replay());
            }
            slot.failure = None;
        }
        let connected = timeout(CONNECT_AND_OPEN_TIMEOUT, connect())
            .await
            .unwrap_or_else(|_| {
                Err(ErrorKind::SshConnectionFailed(
                    "the server did not answer in time".into(),
                )
                .into())
            });
        match connected {
            Ok(client) => {
                let client = Arc::new(client);
                slot.client = Some(client.clone());
                Ok(client)
            }
            Err(error) => {
                slot.failure = ConnectFailure::remember(&error);
                Err(error)
            }
        }
    }

    /// Lets the next call of `id` connect again even though the last
    /// attempt failed, for when the user has seen the problem fixed.
    pub async fn retry_connect(&self, id: &str) {
        if let Some(entry) = self.entries.get(id).map(|entry| entry.clone()) {
            entry.client.lock().await.failure = None;
        }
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
            .client
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, client))
            && let Some(stale) = slot.client.take()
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
        if let Some(session) = entry.terminal.lock().take() {
            session.close();
        }
        entry.rcon.lock().await.take();
        if let Some(client) = entry.client.lock().await.client.take() {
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

    #[tokio::test]
    async fn a_failed_connect_is_not_repeated_until_it_is_cleared() {
        let sessions = SshSessions::default();
        let attempts = AtomicU64::new(0);
        let connect = || async {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err::<SftpClient, crate::Error>(ErrorKind::SshAuthFailed.into())
        };

        for _ in 0..3 {
            let error = sessions
                .client("a", &connect)
                .await
                .err()
                .expect("the connect fails");
            assert!(matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::SshAuthFailed)
            ));
        }
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        sessions.retry_connect("a").await;
        assert!(sessions.client("a", &connect).await.is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_network_failure_is_remembered_for_a_short_time_only() {
        let sessions = SshSessions::default();
        let attempts = AtomicU64::new(0);
        let connect = || async {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err::<SftpClient, crate::Error>(
                ErrorKind::SshConnectionFailed("no route".into()).into(),
            )
        };

        assert!(sessions.client("a", &connect).await.is_err());
        assert!(sessions.client("a", &connect).await.is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        sessions
            .entry("a")
            .client
            .lock()
            .await
            .failure
            .as_mut()
            .expect("the failure is remembered")
            .at = Instant::now() - FAILURE_MEMORY * 2;
        assert!(sessions.client("a", &connect).await.is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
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
