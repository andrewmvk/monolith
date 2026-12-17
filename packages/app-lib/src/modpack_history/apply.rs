use super::model::{ContentId, ContentItem, Mine, Snapshot};
use super::plan::{FileResolution, MergePlan};
use super::workspace::{ContentOp, EditableWorkspace, FileWrite};
use crate::ssh::content::model::Side;
use async_trait::async_trait;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagChange {
    pub path: String,
    pub enabled: bool,
    pub side: Side,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerSteps {
    pub remove_content: Vec<String>,
    pub import_content: BTreeSet<String>,
    pub flags: Vec<FlagChange>,
    pub pack_content: BTreeSet<String>,
    pub import_files: BTreeSet<String>,
    pub write_files: BTreeMap<String, String>,
    pub remove_files: Vec<String>,
}

fn available<'a>(
    snapshot: &'a Snapshot,
    id: &ContentId,
) -> Option<&'a ContentItem> {
    snapshot.content.get(id).filter(|item| !item.unavailable)
}

fn same_flags(result: &ContentItem, other: &ContentItem) -> bool {
    result.enabled == other.enabled && result.side == other.side
}

fn takes_pack_version(result: &ContentItem, theirs: &ContentItem) -> bool {
    result.version_token() == theirs.version_token()
}

pub fn server_steps(
    plan: &MergePlan,
    theirs: &Snapshot,
    mine: &Mine,
) -> ServerSteps {
    let mut steps = ServerSteps::default();
    for (id, result) in &plan.content {
        let pack_item = available(theirs, id);
        let own_item = mine.content.get(id);
        let Some(result) = result else {
            if let Some(own) = own_item {
                steps.remove_content.push(own.path.clone());
            }
            continue;
        };
        let takes_pack =
            pack_item.filter(|pack| takes_pack_version(result, pack));
        if let Some(pack) = takes_pack {
            steps.pack_content.insert(pack.path.clone());
        }
        let own_has_it = own_item
            .is_some_and(|own| own.version_token() == result.version_token());
        match (takes_pack, own_item) {
            (Some(pack), _) if !own_has_it => {
                if let Some(own) = own_item
                    && own.path != pack.path
                {
                    steps.remove_content.push(own.path.clone());
                }
                steps.import_content.insert(pack.path.clone());
                if !same_flags(result, pack) {
                    steps.flags.push(FlagChange {
                        path: pack.path.clone(),
                        enabled: result.enabled,
                        side: result.side,
                    });
                }
            }
            (_, Some(own)) => {
                if !same_flags(result, own) {
                    steps.flags.push(FlagChange {
                        path: own.path.clone(),
                        enabled: result.enabled,
                        side: result.side,
                    });
                }
            }
            (_, None) => {}
        }
    }
    for (path, resolution) in &plan.files {
        match resolution {
            FileResolution::Keep => {}
            FileResolution::Pack => {
                steps.import_files.insert(path.clone());
            }
            FileResolution::Remove => {
                if mine.files.contains_key(path) {
                    steps.remove_files.push(path.clone());
                }
            }
            FileResolution::Write { text } => {
                steps.write_files.insert(path.clone(), text.clone());
            }
        }
    }
    steps
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreFile {
    pub path: String,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceSteps {
    pub restore_files: Vec<RestoreFile>,
    pub delete_files: Vec<String>,
    pub write_files: BTreeMap<String, String>,
    pub content: Vec<ContentOp>,
}

struct InstanceContext<'a> {
    base: &'a Snapshot,
    theirs: &'a Snapshot,
    mine: &'a Mine,
}

impl InstanceContext<'_> {
    fn content_steps(
        &self,
        id: &ContentId,
        result: Option<&ContentItem>,
        steps: &mut InstanceSteps,
    ) {
        let pack_item = available(self.theirs, id);
        let own_item = self.mine.content.get(id);
        let remove = |path: &str, steps: &mut InstanceSteps| {
            steps.content.push(ContentOp::Remove {
                path: path.to_owned(),
            });
        };
        let Some(result) = result else {
            if let Some(pack) = pack_item {
                remove(&pack.path, steps);
            }
            if let Some(own) = own_item
                && pack_item.is_none_or(|pack| pack.path != own.path)
            {
                remove(&own.path, steps);
            }
            return;
        };
        let Some(pack) = pack_item else {
            return;
        };
        if let Some(own) = own_item
            && own.path != pack.path
        {
            remove(&own.path, steps);
        }
        if result.enabled != pack.enabled {
            steps.content.push(ContentOp::SetEnabled {
                path: pack.path.clone(),
                enabled: result.enabled,
            });
        }
    }

    fn file_steps(
        &self,
        path: &str,
        resolution: &FileResolution,
        steps: &mut InstanceSteps,
    ) {
        let touched_by_install = self.base.files.contains_key(path)
            || self.theirs.files.contains_key(path);
        match resolution {
            FileResolution::Keep => match self.mine.files.get(path) {
                Some(own) if touched_by_install => {
                    steps.restore_files.push(RestoreFile {
                        path: path.to_owned(),
                        text: own.text.clone(),
                    });
                }
                Some(_) => {}
                None if self.theirs.files.contains_key(path) => {
                    steps.delete_files.push(path.to_owned());
                }
                None => {}
            },
            FileResolution::Pack => {}
            FileResolution::Remove => steps.delete_files.push(path.to_owned()),
            FileResolution::Write { text } => {
                steps.write_files.insert(path.to_owned(), text.clone());
            }
        }
    }
}

pub fn instance_steps(
    plan: &MergePlan,
    base: &Snapshot,
    theirs: &Snapshot,
    mine: &Mine,
) -> InstanceSteps {
    let context = InstanceContext { base, theirs, mine };
    let mut steps = InstanceSteps::default();
    for (id, result) in &plan.content {
        context.content_steps(id, result.as_ref(), &mut steps);
    }
    for (path, resolution) in &plan.files {
        context.file_steps(path, resolution, &mut steps);
    }
    steps
}

#[async_trait]
pub trait BackupSource: Send + Sync {
    async fn read(&self, path: &str) -> crate::Result<Option<Vec<u8>>>;
}

/// Puts back the files of `steps` and returns the ones that could not be
/// restored because neither the backup nor the step has a copy of them.
pub async fn restore_instance_customizations(
    workspace: &dyn EditableWorkspace,
    steps: &InstanceSteps,
    backup: &dyn BackupSource,
) -> crate::Result<Vec<String>> {
    let effect = workspace.base_effect();
    let mut writes = Vec::new();
    let mut missing = Vec::new();
    let restores = steps.restore_files.iter().filter(|_| {
        effect.overwrites_pack_files || effect.removes_old_pack_files
    });
    for file in restores {
        let bytes = match backup.read(&file.path).await? {
            Some(bytes) => bytes,
            None => match &file.text {
                Some(text) => text.clone().into_bytes(),
                None => {
                    tracing::warn!(
                        "the backup has no copy of {}, so the pack's file stays",
                        file.path
                    );
                    missing.push(file.path.clone());
                    continue;
                }
            },
        };
        writes.push(FileWrite {
            path: file.path.clone(),
            bytes,
        });
    }
    writes.extend(steps.write_files.iter().map(|(path, text)| FileWrite {
        path: path.clone(),
        bytes: text.clone().into_bytes(),
    }));
    if !writes.is_empty() {
        workspace.write(writes).await?;
    }
    if effect.overwrites_pack_files && !steps.delete_files.is_empty() {
        workspace.remove(steps.delete_files.clone()).await?;
    }
    if !steps.content.is_empty() {
        workspace.apply_content(steps.content.clone()).await?;
    }
    Ok(missing)
}

#[cfg(test)]
impl ServerSteps {
    pub fn changes_nothing(&self) -> bool {
        self.remove_content.is_empty()
            && self.import_content.is_empty()
            && self.flags.is_empty()
            && self.import_files.is_empty()
            && self.write_files.is_empty()
            && self.remove_files.is_empty()
    }
}

#[cfg(test)]
mod tests;
