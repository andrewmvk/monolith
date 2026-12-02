//! Working out which loader and Minecraft version a server runs, from what
//! it holds.
//!
//! Only reads are made, and what is found is a suggestion: nothing is saved
//! until the user confirms it. The manifest Monolith keeps on the server is
//! asked first, since it records what the user had set; [`discover`] falls
//! back to the markers below when there is none that can be used. The jar
//! tells the Minecraft version through
//! the `version.json` inside it, read without downloading the jar. The
//! loader shows in the folders and files its installer and its first start
//! leave behind, and the log of the last start names both.
use crate::ErrorKind;
use crate::ssh::content::manifest::{
    self, MANIFEST_PATH, Manifest, RemoteManifest,
};
use crate::ssh::log_tail::LOG_FILE;
use crate::ssh::sftp::{EntryKind, RemoteEntry, SftpClient};
use crate::ssh::validation::is_version;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::LazyLock;

const MAX_VERSION_JSON_BYTES: u64 = 64 * 1024;
const LOG_HEAD_BYTES: u64 = 64 * 1024;
const MAX_JARS_READ: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceField {
    Loader,
    GameVersion,
    LoaderVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSource {
    /// The manifest Monolith keeps on the server, written by a computer
    /// that had these values set.
    Manifest,
    /// The `version.json` inside a jar of the server.
    JarVersionJson,
    /// A folder the loader leaves in `libraries`.
    LibraryFolder,
    /// A folder the loader keeps in the server's folder.
    LoaderFolder,
    /// A configuration file only one kind of server writes.
    ConfigFile,
    /// The log of the last start.
    LatestLog,
    /// The name of a jar.
    JarName,
}

/// Where one of the suggested values came from, so the user can judge it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub field: EvidenceField,
    pub source: EvidenceSource,
    /// The file or folder, or the line of the log.
    pub detail: String,
}

/// What was found. Every value is a guess until the user accepts it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DetectedInstallation {
    pub loader: Option<String>,
    pub game_version: Option<String>,
    pub loader_version: Option<String>,
    pub evidence: Vec<Evidence>,
}

/// A value together with where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    value: String,
    source: EvidenceSource,
    detail: String,
}

impl Found {
    fn new(
        value: impl Into<String>,
        source: EvidenceSource,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            value: value.into(),
            source,
            detail: detail.into(),
        }
    }
}

/// Candidates for each value, tried in the order they are given.
#[derive(Debug, Default)]
struct Findings {
    loader: Vec<Found>,
    game_version: Vec<Found>,
    loader_version: Vec<Found>,
}

impl Findings {
    fn finish(self) -> DetectedInstallation {
        let mut evidence = Vec::new();
        let mut take = |candidates: Vec<Found>, field| {
            let first = candidates.into_iter().next()?;
            evidence.push(Evidence {
                field,
                source: first.source,
                detail: first.detail,
            });
            Some(first.value)
        };
        let loader = take(self.loader, EvidenceField::Loader);
        let game_version = take(self.game_version, EvidenceField::GameVersion);
        let loader_version =
            take(self.loader_version, EvidenceField::LoaderVersion);
        DetectedInstallation {
            loader,
            game_version,
            loader_version,
            evidence,
        }
    }
}

/// The fields of a jar's `version.json` that name the Minecraft version.
#[derive(Deserialize)]
struct VersionJson {
    id: Option<String>,
    name: Option<String>,
}

/// The Minecraft version a `version.json` names.
fn parse_version_json(bytes: &[u8]) -> Option<String> {
    let value: VersionJson = serde_json::from_slice(bytes).ok()?;
    [value.id.as_deref(), value.name.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|version| !version.is_empty() && is_version(version))
        .map(str::to_owned)
}

/// What the log of a start says.
#[derive(Debug, Default, PartialEq, Eq)]
struct LogFacts {
    game_version: Option<String>,
    loader: Option<&'static str>,
    loader_version: Option<String>,
    /// The line the facts come from.
    line: Option<String>,
}

static STARTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Starting minecraft server version (\S+)").unwrap()
});
static FABRIC_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Loading Minecraft (\S+) with (Fabric|Quilt) Loader (\S+)")
        .unwrap()
});
static FORGE_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(Forge|NeoForge) mod loading, version (\S+?),? for MC (\S+)")
        .unwrap()
});
static BUKKIT_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"This server is running (\w+) version (\d[\w.]*)-(\d+)-\S*|This server is running (\w+) version git-\w+-(\d+) \(MC: (\S+)\)",
    )
    .unwrap()
});

/// Reads the head of `logs/latest.log`.
fn parse_log(text: &str) -> LogFacts {
    let mut facts = LogFacts::default();
    for line in text.lines() {
        if let Some(found) = FABRIC_LIKE.captures(line) {
            facts.game_version = Some(found[1].to_owned());
            facts.loader = Some(if &found[2] == "Fabric" {
                "fabric"
            } else {
                "quilt"
            });
            facts.loader_version = Some(found[3].to_owned());
            facts.line = Some(line.trim().to_owned());
            return facts;
        }
        if let Some(found) = FORGE_LIKE.captures(line) {
            facts.game_version = Some(found[3].to_owned());
            facts.loader = Some(if &found[1] == "Forge" {
                "forge"
            } else {
                "neoforge"
            });
            facts.loader_version = Some(found[2].to_owned());
            facts.line = Some(line.trim().to_owned());
            return facts;
        }
        if let Some(found) = BUKKIT_LIKE.captures(line) {
            let (name, game, build) = match found.get(1) {
                Some(name) => {
                    (name.as_str(), found[2].to_owned(), found[3].to_owned())
                }
                None => (
                    found.get(4).map_or("", |name| name.as_str()),
                    found[6].to_owned(),
                    found[5].to_owned(),
                ),
            };
            facts.loader = match name.to_ascii_lowercase().as_str() {
                "paper" => Some("paper"),
                "purpur" => Some("purpur"),
                "spigot" => Some("spigot"),
                "craftbukkit" | "bukkit" => Some("bukkit"),
                _ => None,
            };
            facts.game_version = Some(game);
            if matches!(facts.loader, Some("paper" | "purpur")) {
                facts.loader_version = Some(build);
            }
            facts.line = Some(line.trim().to_owned());
            return facts;
        }
        if facts.game_version.is_none()
            && let Some(found) = STARTING.captures(line)
        {
            facts.game_version = Some(found[1].to_owned());
            facts.line = Some(line.trim().to_owned());
        }
    }
    facts
}

static JAR_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(paper|purpur|spigot|craftbukkit|minecraft_server|server)[-.](\d[\w.]*?)(?:-(\d+))?\.jar$",
    )
    .unwrap()
});

/// What the name of a jar says, such as `paper-1.21.1-133.jar`.
fn parse_jar_name(
    name: &str,
) -> Option<(Option<&'static str>, String, Option<String>)> {
    let found = JAR_NAME.captures(name)?;
    let loader = match found[1].to_ascii_lowercase().as_str() {
        "paper" => Some("paper"),
        "purpur" => Some("purpur"),
        "spigot" => Some("spigot"),
        "craftbukkit" => Some("bukkit"),
        _ => None,
    };
    let build = found
        .get(3)
        .map(|build| build.as_str().to_owned())
        .filter(|_| matches!(loader, Some("paper" | "purpur")));
    Some((loader, found[2].to_owned(), build))
}

/// The Minecraft version a NeoForge version belongs to: `21.1.77` is for
/// 1.21.1 and `21.0.5` for 1.21. Only versions in the scheme NeoForge has
/// used since 1.20.2 are understood.
fn neoforge_game_version(version: &str) -> Option<String> {
    let mut parts = version.split(['.', '-']);
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = parts.next()?.parse().ok()?;
    if !(20..=25).contains(&minor) {
        return None;
    }
    Some(if patch == 0 {
        format!("1.{minor}")
    } else {
        format!("1.{minor}.{patch}")
    })
}

fn version_order(a: &str, b: &str) -> Ordering {
    let numbers = |value: &str| -> Vec<u64> {
        value
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    numbers(a).cmp(&numbers(b)).then_with(|| a.cmp(b))
}

fn newest(names: impl IntoIterator<Item = String>) -> Option<String> {
    names.into_iter().max_by(|a, b| version_order(a, b))
}

fn directories(entries: &[RemoteEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Directory)
        .map(|entry| entry.name.clone())
        .collect()
}

fn has(entries: &[RemoteEntry], name: &str, kind: EntryKind) -> bool {
    entries
        .iter()
        .any(|entry| entry.name == name && entry.kind == kind)
}

async fn list_or_empty(
    client: &SftpClient,
    path: &str,
) -> crate::Result<Vec<RemoteEntry>> {
    match client.list_if_exists(path).await {
        Err(error)
            if matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::SshPermissionDenied(_))
            ) =>
        {
            Ok(Vec::new())
        }
        result => result,
    }
}

/// The jars worth looking into: the ones the common start commands use first,
/// then the ones whose name says what they are.
fn candidate_jars(root: &[RemoteEntry]) -> Vec<String> {
    let mut jars: Vec<&RemoteEntry> = root
        .iter()
        .filter(|entry| {
            entry.kind == EntryKind::File
                && entry.name.to_ascii_lowercase().ends_with(".jar")
        })
        .collect();
    let rank = |name: &str| match name {
        "server.jar" => 0,
        "fabric-server-launch.jar" => 1,
        _ if parse_jar_name(name).is_some() => 2,
        _ => 3,
    };
    jars.sort_by(|a, b| {
        rank(&a.name)
            .cmp(&rank(&b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    jars.into_iter()
        .take(MAX_JARS_READ)
        .map(|entry| entry.name.clone())
        .collect()
}

/// Looks at the server and suggests its loader and Minecraft version.
/// What the manifest records about the server, when it records a Minecraft
/// version or a loader. The values were validated when the manifest was read.
/// A manifest from a newer Monolith is not used: what its fields mean may have
/// changed.
fn from_manifest(manifest: &Manifest) -> Option<DetectedInstallation> {
    let mut found = Findings::default();
    let detail = format!("{MANIFEST_PATH}, revision {}", manifest.revision);
    let note = |candidates: &mut Vec<Found>, value: &Option<String>| {
        if let Some(value) = value {
            candidates.push(Found::new(
                value.clone(),
                EvidenceSource::Manifest,
                detail.clone(),
            ));
        }
    };
    note(&mut found.loader, &manifest.loader);
    note(&mut found.game_version, &manifest.game_version);
    note(&mut found.loader_version, &manifest.loader_version);
    (!found.loader.is_empty() || !found.game_version.is_empty())
        .then(|| found.finish())
}

/// Looks for the loader and Minecraft version of the server: in the manifest
/// first, then in what the server's files and log give away. A manifest that
/// names both the loader and the version is the whole answer; one that names
/// less only supplies its values, and the markers fill in the rest.
pub async fn discover(
    client: &SftpClient,
) -> crate::Result<DetectedInstallation> {
    let recorded = match manifest::read(client).await? {
        RemoteManifest::Present(manifest) => from_manifest(&manifest),
        _ => None,
    };
    let Some(recorded) = recorded else {
        return detect(client).await;
    };
    if recorded.loader.is_some() && recorded.game_version.is_some() {
        return Ok(recorded);
    }
    let marked = detect(client).await?;
    let evidence_of = |detected: &DetectedInstallation, field| {
        detected
            .evidence
            .iter()
            .filter(|item| item.field == field)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut evidence = Vec::new();
    let mut pick =
        |field, from_manifest: Option<String>, marker: Option<String>| {
            if from_manifest.is_some() {
                evidence.extend(evidence_of(&recorded, field));
                from_manifest
            } else {
                evidence.extend(evidence_of(&marked, field));
                marker
            }
        };
    let loader = pick(
        EvidenceField::Loader,
        recorded.loader.clone(),
        marked.loader.clone(),
    );
    let game_version = pick(
        EvidenceField::GameVersion,
        recorded.game_version.clone(),
        marked.game_version.clone(),
    );
    let loader_version = pick(
        EvidenceField::LoaderVersion,
        recorded.loader_version.clone(),
        marked.loader_version.clone(),
    );
    Ok(DetectedInstallation {
        loader,
        game_version,
        loader_version,
        evidence,
    })
}

pub async fn detect(
    client: &SftpClient,
) -> crate::Result<DetectedInstallation> {
    let root = list_or_empty(client, "/").await?;
    let mut found = Findings::default();

    let jars = candidate_jars(&root);
    for jar in &jars {
        match client
            .read_zip_entry(jar, "version.json", MAX_VERSION_JSON_BYTES)
            .await
        {
            Ok(Some(bytes)) => {
                if let Some(version) = parse_version_json(&bytes) {
                    found.game_version.push(Found::new(
                        version,
                        EvidenceSource::JarVersionJson,
                        format!("version.json in {jar}"),
                    ));
                    break;
                }
            }
            Ok(None) => {}
            Err(error) => match error.downcast_ref::<ErrorKind>() {
                Some(
                    ErrorKind::SshArchiveInvalid(_)
                    | ErrorKind::SshFileTooLarge { .. }
                    | ErrorKind::SshPathNotFound(_)
                    | ErrorKind::SshPermissionDenied(_),
                ) => {}
                _ => return Err(error),
            },
        }
    }

    if has(&root, "libraries", EntryKind::Directory) {
        read_libraries(client, &mut found).await?;
    }
    if has(&root, ".fabric", EntryKind::Directory) {
        found.loader.push(Found::new(
            "fabric",
            EvidenceSource::LoaderFolder,
            ".fabric",
        ));
    }
    if has(&root, ".quilt", EntryKind::Directory) {
        found.loader.push(Found::new(
            "quilt",
            EvidenceSource::LoaderFolder,
            ".quilt",
        ));
    }

    let log = match client.read_range(LOG_FILE, 0, LOG_HEAD_BYTES).await {
        Ok(bytes) => parse_log(&String::from_utf8_lossy(&bytes)),
        Err(error) => match error.downcast_ref::<ErrorKind>() {
            Some(
                ErrorKind::SshPathNotFound(_)
                | ErrorKind::SshPermissionDenied(_)
                | ErrorKind::SshInvalidPath(_),
            ) => LogFacts::default(),
            _ => return Err(error),
        },
    };
    let from_log = |value: String| -> Found {
        Found::new(
            value,
            EvidenceSource::LatestLog,
            log.line.clone().unwrap_or_default(),
        )
    };
    if let Some(loader) = log.loader {
        found.loader.push(from_log(loader.to_owned()));
    }
    if let Some(version) = log.game_version.clone() {
        found.game_version.push(from_log(version));
    }
    if let Some(version) = log.loader_version.clone() {
        found.loader_version.push(from_log(version));
    }

    let config = list_or_empty(client, "config").await?;
    let specific = [
        (
            "purpur",
            "purpur.yml",
            has(&root, "purpur.yml", EntryKind::File),
        ),
        (
            "paper",
            if has(&root, "paper.yml", EntryKind::File) {
                "paper.yml"
            } else {
                "config/paper-global.yml"
            },
            has(&root, "paper.yml", EntryKind::File)
                || has(&config, "paper-global.yml", EntryKind::File),
        ),
    ];
    for (loader, detail, present) in specific {
        if present {
            found.loader.push(Found::new(
                loader,
                EvidenceSource::ConfigFile,
                detail,
            ));
        }
    }

    for jar in &jars {
        if let Some((loader, game, build)) = parse_jar_name(jar) {
            if let Some(loader) = loader {
                found.loader.push(Found::new(
                    loader,
                    EvidenceSource::JarName,
                    jar.clone(),
                ));
            }
            found.game_version.push(Found::new(
                game,
                EvidenceSource::JarName,
                jar.clone(),
            ));
            if let Some(build) = build {
                found.loader_version.push(Found::new(
                    build,
                    EvidenceSource::JarName,
                    jar.clone(),
                ));
            }
        }
    }
    for (loader, detail) in [("spigot", "spigot.yml"), ("bukkit", "bukkit.yml")]
    {
        if has(&root, detail, EntryKind::File) {
            found.loader.push(Found::new(
                loader,
                EvidenceSource::ConfigFile,
                detail,
            ));
        }
    }
    if let Some(version) = newest(
        directories(&list_or_empty(client, "versions").await?)
            .into_iter()
            .filter(|name| is_version(name)),
    ) {
        found.game_version.push(Found::new(
            version.clone(),
            EvidenceSource::LoaderFolder,
            format!("versions/{version}"),
        ));
    }

    Ok(found.finish())
}

/// Reads what the loaders' installers leave in `libraries`, which also gives
/// the version of the loader.
async fn read_libraries(
    client: &SftpClient,
    found: &mut Findings,
) -> crate::Result<()> {
    let fabric_like = [
        ("fabric", "libraries/net/fabricmc/fabric-loader"),
        ("quilt", "libraries/org/quiltmc/quilt-loader"),
    ];
    for (loader, folder) in fabric_like {
        let versions = directories(&list_or_empty(client, folder).await?);
        if let Some(version) = newest(versions) {
            found.loader.push(Found::new(
                loader,
                EvidenceSource::LibraryFolder,
                folder,
            ));
            found.loader_version.push(Found::new(
                version.clone(),
                EvidenceSource::LibraryFolder,
                format!("{folder}/{version}"),
            ));
            if loader == "fabric" {
                let intermediary = "libraries/net/fabricmc/intermediary";
                if let Some(game) = newest(directories(
                    &list_or_empty(client, intermediary).await?,
                )) {
                    found.game_version.push(Found::new(
                        game.clone(),
                        EvidenceSource::LibraryFolder,
                        format!("{intermediary}/{game}"),
                    ));
                }
            }
        }
    }

    let neoforge = "libraries/net/neoforged/neoforge";
    if let Some(version) =
        newest(directories(&list_or_empty(client, neoforge).await?))
    {
        found.loader.push(Found::new(
            "neoforge",
            EvidenceSource::LibraryFolder,
            neoforge,
        ));
        found.loader_version.push(Found::new(
            version.clone(),
            EvidenceSource::LibraryFolder,
            format!("{neoforge}/{version}"),
        ));
        if let Some(game) = neoforge_game_version(&version) {
            found.game_version.push(Found::new(
                game,
                EvidenceSource::LibraryFolder,
                format!("{neoforge}/{version}"),
            ));
        }
    }

    let forge = "libraries/net/minecraftforge/forge";
    if let Some(name) =
        newest(directories(&list_or_empty(client, forge).await?))
    {
        found.loader.push(Found::new(
            "forge",
            EvidenceSource::LibraryFolder,
            forge,
        ));
        if let Some((game, version)) = name.split_once('-') {
            found.loader_version.push(Found::new(
                version,
                EvidenceSource::LibraryFolder,
                format!("{forge}/{name}"),
            ));
            found.game_version.push(Found::new(
                game,
                EvidenceSource::LibraryFolder,
                format!("{forge}/{name}"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_json_names_the_game_version() {
        assert_eq!(
            parse_version_json(
                br#"{"id":"1.21.1","name":"1.21.1","world_version":3955}"#
            ),
            Some("1.21.1".to_owned())
        );
        assert_eq!(
            parse_version_json(br#"{"name":"24w14a"}"#),
            Some("24w14a".to_owned())
        );
        assert_eq!(parse_version_json(br#"{"id":"not a version!"}"#), None);
        assert_eq!(parse_version_json(b"nope"), None);
    }

    #[test]
    fn the_log_of_a_vanilla_start_gives_the_version() {
        let log = "[12:00:00] [ServerMain/INFO]: Environment: ...\n[12:00:01] [Server thread/INFO]: Starting minecraft server version 1.20.4\n";
        let facts = parse_log(log);
        assert_eq!(facts.game_version.as_deref(), Some("1.20.4"));
        assert_eq!(facts.loader, None);
    }

    #[test]
    fn the_log_of_a_fabric_start_gives_both_versions() {
        let log = "[12:00:00] [main/INFO] (FabricLoader) Loading Minecraft 1.21.1 with Fabric Loader 0.16.5\n";
        let facts = parse_log(log);
        assert_eq!(facts.loader, Some("fabric"));
        assert_eq!(facts.game_version.as_deref(), Some("1.21.1"));
        assert_eq!(facts.loader_version.as_deref(), Some("0.16.5"));
    }

    #[test]
    fn the_log_of_a_forge_start_gives_both_versions() {
        let facts = parse_log(
            "[main/INFO] [cp.mo.mo.Launcher/MODLAUNCHER]: Forge mod loading, version 47.2.0, for MC 1.20.1 with MCP 20230612.114412\n",
        );
        assert_eq!(facts.loader, Some("forge"));
        assert_eq!(facts.loader_version.as_deref(), Some("47.2.0"));
        assert_eq!(facts.game_version.as_deref(), Some("1.20.1"));

        let facts = parse_log(
            "NeoForge mod loading, version 21.1.77, for MC 1.21.1 with MCP 1\n",
        );
        assert_eq!(facts.loader, Some("neoforge"));
        assert_eq!(facts.loader_version.as_deref(), Some("21.1.77"));
    }

    #[test]
    fn the_log_of_a_paper_or_purpur_start_gives_the_build() {
        let paper = parse_log(
            "[12:00:02] [Server thread/INFO]: This server is running Paper version 1.21.1-133-main@7f7bc17 (2025-03-28T15:50:48Z) (Implementing API version 1.21.1-R0.1-SNAPSHOT)\n",
        );
        assert_eq!(paper.loader, Some("paper"));
        assert_eq!(paper.game_version.as_deref(), Some("1.21.1"));
        assert_eq!(paper.loader_version.as_deref(), Some("133"));

        let purpur = parse_log(
            "This server is running Purpur version 1.21.1-2329-HEAD@abc (2024-11-01) (Implementing API version 1.21.1-R0.1-SNAPSHOT)\n",
        );
        assert_eq!(purpur.loader, Some("purpur"));
        assert_eq!(purpur.loader_version.as_deref(), Some("2329"));

        let old = parse_log(
            "This server is running Paper version git-Paper-794 (MC: 1.16.5) (Implementing API version 1.16.5-R0.1-SNAPSHOT)\n",
        );
        assert_eq!(old.loader, Some("paper"));
        assert_eq!(old.game_version.as_deref(), Some("1.16.5"));
        assert_eq!(old.loader_version.as_deref(), Some("794"));

        let spigot = parse_log(
            "This server is running CraftBukkit version 4050-Spigot-abc-def (MC: 1.20.4)\n",
        );
        assert_eq!(spigot.loader, None);
    }

    #[test]
    fn jar_names_say_what_they_hold() {
        assert_eq!(
            parse_jar_name("paper-1.21.1-133.jar"),
            Some((Some("paper"), "1.21.1".to_owned(), Some("133".to_owned())))
        );
        assert_eq!(
            parse_jar_name("purpur-1.20.4-2176.jar"),
            Some((
                Some("purpur"),
                "1.20.4".to_owned(),
                Some("2176".to_owned())
            ))
        );
        assert_eq!(
            parse_jar_name("spigot-1.19.4.jar"),
            Some((Some("spigot"), "1.19.4".to_owned(), None))
        );
        assert_eq!(
            parse_jar_name("minecraft_server.1.20.1.jar"),
            Some((None, "1.20.1".to_owned(), None))
        );
        assert_eq!(parse_jar_name("server.jar"), None);
        assert_eq!(parse_jar_name("worldedit-7.3.jar"), None);
    }

    #[test]
    fn neoforge_versions_map_to_game_versions() {
        assert_eq!(neoforge_game_version("21.1.77").as_deref(), Some("1.21.1"));
        assert_eq!(neoforge_game_version("21.0.5").as_deref(), Some("1.21"));
        assert_eq!(
            neoforge_game_version("20.4.237").as_deref(),
            Some("1.20.4")
        );
        assert_eq!(neoforge_game_version("47.1.0"), None);
        assert_eq!(neoforge_game_version("x"), None);
    }

    #[test]
    fn the_newest_version_is_compared_by_number() {
        assert_eq!(
            newest([
                "0.9.0".to_owned(),
                "0.16.5".to_owned(),
                "0.16.10".to_owned()
            ]),
            Some("0.16.10".to_owned())
        );
        assert_eq!(newest(Vec::new()), None);
    }
}
