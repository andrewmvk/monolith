use super::model::{
    ContentItem, ContentSource, FileItem, PackVersionInfo, Snapshot,
};
use super::text::mergeable_text;
use super::{MAX_BASELINE_TEXT_BYTES, MAX_TEXT_BYTES};
use crate::api::pack::install_from::{
    EnvType, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipEntry;
use crate::curseforge;
use crate::curseforge::modpack::{PackReference, REFERENCE_ENTRY};
use crate::error::input_error;
use crate::invite::config_bundle::has_text_extension;
use crate::ssh::content::model::{ContentKind, EntryState, Side};
use crate::ssh::content::pack::{
    INDEX_ENTRY, ImportContent, ImportFile, ImportPlan, ImportSource, PackPath,
    classify, loader_of, pack_path, plan_import, valid_entry_path,
};
use crate::state::SideType;
use crate::state::content_store::is_managed_content_path;
use crate::util::content_hash::encode_hex;
use serde::{Deserialize, Serialize};
use sha1_smol::Sha1;
use sha2::{Digest, Sha512};
use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;

const OVERRIDES: &str = "overrides/";
const CLIENT_OVERRIDES: &str = "client-overrides/";
const SERVER_OVERRIDES: &str = "server-overrides/";
const DISABLED_SUFFIX: &str = ".disabled";
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
const READ_CHUNK_BYTES: usize = 64 * 1024;
pub const IGNORED_INSTANCE_FILES: [&str; 3] =
    ["options.txt", "servers.dat", "icon.png"];
const MODRINTH_CDN_PREFIX: &str = "https://cdn.modrinth.com/data/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotTarget {
    Server,
    Instance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFileIdentity {
    pub path: Option<String>,
    pub sha1: Option<String>,
    pub source: ContentSource,
    pub project_id: String,
    pub version_id: Option<String>,
    pub version_label: Option<String>,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryDigest {
    pub sha1: String,
    pub sha512: String,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackEntry {
    pub name: String,
    pub size: u64,
    pub digest: Option<EntryDigest>,
}

#[derive(Debug, Clone)]
pub struct PackArchive {
    pub index: PackFormat,
    pub target: SnapshotTarget,
    pub plan: ImportPlan,
    pub entries: Vec<PackEntry>,
    pub pack_sha512: String,
    pub curseforge: Option<PackReference>,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotInput<'a> {
    pub archive: &'a PackArchive,
    pub version_key: &'a str,
    pub identities: &'a [PackFileIdentity],
}

fn modrinth_ids(url: &str) -> Option<(String, String)> {
    let mut parts = url.strip_prefix(MODRINTH_CDN_PREFIX)?.split('/');
    let project = parts.next().filter(|part| !part.is_empty())?;
    if parts.next()? != "versions" {
        return None;
    }
    let version = parts.next().filter(|part| !part.is_empty())?;
    Some((project.to_owned(), version.to_owned()))
}

pub fn modrinth_identities(index: &PackFormat) -> Vec<PackFileIdentity> {
    index
        .files
        .iter()
        .filter_map(|file| {
            let (project_id, version_id) =
                file.downloads.iter().find_map(|url| modrinth_ids(url))?;
            Some(PackFileIdentity {
                path: Some(file.path.to_string()),
                sha1: file.hashes.get(&PackFileHash::Sha1).cloned(),
                source: ContentSource::Modrinth,
                project_id,
                version_id: Some(version_id),
                version_label: None,
                available: true,
            })
        })
        .collect()
}

/// Told how many of the files an archive carries have been read, out of how
/// many there are. A total of zero means the count is not known yet.
pub type EntryProgress = Arc<dyn Fn(u64, u64) + Send + Sync>;

const PROGRESS_EVERY_ENTRIES: u64 = 25;

pub async fn read_pack_archive(
    path: &Path,
    target: SnapshotTarget,
) -> crate::Result<PackArchive> {
    read_pack_archive_with(path, target, None).await
}

/// Reads the archive of a pack, telling `progress` how far the reading of its
/// files is.
pub async fn read_pack_archive_with(
    path: &Path,
    target: SnapshotTarget,
    progress: Option<EntryProgress>,
) -> crate::Result<PackArchive> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        read_archive(&path, target, progress.as_deref())
    })
    .await?
}

fn read_archive(
    path: &Path,
    target: SnapshotTarget,
    progress: Option<&(dyn Fn(u64, u64) + Send + Sync)>,
) -> crate::Result<PackArchive> {
    if let Some(progress) = progress {
        progress(0, 0);
    }
    let pack_sha512 = hash_file(path)?;
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|_| input_error("this file is not a modpack"))?;
    let index = read_index(&mut archive)?;
    let mut entries = Vec::with_capacity(archive.len());
    for position in 0..archive.len() {
        let entry = archive.by_index(position)?;
        entries.push(PackEntry {
            name: entry.name()?.into_owned(),
            size: entry.size(),
            digest: None,
        });
    }
    let plan = plan_of(target, &index, &entries);
    let mut text_budget = MAX_BASELINE_TEXT_BYTES;
    let carried: Vec<usize> = plan
        .content
        .iter()
        .map(|content| content.source)
        .chain(plan.files.iter().map(|file| file.source))
        .filter_map(|source| match source {
            ImportSource::Entry(position) => Some(position),
            ImportSource::Download(_) => None,
        })
        .collect();
    let total = carried.len() as u64;
    if let Some(progress) = progress {
        progress(0, total);
    }
    for (done, position) in carried.into_iter().enumerate() {
        let mut entry = archive.by_index(position)?;
        let packed = &mut entries[position];
        packed.digest = Some(digest_entry(
            &mut entry,
            &packed.name,
            packed.size,
            &mut text_budget,
        )?);
        let done = done as u64 + 1;
        if let Some(progress) = progress
            && (done.is_multiple_of(PROGRESS_EVERY_ENTRIES) || done == total)
        {
            progress(done, total);
        }
    }
    let curseforge = read_reference(&mut archive);
    Ok(PackArchive {
        index,
        target,
        plan,
        entries,
        pack_sha512,
        curseforge,
    })
}

fn plan_of(
    target: SnapshotTarget,
    index: &PackFormat,
    entries: &[PackEntry],
) -> ImportPlan {
    let zip_entries: Vec<MrpackZipEntry> = entries
        .iter()
        .map(|entry| MrpackZipEntry {
            name: entry.name.clone(),
            size: entry.size,
        })
        .collect();
    match target {
        SnapshotTarget::Server => plan_import(index, &zip_entries, true),
        SnapshotTarget::Instance => plan_instance(index, &zip_entries),
    }
}

const MAX_REFERENCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REFERENCE_FILES: usize = 20_000;
const MAX_LABEL_CHARS: usize = 256;

fn read_reference<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> Option<PackReference> {
    let entry = archive.by_name(REFERENCE_ENTRY).ok()?;
    if entry.size() > MAX_REFERENCE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    entry
        .take(MAX_REFERENCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let reference: PackReference = serde_json::from_slice(&bytes).ok()?;
    Some(clean_reference(reference))
}

fn is_lower_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn clean_reference(mut reference: PackReference) -> PackReference {
    let ids_valid = reference
        .project_id
        .as_deref()
        .and_then(curseforge::parse_id)
        .is_some()
        && reference
            .file_id
            .as_deref()
            .and_then(curseforge::parse_id)
            .is_some();
    if !ids_valid {
        reference.project_id = None;
        reference.file_id = None;
    }
    reference.files.retain_mut(|file| {
        file.version_label = file
            .version_label
            .take()
            .filter(|label| label.chars().count() <= MAX_LABEL_CHARS);
        file.source == ContentSource::Curseforge
            && curseforge::parse_id(&file.project_id).is_some()
            && file
                .version_id
                .as_deref()
                .is_none_or(|id| curseforge::parse_id(id).is_some())
            && file.path.as_deref().is_none_or(valid_entry_path)
            && file
                .sha1
                .as_deref()
                .is_none_or(|sha1| is_lower_hex(sha1, 40))
    });
    reference.files.truncate(MAX_REFERENCE_FILES);
    reference
}

fn hash_file(path: &Path) -> crate::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha512::new();
    let mut buffer = vec![0; READ_CHUNK_BYTES];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(encode_hex(hasher.finalize().as_slice()))
}

fn read_index<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> crate::Result<PackFormat> {
    let entry = archive
        .by_name(INDEX_ENTRY)
        .map_err(|_| input_error("this file is not a modpack"))?;
    if entry.size() > MAX_INDEX_BYTES {
        return Err(input_error("this modpack is damaged"));
    }
    let mut bytes = Vec::new();
    entry.take(MAX_INDEX_BYTES + 1).read_to_end(&mut bytes)?;
    let index: PackFormat = serde_json::from_slice(&bytes)
        .map_err(|_| input_error("this modpack is damaged"))?;
    if index.game != "minecraft" {
        return Err(input_error("this modpack is not for Minecraft"));
    }
    Ok(index)
}

fn digest_entry(
    reader: &mut impl Read,
    name: &str,
    size: u64,
    text_budget: &mut usize,
) -> crate::Result<EntryDigest> {
    let keeps_text = has_text_extension(name)
        && usize::try_from(size)
            .is_ok_and(|size| size <= MAX_TEXT_BYTES.min(*text_budget));
    let mut kept = keeps_text.then(Vec::new);
    let mut sha1 = Sha1::new();
    let mut sha512 = Sha512::new();
    let mut buffer = vec![0; READ_CHUNK_BYTES];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        sha1.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
        if let Some(bytes) = kept.as_mut() {
            if bytes.len() + read > MAX_TEXT_BYTES {
                kept = None;
            } else {
                bytes.extend_from_slice(&buffer[..read]);
            }
        }
    }
    let text = kept.as_deref().and_then(mergeable_text).map(str::to_owned);
    if let Some(text) = &text {
        *text_budget = text_budget.saturating_sub(text.len());
    }
    Ok(EntryDigest {
        sha1: sha1.digest().to_string(),
        sha512: encode_hex(sha512.finalize().as_slice()),
        text,
    })
}

fn client_unsupported(file: &PackFile) -> bool {
    file.env.as_ref().is_some_and(|env| {
        env.get(&EnvType::Client) == Some(&SideType::Unsupported)
    })
}

fn instance_content(path: &str) -> Option<(ContentKind, String, bool)> {
    if !is_managed_content_path(path) {
        return None;
    }
    let (folder, name) = path.split_once('/')?;
    let kind = ContentKind::ALL.into_iter().find(|kind| {
        *kind != ContentKind::Plugin && kind.pack_folder() == folder
    })?;
    Some(match name.strip_suffix(DISABLED_SUFFIX) {
        Some(active) if !active.is_empty() => (kind, active.to_owned(), true),
        _ => (kind, name.to_owned(), false),
    })
}

fn is_ignored_instance_file(path: &str) -> bool {
    IGNORED_INSTANCE_FILES.contains(&path)
}

fn plan_instance(index: &PackFormat, entries: &[MrpackZipEntry]) -> ImportPlan {
    let listed = index
        .files
        .iter()
        .enumerate()
        .filter(|(_, file)| !client_unsupported(file))
        .map(|(position, file)| InstanceCandidate {
            path: file.path.as_str(),
            source: ImportSource::Download(position),
            size: u64::from(file.file_size),
            file: Some(file),
        });
    let carried = [OVERRIDES, CLIENT_OVERRIDES].into_iter().flat_map(|root| {
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.name.ends_with('/'))
            .filter_map(move |(position, entry)| {
                Some(InstanceCandidate {
                    path: entry.name.strip_prefix(root)?,
                    source: ImportSource::Entry(position),
                    size: entry.size,
                    file: None,
                })
            })
    });

    let mut content = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut skipped = 0;
    for candidate in listed.chain(carried) {
        let path = candidate.path;
        if !valid_entry_path(path) {
            skipped += 1;
            continue;
        }
        if is_ignored_instance_file(path) {
            continue;
        }
        match instance_content(path) {
            Some((kind, file_name, disabled)) => {
                let hash = |hash: PackFileHash| {
                    candidate
                        .file
                        .and_then(|file| file.hashes.get(&hash))
                        .cloned()
                };
                content.insert(
                    pack_path(kind, &file_name),
                    ImportContent {
                        kind,
                        file_name,
                        state: EntryState {
                            side: Side::Both,
                            enabled: !disabled,
                        },
                        source: candidate.source,
                        size: candidate.size,
                        sha1: hash(PackFileHash::Sha1),
                        sha512: hash(PackFileHash::Sha512),
                    },
                );
            }
            None => {
                files.insert(
                    path.to_owned(),
                    ImportFile {
                        path: path.to_owned(),
                        source: candidate.source,
                        size: candidate.size,
                    },
                );
            }
        }
    }
    ImportPlan {
        content: content.into_values().collect(),
        files: files.into_values().collect(),
        skipped,
    }
}

struct InstanceCandidate<'a> {
    path: &'a str,
    source: ImportSource,
    size: u64,
    file: Option<&'a PackFile>,
}

struct IdentityLookup<'a> {
    by_sha1: BTreeMap<&'a str, &'a PackFileIdentity>,
    by_path: BTreeMap<&'a str, &'a PackFileIdentity>,
}

impl<'a> IdentityLookup<'a> {
    fn new(identities: &'a [PackFileIdentity]) -> Self {
        let available = identities.iter().filter(|identity| identity.available);
        let mut by_sha1 = BTreeMap::new();
        let mut by_path = BTreeMap::new();
        for identity in available {
            if let Some(sha1) = identity.sha1.as_deref() {
                by_sha1.insert(sha1, identity);
            }
            if let Some(path) = identity.path.as_deref() {
                by_path.insert(path, identity);
            }
        }
        Self { by_sha1, by_path }
    }

    fn find(
        &self,
        sha1: Option<&str>,
        path: &str,
    ) -> Option<&'a PackFileIdentity> {
        sha1.and_then(|sha1| self.by_sha1.get(sha1))
            .or_else(|| self.by_path.get(path))
            .copied()
    }
}

fn version_info(input: &SnapshotInput<'_>) -> PackVersionInfo {
    let index = &input.archive.index;
    let loader = loader_of(&index.dependencies);
    PackVersionInfo {
        version_key: input.version_key.to_owned(),
        label: Some(index.version_id.clone()).filter(|id| !id.is_empty()),
        game_version: index
            .dependencies
            .get(&PackDependency::Minecraft)
            .cloned(),
        loader: loader.as_ref().map(|(name, _)| (*name).to_owned()),
        loader_version: loader.map(|(_, version)| version),
    }
}

fn override_side(entry_name: &str) -> Side {
    if entry_name.starts_with(SERVER_OVERRIDES) {
        Side::Server
    } else {
        Side::Both
    }
}

fn content_item(
    lookup: &IdentityLookup<'_>,
    entries: &[PackEntry],
    content: &ImportContent,
) -> ContentItem {
    let path = pack_path(content.kind, &content.file_name);
    let mut item = ContentItem::new(path.clone(), content.kind);
    item.side = content.state.side;
    item.enabled = content.state.enabled;
    item.size = content.size;
    item.sha1 = content.sha1.clone();
    item.sha512 = content.sha512.clone();
    if let ImportSource::Entry(position) = content.source
        && let Some(digest) = entries
            .get(position)
            .and_then(|entry| entry.digest.as_ref())
    {
        item.sha1 = Some(digest.sha1.clone());
        item.sha512 = Some(digest.sha512.clone());
    }
    if let Some(identity) = lookup.find(item.sha1.as_deref(), &path) {
        item.project_id = Some(identity.project_id.clone());
        item.version_id = identity.version_id.clone();
        item.version_label = identity.version_label.clone();
        item.source = Some(identity.source);
    }
    item
}

fn unavailable_item(
    target: SnapshotTarget,
    identity: &PackFileIdentity,
) -> Option<ContentItem> {
    let path = identity.path.as_deref()?;
    let (kind, file_name) = match target {
        SnapshotTarget::Server => match classify(path) {
            PackPath::Content {
                kind, file_name, ..
            } => (kind, file_name),
            PackPath::Other => return None,
        },
        SnapshotTarget::Instance => {
            let (kind, file_name, _) = instance_content(path)?;
            (kind, file_name)
        }
    };
    let mut item = ContentItem::new(pack_path(kind, &file_name), kind);
    item.project_id = Some(identity.project_id.clone());
    item.version_id = identity.version_id.clone();
    item.version_label = identity.version_label.clone();
    item.source = Some(identity.source);
    item.sha1 = identity.sha1.clone();
    item.unavailable = true;
    Some(item)
}

fn file_item(archive: &PackArchive, file: &ImportFile) -> Option<FileItem> {
    match file.source {
        ImportSource::Entry(position) => {
            let entry = archive.entries.get(position)?;
            let digest = entry.digest.as_ref()?;
            let mut item = FileItem::opaque(digest.sha512.clone(), entry.size);
            item.side = override_side(&entry.name);
            item.text.clone_from(&digest.text);
            Some(item)
        }
        ImportSource::Download(position) => {
            let listed = archive.index.files.get(position)?;
            let sha512 = listed.hashes.get(&PackFileHash::Sha512)?;
            Some(FileItem::opaque(
                sha512.clone(),
                u64::from(listed.file_size),
            ))
        }
    }
}

pub fn build_snapshot(input: SnapshotInput<'_>) -> Snapshot {
    let archive = input.archive;
    let target = archive.target;
    let lookup = IdentityLookup::new(input.identities);
    let mut snapshot = Snapshot::new(version_info(&input));

    for content in &archive.plan.content {
        snapshot.insert_content(content_item(
            &lookup,
            &archive.entries,
            content,
        ));
    }
    for identity in input
        .identities
        .iter()
        .filter(|identity| !identity.available)
    {
        if let Some(item) = unavailable_item(target, identity) {
            snapshot.insert_content(item);
        }
    }
    for file in &archive.plan.files {
        if let Some(item) = file_item(archive, file) {
            snapshot.insert_file(file.path.clone(), item);
        }
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::config_bundle::hash_bytes;
    use serde_json::json;
    use std::io::Write;

    const SODIUM_SHA1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn listed(
        path: &str,
        sha1: &str,
        env: Option<(&str, &str)>,
    ) -> serde_json::Value {
        let mut file = json!({
            "path": path,
            "hashes": {"sha1": sha1, "sha512": "b".repeat(128)},
            "downloads": ["https://cdn.modrinth.com/data/x/versions/y/f.jar"],
            "fileSize": 10,
        });
        if let Some((client, server)) = env {
            file["env"] = json!({"client": client, "server": server});
        }
        file
    }

    fn index(files: Vec<serde_json::Value>) -> serde_json::Value {
        json!({
            "game": "minecraft",
            "formatVersion": 1,
            "versionId": "1.2.0",
            "name": "Pack",
            "files": files,
            "dependencies": {"minecraft": "1.21.1", "fabric-loader": "0.16.0"},
        })
    }

    fn write_pack(
        index: &serde_json::Value,
        entries: &[(&str, Vec<u8>)],
    ) -> tempfile::TempPath {
        let output = tempfile::Builder::new()
            .suffix(".mrpack")
            .tempfile()
            .unwrap();
        let mut writer = zip::ZipWriter::new(output.reopen().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file(INDEX_ENTRY, options).unwrap();
        writer
            .write_all(&serde_json::to_vec(index).unwrap())
            .unwrap();
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        output.into_temp_path()
    }

    fn fixture() -> tempfile::TempPath {
        let big = "a = 1\n".repeat(2 * 1024 * 1024 / 6 + 1);
        write_pack(
            &index(vec![
                listed("mods/sodium.jar", SODIUM_SHA1, None),
                listed(
                    "mods/lithium.jar",
                    &"c".repeat(40),
                    Some(("unsupported", "required")),
                ),
                listed(
                    "mods/iris.jar.disabled",
                    &"d".repeat(40),
                    Some(("required", "unsupported")),
                ),
            ]),
            &[
                ("overrides/config/sodium.toml", b"a = 1\n".to_vec()),
                ("overrides/mods/local.jar", b"PK-jar".to_vec()),
                ("server-overrides/config/server.toml", b"s = 1\n".to_vec()),
                ("client-overrides/config/client.toml", b"c = 1\n".to_vec()),
                ("client-overrides/config/sodium.toml", b"a = 2\n".to_vec()),
                ("overrides/options.txt", b"fov:70\n".to_vec()),
                ("overrides/servers.dat", vec![1, 2, 3]),
                ("overrides/icon.png", vec![4, 5, 6]),
                ("overrides/config/big.json", big.into_bytes()),
                ("overrides/config/blob.dat", vec![0, 159, 146, 150]),
                ("overrides/start.sh", b"echo hi\n".to_vec()),
            ],
        )
    }

    async fn snapshot_of(
        pack: &Path,
        target: SnapshotTarget,
        identities: &[PackFileIdentity],
    ) -> Snapshot {
        let archive = read_pack_archive(pack, target).await.unwrap();
        build_snapshot(SnapshotInput {
            archive: &archive,
            version_key: "version-key",
            identities,
        })
    }

    fn content<'a>(snapshot: &'a Snapshot, path: &str) -> &'a ContentItem {
        snapshot
            .content
            .values()
            .find(|item| item.path == path)
            .unwrap_or_else(|| panic!("no content {path}"))
    }

    fn content_paths(snapshot: &Snapshot) -> Vec<&str> {
        snapshot
            .content
            .values()
            .map(|item| item.path.as_str())
            .collect()
    }

    fn file_paths(snapshot: &Snapshot) -> Vec<&str> {
        snapshot.files.keys().map(String::as_str).collect()
    }

    fn identity(
        path: Option<&str>,
        sha1: Option<&str>,
        source: ContentSource,
        project_id: &str,
        available: bool,
    ) -> PackFileIdentity {
        PackFileIdentity {
            path: path.map(str::to_owned),
            sha1: sha1.map(str::to_owned),
            source,
            project_id: project_id.to_owned(),
            version_id: Some(format!("{project_id}-version")),
            version_label: None,
            available,
        }
    }

    #[tokio::test]
    async fn reading_the_files_of_an_archive_is_reported_up_to_the_total() {
        let pack = fixture();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<(u64, u64)>::new()));
        let sink = seen.clone();
        let progress: EntryProgress = Arc::new(move |done, total| {
            sink.lock().unwrap().push((done, total))
        });

        let archive = read_pack_archive_with(
            &pack,
            SnapshotTarget::Server,
            Some(progress),
        )
        .await
        .unwrap();

        let carried = archive
            .entries
            .iter()
            .filter(|entry| entry.digest.is_some())
            .count() as u64;
        let seen = seen.lock().unwrap();
        assert_eq!(seen.first(), Some(&(0, 0)));
        assert_eq!(seen.last(), Some(&(carried, carried)));
        assert!(seen.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    }

    #[tokio::test]
    async fn the_archive_is_read_with_hashes_and_text() {
        let pack = fixture();
        let archive = read_pack_archive(&pack, SnapshotTarget::Server)
            .await
            .unwrap();
        assert_eq!(
            archive.pack_sha512,
            hash_bytes(&std::fs::read(&pack).unwrap())
        );
        assert_eq!(archive.index.version_id, "1.2.0");
        let text_of = |name: &str| {
            archive
                .entries
                .iter()
                .find(|entry| entry.name == name)
                .unwrap()
                .digest
                .clone()
                .unwrap()
        };
        let digest = text_of("overrides/config/sodium.toml");
        assert_eq!(digest.sha512, hash_bytes(b"a = 1\n"));
        assert_eq!(digest.sha1, Sha1::from("a = 1\n").hexdigest());
        assert_eq!(digest.text.as_deref(), Some("a = 1\n"));
        assert_eq!(text_of("overrides/config/big.json").text, None);
        assert_eq!(text_of("overrides/config/blob.dat").text, None);
        assert_eq!(text_of("overrides/mods/local.jar").text, None);
        let index_entry = archive
            .entries
            .iter()
            .find(|entry| entry.name == INDEX_ENTRY)
            .unwrap();
        assert!(index_entry.digest.is_none());
    }

    #[tokio::test]
    async fn a_file_that_is_not_a_pack_is_refused() {
        let output = tempfile::Builder::new().tempfile().unwrap();
        std::fs::write(output.path(), b"not a zip").unwrap();
        assert!(
            read_pack_archive(output.path(), SnapshotTarget::Server)
                .await
                .is_err()
        );

        let without_index = tempfile::Builder::new().tempfile().unwrap();
        let mut writer = zip::ZipWriter::new(without_index.reopen().unwrap());
        writer
            .start_file("a.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        assert!(
            read_pack_archive(without_index.path(), SnapshotTarget::Server)
                .await
                .is_err()
        );

        let other_game = write_pack(
            &json!({
                "game": "other", "formatVersion": 1, "versionId": "1",
                "name": "n", "files": [], "dependencies": {},
            }),
            &[],
        );
        assert!(
            read_pack_archive(&other_game, SnapshotTarget::Server)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_server_snapshot_follows_the_import_rule() {
        let pack = fixture();
        let snapshot = snapshot_of(&pack, SnapshotTarget::Server, &[]).await;

        assert_eq!(snapshot.version.version_key, "version-key");
        assert_eq!(snapshot.version.label.as_deref(), Some("1.2.0"));
        assert_eq!(snapshot.version.game_version.as_deref(), Some("1.21.1"));
        assert_eq!(snapshot.version.loader.as_deref(), Some("fabric"));
        assert_eq!(snapshot.version.loader_version.as_deref(), Some("0.16.0"));

        assert_eq!(
            content_paths(&snapshot),
            vec![
                "mods/iris.jar",
                "mods/lithium.jar",
                "mods/local.jar",
                "mods/sodium.jar"
            ]
        );
        let sodium = content(&snapshot, "mods/sodium.jar");
        assert_eq!(sodium.side, Side::Both);
        assert!(sodium.enabled);
        assert_eq!(sodium.sha1.as_deref(), Some(SODIUM_SHA1));
        assert_eq!(sodium.sha512, Some("b".repeat(128)));
        assert_eq!(sodium.size, 10);
        assert_eq!(content(&snapshot, "mods/lithium.jar").side, Side::Server);
        let iris = content(&snapshot, "mods/iris.jar");
        assert_eq!(iris.side, Side::Client);
        assert!(!iris.enabled);
        let local = content(&snapshot, "mods/local.jar");
        assert_eq!(local.sha512, Some(hash_bytes(b"PK-jar")));
        assert_eq!(local.sha1, Some(Sha1::from("PK-jar").hexdigest()));

        assert_eq!(
            file_paths(&snapshot),
            vec![
                "config/big.json",
                "config/blob.dat",
                "config/server.toml",
                "config/sodium.toml",
                "options.txt"
            ]
        );
        let sodium_toml = &snapshot.files["config/sodium.toml"];
        assert_eq!(sodium_toml.text.as_deref(), Some("a = 1\n"));
        assert_eq!(sodium_toml.sha512, hash_bytes(b"a = 1\n"));
        assert_eq!(sodium_toml.side, Side::Both);
        assert_eq!(snapshot.files["config/server.toml"].side, Side::Server);
        let big = &snapshot.files["config/big.json"];
        assert_eq!(big.text, None);
        assert!(big.size > 2 * 1024 * 1024);
        assert_eq!(snapshot.files["config/blob.dat"].text, None);
    }

    #[tokio::test]
    async fn the_instance_snapshot_follows_the_install_rule() {
        let pack = fixture();
        let snapshot = snapshot_of(&pack, SnapshotTarget::Instance, &[]).await;

        assert_eq!(
            content_paths(&snapshot),
            vec!["mods/iris.jar", "mods/local.jar", "mods/sodium.jar"]
        );
        assert!(
            snapshot
                .content
                .values()
                .all(|item| item.side == Side::Both)
        );
        assert!(!content(&snapshot, "mods/iris.jar").enabled);
        assert!(content(&snapshot, "mods/sodium.jar").enabled);

        assert_eq!(
            file_paths(&snapshot),
            vec![
                "config/big.json",
                "config/blob.dat",
                "config/client.toml",
                "config/sodium.toml",
                "start.sh"
            ]
        );
        assert_eq!(
            snapshot.files["config/sodium.toml"].text.as_deref(),
            Some("a = 2\n")
        );
        assert!(snapshot.files.values().all(|file| file.side == Side::Both));
    }

    #[tokio::test]
    async fn identities_give_content_its_project_and_version() {
        let pack = fixture();
        let mut modrinth = identity(
            None,
            Some(SODIUM_SHA1),
            ContentSource::Modrinth,
            "AANobbMI",
            true,
        );
        modrinth.version_label = Some("0.6.0".to_owned());
        let identities = [
            modrinth,
            identity(
                Some("mods/iris.jar"),
                None,
                ContentSource::Curseforge,
                "cf:5",
                true,
            ),
        ];
        let snapshot =
            snapshot_of(&pack, SnapshotTarget::Server, &identities).await;

        let sodium = content(&snapshot, "mods/sodium.jar");
        assert_eq!(sodium.project_id.as_deref(), Some("AANobbMI"));
        assert_eq!(sodium.version_id.as_deref(), Some("AANobbMI-version"));
        assert_eq!(sodium.version_label.as_deref(), Some("0.6.0"));
        assert_eq!(sodium.source, Some(ContentSource::Modrinth));
        let iris = content(&snapshot, "mods/iris.jar");
        assert_eq!(iris.project_id.as_deref(), Some("cf:5"));
        assert_eq!(iris.source, Some(ContentSource::Curseforge));
        assert_eq!(content(&snapshot, "mods/local.jar").project_id, None);
        assert_eq!(sodium.id().target_key(), "content:mod:project:AANobbMI");
    }

    #[tokio::test]
    async fn manual_downloads_are_kept_as_unavailable_content() {
        let pack = fixture();
        let identities = [
            identity(
                Some("mods/manual.jar"),
                None,
                ContentSource::Curseforge,
                "cf:7",
                false,
            ),
            identity(None, None, ContentSource::Curseforge, "cf:9", false),
        ];
        for target in [SnapshotTarget::Server, SnapshotTarget::Instance] {
            let snapshot = snapshot_of(&pack, target, &identities).await;
            let manual = content(&snapshot, "mods/manual.jar");
            assert!(manual.unavailable);
            assert_eq!(manual.project_id.as_deref(), Some("cf:7"));
            assert_eq!(manual.version_id.as_deref(), Some("cf:7-version"));
            assert_eq!(manual.source, Some(ContentSource::Curseforge));
            assert_eq!(
                snapshot
                    .content
                    .values()
                    .filter(|item| item.unavailable)
                    .count(),
                1
            );
        }
    }

    #[tokio::test]
    async fn text_over_the_total_cap_is_kept_by_hash_only() {
        let mut padded = "k = 1\n".repeat(MAX_TEXT_BYTES / 6).into_bytes();
        padded.resize(MAX_TEXT_BYTES, b'\n');
        let names: Vec<String> = (0..17)
            .map(|position| format!("overrides/config/f{position:02}.toml"))
            .collect();
        let entries: Vec<(&str, Vec<u8>)> = names
            .iter()
            .map(|name| (name.as_str(), padded.clone()))
            .collect();
        let pack = write_pack(&index(Vec::new()), &entries);

        let snapshot = snapshot_of(&pack, SnapshotTarget::Server, &[]).await;

        assert_eq!(snapshot.files.len(), 17);
        let stored = snapshot
            .files
            .values()
            .filter(|file| file.text.is_some())
            .count();
        assert_eq!(stored, MAX_BASELINE_TEXT_BYTES / MAX_TEXT_BYTES);
        let last = &snapshot.files["config/f16.toml"];
        assert_eq!(last.text, None);
        assert_eq!(last.sha512, hash_bytes(&padded));
        assert_eq!(last.size, MAX_TEXT_BYTES as u64);
    }

    #[tokio::test]
    async fn a_pack_in_budget_lists_every_file() {
        let pack = write_pack(
            &index(vec![
                listed("config/listed.toml", &"e".repeat(40), None),
                listed("mods/ok.jar", &"f".repeat(40), None),
            ]),
            &[
                ("overrides/config/a.toml", b"a = 1\n".to_vec()),
                ("overrides/mods/sub/x.zs", b"x".to_vec()),
            ],
        );
        let snapshot = snapshot_of(&pack, SnapshotTarget::Server, &[]).await;
        assert_eq!(content_paths(&snapshot), vec!["mods/ok.jar"]);
        assert_eq!(
            file_paths(&snapshot),
            vec!["config/a.toml", "config/listed.toml", "mods/sub/x.zs"]
        );
        assert_eq!(snapshot.files["config/listed.toml"].text, None);
        assert_eq!(snapshot.files["config/listed.toml"].size, 10);
    }

    #[tokio::test]
    async fn modrinth_downloads_give_content_its_ids_without_the_network() {
        let mut elsewhere = listed("mods/b.jar", &"b".repeat(40), None);
        elsewhere["downloads"] = json!(["https://example.com/b.jar"]);
        let mut odd_path = listed("mods/c.jar", &"c".repeat(40), None);
        odd_path["downloads"] =
            json!(["https://cdn.modrinth.com/data/P/other/V/c.jar"]);
        let pack = write_pack(
            &index(vec![
                listed("mods/a.jar", &"a".repeat(40), None),
                elsewhere,
                odd_path,
            ]),
            &[],
        );
        let archive = read_pack_archive(&pack, SnapshotTarget::Server)
            .await
            .unwrap();
        let identities = modrinth_identities(&archive.index);
        assert_eq!(
            identities,
            [PackFileIdentity {
                path: Some("mods/a.jar".to_owned()),
                sha1: Some("a".repeat(40)),
                source: ContentSource::Modrinth,
                project_id: "x".to_owned(),
                version_id: Some("y".to_owned()),
                version_label: None,
                available: true,
            }]
        );
        let snapshot = build_snapshot(SnapshotInput {
            archive: &archive,
            version_key: "k",
            identities: &identities,
        });
        let known = content(&snapshot, "mods/a.jar");
        assert_eq!(known.project_id.as_deref(), Some("x"));
        assert_eq!(known.version_id.as_deref(), Some("y"));
        assert_eq!(content(&snapshot, "mods/b.jar").project_id, None);
        assert_eq!(content(&snapshot, "mods/c.jar").project_id, None);
    }
}
