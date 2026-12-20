use super::model::{ContentItem, Record, RecordKind};
use super::text::mergeable_text;
use super::workspace::{
    BaseEffect, ContentOp, EditableWorkspace, FileRead, FileScope, FileStat,
    FileWrite, Workspace,
};
use crate::invite::config_bundle::hash_bytes;
use crate::ssh::content::model::ContentKind;
use async_trait::async_trait;
use parking_lot::Mutex;
use sqlx::SqlitePool;
use sqlx::sqlite::SqlitePoolOptions;
use std::collections::BTreeMap;

pub(crate) async fn pool_with_owners() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!().run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO ssh_servers (id, name, host, username, auth_method, created, modified)
        VALUES ('s1', 'One', 'host', 'user', 'password', 0, 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO instances (id, path, install_stage, launcher_feature_version, name, created, modified)
        VALUES ('i1', 'one', 'installed', '1', 'One', 0, 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

pub(crate) fn listed_file(
    path: &str,
    sha1: &str,
    project: &str,
    version: &str,
) -> serde_json::Value {
    serde_json::json!({
        "path": path,
        "hashes": {"sha1": sha1, "sha512": "b".repeat(128)},
        "downloads": [format!(
            "https://cdn.modrinth.com/data/{project}/versions/{version}/f.jar"
        )],
        "fileSize": 10,
    })
}

pub(crate) fn pack_index(files: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "game": "minecraft",
        "formatVersion": 1,
        "versionId": "1.2.0",
        "name": "Pack",
        "files": files,
        "dependencies": {"minecraft": "1.21.1", "fabric-loader": "0.16.0"},
    })
}

pub(crate) fn write_pack(
    index: &serde_json::Value,
    entries: &[(&str, Vec<u8>)],
) -> tempfile::TempPath {
    use std::io::Write;
    let output = tempfile::Builder::new()
        .suffix(".mrpack")
        .tempfile()
        .unwrap();
    let mut writer = zip::ZipWriter::new(output.reopen().unwrap());
    let options = zip::write::SimpleFileOptions::default();
    writer
        .start_file(crate::ssh::content::pack::INDEX_ENTRY, options)
        .unwrap();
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

struct FakeFile {
    bytes: Vec<u8>,
    modified: i64,
}

#[derive(Default)]
struct FakeState {
    files: BTreeMap<String, FakeFile>,
    content: Vec<ContentItem>,
}

pub struct FakeWorkspace {
    state: Mutex<FakeState>,
    effect: BaseEffect,
    reads: Mutex<Vec<String>>,
}

impl FakeWorkspace {
    pub fn new(effect: BaseEffect) -> Self {
        Self {
            state: Mutex::new(FakeState::default()),
            effect,
            reads: Mutex::default(),
        }
    }

    pub fn with_file(self, path: &str, bytes: &[u8]) -> Self {
        self.with_file_modified(path, bytes, 1)
    }

    pub fn with_file_modified(
        self,
        path: &str,
        bytes: &[u8],
        modified: i64,
    ) -> Self {
        self.state.lock().files.insert(
            path.to_owned(),
            FakeFile {
                bytes: bytes.to_vec(),
                modified,
            },
        );
        self
    }

    pub fn with_content(self, item: ContentItem) -> Self {
        self.state.lock().content.push(item);
        self
    }

    /// The paths of the files that were read, in the order they were.
    pub fn reads(&self) -> Vec<String> {
        self.reads.lock().clone()
    }

    pub fn file_bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.state
            .lock()
            .files
            .get(path)
            .map(|file| file.bytes.clone())
    }
}

#[async_trait]
impl Workspace for FakeWorkspace {
    async fn files(&self, scope: &FileScope) -> crate::Result<Vec<FileStat>> {
        let state = self.state.lock();
        Ok(state
            .files
            .iter()
            .filter(|(path, _)| {
                scope.paths.contains(path.as_str())
                    || scope
                        .roots
                        .iter()
                        .any(|root| path.starts_with(&format!("{root}/")))
            })
            .map(|(path, file)| FileStat {
                path: path.clone(),
                size: file.bytes.len() as u64,
                modified: Some(file.modified),
            })
            .collect())
    }

    async fn read(
        &self,
        stat: &FileStat,
        limit: u64,
    ) -> crate::Result<FileRead> {
        self.reads.lock().push(stat.path.clone());
        let state = self.state.lock();
        let Some(file) = state.files.get(&stat.path) else {
            return Ok(FileRead::Missing);
        };
        let size = file.bytes.len() as u64;
        if size > limit {
            return Ok(FileRead::TooLarge { size });
        }
        Ok(match mergeable_text(&file.bytes) {
            Some(text) => FileRead::Text(text.to_owned()),
            None => FileRead::Binary {
                sha512: hash_bytes(&file.bytes),
                size,
            },
        })
    }

    async fn content(&self) -> crate::Result<Vec<ContentItem>> {
        Ok(self.state.lock().content.clone())
    }
}

#[async_trait]
impl EditableWorkspace for FakeWorkspace {
    async fn write(&self, writes: Vec<FileWrite>) -> crate::Result<()> {
        let mut state = self.state.lock();
        for write in writes {
            state.files.insert(
                write.path,
                FakeFile {
                    bytes: write.bytes,
                    modified: 2,
                },
            );
        }
        Ok(())
    }

    async fn remove(&self, paths: Vec<String>) -> crate::Result<()> {
        let mut state = self.state.lock();
        for path in paths {
            state.files.remove(&path);
        }
        Ok(())
    }

    async fn apply_content(&self, ops: Vec<ContentOp>) -> crate::Result<()> {
        let mut state = self.state.lock();
        for op in ops {
            match op {
                ContentOp::SetEnabled { path, enabled } => {
                    for item in
                        state.content.iter_mut().filter(|i| i.path == path)
                    {
                        item.enabled = enabled;
                    }
                }
                ContentOp::Remove { path } => {
                    state.content.retain(|item| item.path != path);
                }
                ContentOp::Reinstall { path, version_id } => {
                    for item in
                        state.content.iter_mut().filter(|i| i.path == path)
                    {
                        item.version_id = Some(version_id.clone());
                    }
                }
            }
        }
        Ok(())
    }

    fn base_effect(&self) -> BaseEffect {
        self.effect
    }
}

pub(crate) fn zoom() -> ContentItem {
    let mut item = ContentItem::new("mods/zoom.jar", ContentKind::Mod);
    item.sha1 = Some("f".repeat(40));
    item
}

pub(crate) fn kinds(records: &[Record]) -> Vec<RecordKind> {
    let mut kinds: Vec<RecordKind> =
        records.iter().map(|record| record.kind).collect();
    kinds.sort();
    kinds
}
