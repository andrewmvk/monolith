use super::apply::{FlagChange, InstanceSteps, RestoreFile, ServerSteps};
use super::journal::line_regions;
use super::model::{
    ContentItem, ContentSource, Mine, Record, RecordKind, Snapshot,
};
use super::text::ConfigFormat;
use super::text::diff::{Region, diff};
use super::text::keys::{self, touches};
use super::text::lines::TextLines;
use super::workspace::ContentOp;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoAction {
    ContentRemoved,
    ContentRestored,
    ContentEnabled,
    ContentDisabled,
    ContentSideRestored,
    FileRemoved,
    FileRestored,
    ConfigKeyRestored,
    ConfigKeyRemoved,
    ConfigKeyAdded,
    ConfigLinesRestored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoFailure {
    RecordNotFound,
    BaselineMissing,
    PackUnavailable,
    NothingToUndo,
    ContentNotReinstallable,
    KeySharesLinesWithOthers,
    FileTextUnavailable,
    FileNotInPack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoSteps {
    pub action: UndoAction,
    pub remove_content: Vec<String>,
    pub restore_content: Vec<ContentItem>,
    pub flags: Vec<FlagChange>,
    pub write_files: BTreeMap<String, String>,
    pub pack_files: Vec<String>,
    pub remove_files: Vec<String>,
}

impl UndoSteps {
    fn new(action: UndoAction) -> Self {
        Self {
            action,
            remove_content: Vec::new(),
            restore_content: Vec::new(),
            flags: Vec::new(),
            write_files: BTreeMap::new(),
            pack_files: Vec::new(),
            remove_files: Vec::new(),
        }
    }

    pub fn server_needs_pack(&self) -> bool {
        !self.restore_content.is_empty() || !self.pack_files.is_empty()
    }

    pub fn instance_needs_pack(&self) -> bool {
        !self.pack_files.is_empty()
    }

    pub fn server_steps(&self) -> ServerSteps {
        let restored: BTreeSet<String> = self
            .restore_content
            .iter()
            .map(|item| item.path.clone())
            .collect();
        ServerSteps {
            remove_content: self.remove_content.clone(),
            import_content: restored.clone(),
            flags: self.flags.clone(),
            pack_content: restored,
            import_files: self.pack_files.iter().cloned().collect(),
            write_files: self.write_files.clone(),
            remove_files: self.remove_files.clone(),
        }
    }

    pub fn instance_steps(&self) -> Result<InstanceSteps, UndoFailure> {
        let mut steps = InstanceSteps {
            restore_files: self
                .pack_files
                .iter()
                .map(|path| RestoreFile {
                    path: path.clone(),
                    text: None,
                })
                .collect(),
            delete_files: self.remove_files.clone(),
            write_files: self.write_files.clone(),
            ..InstanceSteps::default()
        };
        for path in &self.remove_content {
            steps.content.push(ContentOp::Remove { path: path.clone() });
        }
        for item in &self.restore_content {
            let version_id = reinstall_version(item)
                .ok_or(UndoFailure::ContentNotReinstallable)?;
            steps.content.push(ContentOp::Reinstall {
                path: item.path.clone(),
                version_id: version_id.to_owned(),
            });
            if !item.enabled {
                steps.content.push(ContentOp::SetEnabled {
                    path: item.path.clone(),
                    enabled: false,
                });
            }
        }
        for flag in &self.flags {
            steps.content.push(ContentOp::SetEnabled {
                path: flag.path.clone(),
                enabled: flag.enabled,
            });
        }
        Ok(steps)
    }
}

fn reinstall_version(item: &ContentItem) -> Option<&str> {
    match (item.source, item.version_id.as_deref()) {
        (Some(ContentSource::Modrinth), Some(version_id)) => Some(version_id),
        _ => None,
    }
}

pub fn plan_undo(
    record: &Record,
    base: &Snapshot,
    mine: &Mine,
) -> Result<UndoSteps, UndoFailure> {
    match record.kind {
        RecordKind::ContentAdded
        | RecordKind::ContentRemoved
        | RecordKind::ContentDisabled
        | RecordKind::ContentEnabled
        | RecordKind::ContentSideChanged => content_undo(record, base, mine),
        RecordKind::FileAdded
        | RecordKind::FileRemoved
        | RecordKind::FileEdited => file_undo(record, base, mine),
        RecordKind::ConfigKeyChanged | RecordKind::ConfigLinesChanged => {
            config_undo(record, base, mine)
        }
    }
}

fn content_undo(
    record: &Record,
    base: &Snapshot,
    mine: &Mine,
) -> Result<UndoSteps, UndoFailure> {
    let id = base
        .content
        .keys()
        .chain(mine.content.keys())
        .find(|id| id.target_key() == record.target_key)
        .ok_or(UndoFailure::NothingToUndo)?;
    let pack_item = base.content.get(id).filter(|item| !item.unavailable);
    let own_item = mine.content.get(id);
    match record.kind {
        RecordKind::ContentAdded => {
            let own = own_item.ok_or(UndoFailure::NothingToUndo)?;
            let mut steps = UndoSteps::new(UndoAction::ContentRemoved);
            steps.remove_content.push(own.path.clone());
            Ok(steps)
        }
        RecordKind::ContentRemoved => {
            let pack = pack_item.ok_or(UndoFailure::ContentNotReinstallable)?;
            if own_item.is_some() {
                return Err(UndoFailure::NothingToUndo);
            }
            let mut steps = UndoSteps::new(UndoAction::ContentRestored);
            steps.restore_content.push(pack.clone());
            Ok(steps)
        }
        RecordKind::ContentDisabled | RecordKind::ContentEnabled => {
            let (pack, own) =
                pack_item.zip(own_item).ok_or(UndoFailure::NothingToUndo)?;
            if pack.enabled == own.enabled {
                return Err(UndoFailure::NothingToUndo);
            }
            let action = if pack.enabled {
                UndoAction::ContentEnabled
            } else {
                UndoAction::ContentDisabled
            };
            let mut steps = UndoSteps::new(action);
            steps.flags.push(FlagChange {
                path: own.path.clone(),
                enabled: pack.enabled,
                side: own.side,
            });
            Ok(steps)
        }
        _ => {
            let (pack, own) =
                pack_item.zip(own_item).ok_or(UndoFailure::NothingToUndo)?;
            if pack.side == own.side {
                return Err(UndoFailure::NothingToUndo);
            }
            let mut steps = UndoSteps::new(UndoAction::ContentSideRestored);
            steps.flags.push(FlagChange {
                path: own.path.clone(),
                enabled: own.enabled,
                side: pack.side,
            });
            Ok(steps)
        }
    }
}

fn restore_file(path: &str, text: Option<&str>, steps: &mut UndoSteps) {
    match text {
        Some(text) => {
            steps.write_files.insert(path.to_owned(), text.to_owned());
        }
        None => steps.pack_files.push(path.to_owned()),
    }
}

fn file_undo(
    record: &Record,
    base: &Snapshot,
    mine: &Mine,
) -> Result<UndoSteps, UndoFailure> {
    let path = record.path.as_str();
    let pack_file = base.files.get(path);
    let own_file = mine.files.get(path);
    match record.kind {
        RecordKind::FileAdded => {
            own_file.ok_or(UndoFailure::NothingToUndo)?;
            if pack_file.is_some() {
                return Err(UndoFailure::NothingToUndo);
            }
            let mut steps = UndoSteps::new(UndoAction::FileRemoved);
            steps.remove_files.push(path.to_owned());
            Ok(steps)
        }
        _ => {
            let pack = pack_file.ok_or(UndoFailure::NothingToUndo)?;
            if own_file.is_some_and(|own| own.sha512 == pack.sha512) {
                return Err(UndoFailure::NothingToUndo);
            }
            let mut steps = UndoSteps::new(UndoAction::FileRestored);
            restore_file(path, pack.text.as_deref(), &mut steps);
            Ok(steps)
        }
    }
}

fn config_undo(
    record: &Record,
    base: &Snapshot,
    mine: &Mine,
) -> Result<UndoSteps, UndoFailure> {
    let path = record.path.as_str();
    let (Some(base_text), Some(mine_text)) = (
        base.files.get(path).and_then(|file| file.text.as_deref()),
        mine.files.get(path).and_then(|file| file.text.as_deref()),
    ) else {
        return Err(UndoFailure::FileTextUnavailable);
    };
    let (text, action) = match (record.kind, record.key_path.as_deref()) {
        (RecordKind::ConfigKeyChanged, Some(key)) => {
            revert_key(path, base_text, mine_text, key)?
        }
        _ => (
            revert_lines(path, base_text, mine_text, &record.target_key)?,
            UndoAction::ConfigLinesRestored,
        ),
    };
    let mut steps = UndoSteps::new(action);
    steps.write_files.insert(path.to_owned(), text);
    Ok(steps)
}

fn revert_regions(
    mine_text: &str,
    base_lines: &[String],
    regions: &[Region],
    select: impl Fn(&Region) -> bool,
) -> String {
    let mine = TextLines::parse(mine_text);
    let mut lines = Vec::new();
    let mut cursor = 0;
    for region in regions {
        lines.extend_from_slice(&mine.lines[cursor..region.other.start]);
        if select(region) {
            lines.extend_from_slice(&base_lines[region.base.clone()]);
        } else {
            lines.extend_from_slice(&mine.lines[region.other.clone()]);
        }
        cursor = region.other.end;
    }
    lines.extend_from_slice(&mine.lines[cursor..]);
    mine.with_lines(lines).render()
}

fn revert_lines(
    path: &str,
    base_text: &str,
    mine_text: &str,
    target_key: &str,
) -> Result<String, UndoFailure> {
    let base = TextLines::parse(base_text).lines;
    let mine = TextLines::parse(mine_text).lines;
    let keyed = line_regions(path, &base, &mine)
        .ok_or(UndoFailure::FileTextUnavailable)?;
    let chosen = keyed
        .iter()
        .find(|(key, _)| key == target_key)
        .map(|(_, region)| region.clone())
        .ok_or(UndoFailure::NothingToUndo)?;
    let regions: Vec<Region> =
        keyed.into_iter().map(|(_, region)| region).collect();
    Ok(revert_regions(mine_text, &base, &regions, |region| {
        *region == chosen
    }))
}

pub(super) fn revert_key(
    path: &str,
    base_text: &str,
    mine_text: &str,
    key: &str,
) -> Result<(String, UndoAction), UndoFailure> {
    let format = ConfigFormat::detect(path)
        .filter(|format| format.is_structured())
        .ok_or(UndoFailure::KeySharesLinesWithOthers)?;
    let base_index = keys::index(format, base_text)
        .ok_or(UndoFailure::KeySharesLinesWithOthers)?;
    let mine_index = keys::index(format, mine_text)
        .ok_or(UndoFailure::KeySharesLinesWithOthers)?;
    let pack_entry = base_index.entries.get(key);
    let own_entry = mine_index.entries.get(key);
    let action = match (pack_entry, own_entry) {
        (Some(pack), Some(own)) if pack.value != own.value => {
            UndoAction::ConfigKeyRestored
        }
        (Some(_), None) => UndoAction::ConfigKeyAdded,
        (None, Some(_)) => UndoAction::ConfigKeyRemoved,
        _ => return Err(UndoFailure::NothingToUndo),
    };
    let base_lines = TextLines::parse(base_text).lines;
    let mine_lines = TextLines::parse(mine_text).lines;
    let regions = diff(&base_lines, &mine_lines)
        .map_err(|_| UndoFailure::KeySharesLinesWithOthers)?;
    let pack_span = pack_entry.and_then(|entry| entry.lines.clone());
    let own_span = own_entry.and_then(|entry| entry.lines.clone());
    let selected = |region: &Region| {
        pack_span
            .as_ref()
            .is_some_and(|span| touches(span, &region.base))
            || own_span
                .as_ref()
                .is_some_and(|span| touches(span, &region.other))
    };
    if !regions.iter().any(&selected) {
        return Err(UndoFailure::NothingToUndo);
    }
    let text = revert_regions(mine_text, &base_lines, &regions, selected);
    let new_index = keys::index(format, &text)
        .ok_or(UndoFailure::KeySharesLinesWithOthers)?;
    let mine_values = mine_index.values();
    let new_values = new_index.values();
    let keys_involved: BTreeSet<&String> =
        mine_values.keys().chain(new_values.keys()).collect();
    for involved in keys_involved {
        let expected = if involved == key {
            base_index.entries.get(key).map(|entry| &entry.value)
        } else {
            mine_values.get(involved)
        };
        if new_values.get(involved) != expected {
            return Err(UndoFailure::KeySharesLinesWithOthers);
        }
    }
    Ok((text, action))
}

#[cfg(test)]
mod tests;
