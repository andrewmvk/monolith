use super::test_support::{FixturePackSource, file_link, instance_owner};
use super::*;
use crate::api::instance::InstanceWorkspace;
use crate::install::InstallRequest;
use crate::modpack_history::apply::{
    BackupSource, InstanceSteps, instance_steps,
    restore_instance_customizations,
};
use crate::modpack_history::model::{
    ContentItem, ContentSource, PackSourceKind, Record, RecordKind,
};
use crate::modpack_history::plan::Choices;
use crate::modpack_history::testing::{
    FakeWorkspace, listed_file, pack_index, pool_with_owners, write_pack,
};
use crate::modpack_history::workspace::{BaseEffect, ContentOp};
use crate::state::modpack_history::{active_history, load_baseline};

const EFFECT: BaseEffect = BaseEffect {
    overwrites_pack_files: true,
    removes_old_pack_files: true,
};
const A_V1: &str = "a = 1\nb = 2\nc = 3\n";
const A_V2: &str = "a = 10\nb = 2\nc = 3\n";

fn pack(
    version: &str,
    a: &str,
    extra: Option<(&str, &str)>,
) -> tempfile::TempPath {
    let mut index = pack_index(vec![listed_file(
        "mods/sodium.jar",
        &"a".repeat(40),
        "AANobbMI",
        "v1",
    )]);
    index["versionId"] = version.into();
    let mut entries = vec![
        ("overrides/config/a.toml", a.as_bytes().to_vec()),
        ("overrides/config/plain.txt", b"one\n".to_vec()),
        ("overrides/config/kept.txt", b"kept\n".to_vec()),
    ];
    if version == "1.0.0" {
        entries.push((
            "overrides/config/gone.txt",
            b"gone
"
            .to_vec(),
        ));
    }
    if let Some((path, text)) = extra {
        entries.push((path, text.as_bytes().to_vec()));
    }
    write_pack(&index, &entries)
}

fn write(root: &std::path::Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn read(root: &std::path::Path, path: &str) -> Option<String> {
    std::fs::read_to_string(root.join(path)).ok()
}

#[test]
fn a_stored_install_request_without_the_new_field_still_loads() {
    let stored = r#"{"type":"install_pack_to_existing_instance","instance_id":"i1","location":{"type":"fromFile","path":"C:/packs/a.mrpack"}}"#;
    let request: InstallRequest = serde_json::from_str(stored).unwrap();
    let InstallRequest::InstallPackToExistingInstance {
        instance_id,
        customization,
        post_install_edit,
        ..
    } = request
    else {
        panic!("the request keeps its kind");
    };
    assert_eq!(instance_id, "i1");
    assert!(customization.is_none());
    assert!(post_install_edit.is_none());
}

struct InstalledPack {
    root: tempfile::TempDir,
    staging: tempfile::TempDir,
}

fn simulate_the_job_up_to_the_post_pass(
    installed: &InstalledPack,
    steps: &InstanceSteps,
) {
    let live = installed.root.path();
    let staged = crate::install::recovery::staged_instance_root(
        installed.staging.path(),
    );
    for file in &steps.restore_files {
        if let Some(text) = read(live, &file.path) {
            write(&staged, &file.path, &text);
        }
    }
    for path in ["config/a.toml", "config/plain.txt", "config/gone.txt"] {
        std::fs::remove_file(live.join(path)).ok();
    }
    write(live, "config/a.toml", A_V2);
    write(live, "config/plain.txt", "one\n");
    write(live, "config/kept.txt", "kept\n");
    write(live, "config/new.toml", "n = 1\n");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_instance_post_pass_restores_the_users_files_over_the_new_pack() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let link = OwnerLink::Pack(file_link("Pack"));
    let installed = InstalledPack {
        root: tempfile::tempdir().unwrap(),
        staging: tempfile::tempdir().unwrap(),
    };
    let live = installed.root.path();
    write(live, "config/a.toml", A_V1);
    write(live, "config/plain.txt", "one\n");
    write(live, "config/gone.txt", "gone\n");
    write(live, "config/kept.txt", "kept\n");
    let first = pack("1.0.0", A_V1, None);
    capture_pack(&owner, &file_link("Pack"), &first, Vec::new(), 10, &pool)
        .await
        .unwrap()
        .unwrap();
    let baseline_history =
        active_history(&owner, &pool).await.unwrap().unwrap();
    let baseline = load_baseline(&baseline_history, &pool)
        .await
        .unwrap()
        .unwrap();
    let content: Vec<ContentItem> =
        baseline.content.values().cloned().collect();

    write(live, "config/a.toml", "a = 1\nb = 20\nc = 3\n");
    write(live, "config/plain.txt", "user edited\n");
    std::fs::remove_file(live.join("config/kept.txt")).unwrap();
    write(live, "config/user.toml", "mine = true\n");

    let second = pack(
        "2.0.0",
        A_V2,
        Some(("overrides/config/new.toml", "n = 1\n")),
    );
    let workspace = InstanceWorkspace::new(live.to_path_buf(), content);
    let merge = gather_merge(
        &owner,
        &link,
        &workspace,
        &FixturePackSource { path: None },
        &NewPack {
            path: second.to_path_buf(),
            link: file_link("Pack"),
            identities: Vec::new(),
        },
        20,
        &pool,
    )
    .await
    .unwrap();
    assert!(!merge.journal_is_empty());
    let plan = merge.plan(&Choices::new());
    assert!(plan.conflicts.is_empty());
    let steps = instance_steps(&plan, &merge.base, &merge.theirs, &merge.mine);

    simulate_the_job_up_to_the_post_pass(&installed, &steps);
    assert_eq!(read(live, "config/plain.txt").as_deref(), Some("one\n"));
    assert!(read(live, "config/kept.txt").is_some());

    restore_with(&workspace, &steps, Some(installed.staging.path()))
        .await
        .unwrap();

    assert_eq!(
        read(live, "config/a.toml").as_deref(),
        Some("a = 10\nb = 20\nc = 3\n")
    );
    assert_eq!(
        read(live, "config/plain.txt").as_deref(),
        Some("user edited\n")
    );
    assert_eq!(read(live, "config/kept.txt"), None);
    assert_eq!(read(live, "config/gone.txt"), None);
    assert_eq!(read(live, "config/new.toml").as_deref(), Some("n = 1\n"));
    assert_eq!(
        read(live, "config/user.toml").as_deref(),
        Some("mine = true\n")
    );

    let history_id = merge.history.id.clone();
    capture_pack(&owner, &file_link("Pack"), &second, Vec::new(), 30, &pool)
        .await
        .unwrap()
        .unwrap();
    refresh_records(&history_id, &workspace, 40, &pool)
        .await
        .unwrap();
    let records =
        crate::state::modpack_history::list_records(&history_id, &pool)
            .await
            .unwrap();
    assert!(records.iter().any(|record| {
        record.kind == RecordKind::ConfigLinesChanged
            && record.path == "config/plain.txt"
    }));
    assert!(records.iter().any(|record| {
        record.kind == RecordKind::FileAdded
            && record.path == "config/user.toml"
    }));
    assert!(records.iter().any(|record| {
        record.kind == RecordKind::FileRemoved
            && record.path == "config/kept.txt"
    }));
    let after = active_history(&owner, &pool).await.unwrap().unwrap();
    assert_eq!(after.version.unwrap().label.as_deref(), Some("2.0.0"));
}

const BLOB: [u8; 4] = [0, 159, 146, 150];

fn blob_pack() -> tempfile::TempPath {
    let mut index = pack_index(vec![listed_file(
        "mods/sodium.jar",
        &"a".repeat(40),
        "AANobbMI",
        "v1",
    )]);
    index["versionId"] = "1.0.0".into();
    write_pack(
        &index,
        &[
            ("overrides/config/a.toml", A_V1.as_bytes().to_vec()),
            ("overrides/config/plain.txt", b"one\n".to_vec()),
            ("overrides/config/blob.dat", BLOB.to_vec()),
        ],
    )
}

async fn undo_steps_for(
    pool: &sqlx::SqlitePool,
    workspace: &dyn Workspace,
    pick: impl Fn(&Record) -> bool,
) -> crate::modpack_history::undo::UndoSteps {
    let history = active_history(&instance_owner(), pool)
        .await
        .unwrap()
        .unwrap();
    let reconciled = reconcile_history_full(&history, workspace, 20, pool)
        .await
        .unwrap();
    let record = reconciled
        .records
        .iter()
        .find(|record| pick(record))
        .expect("the record exists");
    crate::modpack_history::undo::plan_undo(
        record,
        &reconciled.baseline,
        &reconciled.mine,
    )
    .expect("the change can be undone")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undoing_file_changes_works_on_an_instance_folder() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let root = tempfile::tempdir().unwrap();
    let live = root.path();
    write(live, "config/a.toml", A_V1);
    write(live, "config/plain.txt", "one\n");
    std::fs::write(live.join("config/blob.dat"), BLOB).unwrap();
    let pack = blob_pack();
    capture_pack(&owner, &file_link("Pack"), &pack, Vec::new(), 10, &pool)
        .await
        .unwrap()
        .unwrap();
    let history = active_history(&owner, &pool).await.unwrap().unwrap();
    let content: Vec<ContentItem> = load_baseline(&history, &pool)
        .await
        .unwrap()
        .unwrap()
        .content
        .values()
        .cloned()
        .collect();
    let workspace = InstanceWorkspace::new(live.to_path_buf(), content);
    let source = PackFiles {
        path: pack.to_path_buf(),
    };

    write(live, "config/own.toml", "mine = 1\n");
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::FileAdded && record.path == "config/own.toml"
    })
    .await;
    restore_instance_customizations(
        &workspace,
        &steps.instance_steps().unwrap(),
        &source,
    )
    .await
    .unwrap();
    assert_eq!(read(live, "config/own.toml"), None);

    std::fs::remove_file(live.join("config/plain.txt")).unwrap();
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::FileRemoved
            && record.path == "config/plain.txt"
    })
    .await;
    restore_instance_customizations(
        &workspace,
        &steps.instance_steps().unwrap(),
        &source,
    )
    .await
    .unwrap();
    assert_eq!(read(live, "config/plain.txt").as_deref(), Some("one\n"));

    std::fs::write(live.join("config/blob.dat"), [1, 2, 3, 4]).unwrap();
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::FileEdited
            && record.path == "config/blob.dat"
    })
    .await;
    restore_instance_customizations(
        &workspace,
        &steps.instance_steps().unwrap(),
        &source,
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(live.join("config/blob.dat")).unwrap(), BLOB);

    write(live, "config/a.toml", "a = 1\nb = 20\nc = 3\n");
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::ConfigKeyChanged
            && record.key_path.as_deref() == Some("b")
    })
    .await;
    restore_instance_customizations(
        &workspace,
        &steps.instance_steps().unwrap(),
        &source,
    )
    .await
    .unwrap();
    assert_eq!(read(live, "config/a.toml").as_deref(), Some(A_V1));

    assert_eq!(source.read("config/not-there.txt").await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undoing_content_changes_works_on_an_instance() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let pack = blob_pack();
    capture_pack(&owner, &file_link("Pack"), &pack, Vec::new(), 10, &pool)
        .await
        .unwrap()
        .unwrap();
    let history = active_history(&owner, &pool).await.unwrap().unwrap();
    let baseline: Vec<ContentItem> = load_baseline(&history, &pool)
        .await
        .unwrap()
        .unwrap()
        .content
        .values()
        .cloned()
        .collect();
    let sodium = baseline
        .iter()
        .find(|item| item.path == "mods/sodium.jar")
        .unwrap()
        .clone();
    let zoom = ContentItem::new(
        "mods/zoom.jar",
        crate::ssh::content::model::ContentKind::Mod,
    );
    let empty = tempfile::tempdir().unwrap();
    let nothing = PackFiles {
        path: empty.path().join("none.mrpack"),
    };

    let workspace = FakeWorkspace::new(EFFECT)
        .with_content(sodium.clone())
        .with_content(zoom);
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::ContentAdded
            && record.path == "mods/zoom.jar"
    })
    .await;
    restore_instance_customizations(
        &workspace,
        &steps.instance_steps().unwrap(),
        &nothing,
    )
    .await
    .unwrap();
    let left = workspace.content().await.unwrap();
    assert!(left.iter().all(|item| item.path != "mods/zoom.jar"));

    let mut disabled = sodium.clone();
    disabled.enabled = false;
    let workspace = FakeWorkspace::new(EFFECT).with_content(disabled);
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::ContentDisabled
    })
    .await;
    restore_instance_customizations(
        &workspace,
        &steps.instance_steps().unwrap(),
        &nothing,
    )
    .await
    .unwrap();
    assert!(workspace.content().await.unwrap()[0].enabled);

    let workspace = FakeWorkspace::new(EFFECT);
    let steps = undo_steps_for(&pool, &workspace, |record| {
        record.kind == RecordKind::ContentRemoved
    })
    .await;
    assert_eq!(
        steps.instance_steps().unwrap().content,
        [ContentOp::Reinstall {
            path: "mods/sodium.jar".to_owned(),
            version_id: "v1".to_owned()
        }]
    );
}

fn curseforge_pack(
    file_id: &str,
    version: &str,
    mod_file: &str,
) -> tempfile::TempPath {
    let mut index = serde_json::json!({
        "game": "minecraft",
        "formatVersion": 1,
        "versionId": version,
        "name": "Cursed Pack",
        "files": [{
            "path": "mods/jei.jar",
            "hashes": {"sha1": "e".repeat(40), "sha512": "b".repeat(128)},
            "downloads": [format!("https://edge.forgecdn.net/files/1/{mod_file}")],
            "fileSize": 10,
        }],
        "dependencies": {"minecraft": "1.20.1", "forge": "47.1.0"},
    });
    index["versionId"] = version.into();
    let reference = serde_json::json!({
        "project_id": "cf:10",
        "file_id": file_id,
        "files": [
            {
                "path": "mods/jei.jar",
                "sha1": "e".repeat(40),
                "source": "curseforge",
                "project_id": "cf:55",
                "version_id": "cf:555",
                "version_label": null,
                "available": true
            },
            {
                "path": "mods/manual.jar",
                "sha1": null,
                "source": "curseforge",
                "project_id": "cf:56",
                "version_id": "cf:556",
                "version_label": null,
                "available": false
            },
            {
                "path": "../escape.jar",
                "sha1": "not-a-hash",
                "source": "curseforge",
                "project_id": "cf:57",
                "version_id": null,
                "version_label": null,
                "available": true
            }
        ]
    });
    write_pack(
        &index,
        &[
            (
                crate::curseforge::modpack::REFERENCE_ENTRY,
                serde_json::to_vec(&reference).unwrap(),
            ),
            ("overrides/config/a.toml", A_V1.as_bytes().to_vec()),
        ],
    )
}

fn curseforge_link_of(
    project: &str,
    file: &str,
) -> crate::api::pack_history::LinkedPack {
    crate::api::pack_history::LinkedPack {
        source: PackSourceKind::Curseforge,
        project_id: Some(project.to_owned()),
        name: Some("Cursed Pack".to_owned()),
        version_id: Some(file.to_owned()),
        version_label: None,
    }
}

#[tokio::test]
async fn a_curseforge_pack_keeps_its_ids_for_an_instance() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let pack = curseforge_pack("cf:100", "1.0", "jei-1.jar");

    let archive = crate::modpack_history::snapshot::read_pack_archive(
        &pack,
        crate::modpack_history::snapshot::SnapshotTarget::Instance,
    )
    .await
    .unwrap();
    let reference = archive.curseforge.as_ref().unwrap();
    assert_eq!(reference.files.len(), 2, "the invalid identity is dropped");

    let history = capture_pack(
        &owner,
        &file_link("Cursed Pack"),
        &pack,
        Vec::new(),
        10,
        &pool,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(history.identity.source, PackSourceKind::Curseforge);
    assert_eq!(history.identity.project_id.as_deref(), Some("cf:10"));
    let baseline = load_baseline(&history, &pool).await.unwrap().unwrap();
    assert_eq!(baseline.version.version_key, "cf:100");
    let jei = baseline
        .content
        .values()
        .find(|item| item.path == "mods/jei.jar")
        .unwrap();
    assert_eq!(jei.project_id.as_deref(), Some("cf:55"));
    assert_eq!(jei.version_id.as_deref(), Some("cf:555"));
    assert_eq!(jei.source, Some(ContentSource::Curseforge));
    let manual = baseline
        .content
        .values()
        .find(|item| item.path == "mods/manual.jar")
        .unwrap();
    assert!(manual.unavailable);
}

#[tokio::test]
async fn a_curseforge_instance_updates_through_the_same_merge() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let first = curseforge_pack("cf:100", "1.0", "jei-1.jar");
    capture_pack(
        &owner,
        &file_link("Cursed Pack"),
        &first,
        Vec::new(),
        10,
        &pool,
    )
    .await
    .unwrap()
    .unwrap();
    let history = active_history(&owner, &pool).await.unwrap().unwrap();
    let content: Vec<ContentItem> = load_baseline(&history, &pool)
        .await
        .unwrap()
        .unwrap()
        .content
        .values()
        .filter(|item| !item.unavailable)
        .cloned()
        .collect();
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "config/a.toml", A_V1);
    let workspace = InstanceWorkspace::new(root.path().to_path_buf(), content);

    let second = curseforge_pack("cf:101", "1.1", "jei-2.jar");
    let link = OwnerLink::Pack(curseforge_link_of("cf:10", "cf:100"));
    let merge = gather_merge(
        &owner,
        &link,
        &workspace,
        &FixturePackSource { path: None },
        &NewPack {
            path: second.to_path_buf(),
            link: file_link("Cursed Pack"),
            identities: Vec::new(),
        },
        20,
        &pool,
    )
    .await
    .unwrap();
    assert!(merge.journal_is_empty());
    assert_eq!(merge.theirs.version.version_key, "cf:101");
    assert_eq!(merge.base.version.version_key, "cf:100");

    let unrelated = write_pack(
        &pack_index(Vec::new()),
        &[("overrides/config/a.toml", b"a = 1\n".to_vec())],
    );
    let error = gather_merge(
        &owner,
        &link,
        &workspace,
        &FixturePackSource { path: None },
        &NewPack {
            path: unrelated.to_path_buf(),
            link: file_link("Pack"),
            identities: Vec::new(),
        },
        30,
        &pool,
    )
    .await
    .err()
    .unwrap();
    assert_eq!(crate::error_code(&error), "modpack_history_unsupported");
}

#[test]
fn the_newest_curseforge_file_follows_the_channel_rules() {
    use crate::state::ReleaseChannel;
    let day = |n: i64| chrono::DateTime::from_timestamp(n * 86_400, 0).unwrap();
    let file = |id: u32, n: i64, channel: ReleaseChannel| {
        super::update::CurseForgeChoice {
            id,
            name: format!("file {id}"),
            date: day(n),
            channel,
        }
    };
    let files = vec![
        file(1, 1, ReleaseChannel::Release),
        file(2, 2, ReleaseChannel::Release),
        file(3, 3, ReleaseChannel::Beta),
        file(4, 4, ReleaseChannel::Release),
    ];
    let newest = |installed, channel| {
        super::update::newest_curseforge_file(&files, installed, channel)
            .map(|file| file.id)
    };
    assert_eq!(newest(1, ReleaseChannel::Release), Some(4));
    assert_eq!(newest(4, ReleaseChannel::Release), None);
    let betas = vec![
        file(1, 1, ReleaseChannel::Release),
        file(2, 2, ReleaseChannel::Beta),
    ];
    assert_eq!(
        super::update::newest_curseforge_file(
            &betas,
            1,
            ReleaseChannel::Release
        )
        .map(|file| file.id),
        None
    );
    assert_eq!(
        super::update::newest_curseforge_file(&betas, 1, ReleaseChannel::Beta)
            .map(|file| file.id),
        Some(2)
    );
    assert_eq!(newest(99, ReleaseChannel::Release), None);
}
