//! The manifest kept on the server next to its content.
//!
//! It records, for every piece of content, which side it is meant for, so
//! that every computer connecting to the same server sees the same flags and
//! so that a share bundle can be built from it. It also carries what was
//! learned about each file (the project and version it is, what it needs)
//! and the modpack the server is linked to, so that a computer without that
//! knowledge can restore it. The manifest is the only place the flags are
//! kept: the local database only caches what was learned about the files.
//!
//! Everything the file says is untrusted input. Reading drops the values
//! that do not validate instead of failing, so that one bad value never
//! hides the rest.
//!
//! Format 1 grew optional fields without a new version: the parser ignores
//! fields it does not know, so older copies of Monolith read the same file
//! and only lose the extra fields when they rewrite it.
use super::model::{ContentKind, SOURCE_CURSEFORGE, SOURCE_MODRINTH, Side};
use crate::ErrorKind;
use crate::curseforge;
use crate::ssh::sftp::SftpClient;
use crate::ssh::validation::{
    is_modrinth_id, validate_game_version, validate_loader,
    validate_loader_version,
};
use crate::state::ssh_servers::{SshModpackSource, SshServerModpack};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const MANIFEST_DIR: &str = ".monolith";
pub const MANIFEST_PATH: &str = ".monolith/manifest.json";
pub const MANIFEST_FORMAT: u32 = 1;

const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LINKS: usize = 256;
const MAX_NAME_CHARS: usize = 256;

fn default_true() -> bool {
    true
}

/// The site a piece of content was identified on. A value this version does
/// not know is read as [`ManifestSource::Unknown`], whose ids are not used.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ManifestSource {
    #[default]
    Modrinth,
    Curseforge,
    #[serde(other)]
    Unknown,
}

impl ManifestSource {
    /// The name the database stores, when this is a site content can be
    /// identified on.
    pub fn as_db(self) -> Option<&'static str> {
        match self {
            Self::Modrinth => Some(SOURCE_MODRINTH),
            Self::Curseforge => Some(SOURCE_CURSEFORGE),
            Self::Unknown => None,
        }
    }

    pub fn from_db(source: &str) -> Self {
        match source {
            SOURCE_MODRINTH => Self::Modrinth,
            SOURCE_CURSEFORGE => Self::Curseforge,
            _ => Self::Unknown,
        }
    }

    /// Whether `id` is a valid project or version id of this site.
    fn accepts(self, id: &str) -> bool {
        match self {
            Self::Modrinth => is_modrinth_id(id),
            Self::Curseforge => curseforge::parse_id(id).is_some(),
            Self::Unknown => false,
        }
    }
}

/// Whether `id` is the id of a project on Modrinth or CurseForge.
fn is_project_id(id: &str) -> bool {
    is_modrinth_id(id) || curseforge::parse_id(id).is_some()
}

/// One piece of content. `path` is the path the file has when it is
/// active, so it does not change when the content is disabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub path: String,
    pub kind: ContentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha512: Option<String>,
    /// The project the content is, with a `cf:` prefix for CurseForge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    /// Where the content was identified.
    #[serde(default)]
    pub source: ManifestSource,
    /// The projects the content needs. Absent when that was never recorded,
    /// empty when it needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<Vec<String>>,
    /// The projects whose installation brought the content in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependency_of: Vec<String>,
    /// The content came with the modpack the server is linked to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_modpack: bool,
    pub side: Side,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// The user chose the side, so it is not derived from the project.
    #[serde(default)]
    pub locked: bool,
}

/// The modpack a server is linked to, as in the saved server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestModpack {
    pub source: SshModpackSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

impl From<&SshServerModpack> for ManifestModpack {
    fn from(modpack: &SshServerModpack) -> Self {
        Self {
            source: modpack.source,
            project_id: modpack.project_id.clone(),
            version_id: modpack.version_id.clone(),
            name: modpack.name.clone(),
            version: modpack.version_number.clone(),
            file_name: modpack.file_name.clone(),
        }
    }
}

impl From<ManifestModpack> for SshServerModpack {
    fn from(modpack: ManifestModpack) -> Self {
        Self {
            source: modpack.source,
            project_id: modpack.project_id,
            version_id: modpack.version_id,
            name: modpack.name,
            version_number: modpack.version,
            file_name: modpack.file_name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    /// Grows by one with every write.
    pub revision: u64,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub loader_version: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    /// The modpack the server is linked to, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modpack: Option<ManifestModpack>,
    pub entries: Vec<ManifestEntry>,
}

fn clean_hash(hash: &mut Option<String>, length: usize) {
    *hash =
        hash.take()
            .map(|value| value.to_ascii_lowercase())
            .filter(|value| {
                value.len() == length
                    && value.bytes().all(|byte| byte.is_ascii_hexdigit())
            });
}

/// Keeps only valid project ids, at most [`MAX_LINKS`].
fn clean_links(links: &mut Vec<String>) {
    links.retain(|id| is_project_id(id));
    links.truncate(MAX_LINKS);
}

impl ManifestEntry {
    /// Drops what does not validate. An id that does not belong to the site
    /// of the entry takes the whole identity with it, since the rest of it
    /// cannot be trusted either.
    fn sanitize(&mut self) {
        clean_hash(&mut self.sha1, 40);
        clean_hash(&mut self.sha512, 128);
        let source = self.source;
        let belongs = |id: &Option<String>| {
            id.as_deref().is_none_or(|id| source.accepts(id))
        };
        if !belongs(&self.project_id) || !belongs(&self.version_id) {
            self.project_id = None;
            self.version_id = None;
            self.requires = None;
            self.dependency_of.clear();
        }
        if let Some(requires) = &mut self.requires {
            clean_links(requires);
        }
        clean_links(&mut self.dependency_of);
    }
}

impl ManifestModpack {
    /// A link whose ids belong to its source. A file has no ids.
    fn sanitized(mut self) -> Option<Self> {
        let source = match self.source {
            SshModpackSource::Modrinth => ManifestSource::Modrinth,
            SshModpackSource::Curseforge => ManifestSource::Curseforge,
            SshModpackSource::File => ManifestSource::Unknown,
        };
        let ids = [self.project_id.as_deref(), self.version_id.as_deref()];
        let valid = match source {
            ManifestSource::Unknown => ids.iter().all(Option::is_none),
            _ => ids.iter().all(|id| id.is_some_and(|id| source.accepts(id))),
        };
        if !valid {
            return None;
        }
        let short = |text: &str| text.chars().count() <= MAX_NAME_CHARS;
        self.name = self.name.chars().take(MAX_NAME_CHARS).collect();
        self.version = self.version.take().filter(|text| short(text));
        self.file_name = self.file_name.take().filter(|text| short(text));
        Some(self)
    }
}

impl Manifest {
    /// Drops every value that does not validate. The loader and versions go
    /// through the same rules as the ones the user types.
    fn sanitize(&mut self) {
        self.loader = validate_loader(self.loader.as_deref()).ok().flatten();
        self.game_version = validate_game_version(self.game_version.as_deref())
            .ok()
            .flatten();
        self.loader_version =
            validate_loader_version(self.loader_version.as_deref())
                .ok()
                .flatten();
        self.modpack = self.modpack.take().and_then(ManifestModpack::sanitized);
        self.entries.iter_mut().for_each(ManifestEntry::sanitize);
    }
}

/// What the server has at [`MANIFEST_PATH`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "one value is read per refresh, and boxing it would only make every match harder to write"
)]
pub enum RemoteManifest {
    Missing,
    /// A file that is not a manifest, such as a truncated or hand-edited one.
    Corrupt,
    /// Written by a newer version of Monolith, which this one must not touch
    /// and does not trust: what its fields mean may have changed.
    Unsupported,
    Present(Manifest),
}

pub(super) fn parse(bytes: &[u8]) -> RemoteManifest {
    #[derive(Deserialize)]
    struct FormatOnly {
        format: u32,
    }
    let Ok(FormatOnly { format }) = serde_json::from_slice(bytes) else {
        return RemoteManifest::Corrupt;
    };
    if format > MANIFEST_FORMAT {
        return RemoteManifest::Unsupported;
    }
    match serde_json::from_slice::<Manifest>(bytes) {
        Ok(mut manifest) => {
            manifest.sanitize();
            RemoteManifest::Present(manifest)
        }
        Err(_) => RemoteManifest::Corrupt,
    }
}

pub async fn read(client: &SftpClient) -> crate::Result<RemoteManifest> {
    match client.read_limited(MANIFEST_PATH, MAX_MANIFEST_BYTES).await {
        Ok(bytes) => Ok(parse(&bytes)),
        Err(error) => match error.downcast_ref::<ErrorKind>() {
            Some(ErrorKind::SshPathNotFound(_)) => Ok(RemoteManifest::Missing),
            Some(ErrorKind::SshFileTooLarge { .. }) => {
                Ok(RemoteManifest::Corrupt)
            }
            _ => Err(error),
        },
    }
}

/// Replaces the manifest atomically, creating its folder when needed.
pub async fn write(
    client: &SftpClient,
    manifest: &Manifest,
) -> crate::Result<()> {
    client.ensure_dir(MANIFEST_DIR).await?;
    let mut bytes = serde_json::to_vec_pretty(manifest)?;
    bytes.push(b'\n');
    client.write_file(MANIFEST_PATH, &bytes).await
}

#[cfg(test)]
impl Manifest {
    pub(super) fn at(revision: u64, entries: Vec<ManifestEntry>) -> Self {
        Self {
            format: MANIFEST_FORMAT,
            revision,
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            loader: None,
            loader_version: None,
            game_version: None,
            modpack: None,
            entries,
        }
    }
}

#[cfg(test)]
impl ManifestEntry {
    pub(super) fn flagged(path: &str, side: Side, enabled: bool) -> Self {
        Self {
            path: path.to_owned(),
            kind: ContentKind::Mod,
            sha1: None,
            sha512: None,
            project_id: None,
            version_id: None,
            source: ManifestSource::Modrinth,
            requires: None,
            dependency_of: Vec::new(),
            from_modpack: false,
            side,
            enabled,
            locked: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest {
            updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            loader: Some("fabric".to_owned()),
            game_version: Some("1.21.1".to_owned()),
            ..Manifest::at(
                3,
                vec![ManifestEntry {
                    sha1: Some("a".repeat(40)),
                    project_id: Some("AANobbMI".to_owned()),
                    locked: false,
                    ..ManifestEntry::flagged(
                        "mods/sodium.jar",
                        Side::Both,
                        true,
                    )
                }],
            )
        }
    }

    #[test]
    fn a_manifest_survives_a_round_trip() {
        let manifest = sample();
        let bytes = serde_json::to_vec(&manifest).unwrap();
        assert_eq!(parse(&bytes), RemoteManifest::Present(manifest));
    }

    #[test]
    fn the_richer_fields_survive_a_round_trip_and_stay_out_when_empty() {
        let mut manifest = sample();
        manifest.modpack = Some(ManifestModpack {
            source: SshModpackSource::Curseforge,
            project_id: Some("cf:12".to_owned()),
            version_id: Some("cf:34".to_owned()),
            name: "Pack".to_owned(),
            version: Some("1.0".to_owned()),
            file_name: None,
        });
        manifest.entries[0].source = ManifestSource::Curseforge;
        manifest.entries[0].project_id = Some("cf:5".to_owned());
        manifest.entries[0].version_id = Some("cf:6".to_owned());
        manifest.entries[0].requires = Some(vec!["cf:7".to_owned()]);
        manifest.entries[0].dependency_of = vec!["AANobbMI".to_owned()];
        manifest.entries[0].from_modpack = true;
        let bytes = serde_json::to_vec(&manifest).unwrap();
        assert_eq!(parse(&bytes), RemoteManifest::Present(manifest));

        let plain = serde_json::to_string(&sample()).unwrap();
        for absent in [
            "requires",
            "dependency_of",
            "from_modpack",
            "modpack",
            "sha512",
        ] {
            assert!(!plain.contains(absent), "{absent} should be left out");
        }
    }

    #[test]
    fn missing_optional_fields_take_their_defaults() {
        let bytes = br#"{"format":1,"revision":1,"updated_at":"2026-11-07T12:00:00Z","entries":[{"path":"plugins/a.jar","kind":"plugin","side":"server"}]}"#;
        let RemoteManifest::Present(manifest) = parse(bytes) else {
            panic!("expected a manifest");
        };
        let entry = &manifest.entries[0];
        assert_eq!(entry.source, ManifestSource::Modrinth);
        assert!(entry.enabled);
        assert!(!entry.locked);
        assert!(entry.sha1.is_none());
        assert!(entry.requires.is_none());
        assert!(entry.dependency_of.is_empty());
        assert!(!entry.from_modpack);
        assert!(manifest.modpack.is_none());
    }

    #[test]
    fn garbage_is_corrupt() {
        assert_eq!(parse(b""), RemoteManifest::Corrupt);
        assert_eq!(parse(b"{\"format\":1,"), RemoteManifest::Corrupt);
        assert_eq!(parse(b"[]"), RemoteManifest::Corrupt);
        assert_eq!(
            parse(br#"{"format":1,"revision":"x"}"#),
            RemoteManifest::Corrupt
        );
    }

    #[test]
    fn newer_formats_are_left_alone() {
        assert_eq!(
            parse(br#"{"format":2,"anything":true}"#),
            RemoteManifest::Unsupported
        );
    }

    #[test]
    fn hostile_values_are_dropped_and_the_rest_is_kept() {
        let long_id = "a".repeat(5000);
        let json = serde_json::json!({
            "format": 1,
            "revision": 4,
            "updated_at": "2026-11-07T12:00:00Z",
            "loader": "fab ric/../",
            "game_version": "1.21.1; rm -rf /",
            "loader_version": "0.16.0",
            "modpack": {
                "source": "modrinth",
                "project_id": "../../etc",
                "version_id": "AANobbMI",
                "name": "x"
            },
            "entries": [
                {
                    "path": "mods/a.jar", "kind": "mod", "side": "both",
                    "source": "modrinth",
                    "project_id": "AANobbMI", "version_id": "cf:12",
                    "requires": ["AANobbMI"], "dependency_of": ["AANobbMI"],
                    "sha1": "not a hash"
                },
                {
                    "path": "mods/b.jar", "kind": "mod", "side": "both",
                    "source": "curseforge",
                    "project_id": "cf:12", "version_id": "cf:99",
                    "requires": ["cf:1", "cf:x", "<script>", long_id],
                    "sha1": "A".repeat(40)
                },
                {
                    "path": "mods/c.jar", "kind": "mod", "side": "both",
                    "source": "somewhere-new",
                    "project_id": "AANobbMI", "version_id": "AANobbMI"
                }
            ]
        });
        let RemoteManifest::Present(manifest) =
            parse(json.to_string().as_bytes())
        else {
            panic!("expected a manifest");
        };
        assert_eq!(manifest.loader, None);
        assert_eq!(manifest.game_version, None);
        assert_eq!(manifest.loader_version.as_deref(), Some("0.16.0"));
        assert_eq!(manifest.modpack, None);
        let [a, b, c] = &manifest.entries[..] else {
            panic!("expected three entries");
        };
        assert_eq!(
            (a.project_id.as_deref(), a.version_id.as_deref()),
            (None, None)
        );
        assert_eq!(a.requires, None);
        assert!(a.dependency_of.is_empty());
        assert_eq!(a.sha1, None);
        assert_eq!(b.project_id.as_deref(), Some("cf:12"));
        assert_eq!(b.requires, Some(vec!["cf:1".to_owned()]));
        assert_eq!(b.sha1, Some("a".repeat(40)));
        assert_eq!(c.source, ManifestSource::Unknown);
        assert_eq!(c.project_id, None);
    }
}
