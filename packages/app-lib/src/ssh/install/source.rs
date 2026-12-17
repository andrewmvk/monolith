//! Which server jars can be put on a server without running anything on it,
//! and what the official sources say about them.
//!
//! A host reached over SFTP has no shell, so a loader whose installer has to
//! be run with Java (Forge, NeoForge, Quilt) cannot be installed, and a jar
//! that has to be built (Spigot, Bukkit) cannot be downloaded. Paper and
//! Purpur have a download but are not offered. Vanilla and Fabric each have a
//! single jar that can be fetched and written.
use serde::{Deserialize, Serialize};

/// The name the server jar of vanilla gets, which is what hosting panels
/// start by default.
const DEFAULT_JAR_NAME: &str = "server.jar";

/// The Fabric launcher looks for the vanilla `server.jar` next to itself and
/// downloads it when it is missing, so it must not take that name.
const FABRIC_JAR_NAME: &str = "fabric-server-launch.jar";

pub const FABRIC_META_URL: &str = "https://meta.fabricmc.net/v2/versions";

/// Loaders Monolith can record for a server, in the order the UI lists them.
const KNOWN_LOADERS: [&str; 9] = [
    "vanilla", "fabric", "quilt", "forge", "neoforge", "paper", "purpur",
    "spigot", "bukkit",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPlatform {
    Vanilla,
    Fabric,
}

impl InstallPlatform {
    pub fn loader(self) -> &'static str {
        match self {
            Self::Vanilla => "vanilla",
            Self::Fabric => "fabric",
        }
    }

    /// The file name the jar is written under, in the server's folder.
    pub fn jar_name(self) -> &'static str {
        match self {
            Self::Vanilla => DEFAULT_JAR_NAME,
            Self::Fabric => FABRIC_JAR_NAME,
        }
    }
}

/// Why a loader cannot be installed from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnsupportedReason {
    /// Its installer has to be run with Java on the server.
    NeedsInstaller,
    /// Its jar has to be built, and there is no download of it.
    NeedsBuild,
    /// It can be a server platform, but Monolith does not install its jar.
    NotOffered,
    Unknown,
}

/// Maps a loader id to what can be installed, or says why nothing can.
pub fn platform_for(
    loader: &str,
) -> Result<InstallPlatform, UnsupportedReason> {
    match loader.to_ascii_lowercase().as_str() {
        "vanilla" => Ok(InstallPlatform::Vanilla),
        "fabric" => Ok(InstallPlatform::Fabric),
        "forge" | "neoforge" | "quilt" => {
            Err(UnsupportedReason::NeedsInstaller)
        }
        "spigot" | "bukkit" => Err(UnsupportedReason::NeedsBuild),
        "paper" | "purpur" => Err(UnsupportedReason::NotOffered),
        _ => Err(UnsupportedReason::Unknown),
    }
}

/// Whether a loader can be installed, for the UI to enable or disable its
/// install action.
#[derive(Debug, Clone, Serialize)]
pub struct PlatformSupport {
    pub loader: &'static str,
    /// `None` when the loader can be installed.
    pub unsupported: Option<UnsupportedReason>,
    /// The name the installed jar gets, for the loaders that can be installed.
    pub jar_name: Option<&'static str>,
}

pub fn platform_support() -> Vec<PlatformSupport> {
    KNOWN_LOADERS
        .into_iter()
        .map(|loader| PlatformSupport {
            loader,
            unsupported: platform_for(loader).err(),
            jar_name: platform_for(loader).ok().map(InstallPlatform::jar_name),
        })
        .collect()
}

/// The name of a loader as people write it.
pub fn label(loader: &str) -> String {
    match loader.to_ascii_lowercase().as_str() {
        "neoforge" => "NeoForge".to_owned(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// A jar to download, as an official source describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JarSource {
    pub url: String,
    /// What the source calls the file, for messages.
    pub name: String,
    pub size: Option<u64>,
    /// Absent when the source publishes no checksum, which is the case for
    /// the Fabric launcher; the connection is then the only protection.
    pub sha1: Option<String>,
    /// The version of the loader that was resolved.
    pub loader_version: Option<String>,
}

#[derive(Deserialize)]
struct FabricInstaller {
    version: String,
    #[serde(default)]
    stable: bool,
}

/// The newest stable version of the Fabric installer, which names the
/// launcher jar that Fabric builds for a game and loader version.
pub fn pick_fabric_installer(body: &[u8]) -> crate::Result<String> {
    let installers: Vec<FabricInstaller> = serde_json::from_slice(body)?;
    installers
        .iter()
        .find(|installer| installer.stable)
        .or_else(|| installers.first())
        .map(|installer| installer.version.clone())
        .ok_or_else(|| {
            crate::ErrorKind::SshInstallUnavailable(
                "the Fabric server launcher".to_owned(),
            )
            .into()
        })
}

pub fn fabric_source(
    game_version: &str,
    loader_version: &str,
    installer_version: &str,
) -> JarSource {
    JarSource {
        url: format!(
            "{FABRIC_META_URL}/loader/{game_version}/{loader_version}/{installer_version}/server/jar"
        ),
        name: format!(
            "fabric-server-mc.{game_version}-loader.{loader_version}-launcher.{installer_version}.jar"
        ),
        size: None,
        sha1: None,
        loader_version: Some(loader_version.to_owned()),
    }
}

/// The server download of a vanilla version, out of the version's manifest.
pub fn vanilla_source(
    game_version: &str,
    manifest: &minecraft_meta_manifest::minecraft::VersionManifest,
) -> crate::Result<JarSource> {
    use minecraft_meta_manifest::minecraft::DownloadType;
    let download =
        manifest
            .downloads
            .get(&DownloadType::Server)
            .ok_or_else(|| {
                crate::ErrorKind::SshInstallUnavailable(format!(
                    "Minecraft {game_version}"
                ))
            })?;
    Ok(JarSource {
        url: download.url.to_string(),
        name: format!("minecraft_server.{game_version}.jar"),
        size: Some(u64::from(download.size)),
        sha1: Some(download.sha1.to_string()),
        loader_version: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vanilla_and_fabric_are_installable() {
        for loader in ["vanilla", "fabric", "Fabric"] {
            assert!(platform_for(loader).is_ok(), "{loader}");
        }
        for loader in ["forge", "neoforge", "quilt"] {
            assert_eq!(
                platform_for(loader),
                Err(UnsupportedReason::NeedsInstaller),
                "{loader}"
            );
        }
        for loader in ["spigot", "bukkit"] {
            assert_eq!(
                platform_for(loader),
                Err(UnsupportedReason::NeedsBuild),
                "{loader}"
            );
        }
        for loader in ["paper", "purpur", "Paper"] {
            assert_eq!(
                platform_for(loader),
                Err(UnsupportedReason::NotOffered),
                "{loader}"
            );
        }
        assert_eq!(platform_for("magic"), Err(UnsupportedReason::Unknown));
    }

    #[test]
    fn the_newest_stable_fabric_installer_is_used() {
        let body = br#"[{"version":"1.2.0-beta","stable":false},{"version":"1.1.2","stable":true},{"version":"1.1.1","stable":true}]"#;
        assert_eq!(pick_fabric_installer(body).unwrap(), "1.1.2");
        assert!(pick_fabric_installer(b"[]").is_err());
    }
}
