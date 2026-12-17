use dashmap::DashMap;
use std::sync::Arc;
use tokio::sync::{Mutex, OwnedMutexGuard};

/// One async mutex per key, created on first use, so that work on one
/// instance or server never waits for another.
#[derive(Default)]
pub(crate) struct KeyedLocks {
    locks: DashMap<String, Arc<Mutex<()>>>,
}

impl KeyedLocks {
    fn entry(&self, key: &str) -> Arc<Mutex<()>> {
        self.locks.entry(key.to_owned()).or_default().clone()
    }

    /// The lock of `key`, or `None` when somebody else holds it.
    pub(crate) fn try_lock(&self, key: &str) -> Option<OwnedMutexGuard<()>> {
        self.entry(key).try_lock_owned().ok()
    }
}
