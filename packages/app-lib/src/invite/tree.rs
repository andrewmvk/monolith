//! What an instance made from an invite holds, as a list: the files of the
//! modpack at one version, with the owner's changes on top. An update works
//! out the next list from the lists it knows and brings only the files that
//! are new in it, so the modpack itself is not needed again.
use super::compose::active;
use super::delta::PackDelta;
use super::manifest::{InviteManifest, InviteModpack, MANIFEST_ENTRY};
use super::read::{InstalledPack, InviteFile, check_index, pack_files};
use crate::ErrorKind;
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::curseforge::modpack::REFERENCE_ENTRY;
use crate::ssh::content::model::Side;
use crate::ssh::content::pack::{INDEX_ENTRY, env_for_side};
use crate::ssh::content::pack_io::read_index;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

const RECORD_FILE: &str = "record.json";
/// Where archives carry files for players. A file in a later one wins.
const CARRIED_ROOTS: [&str; 2] = ["overrides/", "client-overrides/"];

fn invalid(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteInvalid(message.into()).into()
}

/// A file of a modpack, with what it takes to get it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModpackFile {
    #[serde(flatten)]
    pub file: InviteFile,
    /// Where it is downloaded from. A file without one is only in the
    /// archive of the modpack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
}

/// The files that one version of a modpack gives players.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModpackFiles {
    pub modpack: InviteModpack,
    pub files: Vec<ModpackFile>,
    /// What the archive says about its CurseForge files, which the change
    /// history of the instance names its content by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

impl ModpackFiles {
    pub async fn read(
        path: &Path,
        modpack: InviteModpack,
    ) -> crate::Result<Self> {
        let mut reader =
            MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf()))
                .await?;
        let index = read_index(&mut reader).await?;
        check_index(&index)?;
        let reference = match reader
            .entries()
            .iter()
            .position(|entry| entry.name == REFERENCE_ENTRY)
        {
            Some(position) => {
                Some(reader.read_entry_to_string(position).await?)
            }
            None => None,
        };
        let listed: HashMap<&str, &PackFile> = index
            .files
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect();
        let files = pack_files(path, &reader, &index)
            .await?
            .into_iter()
            .map(|(file, entry)| {
                let source =
                    listed.get(file.path.as_str()).filter(|_| entry.is_none());
                ModpackFile {
                    url: source
                        .and_then(|file| file.downloads.first().cloned()),
                    sha1: source.and_then(|file| {
                        file.hashes.get(&PackFileHash::Sha1).cloned()
                    }),
                    file,
                }
            })
            .collect();
        Ok(Self {
            modpack,
            files,
            reference,
        })
    }

    pub fn is_version(&self, modpack: &InviteModpack) -> bool {
        self.modpack.source == modpack.source
            && self.modpack.project_id == modpack.project_id
            && self.modpack.version_id == modpack.version_id
    }

    /// The files that are not content. A server that is no longer linked to
    /// its modpack lists all its content itself, and the rest stays.
    pub fn without_content(mut self) -> Self {
        self.files.retain(|file| file.file.kind.is_none());
        self
    }
}

/// What the instance holds with `changes` on top of the modpack: a file of the
/// modpack stays unless `removed` names it or the changes have a file for the
/// same path. The game and the loader are those of the changes.
pub fn next_pack(
    base: Option<&ModpackFiles>,
    removed: &[String],
    changes: InstalledPack,
) -> InstalledPack {
    let gone: HashSet<&str> = removed
        .iter()
        .chain(changes.files.iter().map(|file| &file.path))
        .map(|path| active(path))
        .collect();
    let mut files: BTreeMap<&str, &InviteFile> = base
        .iter()
        .flat_map(|base| &base.files)
        .map(|file| (file.file.path.as_str(), &file.file))
        .filter(|(path, _)| !gone.contains(active(path)))
        .collect();
    files.extend(changes.files.iter().map(|file| (file.path.as_str(), file)));
    let files = files.into_values().cloned().collect();
    InstalledPack { files, ..changes }
}

/// What is kept next to a staged pack until it is installed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedRecord {
    /// What the instance holds once the pack is installed.
    pub installed: InstalledPack,
    pub modpack: Option<ModpackFiles>,
    /// What to change in the instance, when the pack only brings a change.
    pub delta: Option<PackDelta>,
}

impl StagedRecord {
    fn path(staged: &Path) -> PathBuf {
        staged.with_file_name(RECORD_FILE)
    }

    pub async fn read(staged: &Path) -> crate::Result<Option<Self>> {
        match tokio::fs::read(Self::path(staged)).await {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub async fn write(&self, staged: &Path) -> crate::Result<()> {
        tokio::fs::write(Self::path(staged), serde_json::to_vec(self)?).await?;
        Ok(())
    }
}

/// A pack that lists all the content the instance ends up with, as its change
/// history needs, and carries nothing but the files of `delta` that cannot be
/// downloaded on their own.
pub struct ChangePack {
    pub name: String,
    pub dependencies: HashMap<PackDependency, String>,
    pub manifest: InviteManifest,
    pub base: Option<ModpackFiles>,
    /// The files the owner's changes link to, by path.
    pub linked: HashMap<String, PackFile>,
    pub next: InstalledPack,
    pub delta: PackDelta,
}

impl ChangePack {
    fn modpack_file(&self, file: &InviteFile) -> Option<&ModpackFile> {
        self.base.as_ref()?.files.iter().rev().find(|known| {
            known.file.path == file.path && known.file.sha512 == file.sha512
        })
    }

    fn listed(&self, file: &InviteFile) -> crate::Result<PackFile> {
        if let Some(linked) = self.linked.get(&file.path) {
            return Ok(linked.clone());
        }
        let known = self.modpack_file(file);
        let mut hashes =
            HashMap::from([(PackFileHash::Sha512, file.sha512.clone())]);
        if let Some(sha1) = known.and_then(|known| known.sha1.clone()) {
            hashes.insert(PackFileHash::Sha1, sha1);
        }
        Ok(PackFile {
            path: file.path.clone().try_into().map_err(|_| {
                invalid("a file has a path that is not allowed")
            })?,
            hashes,
            env: Some(env_for_side(if file.server_side {
                Side::Both
            } else {
                Side::Client
            })),
            downloads: known
                .and_then(|known| known.url.clone())
                .into_iter()
                .collect(),
            file_size: u32::try_from(file.size).unwrap_or(u32::MAX),
        })
    }

    /// The new files that an archive has to provide.
    fn carried(&self) -> Vec<&InviteFile> {
        self.next
            .files
            .iter()
            .filter(|file| {
                self.delta.put.contains(&file.path)
                    && !self.linked.contains_key(&file.path)
                    && self
                        .modpack_file(file)
                        .is_none_or(|known| known.url.is_none())
            })
            .collect()
    }

    /// Whether some of the new files are only in the archive of the modpack.
    pub fn needs_modpack(&self) -> bool {
        self.carried()
            .into_iter()
            .any(|file| self.modpack_file(file).is_some())
    }

    /// Writes the pack to `output`, taking the carried files from `archives`,
    /// the first that has a file being the one that provides it.
    pub fn write(
        &self,
        archives: &[PathBuf],
        output: &Path,
    ) -> crate::Result<()> {
        let file = std::fs::File::create(output)?;
        let mut writer = zip::ZipWriter::new(BufWriter::new(file));
        let options = zip::write::SimpleFileOptions::default();

        let mut missing: BTreeSet<&str> = self
            .carried()
            .into_iter()
            .map(|file| file.path.as_str())
            .collect();
        for path in archives {
            if missing.is_empty() {
                break;
            }
            let mut archive = zip::ZipArchive::new(BufReader::new(
                std::fs::File::open(path)?,
            ))
            .map_err(|_| invalid("an archive of the update is damaged"))?;
            let mut found: BTreeMap<&str, usize> = BTreeMap::new();
            for root in CARRIED_ROOTS {
                for path in &missing {
                    if let Some(position) =
                        archive.index_for_name(&format!("{root}{path}"))
                    {
                        found.insert(path, position);
                    }
                }
            }
            for (path, position) in found {
                writer.raw_copy_file(archive.by_index_raw(position)?)?;
                missing.remove(path);
            }
        }
        if let Some(path) = missing.first() {
            return Err(invalid(format!("the update does not have {path}")));
        }

        let files = self
            .next
            .files
            .iter()
            .filter(|file| {
                file.kind.is_some() || self.delta.put.contains(&file.path)
            })
            .map(|file| self.listed(file))
            .collect::<crate::Result<Vec<_>>>()?
            .into_iter()
            .filter(|file| {
                !file.downloads.is_empty()
                    || crate::state::content_store::is_managed_content_path(
                        file.path.as_str(),
                    )
            })
            .collect();
        let index = PackFormat {
            game: "minecraft".to_owned(),
            format_version: 1,
            version_id: format!("r{}", self.manifest.revision),
            name: self.name.clone(),
            summary: None,
            files,
            dependencies: self.dependencies.clone(),
        };
        let mut entries = vec![
            (INDEX_ENTRY, serde_json::to_vec(&index)?),
            (MANIFEST_ENTRY, self.manifest.to_bytes()?),
        ];
        if let Some(reference) =
            self.base.as_ref().and_then(|base| base.reference.as_ref())
        {
            entries.push((REFERENCE_ENTRY, reference.clone().into_bytes()));
        }
        for (name, bytes) in entries {
            writer.start_file(name, options)?;
            writer.write_all(&bytes)?;
        }
        writer.finish()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::pack_history::pack_snapshot;
    use crate::api::pack_history::test_support::file_link;
    use crate::invite::compose::compose;
    use crate::invite::manifest::MANIFEST_FORMAT;
    use crate::invite::read::read_invite;
    use crate::modpack_history::snapshot::{SnapshotTarget, read_pack_archive};
    use crate::modpack_history::testing::{
        listed_file, pack_index, write_pack,
    };

    fn modpack(version: &str) -> InviteModpack {
        InviteModpack {
            source: "modrinth".to_owned(),
            project_id: "PACK".to_owned(),
            version_id: version.to_owned(),
            name: "Pack".to_owned(),
        }
    }

    fn manifest(removed: &[&str]) -> InviteManifest {
        InviteManifest {
            format: MANIFEST_FORMAT,
            server_name: "Server".to_owned(),
            address: "play.example.com".to_owned(),
            game_version: Some("1.21.1".to_owned()),
            loader: None,
            loader_version: None,
            invite_id: "0123456789abcdef".to_owned(),
            revision: 2,
            icon_url: None,
            update_service: None,
            embedded: BTreeMap::new(),
            curseforge: Vec::new(),
            links: BTreeMap::new(),
            modpack: Some(modpack("v1")),
            removed: removed.iter().map(|path| (*path).to_owned()).collect(),
        }
    }

    fn mod_file(name: &str, hash: &str) -> serde_json::Value {
        let mut file = listed_file(
            &format!("mods/{name}.jar"),
            &hash.repeat(40),
            name,
            "v1",
        );
        file["hashes"]["sha512"] = hash.repeat(128).into();
        file
    }

    fn base_pack() -> tempfile::TempPath {
        write_pack(
            &pack_index(vec![mod_file("keep", "a"), mod_file("gone", "b")]),
            &[
                ("overrides/config/a.toml", b"a = 1\n".to_vec()),
                ("overrides/kubejs/client_scripts/x.js", b"//\n".to_vec()),
                ("client-overrides/config/a.toml", b"a = 2\n".to_vec()),
            ],
        )
    }

    fn invite(
        files: Vec<serde_json::Value>,
        manifest: &InviteManifest,
    ) -> tempfile::TempPath {
        write_pack(
            &pack_index(files),
            &[(MANIFEST_ENTRY, manifest.to_bytes().unwrap())],
        )
    }

    fn paths(delta: &BTreeSet<String>) -> Vec<&str> {
        delta.iter().map(String::as_str).collect()
    }

    #[tokio::test]
    async fn the_list_of_a_joined_pack_is_what_joining_it_installs() {
        let base = base_pack();
        let manifest = manifest(&["mods/gone.jar", "config/a.toml"]);
        let changes = invite(vec![mod_file("added", "c")], &manifest);
        let known = ModpackFiles::read(&base, modpack("v1")).await.unwrap();
        let read = read_invite(&changes).await.unwrap().unwrap();
        let next = next_pack(Some(&known), &manifest.removed, read.installed);

        let whole = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        compose(&base, &changes, &manifest.removed, &whole).unwrap();
        let installed = read_invite(&whole).await.unwrap().unwrap().installed;
        assert_eq!(PackDelta::between(&installed, &next), PackDelta::default());
        assert_eq!(next.files.len(), 3);

        let change = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        ChangePack {
            name: "Server".to_owned(),
            dependencies: HashMap::from([(
                PackDependency::Minecraft,
                "1.21.1".to_owned(),
            )]),
            manifest,
            base: Some(known),
            linked: HashMap::from([(
                "mods/added.jar".to_owned(),
                serde_json::from_value(mod_file("added", "c")).unwrap(),
            )]),
            next,
            delta: PackDelta::default(),
        }
        .write(&[], &change)
        .unwrap();
        let history = async |pack: &Path| {
            let archive = read_pack_archive(pack, SnapshotTarget::Instance)
                .await
                .unwrap();
            pack_snapshot(&file_link("Server"), &archive, Vec::new())
                .1
                .content
        };
        assert_eq!(history(&change).await, history(&whole).await);
    }

    async fn change(
        before: (&[&str], Vec<serde_json::Value>),
        after: (&[&str], Vec<serde_json::Value>),
    ) -> (PackDelta, bool, crate::Result<PackFormat>, Vec<String>) {
        let base = base_pack();
        let known = ModpackFiles::read(&base, modpack("v1")).await.unwrap();
        let old_manifest = manifest(before.0);
        let old = invite(before.1, &old_manifest);
        let old = read_invite(&old).await.unwrap().unwrap().installed;
        let old = next_pack(Some(&known), &old_manifest.removed, old);

        let new_manifest = manifest(after.0);
        let linked: HashMap<String, PackFile> = after
            .1
            .iter()
            .map(|file| serde_json::from_value(file.clone()).unwrap())
            .map(|file: PackFile| (file.path.to_string(), file))
            .collect();
        let new = invite(after.1, &new_manifest);
        let new = read_invite(&new).await.unwrap().unwrap().installed;
        let next = next_pack(Some(&known), &new_manifest.removed, new);
        let delta = PackDelta::between(&old, &next);
        let pack = ChangePack {
            name: "Server".to_owned(),
            dependencies: HashMap::new(),
            manifest: new_manifest,
            base: Some(known),
            linked,
            next,
            delta: delta.clone(),
        };
        let needs_modpack = pack.needs_modpack();
        let output = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let archives: Vec<PathBuf> = needs_modpack
            .then(|| base.to_path_buf())
            .into_iter()
            .collect();
        let written = pack.write(&archives, &output);
        let mut reader = zip::ZipArchive::new(BufReader::new(
            std::fs::File::open(&output).unwrap(),
        ))
        .unwrap();
        let carried = reader
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .filter(|name| name.contains("overrides/"))
            .collect();
        let index = written.map(|()| {
            serde_json::from_reader(reader.by_name(INDEX_ENTRY).unwrap())
                .unwrap()
        });
        (delta, needs_modpack, index, carried)
    }

    #[tokio::test]
    async fn adding_and_restoring_mods_needs_no_modpack() {
        let (delta, needs_modpack, index, carried) = change(
            (&["mods/gone.jar"], Vec::new()),
            (&[], vec![mod_file("added", "c")]),
        )
        .await;
        assert_eq!(paths(&delta.put), ["mods/added.jar", "mods/gone.jar"]);
        assert!(delta.remove.is_empty());
        assert!(!needs_modpack);
        assert!(carried.is_empty());
        let index = index.unwrap();
        assert_eq!(index.files.len(), 3);
        assert!(index.files.iter().all(|file| !file.downloads.is_empty()));
    }

    #[tokio::test]
    async fn a_restored_file_that_only_the_modpack_has_is_taken_from_it() {
        let script = "kubejs/client_scripts/x.js";
        let (delta, needs_modpack, _, carried) =
            change((&[script], Vec::new()), (&[], Vec::new())).await;
        assert_eq!(paths(&delta.put), [script]);
        assert!(needs_modpack);
        assert_eq!(carried, [format!("overrides/{script}")]);
    }

    #[tokio::test]
    async fn replacing_and_dropping_a_change_touches_only_that_file() {
        let (delta, ..) = change(
            (&[], vec![mod_file("keep", "d"), mod_file("mine", "e")]),
            (&[], Vec::new()),
        )
        .await;
        assert_eq!(paths(&delta.put), ["mods/keep.jar"]);
        assert_eq!(
            delta.remove.keys().collect::<Vec<_>>(),
            ["mods/keep.jar", "mods/mine.jar"]
        );
    }
}
