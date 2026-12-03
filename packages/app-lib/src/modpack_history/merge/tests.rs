use super::*;
use crate::modpack_history::model::PackVersionInfo;
use crate::modpack_history::plan::VersionChange;
use crate::ssh::content::model::{ContentKind, Side};

fn mod_item(project: &str, version: &str) -> ContentItem {
    let mut item =
        ContentItem::new(format!("mods/{project}.jar"), ContentKind::Mod);
    item.project_id = Some(project.to_owned());
    item.version_id = Some(version.to_owned());
    item.version_label = Some(version.to_owned());
    item
}

fn id_of(project: &str) -> ContentId {
    mod_item(project, "0").id()
}

fn snapshot(items: &[ContentItem], files: &[(&str, &str)]) -> Snapshot {
    let mut snapshot = Snapshot::new(PackVersionInfo::new("v"));
    for item in items {
        snapshot.insert_content(item.clone());
    }
    for (path, text) in files {
        snapshot.insert_file(*path, FileItem::from_text(text));
    }
    snapshot
}

fn mine_of(items: &[ContentItem], files: &[(&str, &str)]) -> Mine {
    Mine::from(&snapshot(items, files))
}

fn run(base: &Snapshot, theirs: &Snapshot, mine: &Mine) -> MergePlan {
    plan_merge(base, theirs, mine, &Choices::new())
}

fn result_version(plan: &MergePlan, project: &str) -> Option<String> {
    plan.content
        .get(&id_of(project))
        .and_then(Option::as_ref)
        .and_then(|item| item.version_id.clone())
}

fn outcomes(items: &[PlanItem]) -> Vec<Outcome> {
    items.iter().map(|item| item.outcome).collect()
}

fn resolution(plan: &MergePlan, path: &str) -> Option<FileResolution> {
    plan.files.get(path).cloned()
}

#[test]
fn content_pack_updates_an_untouched_item() {
    let plan = run(
        &snapshot(&[mod_item("a", "1")], &[]),
        &snapshot(&[mod_item("a", "2")], &[]),
        &mine_of(&[mod_item("a", "1")], &[]),
    );
    assert_eq!(result_version(&plan, "a").as_deref(), Some("2"));
    assert_eq!(outcomes(&plan.applied), [Outcome::PackUpdated]);
}

#[test]
fn content_pack_updates_and_the_user_flags_stay() {
    let mut disabled = mod_item("a", "1");
    disabled.enabled = false;
    disabled.side = Side::Server;
    let plan = run(
        &snapshot(&[mod_item("a", "1")], &[]),
        &snapshot(&[mod_item("a", "2")], &[]),
        &mine_of(&[disabled], &[]),
    );
    let result = plan.content[&id_of("a")].clone().unwrap();
    assert_eq!(result.version_id.as_deref(), Some("2"));
    assert!(!result.enabled);
    assert_eq!(result.side, Side::Server);
    assert_eq!(outcomes(&plan.applied), [Outcome::YourChangeReapplied]);
    assert!(plan.conflicts.is_empty());
}

#[test]
fn content_the_packs_version_replaces_a_version_the_user_changed() {
    let plan = run(
        &snapshot(&[mod_item("a", "1")], &[]),
        &snapshot(&[mod_item("a", "2")], &[]),
        &mine_of(&[mod_item("a", "3")], &[]),
    );
    assert!(plan.conflicts.is_empty());
    assert_eq!(result_version(&plan, "a").as_deref(), Some("2"));
    assert_eq!(outcomes(&plan.applied), [Outcome::PackUpdated]);
}

#[test]
fn content_user_already_has_the_new_version() {
    let plan = run(
        &snapshot(&[mod_item("a", "1")], &[]),
        &snapshot(&[mod_item("a", "2")], &[]),
        &mine_of(&[mod_item("a", "2")], &[]),
    );
    assert_eq!(result_version(&plan, "a").as_deref(), Some("2"));
    assert!(plan.applied.is_empty());
}

#[test]
fn content_pack_removes_an_untouched_item() {
    let plan = run(
        &snapshot(&[mod_item("a", "1")], &[]),
        &snapshot(&[], &[]),
        &mine_of(&[mod_item("a", "1")], &[]),
    );
    assert_eq!(plan.content[&id_of("a")], None);
    assert_eq!(outcomes(&plan.applied), [Outcome::PackRemoved]);
}

#[test]
fn content_pack_removes_an_item_the_user_changed() {
    let mut changed = mod_item("a", "3");
    changed.enabled = false;
    changed.side = Side::Client;
    let plan = run(
        &snapshot(&[mod_item("a", "1")], &[]),
        &snapshot(&[], &[]),
        &mine_of(&[changed], &[]),
    );
    assert_eq!(plan.content[&id_of("a")], None);
    assert!(plan.applied.is_empty());
    let kinds: Vec<RecordKind> =
        plan.not_applicable.iter().map(|entry| entry.kind).collect();
    assert_eq!(
        kinds,
        [RecordKind::ContentDisabled, RecordKind::ContentSideChanged]
    );
    assert!(
        plan.not_applicable
            .iter()
            .all(|entry| entry.reason
                == NotApplicableReason::TargetRemovedByPack)
    );
}

#[test]
fn content_user_removal_stays_when_the_pack_keeps_or_updates_the_item() {
    for theirs_version in ["1", "2"] {
        let plan = run(
            &snapshot(&[mod_item("a", "1")], &[]),
            &snapshot(&[mod_item("a", theirs_version)], &[]),
            &mine_of(&[], &[]),
        );
        assert_eq!(plan.content[&id_of("a")], None);
        assert_eq!(outcomes(&plan.kept), [Outcome::YourRemovalKept]);
    }
}

#[test]
fn content_pack_adds_an_item_the_user_has() {
    let same = run(
        &snapshot(&[], &[]),
        &snapshot(&[mod_item("a", "1")], &[]),
        &mine_of(&[mod_item("a", "1")], &[]),
    );
    assert_eq!(outcomes(&same.applied), [Outcome::Superseded]);
    assert!(same.conflicts.is_empty());

    let other = run(
        &snapshot(&[], &[]),
        &snapshot(&[mod_item("a", "1")], &[]),
        &mine_of(&[mod_item("a", "2")], &[]),
    );
    assert!(other.conflicts.is_empty());
    assert_eq!(result_version(&other, "a").as_deref(), Some("1"));
}

#[test]
fn content_pack_adds_an_item_the_user_does_not_have() {
    let plan = run(
        &snapshot(&[], &[]),
        &snapshot(&[mod_item("a", "1")], &[]),
        &mine_of(&[], &[]),
    );
    assert_eq!(result_version(&plan, "a").as_deref(), Some("1"));
    assert_eq!(outcomes(&plan.applied), [Outcome::PackAdded]);
}

#[test]
fn content_user_added_items_are_kept_and_counted_on_a_platform_change() {
    let base = snapshot(&[], &[]);
    let mut theirs = snapshot(&[], &[]);
    theirs.version.game_version = Some("1.21".to_owned());
    let mut base_with_version = base.clone();
    base_with_version.version.game_version = Some("1.20".to_owned());
    let mine = mine_of(&[mod_item("mine", "1")], &[]);
    let plan = run(&base_with_version, &theirs, &mine);
    assert_eq!(result_version(&plan, "mine").as_deref(), Some("1"));
    assert_eq!(outcomes(&plan.kept), [Outcome::YourChangeKept]);
    assert_eq!(
        plan.platform_change.game_version,
        Some(VersionChange {
            from: Some("1.20".to_owned()),
            to: Some("1.21".to_owned())
        })
    );
    assert!(
        plan.warnings
            .contains(&PreviewWarning::UncheckedAdded { count: 1 })
    );

    let quiet = run(&base, &snapshot(&[], &[]), &mine);
    assert!(quiet.warnings.is_empty());
}

#[test]
fn content_side_conflict_defaults_to_mine() {
    let mut base = mod_item("a", "1");
    base.side = Side::Both;
    let mut theirs = mod_item("a", "1");
    theirs.side = Side::Server;
    let mut mine = mod_item("a", "1");
    mine.side = Side::Client;
    let plan = run(
        &snapshot(&[base], &[]),
        &snapshot(&[theirs], &[]),
        &mine_of(&[mine], &[]),
    );
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].mine.text.as_deref(), Some("client"));
    assert_eq!(
        plan.content[&id_of("a")].clone().unwrap().side,
        Side::Client
    );
}

#[test]
fn content_unavailable_pack_items_are_ignored() {
    let mut manual = mod_item("a", "1");
    manual.unavailable = true;
    let plan = run(
        &snapshot(&[], &[]),
        &snapshot(&[manual], &[]),
        &mine_of(&[], &[]),
    );
    assert!(plan.content.is_empty());
    assert!(plan.applied.is_empty());
}

#[test]
fn files_pack_changes_a_file_the_user_did_not_edit() {
    let plan = run(
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &snapshot(&[], &[("config/a.toml", "a = 2\n")]),
        &mine_of(&[], &[("config/a.toml", "a = 1\n")]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Pack)
    );
    assert_eq!(outcomes(&plan.applied), [Outcome::PackUpdated]);
}

#[test]
fn files_user_edit_is_kept_when_the_pack_did_not_change_it() {
    let plan = run(
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &mine_of(&[], &[("config/a.toml", "a = 5\n")]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Keep)
    );
    assert_eq!(outcomes(&plan.kept), [Outcome::YourChangeKept]);
}

#[test]
fn files_both_edited_text_files_merge_by_lines() {
    let plan = run(
        &snapshot(&[], &[("config/a.toml", "[a]\nx = 1\ny = 2\n")]),
        &snapshot(&[], &[("config/a.toml", "[a]\nx = 5\ny = 2\n")]),
        &mine_of(&[], &[("config/a.toml", "[a]\nx = 1\ny = 7\n")]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Write {
            text: "[a]\nx = 5\ny = 7\n".to_owned()
        })
    );
    assert!(plan.conflicts.is_empty());
    assert_eq!(plan.applied.len(), 1);
    assert_eq!(plan.applied[0].key_path.as_deref(), Some("a.x"));
    assert_eq!(plan.applied[0].area, Area::Config);
}

#[test]
fn files_both_edited_binary_files_conflict_with_a_default_of_mine() {
    let mut base = Snapshot::new(PackVersionInfo::new("v"));
    base.insert_file("config/a.bin", FileItem::opaque("h1", 1));
    let mut theirs = Snapshot::new(PackVersionInfo::new("v"));
    theirs.insert_file("config/a.bin", FileItem::opaque("h2", 1));
    let mut mine = Mine::default();
    mine.insert_file("config/a.bin", FileItem::opaque("h3", 1));
    let plan = run(&base, &theirs, &mine);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(
        resolution(&plan, "config/a.bin"),
        Some(FileResolution::Keep)
    );
    let mut choices = Choices::new();
    choices.insert(plan.conflicts[0].id.clone(), Choice::Theirs);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    assert_eq!(
        resolution(&chosen, "config/a.bin"),
        Some(FileResolution::Pack)
    );
}

#[test]
fn files_pack_removes_a_file_the_user_did_not_edit() {
    let plan = run(
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &snapshot(&[], &[]),
        &mine_of(&[], &[("config/a.toml", "a = 1\n")]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Remove)
    );
    assert_eq!(outcomes(&plan.applied), [Outcome::PackRemoved]);
}

#[test]
fn files_pack_removes_a_file_the_user_edited_so_it_becomes_the_users() {
    let plan = run(
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &snapshot(&[], &[]),
        &mine_of(&[], &[("config/a.toml", "a = 9\n")]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Keep)
    );
    assert_eq!(outcomes(&plan.kept), [Outcome::YourChangeKept]);
    assert_eq!(
        plan.kept[0].kind,
        PlanItemKind::Record(RecordKind::FileAdded)
    );
}

#[test]
fn files_pack_adds_a_file() {
    let plan = run(
        &snapshot(&[], &[]),
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &mine_of(&[], &[]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Pack)
    );
    assert_eq!(outcomes(&plan.applied), [Outcome::PackAdded]);

    let same = run(
        &snapshot(&[], &[]),
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &mine_of(&[], &[("config/a.toml", "a = 1\n")]),
    );
    assert_eq!(
        resolution(&same, "config/a.toml"),
        Some(FileResolution::Keep)
    );
    assert!(same.conflicts.is_empty());
}

#[test]
fn files_pack_adds_a_path_the_user_added_with_other_content() {
    let plan = run(
        &snapshot(&[], &[]),
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &mine_of(&[], &[("config/a.toml", "a = 2\n")]),
    );
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].key_path.as_deref(), Some("a"));
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Keep)
    );
}

#[test]
fn files_user_removal_stays_when_the_pack_did_not_change_the_file() {
    let plan = run(
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &snapshot(&[], &[("config/a.toml", "a = 1\n")]),
        &mine_of(&[], &[]),
    );
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Keep)
    );
    assert_eq!(outcomes(&plan.kept), [Outcome::YourRemovalKept]);
}

#[test]
fn files_user_removal_against_a_pack_change_conflicts() {
    let base = snapshot(&[], &[("config/a.toml", "a = 1\n")]);
    let theirs = snapshot(&[], &[("config/a.toml", "a = 2\n")]);
    let mine = mine_of(&[], &[]);
    let plan = run(&base, &theirs, &mine);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Keep)
    );
    assert!(plan.conflicts[0].mine.text.is_none());
    let mut choices = Choices::new();
    choices.insert(plan.conflicts[0].id.clone(), Choice::Theirs);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    assert_eq!(
        resolution(&chosen, "config/a.toml"),
        Some(FileResolution::Pack)
    );
}

#[test]
fn files_user_added_files_are_kept() {
    let plan = run(
        &snapshot(&[], &[]),
        &snapshot(&[], &[]),
        &mine_of(&[], &[("config/own.toml", "a = 1\n")]),
    );
    assert_eq!(outcomes(&plan.kept), [Outcome::YourChangeKept]);
    assert_eq!(
        plan.kept[0].kind,
        PlanItemKind::Record(RecordKind::FileAdded)
    );
}

fn merge_one(
    path: &str,
    base: &str,
    theirs: &str,
    mine: &str,
    choices: &Choices,
) -> MergePlan {
    plan_merge(
        &snapshot(&[], &[(path, base)]),
        &snapshot(&[], &[(path, theirs)]),
        &mine_of(&[], &[(path, mine)]),
        choices,
    )
}

#[test]
fn text_key_conflict_is_labelled_with_the_key_and_takes_a_choice() {
    let path = "config/a.toml";
    let base = "[a]\nx = 1\ny = 2\n";
    let theirs = "[a]\nx = 5\ny = 2\n";
    let mine = "[a]\nx = 6\ny = 2\n";
    let plan = merge_one(path, base, theirs, mine, &Choices::new());
    assert_eq!(plan.conflicts.len(), 1);
    let conflict = &plan.conflicts[0];
    assert_eq!(conflict.key_path.as_deref(), Some("a.x"));
    assert_eq!(conflict.label, "a.x");
    assert_eq!(conflict.base.text.as_deref(), Some("1"));
    assert_eq!(conflict.theirs.text.as_deref(), Some("5"));
    assert_eq!(conflict.mine.text.as_deref(), Some("6"));
    assert_eq!(resolution(&plan, path), Some(FileResolution::Keep));

    let mut choices = Choices::new();
    choices.insert(conflict.id.clone(), Choice::Theirs);
    let chosen = merge_one(path, base, theirs, mine, &choices);
    assert_eq!(resolution(&chosen, path), Some(FileResolution::Pack));
}

#[test]
fn text_conflict_ids_are_stable_between_runs() {
    let base = "a = 1\nb = 2\nc = 3\n";
    let theirs = "a = 5\nb = 2\nc = 7\n";
    let mine = "a = 6\nb = 2\nc = 8\n";
    let first = merge_one("config/x.toml", base, theirs, mine, &Choices::new());
    let second =
        merge_one("config/x.toml", base, theirs, mine, &Choices::new());
    assert_eq!(first, second);
    assert_eq!(first.conflicts.len(), 2);
    assert_ne!(first.conflicts[0].id, first.conflicts[1].id);
}

#[test]
fn text_key_the_pack_removed_and_the_user_edited_conflicts() {
    let plan = merge_one(
        "config/a.toml",
        "[a]\nx = 1\ny = 2\n",
        "[a]\ny = 2\n",
        "[a]\nx = 9\ny = 2\n",
        &Choices::new(),
    );
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].key_path.as_deref(), Some("a.x"));
    assert!(plan.conflicts[0].theirs.text.is_none());
    assert_eq!(plan.conflicts[0].mine.text.as_deref(), Some("9"));
    assert_eq!(
        resolution(&plan, "config/a.toml"),
        Some(FileResolution::Keep)
    );
}

#[test]
fn text_clean_merge_that_breaks_the_keys_becomes_a_file_conflict() {
    let base = "{\n  \"a\": {\n    \"v\": 1\n  }\n}\n";
    let theirs = "{\n  \"c\": {\n    \"v\": 1\n  }\n}\n";
    let mine = "{\n  \"a\": {\n    \"v\": 5\n  }\n}\n";
    let plan = merge_one("config/a.json", base, theirs, mine, &Choices::new());
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].area, Area::File);
    assert_eq!(
        resolution(&plan, "config/a.json"),
        Some(FileResolution::Keep)
    );
}

#[test]
fn text_two_inserted_entries_that_duplicate_a_key_become_a_file_conflict() {
    let base = "{\n  \"a\": 1,\n  \"c\": 2\n}\n";
    let theirs = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 2\n}\n";
    let mine = "{\n  \"b\": 3,\n  \"a\": 1,\n  \"c\": 2\n}\n";
    let plan = merge_one("config/a.json", base, theirs, mine, &Choices::new());
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(
        resolution(&plan, "config/a.json"),
        Some(FileResolution::Keep)
    );
}

#[test]
fn text_json_with_comments_merges_clean_changes() {
    let base = "// c\n{\n  \"a\": 1,\n  \"b\": 2,\n}\n";
    let theirs = "// c\n{\n  \"a\": 9,\n  \"b\": 2,\n}\n";
    let mine = "// c\n{\n  \"a\": 1,\n  \"b\": 3,\n}\n";
    let plan = merge_one("config/a.json5", base, theirs, mine, &Choices::new());
    assert!(plan.conflicts.is_empty());
    assert_eq!(
        resolution(&plan, "config/a.json5"),
        Some(FileResolution::Write {
            text: "// c\n{\n  \"a\": 9,\n  \"b\": 3,\n}\n".to_owned()
        })
    );
}

#[test]
fn text_merge_keeps_the_users_line_ending_style() {
    let base = "a = 1\r\nb = 2\r\nc = 3\r\n";
    let theirs = "a = 9\nb = 2\nc = 3\n";
    let mine = "a = 1\r\nb = 2\r\nc = 4\r\n";
    let plan = merge_one("config/a.txt", base, theirs, mine, &Choices::new());
    assert_eq!(
        resolution(&plan, "config/a.txt"),
        Some(FileResolution::Write {
            text: "a = 9\r\nb = 2\r\nc = 4\r\n".to_owned()
        })
    );
}

#[test]
fn text_plain_conflicts_are_labelled_with_line_ranges() {
    let plan = merge_one(
        "config/motd.txt",
        "one\ntwo\nthree\n",
        "one\nTWO\nthree\n",
        "one\ntwo!\nthree\n",
        &Choices::new(),
    );
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].label, "motd.txt lines 2-2");
    assert_eq!(plan.conflicts[0].key_path, None);
    assert_eq!(plan.conflicts[0].area, Area::File);
    assert_eq!(plan.conflicts[0].theirs.text.as_deref(), Some("TWO"));
    assert_eq!(plan.conflicts[0].mine.text.as_deref(), Some("two!"));
}

#[test]
fn text_secret_conflicts_show_no_values() {
    let plan = merge_one(
        "server.properties",
        "rcon.password=a\nport=1\n",
        "rcon.password=b\nport=1\n",
        "rcon.password=c\nport=1\n",
        &Choices::new(),
    );
    assert_eq!(plan.conflicts.len(), 1);
    let conflict = &plan.conflicts[0];
    assert!(
        conflict.base.masked && conflict.theirs.masked && conflict.mine.masked
    );
    let shown = format!("{conflict:?}");
    assert!(!shown.contains("=b") && !shown.contains("=c"));
}

#[test]
fn text_more_than_fifty_hunks_make_the_file_one_conflict() {
    let base: String = (0..120).map(|i| format!("l{i}\n")).collect();
    let edit = |suffix: &str| -> String {
        (0..120)
            .map(|i| {
                if i % 2 == 0 {
                    format!("l{i}{suffix}\n")
                } else {
                    format!("l{i}\n")
                }
            })
            .collect()
    };
    let plan = merge_one(
        "config/a.txt",
        &base,
        &edit("-t"),
        &edit("-m"),
        &Choices::new(),
    );
    assert_eq!(plan.conflicts.len(), 1);
}

#[test]
fn text_yaml_merges_by_lines_without_a_value_check() {
    let base = "a: 1\nb: 2\n";
    let theirs = "a: 9\nb: 2\n";
    let mine = "a: 1\nb: 3\n";
    let plan = merge_one("config/a.yml", base, theirs, mine, &Choices::new());
    assert!(plan.conflicts.is_empty());
    assert_eq!(
        resolution(&plan, "config/a.yml"),
        Some(FileResolution::Write {
            text: "a: 9\nb: 3\n".to_owned()
        })
    );
    assert_eq!(plan.applied.len(), 1);
    assert_eq!(plan.applied[0].key_path, None);
}

#[test]
fn scripts_are_not_line_merged() {
    let plan = merge_one(
        "scripts/a.zs",
        "a\nb\nc\n",
        "A\nb\nc\n",
        "a\nb\nC\n",
        &Choices::new(),
    );
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(
        resolution(&plan, "scripts/a.zs"),
        Some(FileResolution::Keep)
    );
}

#[test]
fn files_a_whole_file_conflict_masks_a_file_with_a_secret_line() {
    let base =
        snapshot(&[], &[("server.properties", "rcon.password=a\nport=1\n")]);
    let theirs =
        snapshot(&[], &[("server.properties", "rcon.password=b\nport=2\n")]);
    let mine = mine_of(&[], &[]);
    let plan = run(&base, &theirs, &mine);
    assert_eq!(plan.conflicts.len(), 1);
    let conflict = &plan.conflicts[0];
    assert!(conflict.theirs.masked);
    assert!(conflict.theirs.text.is_none());
    assert!(!format!("{conflict:?}").contains("=b"));
}

#[test]
fn content_a_manual_download_the_user_supplied_is_pack_content_not_an_addition()
{
    let mut manual = mod_item("m", "1");
    manual.unavailable = true;
    let base = snapshot(&[manual.clone()], &[]);
    let mine = mine_of(&[mod_item("m", "1")], &[]);

    let still_listed = snapshot(&[manual], &[]);
    let plan = run(&base, &still_listed, &mine);
    assert!(plan.kept.is_empty());
    assert!(plan.applied.is_empty());
    assert!(plan.content.is_empty());

    let dropped = snapshot(&[], &[]);
    let plan = run(&base, &dropped, &mine);
    assert!(plan.kept.is_empty());
    assert_eq!(outcomes(&plan.applied), [Outcome::PackRemoved]);
    assert_eq!(plan.content[&id_of("m")], None);
}
