use super::model::{
    ContentItem, FileItem, PackIdentity, PackSourceKind, PackVersionInfo,
    Record, RecordValue, Snapshot, sha1_hex, truncate_text,
};
use super::text::keys::is_secret_text;
use super::{
    MAX_BASELINE_TEXT_BYTES, MAX_RECORDS, MAX_TRACKED_FILES, MAX_VALUE_BYTES,
};
use crate::curseforge;
use crate::ssh::content::pack::valid_entry_path;
use crate::ssh::validation::is_modrinth_id;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SIDECAR_FORMAT: u32 = 1;
pub const MAX_SIDECAR_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_WRITTEN_BYTES: usize = 6 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 256;
const MAX_KEY_CHARS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarHistory {
    pub identity: PackIdentity,
    pub active: bool,
    #[serde(default)]
    pub version: Option<PackVersionInfo>,
    #[serde(default)]
    pub records: Vec<Record>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<SidecarBaseline>,
    /// The files the owner changed, without their text, so that another
    /// computer does not take them for generated ones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub owner_files: BTreeMap<String, FileItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarBaseline {
    pub version: PackVersionInfo,
    #[serde(default)]
    pub content: Vec<ContentItem>,
    #[serde(default)]
    pub files: BTreeMap<String, FileItem>,
}

impl From<&Snapshot> for SidecarBaseline {
    fn from(snapshot: &Snapshot) -> Self {
        Self {
            version: snapshot.version.clone(),
            content: snapshot.content.values().cloned().collect(),
            files: snapshot.files.clone(),
        }
    }
}

impl SidecarBaseline {
    pub fn into_snapshot(self) -> Snapshot {
        let mut snapshot = Snapshot::new(self.version);
        for item in self.content {
            snapshot.insert_content(item);
        }
        snapshot.files = self.files;
        snapshot
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub format: u32,
    pub revision: u64,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub history: Option<SidecarHistory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "one value is read per sync, and boxing it would only make every match harder to write"
)]
pub enum RemoteSidecar {
    Missing,
    Corrupt,
    Unsupported,
    Present(Sidecar),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarAction {
    Nothing,
    Adopt,
    Rewrite { revision: u64 },
}

pub fn plan_history_sync(
    synced_revision: u64,
    local_changed: bool,
    has_local_history: bool,
    remote: &RemoteSidecar,
) -> SidecarAction {
    let next = |remote_revision: u64| SidecarAction::Rewrite {
        revision: synced_revision.max(remote_revision) + 1,
    };
    match remote {
        RemoteSidecar::Unsupported => SidecarAction::Nothing,
        RemoteSidecar::Missing | RemoteSidecar::Corrupt => {
            if local_changed {
                next(0)
            } else {
                SidecarAction::Nothing
            }
        }
        RemoteSidecar::Present(sidecar) => {
            let remote_revision = sidecar.revision;
            if local_changed
                || (remote_revision < synced_revision && has_local_history)
            {
                next(remote_revision)
            } else if remote_revision > synced_revision {
                SidecarAction::Adopt
            } else {
                SidecarAction::Nothing
            }
        }
    }
}

pub fn is_pristine(history: Option<&SidecarHistory>) -> bool {
    history.is_none_or(|history| history.records.is_empty())
}

pub fn payload_hash(history: Option<&SidecarHistory>) -> String {
    let Some(history) = history else {
        return sha1_hex("none");
    };
    let mut normal = history.clone();
    normal.baseline = None;
    for record in &mut normal.records {
        record.history_id.clear();
    }
    normal.records.sort_by(|a, b| a.id.cmp(&b.id));
    sha1_hex(&serde_json::to_string(&normal).unwrap_or_default())
}

pub fn parse(bytes: &[u8]) -> RemoteSidecar {
    #[derive(Deserialize)]
    struct FormatOnly {
        format: u32,
    }
    let Ok(FormatOnly { format }) = serde_json::from_slice(bytes) else {
        return RemoteSidecar::Corrupt;
    };
    if format > SIDECAR_FORMAT {
        return RemoteSidecar::Unsupported;
    }
    match serde_json::from_slice::<Sidecar>(bytes) {
        Ok(mut sidecar) => {
            sidecar.sanitize();
            RemoteSidecar::Present(sidecar)
        }
        Err(_) => RemoteSidecar::Corrupt,
    }
}

fn short(text: &str) -> bool {
    text.chars().count() <= MAX_TEXT_CHARS
}

fn clean_value(value: &mut Option<RecordValue>) {
    if let Some(RecordValue::Text { text, truncated }) = value {
        let (cut, was_cut) = truncate_text(text, MAX_VALUE_BYTES);
        *text = cut;
        *truncated |= was_cut;
    }
}

fn clean_record(record: &mut Record) -> bool {
    clean_value(&mut record.before);
    clean_value(&mut record.after);
    let masked_ok = |value: &Option<RecordValue>| match value {
        Some(RecordValue::Masked { fingerprint }) => {
            fingerprint.len() <= MAX_TEXT_CHARS
        }
        _ => true,
    };
    record.id.len() == 40
        && record.id.bytes().all(|byte| byte.is_ascii_hexdigit())
        && record.target_key.len() <= MAX_KEY_CHARS
        && record
            .key_path
            .as_ref()
            .is_none_or(|key| key.len() <= MAX_KEY_CHARS)
        && short(&record.label)
        && record.path.len() <= MAX_KEY_CHARS
        && valid_entry_path(&record.path)
        && masked_ok(&record.before)
        && masked_ok(&record.after)
}

fn identity_is_valid(identity: &mut PackIdentity) -> bool {
    identity.pack_name =
        identity.pack_name.chars().take(MAX_TEXT_CHARS).collect();
    match (identity.source, identity.project_id.as_deref()) {
        (PackSourceKind::File, None) => true,
        (PackSourceKind::File, Some(_)) => false,
        (PackSourceKind::Modrinth, Some(id)) => is_modrinth_id(id),
        (PackSourceKind::Curseforge, Some(id)) => {
            curseforge::parse_id(id).is_some()
        }
        (PackSourceKind::Modrinth | PackSourceKind::Curseforge, None) => false,
    }
}

fn clean_version(version: &mut Option<PackVersionInfo>) {
    if let Some(info) = version {
        let fine = short(&info.version_key)
            && info.label.as_deref().is_none_or(short)
            && info.game_version.as_deref().is_none_or(short)
            && info.loader.as_deref().is_none_or(short)
            && info.loader_version.as_deref().is_none_or(short);
        if !fine {
            *version = None;
        }
    }
}

fn clean_baseline(baseline: &mut Option<SidecarBaseline>) {
    let Some(snapshot) = baseline else {
        return;
    };
    let version_fine = short(&snapshot.version.version_key);
    let mut text_used = 0;
    snapshot.files.retain(|path, file| {
        let keep = valid_entry_path(path) && file.sha512.len() <= 128;
        if keep && let Some(text) = &file.text {
            if text_used + text.len() <= MAX_BASELINE_TEXT_BYTES {
                text_used += text.len();
            } else {
                file.text = None;
            }
        }
        keep
    });
    snapshot.content.retain(|item| {
        valid_entry_path(&item.path)
            && item.sha1.as_deref().is_none_or(|hash| hash.len() <= 40)
            && item.sha512.as_deref().is_none_or(|hash| hash.len() <= 128)
    });
    if snapshot.files.len() > MAX_TRACKED_FILES || !version_fine {
        *baseline = None;
    }
}

impl SidecarHistory {
    fn sanitize(&mut self) -> bool {
        if !identity_is_valid(&mut self.identity) {
            return false;
        }
        clean_version(&mut self.version);
        self.records.retain_mut(clean_record);
        self.records.truncate(MAX_RECORDS);
        clean_baseline(&mut self.baseline);
        self.owner_files.retain(|path, file| {
            file.text = None;
            valid_entry_path(path) && file.sha512.len() <= 128
        });
        true
    }
}

impl Sidecar {
    fn sanitize(&mut self) {
        self.history = self
            .history
            .take()
            .and_then(|mut history| history.sanitize().then_some(history));
    }
}

pub fn without_secrets(snapshot: &Snapshot) -> Snapshot {
    let mut cleaned = snapshot.clone();
    for (path, file) in &mut cleaned.files {
        let secret = is_secret_text(path)
            || file
                .text
                .as_deref()
                .is_some_and(|text| text.lines().any(is_secret_text));
        if secret {
            file.text = None;
        }
    }
    cleaned
}

pub fn is_downloadable(identity: &PackIdentity) -> bool {
    identity.source != PackSourceKind::File
}

pub fn serialize(sidecar: &Sidecar) -> crate::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(sidecar)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn fit_for_writing(mut sidecar: Sidecar) -> crate::Result<Vec<u8>> {
    let mut bytes = serialize(&sidecar)?;
    if bytes.len() <= MAX_WRITTEN_BYTES {
        return Ok(bytes);
    }
    if let Some(history) = &mut sidecar.history {
        history.baseline = None;
    }
    bytes = serialize(&sidecar)?;
    if bytes.len() <= MAX_WRITTEN_BYTES {
        return Ok(bytes);
    }
    if let Some(history) = &mut sidecar.history {
        history.records.sort_by_key(|record| record.first_seen);
        while serialize(&sidecar)?.len() > MAX_WRITTEN_BYTES {
            let Some(history) = &mut sidecar.history else {
                break;
            };
            if history.records.is_empty() {
                break;
            }
            let cut = (history.records.len() / 4).max(1);
            history.records.drain(..cut);
        }
    }
    serialize(&sidecar)
}

pub fn baseline_fits(snapshot: &Snapshot) -> bool {
    let size: usize = snapshot
        .files
        .values()
        .map(|file: &FileItem| {
            file.text.as_ref().map_or(0, String::len) + file.sha512.len() + 64
        })
        .sum::<usize>()
        + snapshot
            .content
            .values()
            .map(|item: &ContentItem| item.path.len() + 256)
            .sum::<usize>();
    size <= MAX_WRITTEN_BYTES / 2
}

#[cfg(test)]
mod tests;
