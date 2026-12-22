//! Reading an invite: its manifest, the files it would put on a computer
//! and whether it can be trusted to be installed at all. An invite is
//! untrusted input, so everything it names is checked here, before anything
//! is shown or installed.
use super::manifest::{
    InviteManifest, LinkedItem, MANIFEST_ENTRY, MAX_MANIFEST_BYTES, is_sha512,
};
use super::update::is_allowed_download;
use crate::ErrorKind;
use crate::api::pack::install_from::{
    CreatePackFile, EnvType, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::ssh::content::model::file_name;
use crate::ssh::content::pack::{
    self, EXECUTABLE_EXTENSIONS, PackPath, valid_entry_path,
};
use crate::ssh::content::pack_io::read_index;
use crate::state::SideType;
use crate::util::content_hash::ContentHasher;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

const MAX_ENTRIES: usize = 20_000;
const MAX_FILES: usize = 10_000;
const MAX_EMBEDDED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const HASH_BUFFER: usize = 256 * 1024;

fn invalid(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteInvalid(message.into()).into()
}

/// A file an invite puts in the instance of a player.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteFile {
    /// Where the file ends up, relative to the instance.
    pub path: String,
    pub file_name: String,
    /// What it is when it is content: `mod`, `datapack`, `resourcepack` or
    /// `shader`. Other files, such as configuration, have none.
    pub kind: Option<String>,
    pub size: u64,
    pub sha512: String,
    /// The host a linked file is downloaded from. Files the archive carries
    /// have none.
    pub host: Option<String>,
    /// Whether the archive carries the file instead of linking it.
    pub embedded: bool,
    /// What a newer version of the same file is recognised by.
    pub key: String,
    /// The project the file belongs to, when the invite says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// The projects the file needs to work, when the invite says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// The owner put the file on the server as something another file
    /// needs, when the invite says. Kept with the installed pack, so the
    /// next update can tell it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dependency: bool,
    /// The owner's server needs the file too, so removing or disabling it
    /// can keep the player from joining. Instances installed before the
    /// field existed have it unset until their next update.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub server_side: bool,
}

/// What an installed invite holds, kept to tell what an update changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPack {
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub files: Vec<InviteFile>,
}

/// An invite as read from its file.
#[derive(Debug, Clone)]
pub struct ReadInvite {
    pub manifest: InviteManifest,
    pub installed: InstalledPack,
}

fn kind_of(path: &str) -> Option<String> {
    match pack::classify(path) {
        PackPath::Content { kind, .. } => Some(kind.as_str().to_owned()),
        PackPath::Other => None,
    }
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
}

/// What a newer version of a linked file is recognised by: the Modrinth
/// project it comes from, or else its path.
fn key_of(file: &PackFile) -> String {
    key_from_urls(
        file.downloads.iter().map(String::as_str),
        file.path.as_str(),
    )
}

fn key_from_urls<'a>(
    mut urls: impl Iterator<Item = &'a str>,
    path: &str,
) -> String {
    urls.find_map(|url| {
        url.strip_prefix("https://cdn.modrinth.com/data/")
            .and_then(|rest| rest.split('/').next())
            .filter(|project| !project.is_empty())
            .map(|project| format!("modrinth:{project}"))
    })
    .unwrap_or_else(|| path.trim_end_matches(".disabled").to_owned())
}

/// Whether a path of an invite is one that may be written in an instance.
pub(crate) fn is_safe_pack_path(path: &str) -> bool {
    valid_entry_path(path) && !has_executable_extension(path)
}

impl InviteFile {
    pub fn from_item(item: &LinkedItem) -> Self {
        let active = item.path.trim_end_matches(".disabled");
        Self {
            path: item.path.clone(),
            file_name: file_name(active).to_owned(),
            kind: kind_of(&item.path),
            size: item.size,
            sha512: item.sha512.clone().unwrap_or_default(),
            host: item.url.as_deref().and_then(host_of),
            embedded: false,
            key: key_from_urls(item.url.as_deref().into_iter(), &item.path),
            project_id: item.project_id.clone(),
            requires: item.requires.clone(),
            dependency: item.dependency,
            server_side: item.side != "client",
        }
    }
}

/// Refuses an index that points somewhere players should not download from
/// or that leaves a file without the hashes it is verified by.
pub(super) fn check_index(index: &PackFormat) -> crate::Result<()> {
    if index.files.len() > MAX_FILES {
        return Err(invalid("the invite lists too many files"));
    }
    for file in index.files.iter().filter(|file| !is_server_only(file)) {
        let path = file.path.as_str();
        if !valid_entry_path(path) {
            return Err(invalid(format!(
                "{path} has a path that is not allowed"
            )));
        }
        let hashes_ok = file
            .hashes
            .get(&PackFileHash::Sha512)
            .is_some_and(|hash| is_sha512(hash))
            && file.hashes.contains_key(&PackFileHash::Sha1);
        if !hashes_ok {
            return Err(invalid(format!(
                "{path} has no checksum to verify it"
            )));
        }
        if file.downloads.is_empty()
            || file.downloads.iter().any(|url| !is_allowed_download(url))
        {
            return Err(invalid(format!(
                "{path} is downloaded from a host that is not allowed"
            )));
        }
        if has_executable_extension(path) {
            return Err(invalid(format!(
                "{path} is a program, not game content"
            )));
        }
    }
    Ok(())
}

fn needs_server(file: &PackFile) -> bool {
    !file.env.as_ref().is_some_and(|env| {
        env.get(&EnvType::Server) == Some(&SideType::Unsupported)
    })
}

fn is_server_only(file: &PackFile) -> bool {
    file.env.as_ref().is_some_and(|env| {
        env.get(&EnvType::Client) == Some(&SideType::Unsupported)
    })
}

/// Programs are never put on a player's computer by an invite, apart from
/// the jars of mods.
fn has_executable_extension(path: &str) -> bool {
    let active = path.trim_end_matches(".disabled");
    let Some((_, extension)) = file_name(active).rsplit_once('.') else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    if extension == "jar" && active.starts_with("mods/") {
        return false;
    }
    EXECUTABLE_EXTENSIONS.contains(&extension.as_str())
}

fn embedded_path(name: &str) -> Option<&str> {
    name.strip_prefix("overrides/")
        .or_else(|| name.strip_prefix("client-overrides/"))
}

/// Hashes entries of the archive, reading no more of an entry than it
/// declares.
fn hash_entries(path: &Path, wanted: &[usize]) -> crate::Result<Vec<String>> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|_| invalid("this invite is not a valid modpack"))?;
    let mut buffer = vec![0_u8; HASH_BUFFER];
    let mut hashes = Vec::with_capacity(wanted.len());
    for index in wanted {
        let entry = archive.by_index(*index)?;
        let declared = entry.size();
        let mut reader = entry.take(declared.saturating_add(1));
        let mut hasher = ContentHasher::default();
        let mut total = 0_u64;
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            total += read as u64;
        }
        if total != declared {
            return Err(invalid("the invite is damaged"));
        }
        hashes.push(hasher.finish(total).sha512);
    }
    Ok(hashes)
}

/// The files a pack gives players: those `index` lists, and then those the
/// archive at `path` carries, with the name of their entry.
pub(super) async fn pack_files(
    path: &Path,
    reader: &MrpackZipReader,
    index: &PackFormat,
) -> crate::Result<Vec<(InviteFile, Option<String>)>> {
    let mut files: Vec<(InviteFile, Option<String>)> = index
        .files
        .iter()
        .filter(|file| !is_server_only(file))
        .map(|file| {
            let pack_path = file.path.as_str();
            let active = pack_path.trim_end_matches(".disabled");
            let file = InviteFile {
                path: pack_path.to_owned(),
                file_name: file_name(active).to_owned(),
                kind: kind_of(pack_path),
                size: u64::from(file.file_size),
                sha512: file
                    .hashes
                    .get(&PackFileHash::Sha512)
                    .cloned()
                    .unwrap_or_default(),
                host: file.downloads.first().and_then(|url| host_of(url)),
                key: key_of(file),
                server_side: needs_server(file),
                ..InviteFile::default()
            };
            (file, None)
        })
        .collect();

    let mut wanted = Vec::new();
    let mut carried_total = 0_u64;
    for (position, entry) in reader.entries().iter().enumerate() {
        let Some(relative) = embedded_path(&entry.name) else {
            continue;
        };
        if entry.name.ends_with('/') {
            continue;
        }
        if !valid_entry_path(relative) {
            return Err(invalid(format!(
                "{relative} has a path that is not allowed"
            )));
        }
        if has_executable_extension(relative) {
            return Err(invalid(format!(
                "{relative} is a program, not game content"
            )));
        }
        carried_total = carried_total.saturating_add(entry.size);
        if carried_total > MAX_EMBEDDED_BYTES {
            return Err(invalid("the invite carries too much data"));
        }
        wanted.push((position, relative.to_owned(), entry));
    }
    wanted.sort_by_key(|(_, _, entry)| !entry.name.starts_with("overrides/"));
    let hashes = {
        let path = path.to_path_buf();
        let positions: Vec<usize> =
            wanted.iter().map(|(position, ..)| *position).collect();
        tokio::task::spawn_blocking(move || hash_entries(&path, &positions))
            .await??
    };
    for ((_, relative, entry), sha512) in wanted.into_iter().zip(hashes) {
        let key = relative.trim_end_matches(".disabled").to_owned();
        let file = InviteFile {
            file_name: file_name(&key).to_owned(),
            kind: kind_of(&relative),
            path: relative,
            size: entry.size,
            sha512,
            key,
            server_side: entry.name.starts_with("overrides/"),
            ..InviteFile::default()
        };
        files.push((file, Some(entry.name.clone())));
    }
    Ok(files)
}

/// Reads the invite in the modpack at `path`, or `None` when the modpack
/// is not an invite. When the invite is built on a modpack and the pack has
/// been put together with it, only the files the invite itself carries count
/// as carried: the rest came with the modpack. An invite that is damaged, or
/// that asks for anything that is not allowed, is an error.
pub async fn read_invite(path: &Path) -> crate::Result<Option<ReadInvite>> {
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf())).await?;
    if reader.entries().len() > MAX_ENTRIES {
        return Err(invalid("the invite holds too many files"));
    }
    let Some(position) = reader
        .entries()
        .iter()
        .position(|entry| entry.name == MANIFEST_ENTRY)
    else {
        return Ok(None);
    };
    if reader.entries()[position].size > MAX_MANIFEST_BYTES {
        return Err(invalid("the invite information is too large"));
    }
    let manifest = InviteManifest::parse(
        reader.read_entry_to_string(position).await?.as_bytes(),
    )?;
    let index = read_index(&mut reader)
        .await
        .map_err(|_| invalid("the invite is not a valid modpack"))?;
    check_index(&index)?;
    for item in &manifest.curseforge {
        item.check()
            .map_err(|reason| invalid(format!("{}: {reason}", item.name)))?;
    }
    let game_version = index
        .dependencies
        .get(&PackDependency::Minecraft)
        .cloned()
        .ok_or_else(|| {
            invalid("the invite does not say which Minecraft version it is for")
        })?;

    let mut files = Vec::new();
    for (mut file, entry) in pack_files(path, &reader, &index).await? {
        if let Some(entry) = entry {
            let expected = manifest.embedded.get(&entry);
            if expected
                .is_some_and(|hash| !hash.eq_ignore_ascii_case(&file.sha512))
            {
                return Err(invalid(format!(
                    "{} does not match the checksum in the invite",
                    file.path
                )));
            }
            file.embedded = manifest.modpack.is_none() || expected.is_some();
        }
        files.push(file);
    }
    for file in &mut files {
        if let Some(links) = manifest.links.get(&file.path) {
            file.project_id.clone_from(&links.project_id);
            file.requires.clone_from(&links.requires);
            file.dependency = links.dependency;
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let loader = pack::loader_of(&index.dependencies);
    let installed = InstalledPack {
        game_version: Some(game_version),
        loader: loader.as_ref().map(|(name, _)| (*name).to_owned()),
        loader_version: loader.map(|(_, version)| version),
        files,
    };
    Ok(Some(ReadInvite {
        manifest,
        installed,
    }))
}

/// Reads only what the invite at `path` says about itself.
pub async fn read_manifest(path: &Path) -> crate::Result<InviteManifest> {
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf())).await?;
    let position = reader
        .entries()
        .iter()
        .position(|entry| entry.name == MANIFEST_ENTRY)
        .ok_or_else(|| invalid("this file is not an invite"))?;
    if reader.entries()[position].size > MAX_MANIFEST_BYTES {
        return Err(invalid("the invite information is too large"));
    }
    InviteManifest::parse(
        reader.read_entry_to_string(position).await?.as_bytes(),
    )
}

/// Whether the modpack at `path` carries an invite entry. This only reads
/// the list of entries, so it is cheap on a large modpack.
pub async fn is_invite(path: &Path) -> crate::Result<bool> {
    let reader =
        MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf())).await?;
    Ok(reader
        .entries()
        .iter()
        .any(|entry| entry.name == MANIFEST_ENTRY))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::manifest::{InviteModpack, MANIFEST_FORMAT};
    use std::collections::BTreeMap;
    use std::io::Write;

    fn manifest(modpack: Option<InviteModpack>, embedded: &[&str]) -> Vec<u8> {
        let hash = "0".repeat(128);
        InviteManifest {
            format: MANIFEST_FORMAT,
            server_name: "Server".to_owned(),
            address: "play.example.com".to_owned(),
            game_version: Some("1.21.1".to_owned()),
            loader: None,
            loader_version: None,
            invite_id: "0123456789abcdef".to_owned(),
            revision: 1,
            icon_url: None,
            update_service: None,
            embedded: embedded
                .iter()
                .map(|name| ((*name).to_owned(), hash.clone()))
                .collect::<BTreeMap<_, _>>(),
            curseforge: Vec::new(),
            links: BTreeMap::new(),
            modpack,
            removed: Vec::new(),
        }
        .to_bytes()
        .unwrap()
    }

    fn write_invite(
        dir: &Path,
        manifest: &[u8],
        entries: &[(&str, &[u8])],
    ) -> std::path::PathBuf {
        let path = dir.join("invite.mrpack");
        let mut writer =
            zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.start_file(MANIFEST_ENTRY, options).unwrap();
        writer.write_all(manifest).unwrap();
        writer.start_file("modrinth.index.json", options).unwrap();
        writer
            .write_all(
                br#"{"game":"minecraft","formatVersion":1,"versionId":"1","name":"Server","files":[],"dependencies":{"minecraft":"1.21.1"}}"#,
            )
            .unwrap();
        writer.finish().unwrap();
        path
    }

    #[tokio::test]
    async fn an_invite_without_a_modpack_reads_and_carries_all_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_invite(
            dir.path(),
            &manifest(None, &[]),
            &[("overrides/config/a.toml", b"a = 1")],
        );

        let read = read_invite(&path).await.unwrap().unwrap();

        assert_eq!(read.manifest.modpack, None);
        assert_eq!(read.installed.files.len(), 1);
        assert!(read.installed.files[0].embedded);
    }

    #[tokio::test]
    async fn with_a_modpack_only_what_the_invite_carries_counts_as_carried() {
        let dir = tempfile::tempdir().unwrap();
        let modpack = InviteModpack {
            source: "curseforge".to_owned(),
            project_id: "cf:1".to_owned(),
            version_id: "cf:2".to_owned(),
            name: "Pack".to_owned(),
        };
        let path = write_invite(
            dir.path(),
            &manifest(Some(modpack), &[]),
            &[("overrides/config/from-the-pack.toml", b"a = 1")],
        );

        let read = read_invite(&path).await.unwrap().unwrap();

        assert!(!read.installed.files[0].embedded);
    }
}
