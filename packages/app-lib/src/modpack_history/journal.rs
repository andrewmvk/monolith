use super::MAX_RECORDS;
use super::model::{
    Area, ConfigChange, ContentItem, FileItem, Mine, Record, RecordDetail,
    RecordKind, RecordValue, Snapshot, record_id, sha1_hex, short_hash,
};
use super::text::ConfigFormat;
use super::text::diff::{Region, diff};
use super::text::keys::{self, KeyIndex, is_secret_text};
use super::text::lines::TextLines;
use crate::ssh::content::model::file_name;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const CONTEXT_LINES: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedRecord {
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
    pub modified: Option<i64>,
}

pub fn derive(baseline: &Snapshot, mine: &Mine) -> Vec<DerivedRecord> {
    let mut records = derive_content(baseline, mine);
    records.extend(derive_files(baseline, mine));
    records.sort_by(|a, b| {
        (&a.target_key, a.kind.as_str()).cmp(&(&b.target_key, b.kind.as_str()))
    });
    records
}

fn enabled_text(enabled: bool) -> &'static str {
    if enabled { "enabled" } else { "disabled" }
}

fn content_record(
    kind: RecordKind,
    item: &ContentItem,
    before: Option<String>,
    after: Option<String>,
) -> DerivedRecord {
    DerivedRecord {
        kind,
        area: Area::Content,
        target_key: item.id().target_key(),
        path: item.path.clone(),
        key_path: None,
        change: None,
        label: item.label(),
        before: before.as_deref().map(RecordValue::text),
        after: after.as_deref().map(RecordValue::text),
        detail: RecordDetail {
            dependency: item.dependency,
            disabled: kind == RecordKind::ContentAdded && !item.enabled,
            ..RecordDetail::default()
        },
        modified: None,
    }
}

fn derive_content(baseline: &Snapshot, mine: &Mine) -> Vec<DerivedRecord> {
    let mut records = Vec::new();
    let ids: BTreeSet<_> =
        baseline.content.keys().chain(mine.content.keys()).collect();
    for id in ids {
        let base = baseline.content.get(id).filter(|item| !item.unavailable);
        let current = mine.content.get(id);
        match (base, current) {
            (None, None) => {}
            (None, Some(m)) => {
                if !baseline.content.contains_key(id) {
                    records.push(content_record(
                        RecordKind::ContentAdded,
                        m,
                        None,
                        m.version_text(),
                    ));
                }
            }
            (Some(b), None) => records.push(content_record(
                RecordKind::ContentRemoved,
                b,
                b.version_text(),
                None,
            )),
            (Some(b), Some(m)) => {
                if b.enabled != m.enabled {
                    let kind = if m.enabled {
                        RecordKind::ContentEnabled
                    } else {
                        RecordKind::ContentDisabled
                    };
                    records.push(content_record(
                        kind,
                        m,
                        Some(enabled_text(b.enabled).to_owned()),
                        Some(enabled_text(m.enabled).to_owned()),
                    ));
                }
                if b.side != m.side {
                    records.push(content_record(
                        RecordKind::ContentSideChanged,
                        m,
                        Some(b.side.as_str().to_owned()),
                        Some(m.side.as_str().to_owned()),
                    ));
                }
            }
        }
    }
    records
}

fn file_record(
    kind: RecordKind,
    path: &str,
    before: Option<&FileItem>,
    after: Option<&FileItem>,
) -> DerivedRecord {
    let hash = |file: Option<&FileItem>| {
        file.map(|file| RecordValue::text(&short_hash(&file.sha512)))
    };
    DerivedRecord {
        kind,
        area: Area::File,
        target_key: format!("file:{path}"),
        path: path.to_owned(),
        key_path: None,
        change: None,
        label: file_name(path).to_owned(),
        before: hash(before),
        after: hash(after),
        detail: RecordDetail::default(),
        modified: after.and_then(|file| file.modified),
    }
}

fn derive_files(baseline: &Snapshot, mine: &Mine) -> Vec<DerivedRecord> {
    let mut records = Vec::new();
    let paths: BTreeSet<&String> =
        baseline.files.keys().chain(mine.files.keys()).collect();
    for path in paths {
        match (baseline.files.get(path), mine.files.get(path)) {
            (None, None) => {}
            (None, Some(m)) => {
                records.push(file_record(
                    RecordKind::FileAdded,
                    path,
                    None,
                    Some(m),
                ));
            }
            (Some(b), None) => {
                records.push(file_record(
                    RecordKind::FileRemoved,
                    path,
                    Some(b),
                    None,
                ));
            }
            (Some(b), Some(m)) => {
                if b.sha512 != m.sha512 {
                    records.extend(derive_edit(path, b, m));
                }
            }
        }
    }
    records
}

fn derive_edit(
    path: &str,
    base: &FileItem,
    mine: &FileItem,
) -> Vec<DerivedRecord> {
    let whole_file = || {
        vec![file_record(
            RecordKind::FileEdited,
            path,
            Some(base),
            Some(mine),
        )]
    };
    let (Some(base_text), Some(mine_text)) = (&base.text, &mine.text) else {
        return whole_file();
    };
    let Some(format) = ConfigFormat::detect(path, mine_text) else {
        return whole_file();
    };
    let mut unparsable = false;
    if format.is_structured()
        && ConfigFormat::detect(path, base_text) == Some(format)
    {
        match (
            keys::index(format, base_text),
            keys::index(format, mine_text),
        ) {
            (Some(base_index), Some(mine_index)) => {
                let records =
                    key_records(path, &base_index, &mine_index, mine.modified);
                if !records.is_empty() {
                    return records;
                }
            }
            _ => unparsable = true,
        }
    }
    let records =
        line_records(path, base_text, mine_text, unparsable, mine.modified);
    if records.is_empty() {
        whole_file()
    } else {
        records
    }
}

fn key_records(
    path: &str,
    base: &KeyIndex,
    mine: &KeyIndex,
    modified: Option<i64>,
) -> Vec<DerivedRecord> {
    let keys: BTreeSet<&String> =
        base.entries.keys().chain(mine.entries.keys()).collect();
    let mut records = Vec::new();
    for key in keys {
        let before = base.entries.get(key);
        let after = mine.entries.get(key);
        let (change, before_text, after_text) = match (before, after) {
            (Some(b), Some(m)) if b.value != m.value => {
                (ConfigChange::Set, Some(&b.value), Some(&m.value))
            }
            (None, Some(m)) => (ConfigChange::Added, None, Some(&m.value)),
            (Some(b), None) => (ConfigChange::Removed, Some(&b.value), None),
            _ => continue,
        };
        let lines = after.and_then(|entry| entry.lines.clone());
        records.push(DerivedRecord {
            kind: RecordKind::ConfigKeyChanged,
            area: Area::Config,
            target_key: format!("config:{path}#{key}"),
            path: path.to_owned(),
            key_path: Some(key.clone()),
            change: Some(change),
            label: key.clone(),
            before: before_text.map(|text| RecordValue::for_key(key, text)),
            after: after_text.map(|text| RecordValue::for_key(key, text)),
            detail: RecordDetail {
                masked: is_secret_text(key),
                line_start: lines.as_ref().map(|range| range.start),
                line_end: lines.as_ref().map(|range| range.end),
                ..RecordDetail::default()
            },
            modified,
        });
    }
    records
}

pub(crate) fn line_regions(
    path: &str,
    base: &[String],
    mine: &[String],
) -> Option<Vec<(String, Region)>> {
    let regions = diff(base, mine).ok()?;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut keyed = Vec::new();
    for region in regions {
        let from = region.base.start.saturating_sub(CONTEXT_LINES);
        let to = (region.base.end + CONTEXT_LINES).min(base.len());
        let anchor = sha1_hex(&base[from..to].join("\n"));
        let occurrence = seen.entry(anchor.clone()).or_insert(0);
        *occurrence += 1;
        let target_key = if *occurrence == 1 {
            format!("lines:{path}@{anchor}")
        } else {
            format!("lines:{path}@{anchor}#{occurrence}")
        };
        keyed.push((target_key, region));
    }
    Some(keyed)
}

fn line_records(
    path: &str,
    base_text: &str,
    mine_text: &str,
    unparsable: bool,
    modified: Option<i64>,
) -> Vec<DerivedRecord> {
    let base = TextLines::parse(base_text).lines;
    let mine = TextLines::parse(mine_text).lines;
    let Some(regions) = line_regions(path, &base, &mine) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for (target_key, region) in regions {
        let before_lines = &base[region.base.clone()];
        let after_lines = &mine[region.other.clone()];
        let secret = before_lines
            .iter()
            .chain(after_lines)
            .any(|line| is_secret_text(line));
        let value = |lines: &[String]| {
            if lines.is_empty() {
                return None;
            }
            let joined = lines.join("\n");
            Some(if secret {
                RecordValue::secret(&joined)
            } else {
                RecordValue::text(&joined)
            })
        };
        let end = region.base.end.max(region.base.start + 1);
        let span: Range<usize> = region.other.clone();
        records.push(DerivedRecord {
            kind: RecordKind::ConfigLinesChanged,
            area: Area::Config,
            target_key,
            path: path.to_owned(),
            key_path: None,
            change: None,
            label: format!(
                "{} lines {}-{}",
                file_name(path),
                region.base.start + 1,
                end
            ),
            before: value(before_lines),
            after: value(after_lines),
            detail: RecordDetail {
                masked: secret,
                unparsable,
                line_start: Some(span.start),
                line_end: Some(span.end),
                ..RecordDetail::default()
            },
            modified,
        });
    }
    records
}

pub fn reconcile(
    stored: &[Record],
    derived: Vec<DerivedRecord>,
    history_id: &str,
    now: i64,
) -> Vec<Record> {
    let known: BTreeMap<&str, &Record> = stored
        .iter()
        .map(|record| (record.id.as_str(), record))
        .collect();
    let mut records: Vec<Record> = derived
        .into_iter()
        .map(|item| {
            let id = record_id(history_id, item.kind, &item.target_key);
            let earlier = known.get(id.as_str());
            Record {
                id,
                history_id: history_id.to_owned(),
                kind: item.kind,
                area: item.area,
                target_key: item.target_key,
                path: item.path,
                key_path: item.key_path,
                change: item.change,
                label: item.label,
                before: item.before,
                after: item.after,
                detail: item.detail,
                first_seen: earlier.map_or(now, |record| record.first_seen),
                modified: item
                    .modified
                    .or_else(|| earlier.map(|record| record.modified))
                    .unwrap_or(now),
            }
        })
        .collect();
    records.sort_by(|a, b| {
        (a.area, &a.target_key, a.kind).cmp(&(b.area, &b.target_key, b.kind))
    });
    records.truncate(MAX_RECORDS);
    records
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::model::PackVersionInfo;
    use crate::ssh::content::model::{ContentKind, Side};

    fn baseline() -> Snapshot {
        Snapshot::new(PackVersionInfo::new("v1"))
    }

    fn mod_item(project: &str, version: &str) -> ContentItem {
        let mut item =
            ContentItem::new(format!("mods/{project}.jar"), ContentKind::Mod);
        item.project_id = Some(project.to_owned());
        item.version_id = Some(version.to_owned());
        item.version_label = Some(version.to_owned());
        item
    }

    fn kinds(records: &[DerivedRecord]) -> Vec<RecordKind> {
        records.iter().map(|record| record.kind).collect()
    }

    #[test]
    fn identical_states_derive_nothing() {
        let mut base = baseline();
        base.insert_content(mod_item("a", "1"));
        base.insert_file("config/a.toml", FileItem::from_text("a = 1\n"));
        let mine = Mine::from(&base);
        assert!(derive(&base, &mine).is_empty());
    }

    #[test]
    fn content_changes_become_records() {
        let mut base = baseline();
        base.insert_content(mod_item("removed", "1"));
        base.insert_content(mod_item("disabled", "1"));
        base.insert_content(mod_item("sided", "1"));
        base.insert_content(mod_item("reenabled", "1"));
        let mut shipped_off = mod_item("shipped-off", "1");
        shipped_off.enabled = false;
        base.insert_content(shipped_off);

        let mut mine = Mine::default();
        mine.insert_content(mod_item("added", "9"));
        let mut disabled = mod_item("disabled", "1");
        disabled.enabled = false;
        mine.insert_content(disabled);
        let mut sided = mod_item("sided", "1");
        sided.side = Side::Server;
        mine.insert_content(sided);
        mine.insert_content(mod_item("reenabled", "1"));
        mine.insert_content(mod_item("shipped-off", "1"));

        let records = derive(&base, &mine);
        let mut got: Vec<(RecordKind, String)> = records
            .iter()
            .map(|record| (record.kind, record.label.clone()))
            .collect();
        got.sort();
        let mut expected = vec![
            (RecordKind::ContentAdded, "added.jar".to_owned()),
            (RecordKind::ContentRemoved, "removed.jar".to_owned()),
            (RecordKind::ContentDisabled, "disabled.jar".to_owned()),
            (RecordKind::ContentEnabled, "shipped-off.jar".to_owned()),
            (RecordKind::ContentSideChanged, "sided.jar".to_owned()),
        ];
        expected.sort();
        assert_eq!(got, expected);
    }

    #[test]
    fn project_identity_survives_a_renamed_jar() {
        let mut base = baseline();
        base.insert_content(mod_item("a", "1"));
        let mut renamed = mod_item("a", "1");
        renamed.path = "mods/a-renamed.jar".to_owned();
        let mut mine = Mine::default();
        mine.insert_content(renamed);
        assert!(derive(&base, &mine).is_empty());
    }

    #[test]
    fn file_level_records() {
        let mut base = baseline();
        base.insert_file("config/gone.toml", FileItem::from_text("a = 1\n"));
        base.insert_file("config/data.bin", FileItem::opaque("aa", 10));
        let mut mine = Mine::default();
        mine.insert_file("config/new.toml", FileItem::from_text("a = 1\n"));
        mine.insert_file("config/data.bin", FileItem::opaque("bb", 11));
        let records = derive(&base, &mine);
        assert_eq!(
            kinds(&records),
            [
                RecordKind::FileEdited,
                RecordKind::FileRemoved,
                RecordKind::FileAdded
            ]
        );
    }

    #[test]
    fn toml_edits_become_key_records() {
        let mut base = baseline();
        base.insert_file(
            "config/a.toml",
            FileItem::from_text("[a]\nx = 1\ny = 2\n"),
        );
        let mut mine = Mine::default();
        let mut file = FileItem::from_text("[a]\nx = 5\nz = 3\n");
        file.modified = Some(777);
        mine.insert_file("config/a.toml", file);
        let records = derive(&base, &mine);
        assert_eq!(records.len(), 3);
        let by_key: BTreeMap<_, _> = records
            .iter()
            .map(|record| (record.key_path.clone().unwrap(), record))
            .collect();
        assert_eq!(by_key["a.x"].change, Some(ConfigChange::Set));
        assert_eq!(by_key["a.y"].change, Some(ConfigChange::Removed));
        assert_eq!(by_key["a.z"].change, Some(ConfigChange::Added));
        assert_eq!(by_key["a.x"].target_key, "config:config/a.toml#a.x");
        assert_eq!(by_key["a.x"].modified, Some(777));
        assert_eq!(
            by_key["a.x"].before,
            Some(RecordValue::Text {
                text: "1".to_owned(),
                truncated: false
            })
        );
    }

    #[test]
    fn secret_keys_are_masked_but_still_detected() {
        let mut base = baseline();
        base.insert_file(
            "server.properties",
            FileItem::from_text("rcon.password=old\nview-distance=10\n"),
        );
        let mut mine = Mine::default();
        mine.insert_file(
            "server.properties",
            FileItem::from_text("rcon.password=new\nview-distance=10\n"),
        );
        let records = derive(&base, &mine);
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert!(record.detail.masked);
        let (
            Some(RecordValue::Masked { fingerprint: a }),
            Some(RecordValue::Masked { fingerprint: b }),
        ) = (&record.before, &record.after)
        else {
            panic!("values must be masked");
        };
        assert_ne!(a, b);
        assert!(!format!("{record:?}").contains("old"));
    }

    #[test]
    fn plain_text_edits_become_line_records_with_stable_anchors() {
        let mut base = baseline();
        base.insert_file(
            "config/motd.txt",
            FileItem::from_text("one\ntwo\nthree\nfour\nfive\nsix\nseven\n"),
        );
        let mut mine = Mine::default();
        mine.insert_file(
            "config/motd.txt",
            FileItem::from_text("one\nTWO\nthree\nfour\nfive\nsix\nSEVEN\n"),
        );
        let first = derive(&base, &mine);
        let second = derive(&base, &mine);
        assert_eq!(first, second);
        assert_eq!(first.len(), 2);
        assert!(
            first
                .iter()
                .all(|r| r.kind == RecordKind::ConfigLinesChanged)
        );
        assert!(first[0].target_key.starts_with("lines:config/motd.txt@"));
        assert_ne!(first[0].target_key, first[1].target_key);
    }

    #[test]
    fn unparsable_current_files_fall_back_to_lines() {
        let mut base = baseline();
        base.insert_file("config/a.toml", FileItem::from_text("a = 1\n"));
        let mut mine = Mine::default();
        mine.insert_file("config/a.toml", FileItem::from_text("a = = 1\n"));
        let records = derive(&base, &mine);
        assert_eq!(kinds(&records), [RecordKind::ConfigLinesChanged]);
        assert!(records[0].detail.unparsable);
    }

    #[test]
    fn whitespace_only_changes_are_file_edits() {
        let mut base = baseline();
        base.insert_file("config/a.toml", FileItem::from_text("a = 1\n"));
        let mut mine = Mine::default();
        mine.insert_file("config/a.toml", FileItem::from_text("a = 1\r\n"));
        let records = derive(&base, &mine);
        assert_eq!(kinds(&records), [RecordKind::FileEdited]);
    }

    #[test]
    fn scripts_are_whole_file_edits() {
        let mut base = baseline();
        base.insert_file("scripts/a.zs", FileItem::from_text("print(1);\n"));
        let mut mine = Mine::default();
        mine.insert_file("scripts/a.zs", FileItem::from_text("print(2);\n"));
        assert_eq!(kinds(&derive(&base, &mine)), [RecordKind::FileEdited]);
    }

    fn derived_key(key: &str, value: &str) -> DerivedRecord {
        DerivedRecord {
            kind: RecordKind::ConfigKeyChanged,
            area: Area::Config,
            target_key: format!("config:config/a.toml#{key}"),
            path: "config/a.toml".to_owned(),
            key_path: Some(key.to_owned()),
            change: Some(ConfigChange::Set),
            label: key.to_owned(),
            before: Some(RecordValue::text("0")),
            after: Some(RecordValue::text(value)),
            detail: RecordDetail::default(),
            modified: None,
        }
    }

    #[test]
    fn a_record_keeps_its_first_seen_and_disappears_when_it_is_no_longer_derived()
     {
        let first = reconcile(&[], vec![derived_key("a", "1")], "h1", 100);
        assert_eq!(first[0].first_seen, 100);
        assert_eq!(first[0].modified, 100);
        let again = reconcile(&first, vec![derived_key("a", "2")], "h1", 200);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].id, first[0].id);
        assert_eq!(again[0].first_seen, 100);
        assert_eq!(again[0].after, Some(RecordValue::text("2")));
        assert!(reconcile(&again, Vec::new(), "h1", 300).is_empty());
    }

    #[test]
    fn the_journal_is_capped() {
        let derived: Vec<DerivedRecord> = (0..MAX_RECORDS + 10)
            .map(|index| derived_key(&format!("k{index:05}"), "1"))
            .collect();
        assert_eq!(reconcile(&[], derived, "h1", 1).len(), MAX_RECORDS);
    }
}
