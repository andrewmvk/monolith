use crate::invite::config_bundle::hash_bytes;
use crate::ssh::content::model::{ContentKind, Side, file_name};
use serde::{Deserialize, Serialize};
use sha1_smol::Sha1;
use std::collections::BTreeMap;

const DISABLED_SUFFIX: &str = ".disabled";
const FINGERPRINT_CHARS: usize = 16;

pub fn sha1_hex(text: &str) -> String {
    Sha1::from(text).hexdigest()
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum OwnerKind {
    Instance,
    SshServer,
}

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct OwnerRef {
    pub kind: OwnerKind,
    pub id: String,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum PackSourceKind {
    Modrinth,
    Curseforge,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentSource {
    Modrinth,
    Curseforge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackIdentity {
    pub source: PackSourceKind,
    pub project_id: Option<String>,
    pub pack_name: String,
}

impl PackIdentity {
    pub fn is_same_pack(&self, other: &Self) -> bool {
        if self.source != other.source {
            return false;
        }
        match self.source {
            PackSourceKind::File => self.pack_name == other.pack_name,
            PackSourceKind::Modrinth | PackSourceKind::Curseforge => {
                self.project_id.is_some() && self.project_id == other.project_id
            }
        }
    }
}

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ContentSubject {
    Project(String),
    Path(String),
}

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ContentId {
    pub kind: ContentKind,
    pub subject: ContentSubject,
}

impl ContentId {
    pub fn target_key(&self) -> String {
        let kind = self.kind.as_str();
        match &self.subject {
            ContentSubject::Project(id) => {
                format!("content:{kind}:project:{id}")
            }
            ContentSubject::Path(path) => format!("content:{kind}:path:{path}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentItem {
    pub path: String,
    pub kind: ContentKind,
    pub side: Side,
    pub enabled: bool,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub version_label: Option<String>,
    pub source: Option<ContentSource>,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub size: u64,
    pub dependency: bool,
    pub unavailable: bool,
}

impl ContentItem {
    pub fn new(path: impl Into<String>, kind: ContentKind) -> Self {
        Self {
            path: path.into(),
            kind,
            side: Side::Both,
            enabled: true,
            project_id: None,
            version_id: None,
            version_label: None,
            source: None,
            sha1: None,
            sha512: None,
            size: 0,
            dependency: false,
            unavailable: false,
        }
    }

    pub fn id(&self) -> ContentId {
        let subject = match &self.project_id {
            Some(id) => ContentSubject::Project(id.clone()),
            None => ContentSubject::Path(self.path.clone()),
        };
        ContentId {
            kind: self.kind,
            subject,
        }
    }

    pub fn version_token(&self) -> Option<&str> {
        self.version_id.as_deref().or(self.sha512.as_deref())
    }

    pub fn label(&self) -> String {
        let name = file_name(&self.path);
        name.strip_suffix(DISABLED_SUFFIX)
            .unwrap_or(name)
            .to_owned()
    }

    /// The changes of the enabled flag and the side that turn `self` into
    /// `to`, as the record kinds that describe them.
    pub fn state_changes(&self, to: &Self) -> Vec<StateChange> {
        let mut changes = Vec::new();
        if self.enabled != to.enabled {
            changes.push(StateChange {
                kind: if to.enabled {
                    RecordKind::ContentEnabled
                } else {
                    RecordKind::ContentDisabled
                },
                before: enabled_text(self.enabled),
                after: enabled_text(to.enabled),
            });
        }
        if self.side != to.side {
            changes.push(StateChange {
                kind: RecordKind::ContentSideChanged,
                before: self.side.as_str(),
                after: to.side.as_str(),
            });
        }
        changes
    }

    /// The name of the version, when it has one that a person can read.
    pub fn version_text(&self) -> Option<String> {
        self.version_label.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateChange {
    pub kind: RecordKind,
    pub before: &'static str,
    pub after: &'static str,
}

fn enabled_text(enabled: bool) -> &'static str {
    if enabled { "enabled" } else { "disabled" }
}

pub fn short_hash(hash: &str) -> String {
    hash.chars().take(FINGERPRINT_CHARS).collect()
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FileOrigin {
    #[default]
    Pack,
    Generated,
}

impl FileOrigin {
    pub fn is_pack(&self) -> bool {
        *self == Self::Pack
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileItem {
    pub side: Side,
    pub sha512: String,
    pub size: u64,
    pub text: Option<String>,
    pub modified: Option<i64>,
    #[serde(default, skip_serializing_if = "FileOrigin::is_pack")]
    pub origin: FileOrigin,
}

impl FileItem {
    pub fn from_text(text: &str) -> Self {
        Self {
            side: Side::Both,
            sha512: hash_bytes(text.as_bytes()),
            size: text.len() as u64,
            text: Some(text.to_owned()),
            modified: None,
            origin: FileOrigin::Pack,
        }
    }

    pub fn opaque(sha512: impl Into<String>, size: u64) -> Self {
        Self {
            side: Side::Both,
            sha512: sha512.into(),
            size,
            text: None,
            modified: None,
            origin: FileOrigin::Pack,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackVersionInfo {
    pub version_key: String,
    pub label: Option<String>,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
}

impl PackVersionInfo {
    pub fn new(version_key: impl Into<String>) -> Self {
        Self {
            version_key: version_key.into(),
            label: None,
            game_version: None,
            loader: None,
            loader_version: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: PackVersionInfo,
    pub content: BTreeMap<ContentId, ContentItem>,
    pub files: BTreeMap<String, FileItem>,
}

impl Snapshot {
    /// Records the time the owner has for the file at `path`, when the file is
    /// the size the snapshot has. A file with this size and time is the
    /// snapshot's file without being read.
    pub fn note_modified(&mut self, path: &str, size: u64, modified: i64) {
        if let Some(file) = self.files.get_mut(path)
            && file.size == size
        {
            file.modified = Some(modified);
        }
    }
}

impl Snapshot {
    pub fn new(version: PackVersionInfo) -> Self {
        Self {
            version,
            content: BTreeMap::new(),
            files: BTreeMap::new(),
        }
    }

    pub fn insert_content(&mut self, item: ContentItem) {
        self.content.insert(item.id(), item);
    }

    pub fn insert_file(&mut self, path: impl Into<String>, file: FileItem) {
        self.files.insert(path.into(), file);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mine {
    pub content: BTreeMap<ContentId, ContentItem>,
    pub files: BTreeMap<String, FileItem>,
}

impl Mine {
    pub fn insert_content(&mut self, item: ContentItem) {
        self.content.insert(item.id(), item);
    }

    pub fn insert_file(&mut self, path: impl Into<String>, file: FileItem) {
        self.files.insert(path.into(), file);
    }
}

impl From<&Snapshot> for Mine {
    fn from(snapshot: &Snapshot) -> Self {
        Self {
            content: snapshot.content.clone(),
            files: snapshot.files.clone(),
        }
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Content,
    File,
    Config,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    ContentAdded,
    ContentRemoved,
    ContentDisabled,
    ContentEnabled,
    ContentSideChanged,
    FileAdded,
    FileRemoved,
    FileEdited,
    ConfigKeyChanged,
    ConfigLinesChanged,
}

impl RecordKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ContentAdded => "content_added",
            Self::ContentRemoved => "content_removed",
            Self::ContentDisabled => "content_disabled",
            Self::ContentEnabled => "content_enabled",
            Self::ContentSideChanged => "content_side_changed",
            Self::FileAdded => "file_added",
            Self::FileRemoved => "file_removed",
            Self::FileEdited => "file_edited",
            Self::ConfigKeyChanged => "config_key_changed",
            Self::ConfigLinesChanged => "config_lines_changed",
        }
    }

    pub fn area(self) -> Area {
        match self {
            Self::ContentAdded
            | Self::ContentRemoved
            | Self::ContentDisabled
            | Self::ContentEnabled
            | Self::ContentSideChanged => Area::Content,
            Self::FileAdded | Self::FileRemoved | Self::FileEdited => {
                Area::File
            }
            Self::ConfigKeyChanged | Self::ConfigLinesChanged => Area::Config,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigChange {
    Set,
    Added,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotApplicableReason {
    TargetRemovedByPack,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    #[default]
    Manual,
    Automatic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordValue {
    Text { text: String, truncated: bool },
    Masked { fingerprint: String },
}

impl RecordValue {
    pub fn text(text: &str) -> Self {
        let (text, truncated) = truncate_text(text, super::MAX_VALUE_BYTES);
        Self::Text { text, truncated }
    }

    pub fn secret(text: &str) -> Self {
        Self::Masked {
            fingerprint: short_hash(&hash_bytes(text.as_bytes())),
        }
    }

    pub fn for_key(key_path: &str, text: &str) -> Self {
        if super::text::keys::is_secret_text(key_path) {
            Self::secret(text)
        } else {
            Self::text(text)
        }
    }
}

pub fn truncate_text(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordDetail {
    pub dependency: bool,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub history_id: String,
    pub kind: RecordKind,
    pub area: Area,
    pub target_key: String,
    pub path: String,
    pub key_path: Option<String>,
    pub change: Option<ConfigChange>,
    pub label: String,
    pub before: Option<RecordValue>,
    pub after: Option<RecordValue>,
    pub detail: RecordDetail,
    pub first_seen: i64,
    pub modified: i64,
}

pub fn record_id(
    history_id: &str,
    kind: RecordKind,
    target_key: &str,
) -> String {
    sha1_hex(&format!("{history_id}:{}:{target_key}", kind.as_str()))
}
