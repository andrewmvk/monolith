//! Asking the official sources which jar a loader and version stand for.
//!
//! The only requests made are to Modrinth's launcher metadata, Fabric's and
//! Quilt's meta servers and the Forge, NeoForge and Quilt Maven repositories,
//! for the version the user picked.
use super::installer::{
    Installer, QUILT_INSTALLER_VERSIONS_URL, installer_source, installer_url,
    parse_sha1, pick_quilt_installer,
};
use super::source::{
    FABRIC_META_URL, InstallPlatform, JarSource, fabric_source, label,
    pick_fabric_installer, vanilla_source,
};
use crate::ErrorKind;
use crate::ssh::content::pack::pick_loader_version;
use crate::ssh::validation::{validate_game_version, validate_loader_version};
use crate::state::State;
use crate::util::fetch;
use minecraft_meta_manifest::minecraft::VersionManifest;
use reqwest::Method;

fn unavailable(what: String) -> crate::Error {
    ErrorKind::SshInstallUnavailable(what).into()
}

pub(super) fn is_not_found(error: &crate::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<reqwest::Error>()
            .and_then(reqwest::Error::status)
            == Some(reqwest::StatusCode::NOT_FOUND)
    })
}

async fn get_bytes(
    state: &State,
    url: &str,
    missing: impl FnOnce() -> String,
) -> crate::Result<bytes::Bytes> {
    fetch::fetch(url, None, None, None, &state.api_semaphore, &state.pool)
        .await
        .map_err(|error| {
            if is_not_found(&error) {
                unavailable(missing())
            } else {
                error
            }
        })
}

/// The newest stable version of `loader` for `game_version`, from the loader
/// versions Modrinth's launcher metadata lists. `None` when there is none.
pub async fn default_loader_version(
    loader: &str,
    game_version: &str,
) -> crate::Result<Option<String>> {
    let key = if loader.eq_ignore_ascii_case("neoforge") {
        "neo".to_owned()
    } else {
        loader.to_ascii_lowercase()
    };
    let manifest = crate::api::metadata::get_loader_versions(&key).await?;
    Ok(pick_loader_version(&manifest, game_version))
}

/// Works out the jar for `platform` at `game_version`. `loader_version` is
/// the Fabric loader version; when it is missing, the newest stable Fabric
/// loader is used. The versions must be validated by the caller, since they
/// go into URLs.
pub async fn resolve_source(
    state: &State,
    platform: InstallPlatform,
    game_version: &str,
    loader_version: Option<&str>,
) -> crate::Result<JarSource> {
    match platform {
        InstallPlatform::Vanilla => resolve_vanilla(state, game_version).await,
        InstallPlatform::Fabric => {
            resolve_fabric(state, game_version, loader_version).await
        }
    }
}

async fn resolve_vanilla(
    state: &State,
    game_version: &str,
) -> crate::Result<JarSource> {
    let (catalog, index) =
        crate::launcher::resolve_minecraft_manifest(game_version, state)
            .await
            .map_err(|error| {
                if error.downcast_ref::<ErrorKind>().is_some_and(|kind| {
                    matches!(kind, ErrorKind::LauncherError(_))
                }) {
                    unavailable(format!("Minecraft {game_version}"))
                } else {
                    error
                }
            })?;
    let entry = &catalog.versions[index];
    let sha1 = entry.sha1.to_string();
    let manifest: VersionManifest = fetch::fetch_json(
        Method::GET,
        entry.url.as_str(),
        Some(&sha1),
        None,
        None,
        &state.fetch_semaphore,
        &state.pool,
    )
    .await?;
    vanilla_source(game_version, &manifest)
}

async fn resolve_fabric(
    state: &State,
    game_version: &str,
    loader_version: Option<&str>,
) -> crate::Result<JarSource> {
    let loader_version = match loader_version {
        Some(version) => version.to_owned(),
        None => default_loader_version("fabric", game_version)
            .await?
            .ok_or_else(|| {
                unavailable(format!("Fabric for Minecraft {game_version}"))
            })?,
    };
    let installers =
        get_bytes(state, &format!("{FABRIC_META_URL}/installer"), || {
            "the Fabric server launcher".to_owned()
        })
        .await?;
    let installer = pick_fabric_installer(&installers)?;
    Ok(fabric_source(game_version, &loader_version, &installer))
}

/// Works out the installer jar of `installer` for `game_version`. When
/// `loader_version` is missing, the newest stable loader for that Minecraft
/// version is used.
pub async fn resolve_installer(
    state: &State,
    installer: Installer,
    game_version: &str,
    loader_version: Option<&str>,
) -> crate::Result<JarSource> {
    let game_version = validate_game_version(Some(game_version))?
        .ok_or_else(|| unavailable("a Minecraft version".to_owned()))?;
    let loader_version = match validate_loader_version(loader_version)? {
        Some(version) => version,
        None => {
            let manifest = crate::api::metadata::get_loader_versions(
                installer.metadata_name(),
            )
            .await?;
            crate::ssh::content::pack::pick_loader_version(
                &manifest,
                &game_version,
            )
            .ok_or_else(|| {
                unavailable(format!(
                    "{} for Minecraft {game_version}",
                    label(installer.loader())
                ))
            })?
        }
    };

    let artifact_version = match installer {
        Installer::Quilt => {
            let versions =
                get_bytes(state, QUILT_INSTALLER_VERSIONS_URL, || {
                    "the Quilt installer".to_owned()
                })
                .await?;
            pick_quilt_installer(&versions)?
        }
        _ => loader_version.clone(),
    };
    let url = installer_url(installer, &game_version, &artifact_version);
    let sha1 = get_bytes(state, &format!("{url}.sha1"), || {
        format!(
            "{} {loader_version} for Minecraft {game_version}",
            label(installer.loader())
        )
    })
    .await?;
    let sha1 = parse_sha1(&sha1).ok_or_else(|| {
        unavailable(format!(
            "{} {loader_version}, which has no checksum",
            label(installer.loader())
        ))
    })?;
    Ok(installer_source(url, &loader_version, &sha1))
}
