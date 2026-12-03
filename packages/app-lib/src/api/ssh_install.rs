//! Making the loader and Minecraft version of a saved server real: putting
//! the server jar on it, suggesting what it already runs, and recording what
//! the user confirmed.
//!
//! The host has no shell, so installing is limited to what a single jar
//! download can do; see [`platforms`]. The server is never started or
//! stopped from here: the user restarts it on their host.
use crate::ErrorKind;
use crate::api::ssh_content::{note_platform_change, sync_platform};
use crate::api::ssh_files::with_client;
use crate::api::ssh_servers::{load_record, not_found, require};
use crate::ssh::install::detect;
use crate::ssh::install::resolve::resolve_source;
use crate::ssh::install::run::{HttpDownloader, install_jar};
use crate::ssh::install::source::{InstallPlatform, platform_for};
use crate::ssh::manager::Retry;
use crate::ssh::sftp::check_cancelled;
use crate::ssh::validation::{
    invalid, validate_game_version, validate_loader, validate_loader_version,
};
use crate::state::State;
use crate::state::ssh_servers;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub use crate::ssh::install::detect::{
    DetectedInstallation, Evidence, EvidenceField, EvidenceSource,
};
pub use crate::ssh::install::source::{PlatformSupport, UnsupportedReason};
pub use crate::ssh::sftp::{ProgressCallback, TransferProgress};
pub use crate::state::ssh_servers::SshServer;

/// Which loaders can be installed on a server, and why the others cannot.
pub fn platforms() -> Vec<PlatformSupport> {
    crate::ssh::install::source::platform_support()
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstallationChange {
    /// `vanilla` or a loader id; empty clears it.
    pub loader: Option<String>,
    pub game_version: Option<String>,
    pub loader_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallReport {
    pub loader: String,
    pub game_version: String,
    pub loader_version: Option<String>,
    /// The jar that was written, relative to the server's folder.
    pub file_name: String,
    pub bytes: u64,
}

fn installable(loader: &str) -> crate::Result<InstallPlatform> {
    platform_for(loader).map_err(|_| {
        ErrorKind::SshInstallUnsupported(crate::ssh::install::source::label(
            loader,
        ))
        .into()
    })
}

/// Records the loader and versions of a server, such as ones the user
/// picked or confirmed after a detection, without touching the server.
#[tracing::instrument]
pub async fn set_installation(
    id: &str,
    change: InstallationChange,
) -> crate::Result<SshServer> {
    let state = State::get().await?;
    let loader = validate_loader(change.loader.as_deref())?;
    let game_version = validate_game_version(change.game_version.as_deref())?;
    let loader_version =
        validate_loader_version(change.loader_version.as_deref())?;
    if !ssh_servers::set_installation(
        id,
        loader.as_deref(),
        game_version.as_deref(),
        loader_version.as_deref(),
        &state.pool,
    )
    .await?
    {
        return Err(not_found(id));
    }
    note_platform_change(&state, id).await?;
    require(id).await
}

/// Downloads the server jar of a loader and Minecraft version and writes it
/// to the server's folder, then records the loader and versions for the
/// server. The jar is `server.jar`, or `fabric-server-launch.jar` for Fabric.
/// Nothing on the server changes when the download fails or is cancelled.
#[tracing::instrument(skip(progress, cancel))]
pub async fn install(
    id: &str,
    change: InstallationChange,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<InstallReport> {
    let state = State::get().await?;
    load_record(&state, id).await?;
    let loader = validate_loader(change.loader.as_deref())?
        .ok_or_else(|| invalid("loader", "must be chosen"))?;
    let platform = installable(&loader)?;
    let game_version =
        validate_game_version(change.game_version.as_deref())?
            .ok_or_else(|| invalid("game version", "must be chosen"))?;
    let requested_loader_version =
        validate_loader_version(change.loader_version.as_deref())?;

    let source = resolve_source(
        &state,
        platform,
        &game_version,
        requested_loader_version.as_deref(),
    )
    .await?;
    check_cancelled(cancel)?;

    let bytes = with_client(id, Retry::Never, |client| {
        let (source, progress) = (&source, progress.clone());
        async move {
            install_jar(
                &client,
                &HttpDownloader,
                source,
                platform.jar_name(),
                progress,
                cancel,
            )
            .await
        }
    })
    .await?;

    let loader_version = if platform.has_loader_version() {
        validate_loader_version(source.loader_version.as_deref())?
    } else {
        None
    };
    ssh_servers::set_installation(
        id,
        Some(platform.loader()),
        Some(&game_version),
        loader_version.as_deref(),
        &state.pool,
    )
    .await?;
    if let Err(error) = sync_platform(&state, id).await {
        tracing::warn!("could not refresh the content of {id}: {error}");
        note_platform_change(&state, id).await?;
    }

    Ok(InstallReport {
        loader: platform.loader().to_owned(),
        game_version,
        loader_version,
        file_name: platform.jar_name().to_owned(),
        bytes,
    })
}

/// Looks at the manifest and the files of a server and suggests its loader
/// and Minecraft version. Nothing is recorded: the caller decides.
#[tracing::instrument]
pub async fn detect(id: &str) -> crate::Result<DetectedInstallation> {
    with_client(id, Retry::Safe, |client| async move {
        detect::discover(&client).await
    })
    .await
}
