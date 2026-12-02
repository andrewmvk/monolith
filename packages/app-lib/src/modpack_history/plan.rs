use super::model::{
    Area, ContentId, ContentItem, NotApplicableReason, OwnerRef,
    PackVersionInfo, RecordKind, RecordValue, truncate_text,
};
use super::{
    MAX_HUNK_BYTES, MAX_HUNK_LINES, MAX_PREVIEW_PATHS, MAX_VALUE_BYTES,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ConflictId(pub String);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    #[default]
    Mine,
    Theirs,
}

pub type Choices = BTreeMap<ConflictId, Choice>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayValue {
    pub text: Option<String>,
    pub masked: bool,
    pub truncated: bool,
}

impl DisplayValue {
    pub fn absent() -> Self {
        Self::default()
    }

    pub fn text(text: &str) -> Self {
        let (text, truncated) = truncate_text(text, MAX_VALUE_BYTES);
        Self {
            text: Some(text),
            masked: false,
            truncated,
        }
    }

    pub fn masked() -> Self {
        Self {
            text: None,
            masked: true,
            truncated: false,
        }
    }

    pub fn optional(text: Option<&str>) -> Self {
        text.map_or_else(Self::absent, Self::text)
    }

    pub fn for_key(key_path: &str, text: Option<&str>) -> Self {
        match text {
            Some(_) if super::text::keys::is_secret_text(key_path) => {
                Self::masked()
            }
            other => Self::optional(other),
        }
    }
}

impl From<&RecordValue> for DisplayValue {
    fn from(value: &RecordValue) -> Self {
        match value {
            RecordValue::Text { text, truncated } => Self {
                text: Some(text.clone()),
                masked: false,
                truncated: *truncated,
            },
            RecordValue::Masked { .. } => Self::masked(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackChange {
    Added,
    Updated,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PlanItemKind {
    Pack(PackChange),
    Record(RecordKind),
}

impl PlanItemKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Pack(PackChange::Added) => "added",
            Self::Pack(PackChange::Updated) => "updated",
            Self::Pack(PackChange::Removed) => "removed",
            Self::Record(kind) => kind.as_str(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    PackAdded,
    PackUpdated,
    PackRemoved,
    YourChangeReapplied,
    YourChangeKept,
    YourRemovalKept,
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub id: String,
    pub area: Area,
    pub kind: PlanItemKind,
    pub target_key: String,
    pub path: String,
    pub key_path: Option<String>,
    pub label: String,
    pub base: Option<DisplayValue>,
    pub theirs: Option<DisplayValue>,
    pub mine: Option<DisplayValue>,
    pub outcome: Outcome,
    pub record_id: Option<String>,
    pub dependency: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictHunk {
    pub base_lines: Vec<String>,
    pub theirs_lines: Vec<String>,
    pub mine_lines: Vec<String>,
}

impl ConflictHunk {
    pub fn limited(
        base: &[String],
        theirs: &[String],
        mine: &[String],
    ) -> Self {
        Self {
            base_lines: limit_lines(base),
            theirs_lines: limit_lines(theirs),
            mine_lines: limit_lines(mine),
        }
    }
}

fn limit_lines(lines: &[String]) -> Vec<String> {
    let mut budget = MAX_HUNK_BYTES;
    let mut out = Vec::new();
    for line in lines.iter().take(MAX_HUNK_LINES) {
        if line.len() > budget {
            out.push(truncate_text(line, budget).0);
            break;
        }
        budget -= line.len();
        out.push(line.clone());
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub id: ConflictId,
    pub area: Area,
    pub target_key: String,
    pub path: String,
    pub key_path: Option<String>,
    pub label: String,
    pub base: DisplayValue,
    pub theirs: DisplayValue,
    pub mine: DisplayValue,
    pub default: Choice,
    pub hunk: Option<ConflictHunk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotApplicable {
    pub record_id: Option<String>,
    pub target_key: String,
    pub kind: RecordKind,
    pub label: String,
    pub path: String,
    pub key_path: Option<String>,
    pub reason: NotApplicableReason,
    pub before: Option<DisplayValue>,
    pub after: Option<DisplayValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionChange {
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformChange {
    pub game_version: Option<VersionChange>,
    pub loader: Option<VersionChange>,
    pub loader_version: Option<VersionChange>,
}

impl PlatformChange {
    pub fn between(from: &PackVersionInfo, to: &PackVersionInfo) -> Self {
        let change = |from: &Option<String>, to: &Option<String>| {
            (from != to).then(|| VersionChange {
                from: from.clone(),
                to: to.clone(),
            })
        };
        Self {
            game_version: change(&from.game_version, &to.game_version),
            loader: change(&from.loader, &to.loader),
            loader_version: change(&from.loader_version, &to.loader_version),
        }
    }

    pub fn changes_game_or_loader(&self) -> bool {
        self.game_version.is_some() || self.loader.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum PreviewWarning {
    UncheckedAdded { count: usize },
    ManualDownloads { count: usize },
    ServerOnline,
    BaselineRebuilt,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanCounts {
    pub content: usize,
    pub files: usize,
    pub config_keys: usize,
    pub conflicts: usize,
    pub not_applicable: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileResolution {
    Keep,
    Pack,
    Remove,
    Write { text: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergePlan {
    pub platform_change: PlatformChange,
    #[serde(with = "map_as_pairs")]
    pub content: BTreeMap<ContentId, Option<ContentItem>>,
    pub files: BTreeMap<String, FileResolution>,
    pub applied: Vec<PlanItem>,
    pub kept: Vec<PlanItem>,
    pub conflicts: Vec<Conflict>,
    pub not_applicable: Vec<NotApplicable>,
    pub warnings: Vec<PreviewWarning>,
    pub counts: PlanCounts,
    pub touched_paths: BTreeSet<String>,
}

mod map_as_pairs {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<S, K, V>(
        map: &BTreeMap<K, V>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        K: Serialize,
        V: Serialize,
    {
        serializer.collect_seq(map)
    }

    pub fn deserialize<'de, D, K, V>(
        deserializer: D,
    ) -> Result<BTreeMap<K, V>, D::Error>
    where
        D: Deserializer<'de>,
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
    {
        Ok(Vec::<(K, V)>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

impl MergePlan {
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePreview {
    pub owner: OwnerRef,
    pub history_id: String,
    pub from: PackVersionInfo,
    pub to: PackVersionInfo,
    pub platform_change: PlatformChange,
    pub applied: Vec<PlanItem>,
    pub kept: Vec<PlanItem>,
    pub conflicts: Vec<Conflict>,
    pub not_applicable: Vec<NotApplicable>,
    pub counts: PlanCounts,
    pub touched_paths: Vec<String>,
    pub touched_paths_more: usize,
    pub warnings: Vec<PreviewWarning>,
}

impl UpdatePreview {
    pub fn from_plan(
        plan: &MergePlan,
        owner: OwnerRef,
        history_id: String,
        from: PackVersionInfo,
        to: PackVersionInfo,
    ) -> Self {
        let touched_paths: Vec<String> = plan
            .touched_paths
            .iter()
            .take(MAX_PREVIEW_PATHS)
            .cloned()
            .collect();
        Self {
            owner,
            history_id,
            from,
            to,
            platform_change: plan.platform_change.clone(),
            applied: plan.applied.clone(),
            kept: plan.kept.clone(),
            conflicts: plan.conflicts.clone(),
            not_applicable: plan.not_applicable.clone(),
            counts: plan.counts.clone(),
            touched_paths_more: plan.touched_paths.len() - touched_paths.len(),
            touched_paths,
            warnings: plan.warnings.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_values_mask_secrets() {
        assert!(DisplayValue::for_key("rcon.password", Some("x")).masked);
        assert_eq!(
            DisplayValue::for_key("view-distance", Some("10"))
                .text
                .as_deref(),
            Some("10")
        );
        assert_eq!(
            DisplayValue::for_key("rcon.password", None),
            DisplayValue::absent()
        );
    }
}
