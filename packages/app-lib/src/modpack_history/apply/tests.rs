use super::*;
use crate::modpack_history::merge::plan_merge;
use crate::modpack_history::model::{ContentSource, FileItem, PackVersionInfo};
use crate::modpack_history::plan::{Choice, Choices};
use crate::modpack_history::testing::FakeWorkspace;
use crate::modpack_history::workspace::{BaseEffect, Workspace};
use crate::ssh::content::model::ContentKind;
use std::collections::HashMap;

const EFFECT: BaseEffect = BaseEffect {
    overwrites_pack_files: true,
    removes_old_pack_files: true,
};

fn content(project: &str, version: &str) -> ContentItem {
    let mut item =
        ContentItem::new(format!("mods/{project}.jar"), ContentKind::Mod);
    item.project_id = Some(project.to_owned());
    item.version_id = Some(version.to_owned());
    item.source = Some(ContentSource::Modrinth);
    item.sha1 = Some(format!("{project}-{version}"));
    item
}

fn disabled(mut item: ContentItem) -> ContentItem {
    item.enabled = false;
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

fn id_of(item: &ContentItem) -> ContentId {
    item.id()
}

#[test]
fn server_steps_follow_each_row_of_the_merge_table() {
    let base = snapshot(
        vec![
            content("A", "v1"),
            content("B", "v1"),
            content("C", "v1"),
            content("D", "v1"),
            content("E", "v1"),
        ],
        &[],
    );
    let theirs = snapshot(
        vec![
            content("A", "v2"),
            content("B", "v2"),
            content("C", "v2"),
            content("D", "v2"),
            content("F", "v1"),
        ],
        &[],
    );
    let mine = mine_of(
        vec![
            content("A", "v1"),
            disabled(content("B", "v1")),
            content("C", "v9"),
            content("E", "v1"),
            ContentItem::new("mods/zoom.jar", ContentKind::Mod),
        ],
        &[],
    );
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let steps = server_steps(&plan, &theirs, &mine);

    let imported: Vec<&str> =
        steps.import_content.iter().map(String::as_str).collect();
    assert_eq!(imported, ["mods/A.jar", "mods/B.jar", "mods/F.jar"]);
    assert_eq!(steps.remove_content, ["mods/E.jar"]);
    assert_eq!(
        steps.flags,
        [FlagChange {
            path: "mods/B.jar".to_owned(),
            enabled: false,
            side: Side::Both,
        }]
    );
    let pack_content: Vec<&str> =
        steps.pack_content.iter().map(String::as_str).collect();
    assert_eq!(pack_content, ["mods/A.jar", "mods/B.jar", "mods/F.jar"]);
    assert!(
        !steps
            .remove_content
            .iter()
            .any(|path| path == "mods/zoom.jar")
    );
}

#[test]
fn a_side_conflict_keeps_the_users_side_unless_the_devs_is_chosen() {
    let side = |side: Side| {
        let mut item = content("C", "v1");
        item.side = side;
        item
    };
    let base = snapshot(vec![side(Side::Both)], &[]);
    let theirs = snapshot(vec![side(Side::Server)], &[]);
    let mine = mine_of(vec![side(Side::Client)], &[]);
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    assert_eq!(plan.conflicts.len(), 1);
    assert!(server_steps(&plan, &theirs, &mine).flags.is_empty());

    let mut choices = Choices::new();
    choices.insert(plan.conflicts[0].id.clone(), Choice::Theirs);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    let steps = server_steps(&chosen, &theirs, &mine);
    assert_eq!(steps.flags[0].side, Side::Server);
}

#[test]
fn a_version_only_the_user_changed_stays() {
    let base = snapshot(vec![content("C", "v1")], &[]);
    let theirs = snapshot(vec![content("C", "v1")], &[]);
    let mine = mine_of(vec![content("C", "v9")], &[]);
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    assert!(plan.conflicts.is_empty());
    let steps = server_steps(&plan, &theirs, &mine);
    assert!(steps.import_content.is_empty());
}

#[test]
fn a_version_both_changed_keeps_the_users_unless_the_packs_is_chosen() {
    let base = snapshot(vec![content("C", "v1")], &[]);
    let theirs = snapshot(vec![content("C", "v2")], &[]);
    let mine = mine_of(vec![content("C", "v9")], &[]);
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    assert_eq!(plan.conflicts.len(), 1);
    assert!(
        server_steps(&plan, &theirs, &mine)
            .import_content
            .is_empty()
    );

    let mut choices = Choices::new();
    choices.insert(plan.conflicts[0].id.clone(), Choice::Theirs);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    let steps = server_steps(&chosen, &theirs, &mine);
    assert!(steps.import_content.contains("mods/C.jar"));
}

#[test]
fn a_new_file_name_for_a_version_removes_the_old_file() {
    let mut old = content("A", "v1");
    old.path = "mods/A-1.jar".to_owned();
    let mut new = content("A", "v2");
    new.path = "mods/A-2.jar".to_owned();
    let base = snapshot(vec![old.clone()], &[]);
    let theirs = snapshot(vec![new], &[]);
    let mine = mine_of(vec![old], &[]);
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let steps = server_steps(&plan, &theirs, &mine);
    assert_eq!(steps.remove_content, ["mods/A-1.jar"]);
    assert!(steps.import_content.contains("mods/A-2.jar"));
}

#[test]
fn server_steps_for_files_import_remove_write_and_keep() {
    let base = snapshot(
        vec![],
        &[
            ("config/a.txt", "a1\n"),
            ("config/b.txt", "b1\n"),
            ("config/c.txt", "c1\n"),
            ("config/d.txt", "d1\n"),
            ("config/m.toml", "a = 1\nb = 2\n"),
        ],
    );
    let theirs = snapshot(
        vec![],
        &[
            ("config/a.txt", "a2\n"),
            ("config/b.txt", "b1\n"),
            ("config/d.txt", "d2\n"),
            ("config/e.txt", "e1\n"),
            ("config/m.toml", "a = 5\nb = 2\n"),
        ],
    );
    let mine = mine_of(
        vec![],
        &[
            ("config/a.txt", "a1\n"),
            ("config/b.txt", "b edited\n"),
            ("config/c.txt", "c1\n"),
            ("config/d.txt", "d mine\n"),
            ("config/m.toml", "a = 1\nb = 9\n"),
        ],
    );
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let steps = server_steps(&plan, &theirs, &mine);
    let imported: Vec<&str> =
        steps.import_files.iter().map(String::as_str).collect();
    assert_eq!(imported, ["config/a.txt", "config/e.txt"]);
    assert_eq!(steps.remove_files, ["config/c.txt"]);
    assert_eq!(
        steps.write_files.get("config/m.toml").map(String::as_str),
        Some("a = 5\nb = 9\n")
    );
    assert!(!steps.import_files.contains("config/b.txt"));
    assert!(!steps.import_files.contains("config/d.txt"));

    let mut choices = Choices::new();
    choices.insert(plan.conflicts[0].id.clone(), Choice::Theirs);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    assert!(
        server_steps(&chosen, &theirs, &mine)
            .import_files
            .contains("config/d.txt")
    );
}

#[test]
fn the_same_state_gives_no_steps() {
    let state =
        snapshot(vec![content("A", "v1")], &[("config/a.toml", "a = 1\n")]);
    let mine = Mine::from(&state);
    let plan = plan_merge(&state, &state, &mine, &Choices::new());
    assert!(server_steps(&plan, &state, &mine).changes_nothing());
    assert_eq!(
        instance_steps(&plan, &state, &state, &mine),
        InstanceSteps::default()
    );
}

fn instance_fixture() -> (Snapshot, Snapshot, Mine) {
    let base = snapshot(
        vec![content("A", "v1"), content("B", "v1"), content("C", "v1")],
        &[
            ("config/a.toml", "a = 1\nb = 2\n"),
            ("config/p.txt", "p\n"),
            ("config/r.txt", "r\n"),
        ],
    );
    let theirs = snapshot(
        vec![content("A", "v2"), content("B", "v2"), content("C", "v2")],
        &[
            ("config/a.toml", "a = 5\nb = 2\n"),
            ("config/p.txt", "p\n"),
            ("config/r.txt", "r\n"),
        ],
    );
    let mine = mine_of(
        vec![
            disabled(content("A", "v1")),
            content("B", "v7"),
            ContentItem::new("mods/zoom.jar", ContentKind::Mod),
        ],
        &[
            ("config/a.toml", "a = 1\nb = 9\n"),
            ("config/p.txt", "p edited\n"),
            ("config/user.txt", "mine\n"),
        ],
    );
    (base, theirs, mine)
}

#[test]
fn instance_steps_restore_what_the_pack_install_replaced() {
    let (base, theirs, mine) = instance_fixture();
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let steps = instance_steps(&plan, &base, &theirs, &mine);

    assert_eq!(
        steps.restore_files,
        [RestoreFile {
            path: "config/p.txt".to_owned(),
            text: Some("p edited\n".to_owned()),
        }]
    );
    assert_eq!(steps.delete_files, ["config/r.txt"]);
    assert_eq!(
        steps.write_files.get("config/a.toml").map(String::as_str),
        Some("a = 5\nb = 9\n")
    );
    assert!(steps.content.contains(&ContentOp::SetEnabled {
        path: "mods/A.jar".to_owned(),
        enabled: false,
    }));
    assert!(!steps.content.iter().any(|op| matches!(op, ContentOp::SetEnabled { path, .. } if path == "mods/B.jar")));
    assert!(steps.content.contains(&ContentOp::Remove {
        path: "mods/C.jar".to_owned(),
    }));
    assert!(!steps.content.iter().any(
        |op| matches!(op, ContentOp::Remove { path } if path == "mods/zoom.jar")
    ));
}

struct StagedBackup(HashMap<String, Vec<u8>>);

#[async_trait]
impl BackupSource for StagedBackup {
    async fn read(&self, path: &str) -> crate::Result<Option<Vec<u8>>> {
        Ok(self.0.get(path).cloned())
    }
}

#[tokio::test]
async fn the_post_pass_writes_the_users_files_back_over_the_packs() {
    let (base, theirs, mine) = instance_fixture();
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let steps = instance_steps(&plan, &base, &theirs, &mine);

    let workspace = FakeWorkspace::new(EFFECT)
        .with_file("config/a.toml", b"a = 5\nb = 2\n")
        .with_file("config/p.txt", b"p\n")
        .with_file("config/r.txt", b"r\n")
        .with_file("config/user.txt", b"mine\n")
        .with_content(content("A", "v2"))
        .with_content(content("B", "v2"))
        .with_content(content("C", "v2"));
    let backup = StagedBackup(HashMap::from([(
        "config/p.txt".to_owned(),
        b"p edited from the backup\n".to_vec(),
    )]));
    restore_instance_customizations(&workspace, &steps, &backup)
        .await
        .unwrap();

    assert_eq!(
        workspace.file_bytes("config/a.toml").unwrap(),
        b"a = 5\nb = 9\n"
    );
    assert_eq!(
        workspace.file_bytes("config/p.txt").unwrap(),
        b"p edited from the backup\n"
    );
    assert_eq!(workspace.file_bytes("config/r.txt"), None);
    assert_eq!(workspace.file_bytes("config/user.txt").unwrap(), b"mine\n");
    let after = workspace.content().await.unwrap();
    let a = after
        .iter()
        .find(|item| id_of(item) == id_of(&content("A", "v2")))
        .unwrap();
    assert!(!a.enabled);
    assert!(after.iter().all(|item| item.path != "mods/C.jar"));
}

#[tokio::test]
async fn a_file_missing_from_the_backup_falls_back_to_the_text_that_was_read() {
    let (base, theirs, mine) = instance_fixture();
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let steps = instance_steps(&plan, &base, &theirs, &mine);
    let workspace =
        FakeWorkspace::new(EFFECT).with_file("config/p.txt", b"p\n");
    restore_instance_customizations(
        &workspace,
        &steps,
        &StagedBackup(HashMap::new()),
    )
    .await
    .unwrap();
    assert_eq!(workspace.file_bytes("config/p.txt").unwrap(), b"p edited\n");
}

#[tokio::test]
async fn a_file_that_nothing_has_a_copy_of_is_reported() {
    let workspace =
        FakeWorkspace::new(EFFECT).with_file("config/lost.bin", b"pack");
    let steps = InstanceSteps {
        restore_files: vec![RestoreFile {
            path: "config/lost.bin".to_owned(),
            text: None,
        }],
        ..InstanceSteps::default()
    };
    let missing = restore_instance_customizations(
        &workspace,
        &steps,
        &StagedBackup(HashMap::new()),
    )
    .await
    .unwrap();
    assert_eq!(missing, ["config/lost.bin"]);
    assert_eq!(workspace.file_bytes("config/lost.bin").unwrap(), b"pack");
}

fn choosing_the_packs_for_every_kept_item(plan: &MergePlan) -> Choices {
    plan.applied
        .iter()
        .chain(&plan.kept)
        .filter_map(|item| item.choice_id.clone())
        .map(|id| (id, Choice::Theirs))
        .collect()
}

#[test]
fn instance_steps_let_the_pack_win_for_the_items_the_user_gave_up() {
    let (base, theirs, mine) = instance_fixture();
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let choices = choosing_the_packs_for_every_kept_item(&plan);
    assert_eq!(choices.len(), 4);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    let steps = instance_steps(&chosen, &base, &theirs, &mine);

    assert!(steps.restore_files.is_empty());
    assert!(steps.delete_files.is_empty());
    assert!(!steps.content.iter().any(
        |op| matches!(op, ContentOp::Remove { path } if path == "mods/C.jar")
    ));
    assert!(!steps.content.iter().any(|op| matches!(
        op,
        ContentOp::SetEnabled { path, .. } if path == "mods/A.jar"
    )));
}

#[test]
fn server_steps_bring_back_what_the_user_removed_when_the_packs_is_chosen() {
    let base =
        snapshot(vec![content("A", "v1")], &[("config/a.toml", "a = 1\n")]);
    let theirs = base.clone();
    let mine = mine_of(vec![], &[]);
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    let kept = server_steps(&plan, &theirs, &mine);
    assert!(kept.import_content.is_empty());
    assert!(kept.import_files.is_empty());

    let choices = choosing_the_packs_for_every_kept_item(&plan);
    assert_eq!(choices.len(), 2);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    let steps = server_steps(&chosen, &theirs, &mine);
    let imported: Vec<&str> =
        steps.import_content.iter().map(String::as_str).collect();
    assert_eq!(imported, ["mods/A.jar"]);
    let files: Vec<&str> =
        steps.import_files.iter().map(String::as_str).collect();
    assert_eq!(files, ["config/a.toml"]);
}

#[test]
fn server_steps_reset_the_flags_the_user_changed_when_the_packs_is_chosen() {
    let base = snapshot(vec![content("A", "v1")], &[]);
    let theirs = snapshot(vec![content("A", "v2")], &[]);
    let mine = mine_of(vec![disabled(content("A", "v1"))], &[]);
    let plan = plan_merge(&base, &theirs, &mine, &Choices::new());
    assert_eq!(server_steps(&plan, &theirs, &mine).flags.len(), 1);

    let choices = choosing_the_packs_for_every_kept_item(&plan);
    let chosen = plan_merge(&base, &theirs, &mine, &choices);
    let steps = server_steps(&chosen, &theirs, &mine);
    assert!(steps.flags.is_empty());
    assert!(steps.import_content.contains("mods/A.jar"));
}
