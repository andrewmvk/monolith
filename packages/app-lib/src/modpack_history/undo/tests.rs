use super::*;
use crate::modpack_history::journal::{derive, reconcile};
use crate::modpack_history::model::{ContentSource, FileItem, PackVersionInfo};
use crate::ssh::content::model::{ContentKind, Side};

fn content(project: &str, version: &str) -> ContentItem {
    let mut item =
        ContentItem::new(format!("mods/{project}.jar"), ContentKind::Mod);
    item.project_id = Some(project.to_owned());
    item.version_id = Some(version.to_owned());
    item.source = Some(ContentSource::Modrinth);
    item.sha1 = Some(format!("{project}-{version}"));
    item
}

fn snapshot(items: Vec<ContentItem>, files: &[(&str, &str)]) -> Snapshot {
    let mut snapshot = Snapshot::new(PackVersionInfo::new("v"));
    for item in items {
        snapshot.insert_content(item);
    }
    for (path, text) in files {
        snapshot.insert_file(*path, FileItem::from_text(text));
    }
    snapshot
}

fn mine_of(items: Vec<ContentItem>, files: &[(&str, &str)]) -> Mine {
    let mut mine = Mine::default();
    for item in items {
        mine.insert_content(item);
    }
    for (path, text) in files {
        mine.insert_file(*path, FileItem::from_text(text));
    }
    mine
}

fn records(base: &Snapshot, mine: &Mine) -> Vec<Record> {
    reconcile(&[], derive(base, mine), "h", 1)
}

fn find<'a>(
    records: &'a [Record],
    kind: RecordKind,
    path: &str,
    key: Option<&str>,
) -> &'a Record {
    records
        .iter()
        .find(|record| {
            record.kind == kind
                && record.path == path
                && record.key_path.as_deref() == key
        })
        .unwrap_or_else(|| panic!("no {kind:?} record for {path}"))
}

fn content_fixture() -> (Snapshot, Mine) {
    let mut disabled = content("B", "v1");
    disabled.enabled = false;
    let mut sided = content("D", "v1");
    sided.side = Side::Server;
    let base = snapshot(
        vec![content("A", "v1"), content("B", "v1"), content("D", "v1")],
        &[],
    );
    let mine = mine_of(
        vec![
            disabled,
            sided,
            ContentItem::new("mods/zoom.jar", ContentKind::Mod),
        ],
        &[],
    );
    (base, mine)
}

#[test]
fn undoing_content_changes_returns_each_item_to_the_pack() {
    let (base, mine) = content_fixture();
    let all = records(&base, &mine);

    let added = find(&all, RecordKind::ContentAdded, "mods/zoom.jar", None);
    let steps = plan_undo(added, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ContentRemoved);
    assert_eq!(steps.remove_content, ["mods/zoom.jar"]);

    let removed = find(&all, RecordKind::ContentRemoved, "mods/A.jar", None);
    let steps = plan_undo(removed, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ContentRestored);
    assert_eq!(steps.restore_content[0].path, "mods/A.jar");
    assert!(steps.server_steps().import_content.contains("mods/A.jar"));
    assert!(steps.server_needs_pack());
    assert!(!steps.instance_needs_pack());
    assert_eq!(
        steps.instance_steps().unwrap().content,
        [ContentOp::Reinstall {
            path: "mods/A.jar".to_owned(),
            version_id: "v1".to_owned()
        }]
    );

    let disabled = find(&all, RecordKind::ContentDisabled, "mods/B.jar", None);
    let steps = plan_undo(disabled, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ContentEnabled);
    assert_eq!(
        steps.server_steps().flags,
        [FlagChange {
            path: "mods/B.jar".to_owned(),
            enabled: true,
            side: Side::Both
        }]
    );
    assert!(!steps.server_needs_pack());

    let sided = find(&all, RecordKind::ContentSideChanged, "mods/D.jar", None);
    let steps = plan_undo(sided, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ContentSideRestored);
    assert_eq!(steps.flags[0].side, Side::Both);
}

#[test]
fn a_pack_mod_that_cannot_be_reinstalled_is_reported_for_instances() {
    let mut manual = content("M", "v1");
    manual.source = None;
    manual.version_id = None;
    manual.sha512 = Some("s".repeat(128));
    let base = snapshot(vec![manual], &[]);
    let mine = mine_of(Vec::new(), &[]);
    let all = records(&base, &mine);
    let removed = find(&all, RecordKind::ContentRemoved, "mods/M.jar", None);
    let steps = plan_undo(removed, &base, &mine).unwrap();
    assert_eq!(
        steps.instance_steps().unwrap_err(),
        UndoFailure::ContentNotReinstallable
    );
    assert!(steps.server_steps().import_content.contains("mods/M.jar"));
}

#[test]
fn undoing_file_changes_uses_the_baseline_text_or_the_pack() {
    let base = snapshot(
        Vec::new(),
        &[("config/gone.txt", "gone\n"), ("config/edit.txt", "one\n")],
    );
    let mut base = base;
    base.insert_file("config/blob.dat", FileItem::opaque("hash-1", 4));
    let mut mine = mine_of(
        Vec::new(),
        &[("config/edit.txt", "two\n"), ("config/new.txt", "new\n")],
    );
    mine.insert_file("config/blob.dat", FileItem::opaque("hash-2", 4));
    let all = records(&base, &mine);

    let added = find(&all, RecordKind::FileAdded, "config/new.txt", None);
    let steps = plan_undo(added, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::FileRemoved);
    assert_eq!(steps.remove_files, ["config/new.txt"]);

    let removed = find(&all, RecordKind::FileRemoved, "config/gone.txt", None);
    let steps = plan_undo(removed, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::FileRestored);
    assert_eq!(
        steps.write_files.get("config/gone.txt").map(String::as_str),
        Some("gone\n")
    );
    assert!(!steps.server_needs_pack());

    let binary = find(&all, RecordKind::FileEdited, "config/blob.dat", None);
    let steps = plan_undo(binary, &base, &mine).unwrap();
    assert_eq!(steps.pack_files, ["config/blob.dat"]);
    assert!(steps.server_needs_pack());
    assert!(steps.instance_needs_pack());
    assert_eq!(
        steps.instance_steps().unwrap().restore_files,
        [RestoreFile {
            path: "config/blob.dat".to_owned(),
            text: None
        }]
    );
}

const TOML_BASE: &str = "a = 1\nx = 0\nb = 2\ny = 0\nc = 3\nz = 0\n";
const TOML_MINE: &str = "a = 10\nx = 0\ny = 0\nc = 3\nz = 0\nd = 4\n";

#[test]
fn undoing_one_key_changes_only_that_key() {
    let base = snapshot(Vec::new(), &[("config/a.toml", TOML_BASE)]);
    let mine = mine_of(Vec::new(), &[("config/a.toml", TOML_MINE)]);
    let all = records(&base, &mine);

    let set = find(
        &all,
        RecordKind::ConfigKeyChanged,
        "config/a.toml",
        Some("a"),
    );
    let steps = plan_undo(set, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ConfigKeyRestored);
    assert_eq!(
        steps.write_files["config/a.toml"],
        "a = 1\nx = 0\ny = 0\nc = 3\nz = 0\nd = 4\n"
    );

    let removed = find(
        &all,
        RecordKind::ConfigKeyChanged,
        "config/a.toml",
        Some("b"),
    );
    let steps = plan_undo(removed, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ConfigKeyAdded);
    assert_eq!(
        steps.write_files["config/a.toml"],
        "a = 10\nx = 0\nb = 2\ny = 0\nc = 3\nz = 0\nd = 4\n"
    );

    let added = find(
        &all,
        RecordKind::ConfigKeyChanged,
        "config/a.toml",
        Some("d"),
    );
    let steps = plan_undo(added, &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ConfigKeyRemoved);
    assert_eq!(
        steps.write_files["config/a.toml"],
        "a = 10\nx = 0\ny = 0\nc = 3\nz = 0\n"
    );
}

#[test]
fn a_key_that_shares_its_lines_with_other_changes_is_not_undone_alone() {
    let base =
        snapshot(Vec::new(), &[("config/a.toml", "a = 1\nb = 2\nc = 3\n")]);
    let mine =
        mine_of(Vec::new(), &[("config/a.toml", "a = 1\nb = 20\nd = 4\n")]);
    let all = records(&base, &mine);
    let record = find(
        &all,
        RecordKind::ConfigKeyChanged,
        "config/a.toml",
        Some("b"),
    );
    assert_eq!(
        plan_undo(record, &base, &mine).unwrap_err(),
        UndoFailure::KeySharesLinesWithOthers
    );
}

#[test]
fn undoing_a_line_change_in_plain_text_reverts_only_that_hunk() {
    let base_text: String = (1..=12).map(|n| format!("line {n}\n")).collect();
    let mine_text = base_text
        .replace("line 2\n", "line two\n")
        .replace("line 11\n", "line eleven\n");
    let base = snapshot(Vec::new(), &[("config/p.txt", &base_text)]);
    let mine = mine_of(Vec::new(), &[("config/p.txt", &mine_text)]);
    let all = records(&base, &mine);
    let lines: Vec<&Record> = all
        .iter()
        .filter(|record| record.kind == RecordKind::ConfigLinesChanged)
        .collect();
    assert_eq!(lines.len(), 2);
    let steps = plan_undo(lines[0], &base, &mine).unwrap();
    assert_eq!(steps.action, UndoAction::ConfigLinesRestored);
    let rewritten = &steps.write_files["config/p.txt"];
    let line_two = rewritten.contains("line 2\n");
    let line_eleven = rewritten.contains("line 11\n");
    assert!(line_two != line_eleven);
    assert!(
        rewritten.contains("line eleven\n") || rewritten.contains("line two\n")
    );
}

#[test]
fn something_that_is_already_at_the_default_has_nothing_to_undo() {
    let (base, mine) = content_fixture();
    let all = records(&base, &mine);
    let disabled = find(&all, RecordKind::ContentDisabled, "mods/B.jar", None);
    let mut same = mine;
    same.insert_content(content("B", "v1"));
    assert_eq!(
        plan_undo(disabled, &base, &same).unwrap_err(),
        UndoFailure::NothingToUndo
    );
}
