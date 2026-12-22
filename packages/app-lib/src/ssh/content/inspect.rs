//! Hashes content files and reads the names they carry inside.
use super::model::ContentKind;
use super::reconcile::Entry;
use super::scan::ScannedFile;
use crate::ssh::sftp::SftpClient;
use crate::state::ssh_content::ContentRow;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::io::{Cursor, Read};
use std::path::Path;
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

/// Files larger than this are hashed but not opened, so that their bytes
/// never have to be held in memory.
pub const MAX_INSPECT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ICON_BYTES: usize = 128 * 1024;
const MAX_DESCRIPTOR_BYTES: u64 = 1024 * 1024;
const MAX_NAME_CHARS: usize = 256;

/// What a content file says about itself, used to show something better
/// than the file name when the content is not on Modrinth.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Embedded {
    pub name: Option<String>,
    pub version: Option<String>,
    pub icon: Option<Vec<u8>>,
    /// The id the archive declares for itself, see [`declared_id`].
    pub mod_id: Option<String>,
}

impl Embedded {
    fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.version.is_none()
            && self.icon.is_none()
            && self.mod_id.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub sha1: String,
    pub sha512: String,
    pub embedded: Option<Embedded>,
    /// What CurseForge identifies the file by. Files too large to be opened
    /// have none.
    pub curseforge: Option<u32>,
}

/// Whether the bytes of the file of `entry` still have to be read to learn
/// what it is: it was never hashed or changed since, or it was hashed before
/// CurseForge was asked about it or before the id it declares was read.
pub fn needs_reading(entry: &Entry) -> bool {
    !entry.row.hashes_match(entry.file.size, entry.file.modified)
        || lacks_curseforge_fingerprint(entry)
        || lacks_declared_id(entry)
}

fn lacks_curseforge_fingerprint(entry: &Entry) -> bool {
    crate::curseforge::available()
        && entry.row.project_id.is_none()
        && entry.row.curseforge_fingerprint.is_none()
        && entry.file.size <= MAX_INSPECT_BYTES
}

fn lacks_declared_id(entry: &Entry) -> bool {
    matches!(entry.file.kind, ContentKind::Mod | ContentKind::Plugin)
        && entry.row.mod_id.is_none()
        && entry.file.size <= MAX_INSPECT_BYTES
}

impl Fingerprint {
    /// Records what was read from a file on `row`. A file that was opened
    /// has its declared id recorded even when it declares none, so that it
    /// is not opened again for it.
    pub fn record(self, row: &mut ContentRow) {
        row.sha1 = Some(self.sha1);
        row.sha512 = Some(self.sha512);
        let embedded = self.embedded.unwrap_or_default();
        row.embedded_name = embedded.name;
        row.embedded_version = embedded.version;
        row.embedded_icon = embedded.icon;
        row.curseforge_fingerprint = self.curseforge;
        if self.curseforge.is_some() {
            row.mod_id = Some(embedded.mod_id.unwrap_or_default());
        }
    }
}

/// Reads `file` once to hash it and, when it is small enough, to inspect it.
/// `on_bytes` is told how many bytes were read since its last call.
pub async fn fingerprint(
    client: &SftpClient,
    file: &ScannedFile,
    cancel: &CancellationToken,
    on_bytes: &(dyn Fn(u64) + Send + Sync),
) -> crate::Result<Fingerprint> {
    let digest = client
        .digest_file(&file.actual_path(), MAX_INSPECT_BYTES, cancel, on_bytes)
        .await?;
    let kind = file.kind;
    let (embedded, curseforge) = match digest.contents {
        Some(bytes) => {
            tokio::task::spawn_blocking(move || {
                (
                    inspect(kind, &bytes),
                    Some(crate::curseforge::fingerprint::fingerprint(&bytes)),
                )
            })
            .await?
        }
        None => (None, None),
    };
    Ok(Fingerprint {
        sha1: digest.sha1,
        sha512: digest.sha512,
        embedded,
        curseforge,
    })
}

/// Hashes and inspects the file at `path` on this computer the way
/// [`fingerprint`] does a file on a server.
pub async fn fingerprint_local(
    kind: ContentKind,
    path: &Path,
) -> crate::Result<Fingerprint> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || fingerprint_file(kind, &path)).await?
}

fn fingerprint_file(
    kind: ContentKind,
    path: &Path,
) -> crate::Result<Fingerprint> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut sha1 = sha1_smol::Sha1::new();
    let mut sha512 = <sha2::Sha512 as sha2::Digest>::new();
    if size > MAX_INSPECT_BYTES {
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            sha1.update(&buffer[..read]);
            sha2::Digest::update(&mut sha512, &buffer[..read]);
        }
        return Ok(Fingerprint {
            sha1: sha1.digest().to_string(),
            sha512: crate::util::content_hash::encode_hex(
                sha2::Digest::finalize(sha512).as_slice(),
            ),
            embedded: None,
            curseforge: None,
        });
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.read_to_end(&mut bytes)?;
    sha1.update(&bytes);
    sha2::Digest::update(&mut sha512, &bytes);
    Ok(Fingerprint {
        sha1: sha1.digest().to_string(),
        sha512: crate::util::content_hash::encode_hex(
            sha2::Digest::finalize(sha512).as_slice(),
        ),
        embedded: inspect(kind, &bytes),
        curseforge: Some(crate::curseforge::fingerprint::fingerprint(&bytes)),
    })
}

/// Reads the name, version and icon out of a content archive. Anything the
/// archive does not contain, or that cannot be read, is left out.
fn inspect(kind: ContentKind, bytes: &[u8]) -> Option<Embedded> {
    let from_archive = || inspect_archive(bytes);
    let from_plugin = || inspect_plugin(bytes);
    let embedded = match kind {
        ContentKind::Plugin => from_plugin().or_else(from_archive),
        ContentKind::Mod => from_archive().or_else(from_plugin),
        ContentKind::Datapack
        | ContentKind::ResourcePack
        | ContentKind::Shader => from_archive(),
    };
    let mut embedded = embedded.unwrap_or_default();
    if matches!(kind, ContentKind::Mod | ContentKind::Plugin) {
        embedded.mod_id = declared_id(bytes);
    }
    Some(embedded).filter(|embedded| !embedded.is_empty())
}

#[derive(Deserialize)]
struct FabricDescriptor {
    id: String,
}

#[derive(Deserialize)]
struct QuiltDescriptor {
    quilt_loader: QuiltLoader,
}

#[derive(Deserialize)]
struct QuiltLoader {
    id: String,
}

#[derive(Deserialize)]
struct ModsToml {
    mods: Vec<ModsTomlEntry>,
}

#[derive(Deserialize)]
struct ModsTomlEntry {
    #[serde(rename = "modId")]
    mod_id: Option<String>,
}

/// `mcmod.info` is a list of mods, or an object that holds the list as
/// `modList`.
#[derive(Deserialize)]
#[serde(untagged)]
enum McmodInfo {
    List(Vec<McmodEntry>),
    Object {
        #[serde(rename = "modList")]
        mod_list: Vec<McmodEntry>,
    },
}

#[derive(Deserialize)]
struct McmodEntry {
    modid: Option<String>,
}

fn from_json<T: DeserializeOwned>(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
) -> Option<T> {
    serde_json::from_str(&read_text(archive, path)?).ok()
}

/// The id a mod or plugin archive declares for itself: `id` of
/// `fabric.mod.json`, `quilt_loader.id` of `quilt.mod.json`, `modId` of
/// `neoforge.mods.toml` or `mods.toml`, `modid` of `mcmod.info`, or the
/// `name` of `plugin.yml`. It does not depend on the site the file came
/// from, which makes it the way to tell that two downloads are one mod.
/// Lower case.
pub fn declared_id(bytes: &[u8]) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let id = if let Some(fabric) =
        from_json::<FabricDescriptor>(&mut archive, "fabric.mod.json")
    {
        Some(fabric.id)
    } else if let Some(quilt) =
        from_json::<QuiltDescriptor>(&mut archive, "quilt.mod.json")
    {
        Some(quilt.quilt_loader.id)
    } else if let Some(id) =
        ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"]
            .iter()
            .find_map(|path| {
                let text = read_text(&mut archive, path)?;
                let descriptor = toml::from_str::<ModsToml>(&text).ok()?;
                descriptor.mods.into_iter().find_map(|entry| entry.mod_id)
            })
    {
        Some(id)
    } else if let Some(info) =
        from_json::<McmodInfo>(&mut archive, "mcmod.info")
    {
        let (McmodInfo::List(list) | McmodInfo::Object { mod_list: list }) =
            info;
        list.into_iter().find_map(|entry| entry.modid)
    } else {
        ["paper-plugin.yml", "plugin.yml"].iter().find_map(|path| {
            parse_plugin_descriptor(&read_text(&mut archive, path)?).0
        })
    }?;
    normalize_id(&id)
}

fn normalize_id(id: &str) -> Option<String> {
    let id = id.trim().to_lowercase();
    (!id.is_empty()
        && id.chars().count() <= MAX_NAME_CHARS
        && !id.contains("${"))
    .then_some(id)
}

fn inspect_archive(bytes: &[u8]) -> Option<Embedded> {
    let inspection =
        crate::state::instances::commands::inspect_content_archive(
            Cursor::new(bytes),
            None,
        )
        .ok()?;
    let metadata = inspection.metadata.unwrap_or_default();
    Some(Embedded {
        name: metadata.name,
        version: metadata.version,
        icon: inspection
            .icon
            .filter(|icon| icon.len() <= MAX_ICON_BYTES)
            .map(|icon| icon.to_vec()),
        mod_id: None,
    })
}

fn inspect_plugin(bytes: &[u8]) -> Option<Embedded> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    for descriptor in ["paper-plugin.yml", "plugin.yml"] {
        let Some(text) = read_text(&mut archive, descriptor) else {
            continue;
        };
        let (name, version) = parse_plugin_descriptor(&text);
        if name.is_some() || version.is_some() {
            return Some(Embedded {
                name,
                version,
                icon: None,
                mod_id: None,
            });
        }
    }
    None
}

fn read_text(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
) -> Option<String> {
    let entry = archive.by_name(path).ok()?;
    if entry.size() > MAX_DESCRIPTOR_BYTES {
        return None;
    }
    let mut text = String::new();
    entry
        .take(MAX_DESCRIPTOR_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// The `name` and `version` of a `plugin.yml`. Only top-level scalar values
/// are read, which is all these two keys ever are.
fn parse_plugin_descriptor(text: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut version = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let target = match key.trim_end() {
            "name" => &mut name,
            "version" => &mut version,
            _ => continue,
        };
        if target.is_none() {
            *target = clean_yaml_scalar(value);
        }
    }
    (name, version)
}

fn clean_yaml_scalar(value: &str) -> Option<String> {
    let value = value.trim();
    let value = match value.chars().next()? {
        quote @ ('"' | '\'') => {
            let inner = &value[1..];
            inner.split_once(quote).map_or(inner, |(inner, _)| inner)
        }
        _ => value
            .split_once(" #")
            .map_or(value, |(value, _)| value)
            .trim(),
    };
    let cleaned: String = value
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim().to_owned();
    (!cleaned.is_empty() && !cleaned.contains("${")).then_some(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(contents).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_plugin_names_and_versions() {
        let text = "main: a.b.C\nname: WorldGuard\nversion: '7.0.9'\napi-version: 1.20\n";
        assert_eq!(
            parse_plugin_descriptor(text),
            (Some("WorldGuard".to_owned()), Some("7.0.9".to_owned()))
        );
    }

    #[test]
    fn ignores_nested_keys_comments_and_placeholders() {
        let text = "# name: Wrong\ncommands:\n  name: nested\nname: \"Real Name\" # note\nversion: ${project.version}\n";
        assert_eq!(
            parse_plugin_descriptor(text),
            (Some("Real Name".to_owned()), None)
        );
        assert_eq!(parse_plugin_descriptor("name:\n"), (None, None));
    }

    #[test]
    fn inspects_plugin_jars() {
        let jar = archive(&[(
            "plugin.yml",
            b"name: Essentials\nversion: 2.20.1\nmain: x.Y\n",
        )]);
        let embedded = inspect(ContentKind::Plugin, &jar).unwrap();
        assert_eq!(embedded.name.as_deref(), Some("Essentials"));
        assert_eq!(embedded.version.as_deref(), Some("2.20.1"));
        assert!(embedded.icon.is_none());
    }

    #[test]
    fn prefers_the_paper_descriptor() {
        let jar = archive(&[
            ("plugin.yml", b"name: Old\nversion: 1\n"),
            ("paper-plugin.yml", b"name: New\nversion: 2\n"),
        ]);
        let embedded = inspect(ContentKind::Plugin, &jar).unwrap();
        assert_eq!(embedded.name.as_deref(), Some("New"));
    }

    #[test]
    fn inspects_fabric_mods_with_their_icon() {
        let jar = archive(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"sodium","name":"Sodium","version":"0.6.0","icon":"assets/sodium/icon.png"}"#,
            ),
            ("assets/sodium/icon.png", b"png-bytes"),
        ]);
        let embedded = inspect(ContentKind::Mod, &jar).unwrap();
        assert_eq!(embedded.name.as_deref(), Some("Sodium"));
        assert_eq!(embedded.version.as_deref(), Some("0.6.0"));
        assert_eq!(embedded.icon.as_deref(), Some(&b"png-bytes"[..]));
    }

    #[test]
    fn inspects_forge_mods() {
        let jar = archive(&[(
            "META-INF/mods.toml",
            b"modLoader=\"javafml\"\n[[mods]]\nmodId=\"jei\"\ndisplayName=\"Just Enough Items\"\nversion=\"19.0.1\"\n",
        )]);
        let embedded = inspect(ContentKind::Mod, &jar).unwrap();
        assert_eq!(embedded.name.as_deref(), Some("Just Enough Items"));
        assert_eq!(embedded.version.as_deref(), Some("19.0.1"));
    }

    #[test]
    fn a_mod_folder_jar_may_be_a_plugin() {
        let jar = archive(&[("plugin.yml", b"name: Odd\nversion: 1\n")]);
        let embedded = inspect(ContentKind::Mod, &jar).unwrap();
        assert_eq!(embedded.name.as_deref(), Some("Odd"));
    }

    #[test]
    fn unreadable_or_unlabelled_archives_have_no_metadata() {
        assert!(inspect(ContentKind::Mod, b"not a zip").is_none());
        let jar = archive(&[("readme.txt", b"hello")]);
        assert!(inspect(ContentKind::Plugin, &jar).is_none());
        assert!(inspect(ContentKind::Datapack, &jar).is_none());
    }

    #[test]
    fn the_declared_id_is_the_same_whichever_loader_names_it() {
        let id = |entries: &[(&str, &[u8])]| declared_id(&archive(entries));
        assert_eq!(
            id(&[("fabric.mod.json", br#"{"id":"Litematica"}"#)]).as_deref(),
            Some("litematica")
        );
        assert_eq!(
            id(&[(
                "quilt.mod.json",
                br#"{"quilt_loader":{"id":"malilib","version":"1"}}"#
            )])
            .as_deref(),
            Some("malilib")
        );
        assert_eq!(
            id(&[(
                "META-INF/neoforge.mods.toml",
                b"[[mods]]\nmodId=\"jei\"\n"
            )])
            .as_deref(),
            Some("jei")
        );
        assert_eq!(
            id(&[("META-INF/mods.toml", b"[[mods]]\nmodId=\"jei\"\n")])
                .as_deref(),
            Some("jei")
        );
        assert_eq!(
            id(&[("mcmod.info", br#"[{"modid":"oldmod"}]"#)]).as_deref(),
            Some("oldmod")
        );
        assert_eq!(
            id(&[("mcmod.info", br#"{"modList":[{"modid":"listed"}]}"#)])
                .as_deref(),
            Some("listed")
        );
        assert_eq!(
            id(&[("plugin.yml", b"name: WorldGuard\nversion: 7\n")]).as_deref(),
            Some("worldguard")
        );
        assert!(id(&[("readme.txt", b"hi")]).is_none());
        assert!(declared_id(b"not a zip").is_none());
    }

    #[test]
    fn inspecting_a_mod_reports_its_declared_id() {
        let jar = archive(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"sodium","name":"Sodium","version":"0.6.0"}"#,
        )]);
        let embedded = inspect(ContentKind::Mod, &jar).unwrap();
        assert_eq!(embedded.mod_id.as_deref(), Some("sodium"));
    }

    #[test]
    fn oversized_icons_are_dropped() {
        let big = vec![0u8; MAX_ICON_BYTES + 1];
        let jar = archive(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"a","name":"A","version":"1","icon":"icon.png"}"#,
            ),
            ("icon.png", &big),
        ]);
        let embedded = inspect(ContentKind::Mod, &jar).unwrap();
        assert!(embedded.icon.is_none());
        assert_eq!(embedded.name.as_deref(), Some("A"));
    }
}
