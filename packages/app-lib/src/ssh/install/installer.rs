use super::source::JarSource;
use crate::ErrorKind;

const FORGE_MAVEN: &str =
    "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEOFORGE_MAVEN: &str =
    "https://maven.neoforged.net/releases/net/neoforged";
const QUILT_MAVEN: &str =
    "https://maven.quiltmc.org/repository/release/org/quiltmc/quilt-installer";
pub const QUILT_INSTALLER_VERSIONS_URL: &str =
    "https://meta.quiltmc.org/v3/versions/installer";
const NEOFORGE_LEGACY_GAME_VERSION: &str = "1.20.1";
const FORGE_ARGUMENT_FILE_MINOR: u32 = 17;
const SHA1_HEX_LENGTH: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installer {
    Forge,
    NeoForge,
    Quilt,
}

impl Installer {
    pub fn loader(self) -> &'static str {
        match self {
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
            Self::Quilt => "quilt",
        }
    }

    pub fn metadata_name(self) -> &'static str {
        match self {
            Self::NeoForge => "neo",
            other => other.loader(),
        }
    }

    /// The argument file that `--installServer` writes for a server to start
    /// from, relative to the server's folder. `None` for Quilt, which writes a
    /// launcher jar, and for Forge before 1.17, which writes a jar of its own.
    pub fn unix_args(
        self,
        game_version: &str,
        loader_version: &str,
    ) -> Option<String> {
        match self {
            Self::Forge if is_modern_forge(game_version) => Some(format!(
                "libraries/net/minecraftforge/forge/{game_version}-{loader_version}/unix_args.txt"
            )),
            Self::Forge | Self::Quilt => None,
            Self::NeoForge if game_version == NEOFORGE_LEGACY_GAME_VERSION => {
                Some(format!(
                    "libraries/net/neoforged/forge/{game_version}-{loader_version}/unix_args.txt"
                ))
            }
            Self::NeoForge => Some(format!(
                "libraries/net/neoforged/neoforge/{loader_version}/unix_args.txt"
            )),
        }
    }
}

/// Whether Forge for `game_version` installs a server that starts from an
/// argument file, which is the case from Minecraft 1.17.
fn is_modern_forge(game_version: &str) -> bool {
    game_version
        .split('.')
        .nth(1)
        .and_then(|minor| minor.parse::<u32>().ok())
        .is_some_and(|minor| minor >= FORGE_ARGUMENT_FILE_MINOR)
}

pub fn installer_url(
    installer: Installer,
    game_version: &str,
    loader_version: &str,
) -> String {
    match installer {
        Installer::Forge => {
            let id = format!("{game_version}-{loader_version}");
            format!("{FORGE_MAVEN}/{id}/forge-{id}-installer.jar")
        }
        Installer::NeoForge if game_version == NEOFORGE_LEGACY_GAME_VERSION => {
            let id = format!("{game_version}-{loader_version}");
            format!("{NEOFORGE_MAVEN}/forge/{id}/forge-{id}-installer.jar")
        }
        Installer::NeoForge => format!(
            "{NEOFORGE_MAVEN}/neoforge/{loader_version}/neoforge-{loader_version}-installer.jar"
        ),
        Installer::Quilt => format!(
            "{QUILT_MAVEN}/{loader_version}/quilt-installer-{loader_version}.jar"
        ),
    }
}

pub fn parse_sha1(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let token = text.split_whitespace().next()?;
    (token.len() == SHA1_HEX_LENGTH
        && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then(|| token.to_ascii_lowercase())
}

pub fn installer_source(
    url: String,
    loader_version: &str,
    sha1: &str,
) -> JarSource {
    let name = url.rsplit('/').next().unwrap_or("installer.jar").to_owned();
    JarSource {
        url,
        name,
        size: None,
        sha1: Some(sha1.to_owned()),
        loader_version: Some(loader_version.to_owned()),
    }
}

pub fn pick_quilt_installer(body: &[u8]) -> crate::Result<String> {
    #[derive(serde::Deserialize)]
    struct QuiltInstaller {
        version: String,
    }
    let installers: Vec<QuiltInstaller> = serde_json::from_slice(body)?;
    installers
        .into_iter()
        .map(|installer| installer.version)
        .find(|version| crate::ssh::validation::is_version(version))
        .ok_or_else(|| {
            ErrorKind::SshInstallUnavailable("the Quilt installer".to_owned())
                .into()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_metadata_names_are_the_ones_of_the_launcher_meta() {
        assert_eq!(Installer::NeoForge.metadata_name(), "neo");
        assert_eq!(Installer::Forge.metadata_name(), "forge");
        assert_eq!(Installer::Quilt.metadata_name(), "quilt");
    }

    #[test]
    fn installers_come_from_their_official_maven_repositories() {
        assert_eq!(
            installer_url(Installer::Forge, "1.20.1", "47.2.0"),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.2.0/forge-1.20.1-47.2.0-installer.jar"
        );
        assert_eq!(
            installer_url(Installer::NeoForge, "1.21.1", "21.1.77"),
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.77/neoforge-21.1.77-installer.jar"
        );
        assert_eq!(
            installer_url(Installer::NeoForge, "1.20.1", "47.1.106"),
            "https://maven.neoforged.net/releases/net/neoforged/forge/1.20.1-47.1.106/forge-1.20.1-47.1.106-installer.jar"
        );
        assert_eq!(
            installer_url(Installer::Quilt, "1.21.1", "0.9.1"),
            "https://maven.quiltmc.org/repository/release/org/quiltmc/quilt-installer/0.9.1/quilt-installer-0.9.1.jar"
        );
    }

    #[test]
    fn the_argument_file_is_where_each_installer_puts_it() {
        assert_eq!(
            Installer::NeoForge
                .unix_args("1.21.1", "21.1.268")
                .as_deref(),
            Some("libraries/net/neoforged/neoforge/21.1.268/unix_args.txt")
        );
        assert_eq!(
            Installer::NeoForge
                .unix_args("1.20.1", "47.1.106")
                .as_deref(),
            Some("libraries/net/neoforged/forge/1.20.1-47.1.106/unix_args.txt")
        );
        assert_eq!(
            Installer::Forge.unix_args("1.20.1", "47.2.0").as_deref(),
            Some(
                "libraries/net/minecraftforge/forge/1.20.1-47.2.0/unix_args.txt"
            )
        );
        assert!(Installer::Forge.unix_args("1.17.1", "37.1.1").is_some());
        assert_eq!(Installer::Forge.unix_args("1.16.5", "36.2.39"), None);
        assert_eq!(Installer::Forge.unix_args("1.12.2", "14.23.5.2860"), None);
        assert_eq!(Installer::Quilt.unix_args("1.21.1", "0.26.0"), None);
    }

    #[test]
    fn a_source_carries_the_sha1_and_the_file_name() {
        let url = installer_url(Installer::Forge, "1.20.1", "47.2.0");
        let source = installer_source(url, "47.2.0", &"ab".repeat(20));
        assert_eq!(source.name, "forge-1.20.1-47.2.0-installer.jar");
        assert_eq!(source.loader_version.as_deref(), Some("47.2.0"));
        assert_eq!(source.sha1, Some("ab".repeat(20)));
    }

    #[test]
    fn a_checksum_file_gives_one_sha1() {
        let sha1 = "A9993E364706816ABA3E25717850C26C9CD0D89D";
        assert_eq!(
            parse_sha1(format!("{sha1}  forge.jar\n").as_bytes()),
            Some(sha1.to_ascii_lowercase())
        );
        assert_eq!(parse_sha1(b"nope"), None);
        assert_eq!(parse_sha1(b"<html>not found</html>"), None);
        assert_eq!(parse_sha1(b""), None);
        assert_eq!(parse_sha1(&[0xff, 0xfe]), None);
    }

    #[test]
    fn the_newest_valid_quilt_installer_is_used() {
        let body = br#"[{"version":"0.9.1","url":"https://evil.example/x.jar"},{"version":"0.9.0"}]"#;
        assert_eq!(pick_quilt_installer(body).unwrap(), "0.9.1");
        let hostile = br#"[{"version":"1/../../x"},{"version":"0.9.0"}]"#;
        assert_eq!(pick_quilt_installer(hostile).unwrap(), "0.9.0");
        assert!(pick_quilt_installer(b"[]").is_err());
    }
}
