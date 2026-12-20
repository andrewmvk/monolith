//! CurseForge modpacks. The pack is turned into a Modrinth pack (`.mrpack`)
//! so that installing it goes through the code that already installs those,
//! for servers and for instances alike.
//!
//! Every file the pack lists is downloaded from CurseForge here and checked
//! against the hashes the API gives, then kept in the content store. The
//! pack that is written lists those files by the hashes of the store, so
//! the install that follows finds them there. Files whose author only
//! allows downloads from the CurseForge site are not part of that pack: they
//! are reported, with the page to download them from.
use super::ProjectKind;
use super::client::{self, CurseForgeClient};
use super::convert::{environment_hint, project_kind};
use super::download::{self, file_page_url};
use super::manifest::{self, MANIFEST_NAME, PackManifest, invalid};
use super::model::{File, HASH_SHA1, Mod};
use crate::ErrorKind;
use crate::api::pack::install_from::{
    EnvType, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::modpack_history::model::ContentSource;
use crate::modpack_history::snapshot::PackFileIdentity;
use crate::ssh::content::pack::pack_dependency_for;
use crate::state::{SideType, State};
use crate::util::fetch::FetchProgressFn;
use futures::StreamExt;
use path_util::SafeRelativeUtf8UnixPathBuf;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio_util::sync::CancellationToken;

const MODRINTH_INDEX: &str = "modrinth.index.json";
const OVERRIDES: &str = "overrides";
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
const LOOKUP_CHUNK: usize = 100;
const DOWNLOAD_CONCURRENCY: usize = 10;

/// A file that has to be downloaded from CurseForge by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManualDownload {
    pub name: String,
    pub url: String,
}

pub(crate) const REFERENCE_ENTRY: &str = "monolith-curseforge.json";
const MAX_FINGERPRINT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct PackReference {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub file_id: Option<String>,
    #[serde(default)]
    pub files: Vec<PackFileIdentity>,
}

async fn resolve_pack_ids(
    client: &CurseForgeClient,
    source: &Path,
) -> Option<(String, String)> {
    let size = tokio::fs::metadata(source).await.ok()?.len();
    if size > MAX_FINGERPRINT_BYTES {
        return None;
    }
    let source = source.to_path_buf();
    let fingerprint = tokio::task::spawn_blocking(move || {
        super::fingerprint::fingerprint_file(&source)
    })
    .await
    .ok()?
    .ok()?;
    let matches = client.fingerprint_matches(&[fingerprint]).await.ok()?;
    let file = matches.exact_matches.into_iter().next()?.file;
    let project = client.get_mod(file.mod_id).await.ok()?;
    (project_kind(&project) == Some(ProjectKind::Modpack))
        .then(|| (super::prefixed_id(file.mod_id), super::prefixed_id(file.id)))
}

pub(crate) struct PreparedPack {
    /// The pack in the form the existing installers read.
    pub mrpack: tempfile::TempPath,
    pub manifest: PackManifest,
    pub manual: Vec<ManualDownload>,
    pub identities: Vec<PackFileIdentity>,
    pub pack_ids: Option<(String, String)>,
}

/// How far the pack's files are.
#[derive(Debug, Clone)]
pub(crate) struct PrepareProgress {
    pub files_done: u64,
    pub files_total: u64,
    pub current: Option<String>,
}

fn open_archive(
    path: &Path,
) -> crate::Result<zip::ZipArchive<BufReader<std::fs::File>>> {
    let file = std::fs::File::open(path)?;
    zip::ZipArchive::new(BufReader::new(file))
        .map_err(|_| invalid("the file is not a zip archive"))
}

fn read_entry<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
    limit: u64,
) -> crate::Result<Option<Vec<u8>>> {
    let Ok(entry) = archive.by_name(name) else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    entry.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("a file inside it is too large"));
    }
    Ok(Some(bytes))
}

/// Whether the archive at `path` is a CurseForge modpack: it has a
/// `manifest.json` and is not already a Modrinth pack.
pub(crate) async fn is_curseforge_pack(path: &Path) -> bool {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let Ok(mut archive) = open_archive(&path) else {
            return false;
        };
        archive.by_name(MANIFEST_NAME).is_ok()
            && archive.by_name(MODRINTH_INDEX).is_err()
    })
    .await
    .unwrap_or(false)
}

async fn read_manifest(path: &Path) -> crate::Result<PackManifest> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut archive = open_archive(&path)?;
        let bytes =
            read_entry(&mut archive, MANIFEST_NAME, MAX_MANIFEST_BYTES)?
                .ok_or_else(|| invalid("it has no manifest.json"))?;
        manifest::parse(&bytes)
    })
    .await?
}

/// The folder of a pack content of `kind` goes in.
fn folder_of(kind: ProjectKind) -> &'static str {
    match kind {
        ProjectKind::Mod | ProjectKind::Modpack => "mods",
        ProjectKind::ResourcePack => "resourcepacks",
        ProjectKind::Shader => "shaderpacks",
        ProjectKind::DataPack => "datapacks",
        ProjectKind::Plugin => "plugins",
    }
}

fn env_of(file: &File) -> Option<HashMap<EnvType, SideType>> {
    use crate::state::VersionEnvironment::{ClientOnly, ServerOnly};
    match environment_hint(file) {
        Some(ClientOnly) => Some(HashMap::from([
            (EnvType::Client, SideType::Required),
            (EnvType::Server, SideType::Unsupported),
        ])),
        Some(ServerOnly) => Some(HashMap::from([
            (EnvType::Client, SideType::Unsupported),
            (EnvType::Server, SideType::Required),
        ])),
        _ => None,
    }
}

async fn look_up(
    client: &CurseForgeClient,
    manifest: &PackManifest,
) -> crate::Result<(HashMap<u32, File>, HashMap<u32, Mod>)> {
    let mut files = HashMap::new();
    let file_ids: Vec<u32> =
        manifest.files.iter().map(|file| file.file_id).collect();
    for chunk in file_ids.chunks(LOOKUP_CHUNK) {
        for file in client.get_files_by_ids(chunk).await? {
            files.insert(file.id, file);
        }
    }
    let mut mod_ids: Vec<u32> =
        manifest.files.iter().map(|file| file.project_id).collect();
    mod_ids.sort_unstable();
    mod_ids.dedup();
    let mut projects = HashMap::new();
    for chunk in mod_ids.chunks(LOOKUP_CHUNK) {
        for project in client.get_mods(chunk).await? {
            projects.insert(project.id, project);
        }
    }
    Ok((files, projects))
}

enum Outcome {
    Listed {
        file: Box<PackFile>,
        identity: PackFileIdentity,
    },
    Manual {
        item: ManualDownload,
        identity: PackFileIdentity,
    },
}

fn identity_of(
    project_id: u32,
    file_id: u32,
    path: Option<String>,
    sha1: Option<String>,
    available: bool,
) -> PackFileIdentity {
    PackFileIdentity {
        path,
        sha1,
        source: ContentSource::Curseforge,
        project_id: super::prefixed_id(project_id),
        version_id: Some(super::prefixed_id(file_id)),
        version_label: None,
        available,
    }
}

fn missing(project_id: u32, file_id: u32) -> Outcome {
    Outcome::Manual {
        item: ManualDownload {
            name: format!("project {project_id}, file {file_id}"),
            url: format!("https://www.curseforge.com/projects/{project_id}"),
        },
        identity: identity_of(project_id, file_id, None, None, false),
    }
}

async fn fetch_one(
    state: &State,
    client: &CurseForgeClient,
    file: Option<&File>,
    project: Option<&Mod>,
    ids: (u32, u32),
) -> crate::Result<Outcome> {
    let (Some(file), Some(project)) = (file, project) else {
        return Ok(missing(ids.0, ids.1));
    };
    let kind = project_kind(project).unwrap_or(ProjectKind::Mod);
    let manual = || {
        let path = (kind != ProjectKind::Modpack
            && path_util::is_safe_file_name(&file.file_name))
        .then(|| format!("{}/{}", folder_of(kind), file.file_name));
        Outcome::Manual {
            item: ManualDownload {
                name: project.name.clone(),
                url: file_page_url(project, file.id),
            },
            identity: identity_of(project.id, file.id, path, None, false),
        }
    };
    if kind == ProjectKind::Modpack
        || !path_util::is_safe_file_name(&file.file_name)
    {
        return Ok(manual());
    }
    let known = known_blob(state, file).await;
    let blob = match known {
        Some(blob) => blob,
        None => {
            let downloaded =
                match download::download(client, file, project, None).await {
                    Ok(downloaded) => downloaded,
                    Err(error) => {
                        return match error.downcast_ref::<ErrorKind>() {
                            Some(ErrorKind::CurseForgeManualDownload {
                                ..
                            }) => Ok(manual()),
                            _ => Err(error),
                        };
                    }
                };
            let stored = state
                .content_store
                .import_file(&downloaded.path, state)
                .await?;
            let blob = FileBlob {
                sha1: downloaded.sha1,
                sha512: stored.metadata.sha512,
                size: downloaded.size,
                url: downloaded.url,
            };
            remember_blob(state, file.id, &blob).await;
            blob
        }
    };
    let path = SafeRelativeUtf8UnixPathBuf::try_from(format!(
        "{}/{}",
        folder_of(kind),
        file.file_name
    ))
    .map_err(|_| invalid("a file has a name that cannot be used"))?;
    let identity = identity_of(
        project.id,
        file.id,
        Some(path.to_string()),
        Some(blob.sha1.clone()),
        true,
    );
    Ok(Outcome::Listed {
        file: Box::new(PackFile {
            path,
            hashes: HashMap::from([
                (PackFileHash::Sha1, blob.sha1),
                (PackFileHash::Sha512, blob.sha512),
            ]),
            env: env_of(file),
            downloads: vec![blob.url],
            file_size: u32::try_from(blob.size).unwrap_or(u32::MAX),
        }),
        identity,
    })
}

/// A CurseForge file that is in the content store, by what it was downloaded
/// as.
struct FileBlob {
    sha1: String,
    sha512: String,
    size: u64,
    url: String,
}

/// The stored copy of `file` when it was downloaded before, is still in the
/// content store and is the file CurseForge lists now.
async fn known_blob(state: &State, file: &File) -> Option<FileBlob> {
    let expected = file.hash(HASH_SHA1)?;
    let row: (String, String, i64, String) = sqlx::query_as(
        "SELECT sha1, sha512, size, url FROM curseforge_file_blobs WHERE file_id = ?",
    )
    .bind(i64::from(file.id))
    .fetch_optional(&state.pool)
    .await
    .ok()??;
    let (sha1, sha512, size, url) = row;
    let size = u64::try_from(size).ok()?;
    if !sha1.eq_ignore_ascii_case(expected) {
        return None;
    }
    state
        .content_store
        .lookup(Some(&sha512), Some(size))
        .await
        .ok()??;
    Some(FileBlob {
        sha1,
        sha512,
        size,
        url,
    })
}

async fn remember_blob(state: &State, file_id: u32, blob: &FileBlob) {
    let result = sqlx::query(
        "
		INSERT INTO curseforge_file_blobs (file_id, sha1, sha512, size, url)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(file_id) DO UPDATE SET
			sha1 = excluded.sha1,
			sha512 = excluded.sha512,
			size = excluded.size,
			url = excluded.url
		",
    )
    .bind(i64::from(file_id))
    .bind(&blob.sha1)
    .bind(&blob.sha512)
    .bind(i64::try_from(blob.size).unwrap_or(i64::MAX))
    .bind(&blob.url)
    .execute(&state.pool)
    .await;
    if let Err(error) = result {
        tracing::warn!("could not remember a downloaded file: {error}");
    }
}

fn index_of(manifest: &PackManifest, files: Vec<PackFile>) -> PackFormat {
    let mut dependencies = HashMap::from([(
        PackDependency::Minecraft,
        manifest.game_version.clone(),
    )]);
    if let Some(loader) = &manifest.loader
        && let Some(dependency) = pack_dependency_for(&loader.name)
    {
        dependencies.insert(dependency, loader.version.clone());
    }
    PackFormat {
        game: "minecraft".to_owned(),
        format_version: 1,
        version_id: if manifest.version.is_empty() {
            "1.0.0".to_owned()
        } else {
            manifest.version.clone()
        },
        name: if manifest.name.is_empty() {
            "CurseForge modpack".to_owned()
        } else {
            manifest.name.clone()
        },
        summary: None,
        files,
        dependencies,
    }
}

/// Writes the Modrinth pack: the index, and the contents of the overrides
/// folder of the CurseForge pack under `overrides`.
fn write_pack(
    source: &Path,
    manifest: &PackManifest,
    index: &PackFormat,
    reference: &PackReference,
) -> crate::Result<tempfile::TempPath> {
    let mut archive = open_archive(source)?;
    let output = tempfile::Builder::new().suffix(".mrpack").tempfile()?;
    let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(
        output.reopen().map_err(crate::Error::from)?,
    ));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file(MODRINTH_INDEX, options)?;
    writer.write_all(&serde_json::to_vec(index)?)?;
    writer.start_file(REFERENCE_ENTRY, options)?;
    writer.write_all(&serde_json::to_vec(reference)?)?;

    let prefix = format!("{}/", manifest.overrides.trim_end_matches('/'));
    for position in 0..archive.len() {
        let entry = archive.by_index_raw(position)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        writer.raw_copy_file_rename(entry, format!("{OVERRIDES}/{rest}"))?;
    }
    writer.finish()?;
    Ok(output.into_temp_path())
}

/// Downloads the files of the pack at `source` and writes the Modrinth
/// pack that lists them. `progress` is told how many of the files of the pack
/// are done out of how many there are. When this runs inside an install job,
/// cancelling the job stops it.
pub(crate) async fn prepare(
    state: &Arc<State>,
    source: &Path,
    known_pack: Option<(String, String)>,
    on_progress: Arc<dyn Fn(PrepareProgress) + Send + Sync>,
    cancel: &CancellationToken,
    mut progress: Option<&mut FetchProgressFn<'_>>,
) -> crate::Result<PreparedPack> {
    let client = client::shared()?;
    let pack_ids = match known_pack {
        Some(ids) => Some(ids),
        None => resolve_pack_ids(&client, source).await,
    };
    let manifest = read_manifest(source).await?;
    let (files, projects) = look_up(&client, &manifest).await?;
    let total = manifest.files.len() as u64;
    on_progress(PrepareProgress {
        files_done: 0,
        files_total: total,
        current: None,
    });

    let listed: Vec<_> = manifest
        .files
        .iter()
        .enumerate()
        .map(|(position, listed)| {
            (
                position,
                (listed.project_id, listed.file_id),
                files.get(&listed.file_id).cloned(),
                projects.get(&listed.project_id).cloned(),
            )
        })
        .collect();
    let (state, client) = (&**state, &*client);
    let finished = AtomicU64::new(0);
    let (on_progress, finished_count) = (&on_progress, &finished);
    let mut downloads = futures::stream::iter(listed)
        .map(|(position, ids, file, project)| async move {
            if cancel.is_cancelled() {
                return (position, Err(ErrorKind::SshCancelled.into()), None);
            }
            on_progress(PrepareProgress {
                files_done: finished_count.load(Ordering::Relaxed),
                files_total: total,
                current: project.as_ref().map(|project| project.name.clone()),
            });
            let outcome =
                fetch_one(state, client, file.as_ref(), project.as_ref(), ids)
                    .await;
            (position, outcome, project.map(|project| project.name))
        })
        .buffer_unordered(DOWNLOAD_CONCURRENCY);
    let mut outcomes = Vec::new();
    while let Some((position, outcome, name)) = downloads.next().await {
        outcomes.push((position, outcome?));
        let done = outcomes.len() as u64;
        finished.store(done, Ordering::Relaxed);
        on_progress(PrepareProgress {
            files_done: done,
            files_total: total,
            current: name,
        });
        if let Some(progress) = progress.as_mut() {
            progress(done, total).await?;
        }
    }
    drop(downloads);
    outcomes.sort_by_key(|(position, _)| *position);

    let mut listed = Vec::new();
    let mut manual = Vec::new();
    let mut identities = Vec::new();
    for (_, outcome) in outcomes {
        match outcome {
            Outcome::Listed { file, identity } => {
                listed.push(*file);
                identities.push(identity);
            }
            Outcome::Manual { item, identity } => {
                manual.push(item);
                identities.push(identity);
            }
        }
    }
    let index = index_of(&manifest, listed);
    let source = source.to_path_buf();
    let manifest_for_pack = manifest.clone();
    let reference = PackReference {
        project_id: pack_ids.as_ref().map(|(project, _)| project.clone()),
        file_id: pack_ids.as_ref().map(|(_, file)| file.clone()),
        files: identities.clone(),
    };
    let mrpack = tokio::task::spawn_blocking(move || {
        write_pack(&source, &manifest_for_pack, &index, &reference)
    })
    .await??;
    Ok(PreparedPack {
        mrpack,
        manifest,
        manual,
        identities,
        pack_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_zip(entries: &[(&str, &[u8])]) -> tempfile::TempPath {
        let output =
            tempfile::Builder::new().suffix(".zip").tempfile().unwrap();
        let mut writer = zip::ZipWriter::new(output.reopen().unwrap());
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        output.into_temp_path()
    }

    const MANIFEST: &[u8] = br#"{
        "minecraft": {"version": "1.20.1", "modLoaders": [{"id": "fabric-0.15.7", "primary": true}]},
        "manifestType": "minecraftModpack", "name": "Pack", "version": "2.0",
        "files": [{"projectID": 1, "fileID": 2, "required": true}],
        "overrides": "overrides"
    }"#;

    #[tokio::test]
    async fn a_pack_with_a_manifest_is_a_curseforge_pack() {
        let curseforge = write_zip(&[
            ("manifest.json", MANIFEST),
            ("overrides/config/a.toml", b"a = 1"),
        ]);
        let modrinth = write_zip(&[
            ("manifest.json", MANIFEST),
            ("modrinth.index.json", b"{}"),
        ]);
        let neither = write_zip(&[("readme.txt", b"hi")]);
        assert!(is_curseforge_pack(&curseforge).await);
        assert!(!is_curseforge_pack(&modrinth).await);
        assert!(!is_curseforge_pack(&neither).await);
        assert!(!is_curseforge_pack(Path::new("missing.zip")).await);
    }

    #[test]
    fn the_written_pack_lists_the_files_and_carries_the_overrides() {
        let source = write_zip(&[
            ("manifest.json", MANIFEST),
            ("overrides/config/a.toml", b"a = 1"),
            ("overrides/mods/local.jar", b"jar"),
            ("elsewhere/ignored.txt", b"x"),
        ]);
        let manifest = manifest::parse(MANIFEST).unwrap();
        let path =
            SafeRelativeUtf8UnixPathBuf::try_from("mods/some.jar".to_owned())
                .unwrap();
        let index = index_of(
            &manifest,
            vec![PackFile {
                path,
                hashes: HashMap::from([(PackFileHash::Sha1, "a".repeat(40))]),
                env: None,
                downloads: vec![
                    "https://edge.forgecdn.net/files/1/some.jar".to_owned(),
                ],
                file_size: 3,
            }],
        );
        let reference = PackReference {
            project_id: Some("cf:7".to_owned()),
            file_id: Some("cf:8".to_owned()),
            files: Vec::new(),
        };
        let pack = write_pack(&source, &manifest, &index, &reference).unwrap();

        let mut archive = open_archive(&pack).unwrap();
        let written: PackFormat = serde_json::from_slice(
            &read_entry(&mut archive, MODRINTH_INDEX, 1 << 20)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(written.name, "Pack");
        assert_eq!(written.version_id, "2.0");
        assert_eq!(written.files.len(), 1);
        assert_eq!(
            written.dependencies.get(&PackDependency::Minecraft),
            Some(&"1.20.1".to_owned())
        );
        assert_eq!(
            written.dependencies.get(&PackDependency::FabricLoader),
            Some(&"0.15.7".to_owned())
        );
        let mut names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "modrinth.index.json",
                "monolith-curseforge.json",
                "overrides/config/a.toml",
                "overrides/mods/local.jar"
            ]
        );
        assert_eq!(
            read_entry(&mut archive, "overrides/config/a.toml", 100)
                .unwrap()
                .unwrap(),
            b"a = 1"
        );
    }

    #[test]
    fn files_go_to_the_folder_of_their_kind() {
        assert_eq!(folder_of(ProjectKind::Mod), "mods");
        assert_eq!(folder_of(ProjectKind::ResourcePack), "resourcepacks");
        assert_eq!(folder_of(ProjectKind::Shader), "shaderpacks");
        assert_eq!(folder_of(ProjectKind::DataPack), "datapacks");
    }

    #[test]
    fn a_missing_file_is_reported_with_where_to_look() {
        let Outcome::Manual { item, identity } = missing(10, 20) else {
            panic!("a missing file is reported");
        };
        assert!(item.name.contains("10"));
        assert_eq!(item.url, "https://www.curseforge.com/projects/10");
        assert_eq!(identity.project_id, "cf:10");
        assert_eq!(identity.version_id.as_deref(), Some("cf:20"));
        assert!(!identity.available);
    }
}
