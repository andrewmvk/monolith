//! Which server jars can be put on a server without running anything on it,
//! and what the official sources say about them.
//!
//! A host reached over SFTP has no shell, so a loader whose installer has to
//! be run with Java (Forge, NeoForge, Quilt) cannot be installed, and a jar
//! that has to be built (Spigot, Bukkit) cannot be downloaded. The rest each
//! have a single jar that can be fetched and written.
use crate::ssh::sftp::local_error;
use crate::ssh::validation::is_version;
use crate::util::content_hash::encode_hex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// The name the server jar of vanilla, Paper and Purpur gets, which is what
/// hosting panels start by default.
const DEFAULT_JAR_NAME: &str = "server.jar";

/// The Fabric launcher looks for the vanilla `server.jar` next to itself and
/// downloads it when it is missing, so it must not take that name.
const FABRIC_JAR_NAME: &str = "fabric-server-launch.jar";

pub const FABRIC_META_URL: &str = "https://meta.fabricmc.net/v2/versions";
const PAPER_API_URL: &str = "https://fill.papermc.io/v3/projects/paper";
const PURPUR_API_URL: &str = "https://api.purpurmc.org/v2/purpur";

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
    Paper,
    Purpur,
}

impl InstallPlatform {
    pub fn loader(self) -> &'static str {
        match self {
            Self::Vanilla => "vanilla",
            Self::Fabric => "fabric",
            Self::Paper => "paper",
            Self::Purpur => "purpur",
        }
    }

    /// The file name the jar is written under, in the server's folder.
    pub fn jar_name(self) -> &'static str {
        match self {
            Self::Fabric => FABRIC_JAR_NAME,
            _ => DEFAULT_JAR_NAME,
        }
    }

    /// Whether the version of the loader picks what is downloaded.
    pub fn has_loader_version(self) -> bool {
        !matches!(self, Self::Vanilla)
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
    Unknown,
}

/// Maps a loader id to what can be installed, or says why nothing can.
pub fn platform_for(
    loader: &str,
) -> Result<InstallPlatform, UnsupportedReason> {
    match loader.to_ascii_lowercase().as_str() {
        "vanilla" => Ok(InstallPlatform::Vanilla),
        "fabric" => Ok(InstallPlatform::Fabric),
        "paper" => Ok(InstallPlatform::Paper),
        "purpur" => Ok(InstallPlatform::Purpur),
        "forge" | "neoforge" | "quilt" => {
            Err(UnsupportedReason::NeedsInstaller)
        }
        "spigot" | "bukkit" => Err(UnsupportedReason::NeedsBuild),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checksum {
    Sha1(String),
    Sha256(String),
    Md5(String),
}

impl Checksum {
    fn algorithm(&self) -> &'static str {
        match self {
            Self::Sha1(_) => "SHA-1",
            Self::Sha256(_) => "SHA-256",
            Self::Md5(_) => "MD5",
        }
    }

    fn expected(&self) -> &str {
        match self {
            Self::Sha1(value) | Self::Sha256(value) | Self::Md5(value) => value,
        }
    }

    /// Reads the file at `path` and compares its hash with the expected one.
    pub async fn verify(&self, path: &Path) -> crate::Result<()> {
        let path = path.to_path_buf();
        let kind = self.clone();
        let actual =
            tokio::task::spawn_blocking(move || kind.hash(&path)).await??;
        if actual.eq_ignore_ascii_case(self.expected()) {
            Ok(())
        } else {
            Err(crate::ErrorKind::SshInstallChecksum {
                algorithm: self.algorithm(),
            }
            .into())
        }
    }

    fn hash(&self, path: &Path) -> crate::Result<String> {
        let mut file = std::fs::File::open(path).map_err(local_error)?;
        match self {
            Self::Sha1(_) => {
                let mut hasher = sha1_smol::Sha1::new();
                read_chunks(&mut file, |chunk| hasher.update(chunk))?;
                Ok(hasher.digest().to_string())
            }
            Self::Sha256(_) => digest_file::<sha2::Sha256>(&mut file),
            Self::Md5(_) => digest_file::<md5::Md5>(&mut file),
        }
    }
}

fn digest_file<D: sha2::Digest>(
    file: &mut std::fs::File,
) -> crate::Result<String> {
    let mut hasher = D::new();
    read_chunks(file, |chunk| hasher.update(chunk))?;
    Ok(encode_hex(hasher.finalize().as_slice()))
}

fn read_chunks(
    file: &mut std::fs::File,
    mut each: impl FnMut(&[u8]),
) -> crate::Result<()> {
    use std::io::Read;
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(local_error)?;
        if read == 0 {
            return Ok(());
        }
        each(&buffer[..read]);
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
    pub checksum: Option<Checksum>,
    /// The version of the loader that was resolved, such as a Paper build.
    pub loader_version: Option<String>,
}

#[derive(Deserialize)]
struct PaperBuild {
    id: u64,
    #[serde(default)]
    downloads: HashMap<String, PaperDownload>,
}

#[derive(Deserialize)]
struct PaperDownload {
    name: String,
    #[serde(default)]
    size: Option<u64>,
    url: String,
    #[serde(default)]
    checksums: HashMap<String, String>,
}

/// Reads the answer of the PaperMC downloads API for one build.
pub fn paper_source(body: &[u8]) -> crate::Result<JarSource> {
    let build: PaperBuild = serde_json::from_slice(body)?;
    let download = build.downloads.get("server:default").ok_or_else(|| {
        crate::ErrorKind::SshInstallUnavailable("this Paper build".to_owned())
    })?;
    let sha256 =
        download.checksums.get("sha256").cloned().ok_or_else(|| {
            crate::ErrorKind::SshInstallUnavailable(
                "this Paper build, which has no checksum".to_owned(),
            )
        })?;
    Ok(JarSource {
        url: download.url.clone(),
        name: download.name.clone(),
        size: download.size,
        checksum: Some(Checksum::Sha256(sha256)),
        loader_version: Some(build.id.to_string()),
    })
}

pub fn paper_build_url(game_version: &str, build: Option<&str>) -> String {
    format!(
        "{PAPER_API_URL}/versions/{game_version}/builds/{}",
        build.unwrap_or("latest")
    )
}

#[derive(Deserialize)]
struct PurpurBuild {
    build: String,
    #[serde(default)]
    md5: Option<String>,
}

pub fn purpur_build_url(game_version: &str, build: Option<&str>) -> String {
    format!(
        "{PURPUR_API_URL}/{game_version}/{}",
        build.unwrap_or("latest")
    )
}

/// Reads the answer of the Purpur API for one build. Purpur publishes an MD5
/// of its jars, and no stronger hash.
pub fn purpur_source(
    game_version: &str,
    body: &[u8],
) -> crate::Result<JarSource> {
    let build: PurpurBuild = serde_json::from_slice(body)?;
    if !is_version(&build.build) {
        return Err(crate::ErrorKind::SshInstallUnavailable(
            "this Purpur build".to_owned(),
        )
        .into());
    }
    Ok(JarSource {
        url: format!(
            "{PURPUR_API_URL}/{game_version}/{}/download",
            build.build
        ),
        name: format!("purpur-{game_version}-{}.jar", build.build),
        size: None,
        checksum: build.md5.map(Checksum::Md5),
        loader_version: Some(build.build),
    })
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
        checksum: None,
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
        checksum: Some(Checksum::Sha1(download.sha1.to_string())),
        loader_version: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER_BUILD: &str = r#"{"id":133,"time":"2025-03-28T16:16:41.212Z","channel":"STABLE","commits":[],"downloads":{"server:default":{"name":"paper-1.21.1-133.jar","checksums":{"sha256":"39bd8c00b9e18de91dcabd3cc3dcfa5328685a53b7187a2f63280c22e2d287b9"},"size":49394394,"url":"https://fill-data.papermc.io/v1/objects/39bd/paper-1.21.1-133.jar"}}}"#;

    #[test]
    fn only_jars_that_need_nothing_run_are_installable() {
        for loader in ["vanilla", "fabric", "paper", "purpur", "Paper"] {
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
        assert_eq!(platform_for("magic"), Err(UnsupportedReason::Unknown));
    }

    #[test]
    fn the_fabric_launcher_does_not_take_the_vanilla_jar_name() {
        assert_eq!(InstallPlatform::Fabric.jar_name(), FABRIC_JAR_NAME);
        for platform in [
            InstallPlatform::Vanilla,
            InstallPlatform::Paper,
            InstallPlatform::Purpur,
        ] {
            assert_eq!(platform.jar_name(), DEFAULT_JAR_NAME);
        }
    }

    #[test]
    fn support_lists_every_known_loader() {
        let support = platform_support();
        assert_eq!(support.len(), KNOWN_LOADERS.len());
        let installable: Vec<_> = support
            .iter()
            .filter(|entry| entry.unsupported.is_none())
            .map(|entry| entry.loader)
            .collect();
        assert_eq!(installable, ["vanilla", "fabric", "paper", "purpur"]);
    }

    #[test]
    fn a_paper_build_gives_its_download_and_sha256() {
        let source = paper_source(PAPER_BUILD.as_bytes()).unwrap();
        assert_eq!(source.name, "paper-1.21.1-133.jar");
        assert_eq!(source.size, Some(49_394_394));
        assert_eq!(source.loader_version.as_deref(), Some("133"));
        assert_eq!(
            source.checksum,
            Some(Checksum::Sha256(
                "39bd8c00b9e18de91dcabd3cc3dcfa5328685a53b7187a2f63280c22e2d287b9"
                    .to_owned()
            ))
        );
    }

    #[test]
    fn a_paper_build_without_a_checksum_is_refused() {
        let body = r#"{"id":1,"downloads":{"server:default":{"name":"a.jar","checksums":{},"url":"https://x/a.jar"}}}"#;
        assert!(paper_source(body.as_bytes()).is_err());
        assert!(paper_source(br#"{"id":1,"downloads":{}}"#).is_err());
    }

    #[test]
    fn a_purpur_build_gives_its_download_and_md5() {
        let body = br#"{"project":"purpur","version":"1.21.1","build":"2329","md5":"dc0026462cac76c869335feb43388a76"}"#;
        let source = purpur_source("1.21.1", body).unwrap();
        assert_eq!(
            source.url,
            "https://api.purpurmc.org/v2/purpur/1.21.1/2329/download"
        );
        assert_eq!(source.loader_version.as_deref(), Some("2329"));
        assert_eq!(
            source.checksum,
            Some(Checksum::Md5("dc0026462cac76c869335feb43388a76".to_owned()))
        );
    }

    #[test]
    fn a_purpur_build_that_is_not_a_version_is_refused() {
        for build in ["..", "../x", "1/2", ""] {
            let body = format!(r#"{{"build":"{build}"}}"#);
            assert!(
                purpur_source("1.21.1", body.as_bytes()).is_err(),
                "{build}"
            );
        }
    }

    #[test]
    fn the_newest_stable_fabric_installer_is_used() {
        let body = br#"[{"version":"1.2.0-beta","stable":false},{"version":"1.1.2","stable":true},{"version":"1.1.1","stable":true}]"#;
        assert_eq!(pick_fabric_installer(body).unwrap(), "1.1.2");
        assert!(pick_fabric_installer(b"[]").is_err());
    }

    #[test]
    fn the_fabric_launcher_url_names_the_three_versions() {
        let source = fabric_source("1.21.1", "0.16.5", "1.1.2");
        assert_eq!(
            source.url,
            "https://meta.fabricmc.net/v2/versions/loader/1.21.1/0.16.5/1.1.2/server/jar"
        );
        assert!(source.checksum.is_none());
    }

    #[tokio::test]
    async fn verify_accepts_a_matching_hash_and_rejects_another() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jar");
        std::fs::write(&path, b"abc").unwrap();
        let sha1 = "a9993e364706816aba3e25717850c26c9cd0d89d";
        let sha256 =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let md5 = "900150983cd24fb0d6963f7d28e17f72";
        Checksum::Sha1(sha1.to_owned()).verify(&path).await.unwrap();
        Checksum::Sha256(sha256.to_uppercase())
            .verify(&path)
            .await
            .unwrap();
        Checksum::Md5(md5.to_owned()).verify(&path).await.unwrap();

        let error = Checksum::Sha256(sha1.repeat(2)[..64].to_owned())
            .verify(&path)
            .await
            .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<crate::ErrorKind>(),
            Some(crate::ErrorKind::SshInstallChecksum {
                algorithm: "SHA-256"
            })
        ));
    }
}
