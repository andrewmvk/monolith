//! CPU, memory and storage of saved SSH servers.
//!
//! The numbers come from the host's `/proc` over the server's SFTP session,
//! see [`crate::ssh::metrics`]. Storage is the size of the server folder; it
//! is walked in the background and cached, so a poll never waits for it.
use crate::api::ssh_files::with_client;
use crate::ssh::manager::{Retry, SshSessions};
use crate::ssh::metrics::{self, MetricsState};
use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// The most entries a storage walk looks at.
const STORAGE_MAX_ENTRIES: usize = 200_000;
/// The longest a storage walk runs.
const STORAGE_MAX_TIME: Duration = Duration::from_secs(20);

/// The load of a server. A server that is not running is a result with
/// zeros, not an error.
#[derive(Debug, Default, Serialize)]
pub struct SshServerMetrics {
    /// The host offers what is needed to measure the server. When it does
    /// not, for example because it is not Linux or SFTP is confined to the
    /// server folder, every other field is meaningless.
    pub available: bool,
    /// A process of the server was found.
    pub running: bool,
    /// The share of the host's CPU time the server uses, from 0 to 100.
    pub cpu_percent: f64,
    pub ram_usage_bytes: u64,
    /// The host's memory, or the cgroup limit when that is smaller.
    pub ram_total_bytes: u64,
    /// The size of the server folder, once it has been measured.
    pub storage_usage_bytes: Option<u64>,
}

fn start_storage_walk(id: &str, slot: Arc<Mutex<MetricsState>>) {
    let id = id.to_owned();
    tokio::spawn(async move {
        let started = Instant::now();
        let size = with_client(&id, Retry::Safe, |client| async move {
            client
                .directory_size(STORAGE_MAX_ENTRIES, STORAGE_MAX_TIME)
                .await
        })
        .await
        .ok();
        slot.lock().await.finish_storage_walk(
            size.map(|size| size.bytes),
            started.elapsed(),
        );
    });
}

#[tracing::instrument]
pub async fn get(id: &str) -> crate::Result<SshServerMetrics> {
    let slot = SshSessions::global().metrics(id);
    let reading = with_client(id, Retry::Safe, |client| {
        let slot = slot.clone();
        async move {
            let mut state = slot.lock().await;
            metrics::collect(&client, &mut state).await
        }
    })
    .await?;
    let Some(reading) = reading else {
        return Ok(SshServerMetrics::default());
    };

    let storage_usage_bytes = {
        let mut state = slot.lock().await;
        if state.begin_storage_walk() {
            start_storage_walk(id, slot.clone());
        }
        state.storage_bytes()
    };
    Ok(SshServerMetrics {
        available: true,
        running: reading.running,
        cpu_percent: reading.cpu_percent,
        ram_usage_bytes: reading.ram_usage_bytes,
        ram_total_bytes: reading.ram_total_bytes,
        storage_usage_bytes,
    })
}
