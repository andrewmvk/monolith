use crate::State;
use crate::invite::config_bundle::hash_bytes;
use crate::modpack_history::model::{ContentItem, ContentSource};
use crate::modpack_history::snapshot::IGNORED_INSTANCE_FILES;
use crate::modpack_history::text::mergeable_text;
use crate::modpack_history::workspace::{
    BaseEffect, ContentOp, EditableWorkspace, FileRead, FileScope, FileStat,
    FileWrite, Workspace,
};
use crate::modpack_history::{MAX_TRACKED_FILES, MAX_WALK_DEPTH};
use crate::ssh::content::model::ContentKind;
use crate::ssh::content::pack::valid_entry_path;
use crate::state::instances::adapters::sqlite::{content_rows, instance_rows};
use crate::state::instances::{ContentEntry, InstanceFile};
use async_trait::async_trait;
use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const DISABLED_SUFFIX: &str = ".disabled";

pub(crate) struct InstanceWorkspace {
    root: PathBuf,
    content: Vec<ContentItem>,
    instance_id: Option<String>,
    pool: Option<sqlx::SqlitePool>,
    tracks_files: bool,
}

fn content_kind_of(path: &str) -> Option<ContentKind> {
    let folder = path.split_once('/')?.0;
    ContentKind::ALL.into_iter().find(|kind| {
        *kind != ContentKind::Plugin && kind.pack_folder() == folder
    })
}

pub(crate) fn content_items(
    files: &[InstanceFile],
    entries: &[ContentEntry],
) -> Vec<ContentItem> {
    let by_file: HashMap<&str, &ContentEntry> = entries
        .iter()
        .filter_map(|entry| Some((entry.file_id.as_deref()?, entry)))
        .collect();
    files
        .iter()
        .filter(|file| !file.missing)
        .filter_map(|file| {
            let path = file
                .relative_path
                .strip_suffix(DISABLED_SUFFIX)
                .unwrap_or(&file.relative_path);
            let kind = content_kind_of(path)?;
            let entry = by_file.get(file.id.as_str());
            let mut item = ContentItem::new(path, kind);
            item.enabled =
                file.enabled && entry.is_none_or(|entry| entry.enabled);
            item.sha1 = Some(file.sha1.clone()).filter(|hash| !hash.is_empty());
            item.size = file.size;
            if let Some(entry) = entry
                && let Some(project_id) = &entry.project_id
            {
                item.project_id = Some(project_id.clone());
                item.version_id.clone_from(&entry.version_id);
                item.source = Some(ContentSource::Modrinth);
            }
            Some(item)
        })
        .collect()
}

impl InstanceWorkspace {
    async fn note_written(&self, paths: &[String]) {
        if let (Some(instance_id), Some(pool)) = (&self.instance_id, &self.pool)
        {
            crate::api::pack_history::note_instance_written(
                instance_id,
                paths,
                pool,
            )
            .await;
        }
    }

    pub(crate) fn new(root: PathBuf, content: Vec<ContentItem>) -> Self {
        Self {
            root,
            content,
            instance_id: None,
            pool: None,
            tracks_files: true,
        }
    }

    pub(crate) async fn open(
        instance_id: &str,
        state: &State,
    ) -> crate::Result<Self> {
        let files = crate::state::instances::commands::sync_content_files(
            instance_id,
            state,
        )
        .await?;
        let instance =
            instance_rows::get_instance_by_id(instance_id, &state.pool)
                .await?
                .ok_or_else(|| crate::error::input_error("unknown instance"))?;
        let entries = match &instance.applied_content_set_id {
            Some(content_set_id) => {
                content_rows::get_content_entries(content_set_id, &state.pool)
                    .await?
            }
            None => Vec::new(),
        };
        let mut workspace = Self::new(
            state.directories.instances_dir().join(&instance.path),
            content_items(&files, &entries),
        );
        workspace.instance_id = Some(instance_id.to_owned());
        workspace.pool = Some(state.pool.clone());
        workspace.tracks_files =
            !crate::api::server_invite::is_invite_instance(instance_id, state)
                .await?;
        Ok(workspace)
    }

    fn instance_id(&self) -> crate::Result<&str> {
        self.instance_id.as_deref().ok_or_else(|| {
            crate::error::input_error("this workspace has no instance")
        })
    }
}

fn write_bytes(root: &Path, relative: &str, bytes: &[u8]) -> crate::Result<()> {
    if !valid_entry_path(relative) {
        return Err(crate::error::input_error(format!(
            "{relative} cannot be written"
        )));
    }
    let mut path = root.to_path_buf();
    let segments: Vec<&str> = relative.split('/').collect();
    for (position, segment) in segments.iter().enumerate() {
        path.push(segment);
        if let Ok(metadata) = std::fs::symlink_metadata(&path) {
            if metadata.file_type().is_symlink() {
                return Err(crate::error::input_error(format!(
                    "{relative} goes through a link"
                )));
            }
            if position + 1 == segments.len() && metadata.is_dir() {
                return Err(crate::error::input_error(format!(
                    "{relative} is a folder"
                )));
            }
        }
    }
    let parent = path.parent().ok_or_else(|| {
        crate::error::input_error(format!("{relative} has no folder"))
    })?;
    std::fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    std::io::Write::write_all(&mut temporary, bytes)?;
    temporary
        .persist(&path)
        .map_err(|error| crate::Error::from(error.error))?;
    Ok(())
}

fn remove_file_at(root: &Path, relative: &str) -> crate::Result<()> {
    let Some(path) = valid_entry_path(relative)
        .then(|| is_plain_chain(root, relative))
        .flatten()
    else {
        return Ok(());
    };
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn path_without_disabled(relative: &str) -> &str {
    relative.strip_suffix(DISABLED_SUFFIX).unwrap_or(relative)
}

async fn project_file_of(
    instance_id: &str,
    path: &str,
    state: &State,
) -> crate::Result<
    Option<crate::state::instances::commands::InstalledContentFile>,
> {
    Ok(crate::state::instances::commands::list_project_files(
        instance_id,
        state,
    )
    .await?
    .into_iter()
    .find(|file| path_without_disabled(&file.relative_path) == path))
}

fn is_plain_chain(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for segment in relative.split('/') {
        path.push(segment);
        if std::fs::symlink_metadata(&path)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
    }
    Some(path)
}

fn stat_of(path: String, metadata: &Metadata) -> FileStat {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_secs()).ok());
    FileStat {
        path,
        size: metadata.len(),
        modified,
    }
}

fn walk(root: &Path, folder: &str, depth: usize, found: &mut Vec<FileStat>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
        return;
    };
    for entry in entries.flatten() {
        if found.len() >= MAX_TRACKED_FILES {
            return;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let relative = format!("{folder}/{name}");
        if metadata.is_dir() {
            walk(root, &relative, depth + 1, found);
        } else if metadata.is_file() {
            found.push(stat_of(relative, &metadata));
        }
    }
}

fn list_files(root: &Path, scope: &FileScope) -> Vec<FileStat> {
    let mut found = Vec::new();
    for relative in &scope.roots {
        if valid_entry_path(relative)
            && is_plain_chain(root, relative).is_some_and(|path| path.is_dir())
        {
            walk(root, relative, 0, &mut found);
        }
    }
    for relative in &scope.paths {
        let Some(path) = valid_entry_path(relative)
            .then(|| is_plain_chain(root, relative))
            .flatten()
        else {
            continue;
        };
        if let Ok(metadata) = std::fs::symlink_metadata(path)
            && metadata.is_file()
        {
            found.push(stat_of(relative.clone(), &metadata));
        }
    }
    found.retain(|stat| !IGNORED_INSTANCE_FILES.contains(&stat.path.as_str()));
    found
}

fn read_file(
    root: &Path,
    relative: &str,
    limit: u64,
) -> crate::Result<FileRead> {
    let Some(path) = valid_entry_path(relative)
        .then(|| is_plain_chain(root, relative))
        .flatten()
    else {
        return Ok(FileRead::Missing);
    };
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return Ok(FileRead::Missing);
    };
    if !metadata.is_file() {
        return Ok(FileRead::Missing);
    }
    if metadata.len() > limit {
        return Ok(FileRead::TooLarge {
            size: metadata.len(),
        });
    }
    let bytes = std::fs::read(&path)?;
    Ok(match mergeable_text(&bytes) {
        Some(text) => FileRead::Text(text.to_owned()),
        None => FileRead::Binary {
            sha512: hash_bytes(&bytes),
            size: bytes.len() as u64,
        },
    })
}

#[async_trait]
impl Workspace for InstanceWorkspace {
    async fn files(&self, scope: &FileScope) -> crate::Result<Vec<FileStat>> {
        if !self.tracks_files {
            return Ok(Vec::new());
        }
        let root = self.root.clone();
        let scope = scope.clone();
        Ok(
            tokio::task::spawn_blocking(move || list_files(&root, &scope))
                .await?,
        )
    }

    async fn read(
        &self,
        file: &FileStat,
        limit: u64,
    ) -> crate::Result<FileRead> {
        let root = self.root.clone();
        let path = file.path.clone();
        tokio::task::spawn_blocking(move || read_file(&root, &path, limit))
            .await?
    }

    async fn content(&self) -> crate::Result<Vec<ContentItem>> {
        Ok(self.content.clone())
    }
}

#[async_trait]
impl EditableWorkspace for InstanceWorkspace {
    async fn write(&self, writes: Vec<FileWrite>) -> crate::Result<()> {
        let root = self.root.clone();
        let paths: Vec<String> =
            writes.iter().map(|write| write.path.clone()).collect();
        tokio::task::spawn_blocking(move || {
            for write in writes {
                write_bytes(&root, &write.path, &write.bytes)?;
            }
            Ok::<(), crate::Error>(())
        })
        .await??;
        self.note_written(&paths).await;
        Ok(())
    }

    async fn remove(&self, paths: Vec<String>) -> crate::Result<()> {
        let root = self.root.clone();
        let removed = paths.clone();
        tokio::task::spawn_blocking(move || {
            for path in paths {
                remove_file_at(&root, &path)?;
            }
            Ok::<(), crate::Error>(())
        })
        .await??;
        self.note_written(&removed).await;
        Ok(())
    }

    async fn apply_content(&self, ops: Vec<ContentOp>) -> crate::Result<()> {
        let instance_id = self.instance_id()?;
        let state = State::get().await?;
        for op in ops {
            match op {
                ContentOp::SetEnabled { path, enabled } => {
                    if let Some(file) =
                        project_file_of(instance_id, &path, &state).await?
                        && file.enabled != enabled
                    {
                        crate::state::instances::commands::toggle_disable_project(
                            instance_id,
                            &file.relative_path,
                            Some(enabled),
                            &state,
                        )
                        .await?;
                    }
                }
                ContentOp::Remove { path } => {
                    if let Some(file) =
                        project_file_of(instance_id, &path, &state).await?
                    {
                        crate::state::instances::commands::remove_project(
                            instance_id,
                            &file.relative_path,
                            &state,
                        )
                        .await?;
                    }
                }
                ContentOp::Reinstall { version_id, .. } => {
                    crate::state::instances::commands::add_project_from_version(
                        instance_id,
                        &version_id,
                        crate::util::fetch::DownloadReason::Update,
                        None,
                        crate::state::ContentSourceKind::Local,
                        &state,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    fn base_effect(&self) -> BaseEffect {
        BaseEffect {
            overwrites_pack_files: true,
            removes_old_pack_files: true,
        }
    }
}

#[cfg(test)]
mod tests;
