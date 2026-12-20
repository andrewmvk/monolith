use super::model::ContentItem;
use super::run_times::RunTimes;
use async_trait::async_trait;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileScope {
    pub paths: BTreeSet<String>,
    pub roots: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    pub path: String,
    pub size: u64,
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRead {
    Text(String),
    Binary { sha512: String, size: u64 },
    TooLarge { size: u64 },
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWrite {
    pub path: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentOp {
    SetEnabled { path: String, enabled: bool },
    Remove { path: String },
    Reinstall { path: String, version_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BaseEffect {
    pub overwrites_pack_files: bool,
    pub removes_old_pack_files: bool,
}

#[async_trait]
pub trait Workspace: Send + Sync {
    async fn files(&self, scope: &FileScope) -> crate::Result<Vec<FileStat>>;

    async fn read(
        &self,
        file: &FileStat,
        limit: u64,
    ) -> crate::Result<FileRead>;

    async fn content(&self) -> crate::Result<Vec<ContentItem>>;

    /// When what is in the workspace ran, for the runs that ended at or after
    /// `since`. `None` when the workspace keeps no record of its runs.
    async fn run_times(&self, _since: i64) -> crate::Result<Option<RunTimes>> {
        Ok(None)
    }
}

#[async_trait]
pub trait EditableWorkspace: Workspace {
    async fn write(&self, writes: Vec<FileWrite>) -> crate::Result<()>;

    async fn remove(&self, paths: Vec<String>) -> crate::Result<()>;

    async fn apply_content(&self, ops: Vec<ContentOp>) -> crate::Result<()>;

    fn base_effect(&self) -> BaseEffect;
}
