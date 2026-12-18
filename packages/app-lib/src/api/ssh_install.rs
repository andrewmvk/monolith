//! Making the loader and Minecraft version of a saved server real: putting
//! the server jar on it and recording what the user picked.
//!
//! A single server jar is downloaded and written, with a `start.sh` that runs
//! it. A `start.sh` that Monolith wrote for another jar is rewritten, so a
//! changed loader starts the new jar. For Forge, NeoForge and Quilt the
//! official installer is downloaded, with a `start.sh` that runs it on the
//! first start. The server is never started or stopped from here.
use crate::ErrorKind;
use crate::api::ssh_capabilities::can_run_commands;
use crate::api::ssh_content::sync_platform;
use crate::api::ssh_files::with_client;
use crate::api::ssh_servers::{load_record, not_found, require};
use crate::ssh::install::resolve::{resolve_installer, resolve_source};
use crate::ssh::install::run::{HttpDownloader, install_jar};
use crate::ssh::install::source::{
    InstallTarget, label, platform_support, target_for,
};
use crate::ssh::install::start_script::InstallerScript;
use crate::ssh::manager::Retry;
use crate::ssh::process::{StartScript, ensure_script, ensure_start_script};
use crate::ssh::sftp::SftpClient;
use crate::ssh::sftp::check_cancelled;
use crate::ssh::validation::{
    invalid, validate_game_version, validate_loader, validate_loader_version,
};
use crate::state::State;
use crate::state::ssh_servers;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub use crate::ssh::install::source::{PlatformSupport, UnsupportedReason};
pub use crate::ssh::sftp::{ProgressCallback, TransferProgress};
pub use crate::state::ssh_servers::SshServer;

/// Which loaders can be installed on a server, and why the others cannot.
/// Forge, NeoForge and Quilt get their installer downloaded.
pub fn platforms() -> Vec<PlatformSupport> {
    platform_support()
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
    /// The jar that was written, or the installer that was downloaded,
    /// relative to the server's folder.
    pub file_name: String,
    /// Whether `file_name` is an installer and not a server jar.
    pub installer_only: bool,
    /// Whether a `start.sh` for the jar or the installer was written. An
    /// installer without one has to be run by the owner on the host.
    pub start_script: bool,
    pub bytes: u64,
}

fn installable(loader: &str) -> crate::Result<InstallTarget> {
    target_for(loader)
        .map_err(|_| ErrorKind::SshInstallUnsupported(label(loader)).into())
}

struct Performed {
    loader: &'static str,
    loader_version: Option<String>,
    file_name: String,
    installer_only: bool,
    start_script: bool,
    bytes: u64,
}

/// Whether the server has one of `files`, which is how an installation that
/// was only recorded is told from one that was done.
async fn has_any_file(
    client: &SftpClient,
    files: &[String],
) -> crate::Result<bool> {
    for file in files {
        if client.file_status(file).await?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the server already has a file that starts it as `target`.
pub(crate) async fn start_file_present(
    id: &str,
    target: InstallTarget,
) -> crate::Result<bool> {
    let files = target.start_files();
    with_client(id, Retry::Safe, |client| {
        let files = &files;
        async move { has_any_file(&client, files).await }
    })
    .await
}

/// Records the loader and versions of a server, such as ones the user or a
/// modpack install picked, without touching the server.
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
    require(id).await
}

/// Downloads the server jar of a loader and Minecraft version and writes it
/// to the server's folder, then records the loader and versions for the
/// server. The jar is `server.jar`, or `fabric-server-launch.jar` for Fabric.
/// A `start.sh` that runs the jar is written when the server runs commands:
/// a missing one is created, one that Monolith wrote for another jar is
/// replaced, and one the owner wrote is left alone. For Forge, NeoForge and
/// Quilt the official installer jar is downloaded into the server's folder,
/// with a `start.sh` that runs it the first time the server starts (except for
/// Forge before Minecraft 1.17, which the owner installs on the host). Nothing
/// on the server changes when the download fails or is cancelled.
#[tracing::instrument(skip(progress, cancel))]
pub async fn install(
    id: &str,
    change: InstallationChange,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<InstallReport> {
    let state = State::get().await?;
    let record = load_record(&state, id).await?;
    let writes_start_script = can_run_commands(record.server.capabilities);
    let loader = validate_loader(change.loader.as_deref())?
        .ok_or_else(|| invalid("loader", "must be chosen"))?;
    let target = installable(&loader)?;
    let game_version =
        validate_game_version(change.game_version.as_deref())?
            .ok_or_else(|| invalid("game version", "must be chosen"))?;
    let requested_loader_version =
        validate_loader_version(change.loader_version.as_deref())?;

    let performed = match target {
        InstallTarget::Jar(platform) => {
            let source = resolve_source(
                &state,
                platform,
                &game_version,
                requested_loader_version.as_deref(),
            )
            .await?;
            check_cancelled(cancel)?;
            let (bytes, start_script) =
                with_client(id, Retry::Never, |client| {
                    let (source, progress) = (&source, progress.clone());
                    async move {
                        let bytes = install_jar(
                            &client,
                            &HttpDownloader,
                            source,
                            platform.jar_name(),
                            progress,
                            cancel,
                        )
                        .await?;
                        let start_script = writes_start_script
                            && ensure_start_script(
                                &client,
                                platform.jar_name(),
                            )
                            .await?;
                        Ok((bytes, start_script))
                    }
                })
                .await?;
            Performed {
                loader: platform.loader(),
                loader_version: validate_loader_version(
                    source.loader_version.as_deref(),
                )?,
                file_name: platform.jar_name().to_owned(),
                installer_only: false,
                start_script,
                bytes,
            }
        }
        InstallTarget::Installer(installer) => {
            let source = resolve_installer(
                &state,
                installer,
                &game_version,
                requested_loader_version.as_deref(),
            )
            .await?;
            check_cancelled(cancel)?;
            let script = InstallerScript::new(
                installer,
                &game_version,
                source.loader_version.as_deref().unwrap_or_default(),
                &source.name,
            )
            .map(StartScript::Installer)
            .filter(|_| writes_start_script);
            let (bytes, start_script) =
                with_client(id, Retry::Never, |client| {
                    let (source, script, progress) =
                        (&source, &script, progress.clone());
                    async move {
                        let bytes = install_jar(
                            &client,
                            &HttpDownloader,
                            source,
                            &source.name,
                            progress,
                            cancel,
                        )
                        .await?;
                        let start_script = match script {
                            Some(script) => {
                                ensure_script(&client, script).await?
                            }
                            None => false,
                        };
                        Ok((bytes, start_script))
                    }
                })
                .await?;
            Performed {
                loader: installer.loader(),
                loader_version: source.loader_version.clone(),
                file_name: source.name.clone(),
                installer_only: true,
                start_script,
                bytes,
            }
        }
    };

    ssh_servers::set_installation(
        id,
        Some(performed.loader),
        Some(&game_version),
        performed.loader_version.as_deref(),
        &state.pool,
    )
    .await?;
    if let Err(error) = sync_platform(&state, id).await {
        tracing::warn!("could not refresh the content of {id}: {error}");
    }

    Ok(InstallReport {
        loader: performed.loader.to_owned(),
        game_version,
        loader_version: performed.loader_version,
        file_name: performed.file_name,
        installer_only: performed.installer_only,
        start_script: performed.start_script,
        bytes: performed.bytes,
    })
}
