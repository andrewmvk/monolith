use super::first_run::{mark_launched, settle};
use super::test_support::{
    FixturePackSource, file_link, instance_owner, modrinth_link, server_owner,
};
use super::*;
use crate::error_code;
use crate::invite::manifest::MANIFEST_ENTRY;
use crate::modpack_history::first_run::FirstRun;
use crate::modpack_history::model::FileOrigin;
use crate::modpack_history::model::{ContentItem, RecordKind};
use crate::modpack_history::testing::{
    FakeWorkspace, kinds, listed_file, pack_index, pool_with_owners, write_pack,
};
use crate::modpack_history::workspace::BaseEffect;
use crate::ssh::sftp::FileStatus;
use crate::state::modpack_history::{
    get_first_run, inactive_histories, list_records, load_baseline,
    set_first_run, set_update_mode,
};

const EFFECT: BaseEffect = BaseEffect {
    overwrites_pack_files: true,
    removes_old_pack_files: false,
};
const SODIUM_TOML: &[u8] = b"quality = \"high\"\ntoken = \"abc\"\n";
const PLAIN_TXT: &[u8] = b"one\ntwo\nthree\nfour\nfive\nsix\n";
const BLOB: [u8; 4] = [0, 159, 146, 150];

fn fixture_pack() -> tempfile::TempPath {
    write_pack(
        &pack_index(vec![
            listed_file(
                "mods/sodium.jar",
                &"a".repeat(40),
                "AANobbMI",
                "v-old",
            ),
            listed_file(
                "mods/lithium.jar",
                &"c".repeat(40),
                "gvQqBUqZ",
                "v-l1",
            ),
        ]),
        &[
            ("overrides/config/sodium.toml", SODIUM_TOML.to_vec()),
            ("overrides/config/plain.txt", PLAIN_TXT.to_vec()),
            ("overrides/config/blob.dat", BLOB.to_vec()),
            ("overrides/mods/local.jar", b"PK-jar".to_vec()),
        ],
    )
}

fn untouched_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("config/sodium.toml", SODIUM_TOML.to_vec()),
        ("config/plain.txt", PLAIN_TXT.to_vec()),
        ("config/blob.dat", BLOB.to_vec()),
    ]
}

fn workspace(
    files: Vec<(&str, Vec<u8>)>,
    content: Vec<ContentItem>,
) -> FakeWorkspace {
    let mut workspace = FakeWorkspace::new(EFFECT);
    for (path, bytes) in files {
        workspace = workspace.with_file(path, &bytes);
    }
    for item in content {
        workspace = workspace.with_content(item);
    }
    workspace
}

async fn baseline_content(
    history: &StoredHistory,
    pool: &SqlitePool,
) -> Vec<ContentItem> {
    load_baseline(history, pool)
        .await
        .unwrap()
        .unwrap()
        .content
        .into_values()
        .collect()
}

async fn captured(
    pool: &SqlitePool,
    owner: &OwnerRef,
    name: &str,
) -> StoredHistory {
    let pack = fixture_pack();
    capture_pack(owner, &file_link(name), &pack, Vec::new(), 10, pool)
        .await
        .unwrap()
        .unwrap()
}

fn error_of<T>(result: crate::Result<T>) -> &'static str {
    error_code(&result.err().expect("an error"))
}

fn written_by_the_install() -> HashMap<String, FileStatus> {
    [
        ("config/sodium.toml", SODIUM_TOML.len()),
        ("config/plain.txt", PLAIN_TXT.len()),
        ("config/blob.dat", BLOB.len()),
    ]
    .into_iter()
    .map(|(path, size)| {
        (
            path.to_owned(),
            FileStatus {
                size: size as u64,
                modified: 40,
            },
        )
    })
    .collect()
}

#[tokio::test]
async fn files_the_install_wrote_are_not_read_back_for_the_history() {
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let pack = fixture_pack();
    let history = capture_pack_with(
        &owner,
        &file_link("Pack"),
        &pack,
        Vec::new(),
        10,
        &pool,
        CaptureDetails {
            progress: None,
            written: written_by_the_install(),
        },
    )
    .await
    .unwrap()
    .unwrap();
    let content = baseline_content(&history, &pool).await;
    let source = FixturePackSource { path: None };
    let link = OwnerLink::Pack(file_link("Pack"));
    let on_disk = |sodium: &[u8], modified: i64| {
        let mut disk = FakeWorkspace::new(EFFECT)
            .with_file_modified("config/sodium.toml", sodium, modified)
            .with_file_modified("config/plain.txt", PLAIN_TXT, 40)
            .with_file_modified("config/blob.dat", &BLOB, 40);
        for item in content.clone() {
            disk = disk.with_content(item);
        }
        disk
    };

    let untouched = on_disk(SODIUM_TOML, 40);
    let view = refresh_with(&owner, &link, &untouched, &source, 20, &pool)
        .await
        .unwrap();
    assert!(view.current.unwrap().records.is_empty());
    assert!(untouched.reads().is_empty(), "{:?}", untouched.reads());

    let edited = on_disk(b"quality = \"low\"\ntoken = \"abc\"\n", 55);
    let view = refresh_with(&owner, &link, &edited, &source, 30, &pool)
        .await
        .unwrap();
    assert_eq!(edited.reads(), ["config/sodium.toml"]);
    assert!(!view.current.unwrap().records.is_empty());
}

#[tokio::test]
async fn a_captured_pack_with_no_edits_has_an_empty_journal() {
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let history = captured(&pool, &owner, "Pack").await;
    assert!(history.active);
    assert_eq!(history.identity.pack_name, "Pack");
    assert_eq!(
        history.version.as_ref().unwrap().label.as_deref(),
        Some("1.2.0")
    );

    let content = baseline_content(&history, &pool).await;
    assert_eq!(content.len(), 3);
    let disk = workspace(untouched_files(), content);
    let source = FixturePackSource { path: None };
    let view = refresh_with(
        &owner,
        &OwnerLink::Pack(file_link("Pack")),
        &disk,
        &source,
        20,
        &pool,
    )
    .await
    .unwrap();
    assert!(view.current.unwrap().records.is_empty());
    assert!(inactive_histories(&owner, &pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_edit_that_is_undone_leaves_no_record() {
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let history = captured(&pool, &owner, "Pack").await;
    let content = baseline_content(&history, &pool).await;
    let mut files = untouched_files();
    files.push(("config/new.toml", b"extra = 1\n".to_vec()));
    let source = FixturePackSource { path: None };
    let link = OwnerLink::Pack(file_link("Pack"));
    let edited = workspace(files, content.clone());
    refresh_with(&owner, &link, &edited, &source, 20, &pool)
        .await
        .unwrap();

    let restored = workspace(untouched_files(), content);
    let view = refresh_with(&owner, &link, &restored, &source, 30, &pool)
        .await
        .unwrap();
    let records = view.current.unwrap().records;
    assert!(records.is_empty());
}

#[tokio::test]
async fn unlinking_keeps_the_history_inactive_and_relinking_reactivates_it() {
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let history = captured(&pool, &owner, "Pack").await;
    let content = baseline_content(&history, &pool).await;
    let mut files = untouched_files();
    files.push(("config/new.toml", b"extra = 1\n".to_vec()));
    let disk = workspace(files, content);

    finish_history(&owner, Some(&disk), 40, &pool)
        .await
        .unwrap();
    let view = load_owner_history(&owner, &pool).await.unwrap();
    assert!(view.current.is_none());
    let inactive = inactive_histories(&owner, &pool).await.unwrap();
    assert_eq!(inactive.len(), 1);
    assert!(!inactive[0].active);
    assert_eq!(inactive[0].deactivated, Some(40));
    let records = list_records(&inactive[0].id, &pool).await.unwrap();
    assert_eq!(kinds(&records), [RecordKind::FileAdded]);

    let relinked = captured(&pool, &owner, "Pack").await;
    assert_eq!(relinked.id, history.id);
    assert!(relinked.active);
    assert_eq!(relinked.deactivated, None);

    let other = fixture_pack();
    let switched = capture_pack(
        &owner,
        &file_link("Another"),
        &other,
        Vec::new(),
        60,
        &pool,
    )
    .await
    .unwrap()
    .unwrap();
    assert_ne!(switched.id, history.id);
    let view = load_owner_history(&owner, &pool).await.unwrap();
    assert_eq!(view.current.unwrap().summary.id, switched.id);
    assert!(inactive_histories(&owner, &pool).await.unwrap().is_empty());
    assert!(get_history(&history.id, &pool).await.unwrap().is_none());
    assert!(list_records(&history.id, &pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_baseline_is_rebuilt_from_the_pack_source_or_reported_missing() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let disk = workspace(untouched_files(), Vec::new());
    let link = OwnerLink::Pack(modrinth_link("PACK", "v1"));

    let gone = FixturePackSource { path: None };
    let missing = refresh_with(&owner, &link, &disk, &gone, 10, &pool)
        .await
        .unwrap();
    let current = missing.current.unwrap();
    assert!(current.summary.baseline_missing);
    assert!(current.summary.active);
    assert!(current.records.is_empty());

    let pack = fixture_pack();
    let source = FixturePackSource {
        path: Some(pack.to_path_buf()),
    };
    let view = refresh_with(&owner, &link, &disk, &source, 20, &pool)
        .await
        .unwrap();
    let current = view.current.unwrap();
    assert_eq!(current.summary.identity.project_id.as_deref(), Some("PACK"));
    assert_eq!(current.summary.version.unwrap().version_key, "v1");
    assert_eq!(
        kinds(&current.records),
        [
            RecordKind::ContentRemoved,
            RecordKind::ContentRemoved,
            RecordKind::ContentRemoved
        ]
    );

    let no_pack =
        refresh_with(&owner, &OwnerLink::NoPack, &disk, &gone, 30, &pool)
            .await
            .unwrap();
    assert!(no_pack.current.is_none());
    assert_eq!(inactive_histories(&owner, &pool).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_history_follows_the_link_of_its_owner() {
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let history = captured(&pool, &owner, "Pack").await;

    let same =
        follow_link(&owner, &OwnerLink::Pack(file_link("Pack")), 20, &pool)
            .await
            .unwrap();
    assert_eq!(same.unwrap().id, history.id);
    let other =
        follow_link(&owner, &OwnerLink::Pack(file_link("Other")), 30, &pool)
            .await
            .unwrap();
    assert!(other.is_none());
    let stored = get_history(&history.id, &pool).await.unwrap().unwrap();
    assert!(!stored.active);
    assert_eq!(stored.deactivated, Some(30));
}

#[test]
fn only_packs_that_the_user_controls_are_supported() {
    let imported = InstanceLink::ImportedModpack {
        project_id: None,
        version_id: None,
        name: Some("Pack".to_owned()),
        version_number: Some("1".to_owned()),
        filename: None,
    };
    assert_eq!(
        instance_link(&imported),
        OwnerLink::Pack(LinkedPack {
            source: PackSourceKind::File,
            project_id: None,
            name: Some("Pack".to_owned()),
            version_id: None,
            version_label: Some("1".to_owned()),
        })
    );
    assert_eq!(instance_link(&InstanceLink::Unmanaged), OwnerLink::NoPack);
    assert_eq!(
        instance_link(&InstanceLink::ModrinthModpack {
            project_id: "P".to_owned(),
            version_id: "V".to_owned(),
        }),
        OwnerLink::Pack(modrinth_link("P", "V"))
    );
    for remote in [
        InstanceLink::ServerProject {
            project_id: "P".to_owned(),
        },
        InstanceLink::ServerProjectModpack {
            server_project_id: "S".to_owned(),
            content_project_id: "C".to_owned(),
            content_version_id: "V".to_owned(),
        },
        InstanceLink::SharedInstance {
            modpack_project_id: None,
            modpack_version_id: None,
        },
        InstanceLink::ModrinthHosting {
            server_id: uuid::Uuid::nil(),
            instance_ids: Vec::new(),
            active_instance_id: None,
        },
    ] {
        assert!(matches!(instance_link(&remote), OwnerLink::Unsupported(_)));
    }
    assert_eq!(server_link(None), OwnerLink::NoPack);
}

#[tokio::test]
async fn an_owner_that_is_not_supported_gets_no_history() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let disk = workspace(Vec::new(), Vec::new());
    let source = FixturePackSource { path: None };
    let link = instance_link(&InstanceLink::SharedInstance {
        modpack_project_id: None,
        modpack_version_id: None,
    });
    assert_eq!(
        error_of(refresh_with(&owner, &link, &disk, &source, 1, &pool).await),
        "modpack_history_unsupported"
    );
    assert!(active_history(&owner, &pool).await.unwrap().is_none());
}

#[tokio::test]
async fn an_invite_pack_makes_a_history_of_its_content_only() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let invite = write_pack(
        &pack_index(vec![listed_file(
            "mods/sodium.jar",
            &"a".repeat(40),
            "AANobbMI",
            "v-old",
        )]),
        &[
            (MANIFEST_ENTRY, b"{}".to_vec()),
            ("overrides/config/a.toml", b"a = 1\n".to_vec()),
        ],
    );
    let made = capture_pack(
        &owner,
        &file_link("Server"),
        &invite,
        Vec::new(),
        10,
        &pool,
    )
    .await
    .unwrap()
    .expect("an invite pack is captured");
    assert!(made.active);
    let baseline = load_baseline(&made, &pool).await.unwrap().unwrap();
    assert_eq!(baseline.content.len(), 1);
    assert!(baseline.files.is_empty());
}

#[tokio::test]
async fn a_second_owner_does_not_share_a_history() {
    let pool = pool_with_owners().await;
    let on_server = captured(&pool, &server_owner(), "Pack").await;
    let on_instance = captured(&pool, &instance_owner(), "Pack").await;
    assert_ne!(on_server.id, on_instance.id);
    assert_eq!(on_instance.owner, instance_owner());
}

#[tokio::test]
async fn nothing_is_captured_for_a_remote_owner_or_without_a_pack() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let pack = fixture_pack();
    let imported = InstanceLink::ImportedModpack {
        project_id: None,
        version_id: None,
        name: Some("Pack".to_owned()),
        version_number: None,
        filename: None,
    };
    let remote = InstanceLink::SharedInstance {
        modpack_project_id: None,
        modpack_version_id: None,
    };
    for link in [instance_link(&remote), OwnerLink::NoPack] {
        let made = capture_with(
            &owner,
            &link,
            &pack,
            Vec::new(),
            Capture::Fresh,
            &pool,
        )
        .await
        .unwrap();
        assert!(made.is_none());
    }
    assert!(active_history(&owner, &pool).await.unwrap().is_none());

    let made = capture_with(
        &owner,
        &instance_link(&imported),
        &pack,
        Vec::new(),
        Capture::Fresh,
        &pool,
    )
    .await
    .unwrap();
    assert!(made.is_some());
    assert!(active_history(&owner, &pool).await.unwrap().is_some());
}

fn pack_link() -> OwnerLink {
    OwnerLink::Pack(file_link("Pack"))
}

async fn captured_as(
    pool: &SqlitePool,
    owner: &OwnerRef,
    capture: Capture,
) -> StoredHistory {
    let pack = fixture_pack();
    capture_with(owner, &pack_link(), &pack, Vec::new(), capture, pool)
        .await
        .unwrap()
        .unwrap()
}

async fn records_of(
    owner: &OwnerRef,
    disk: &FakeWorkspace,
    pool: &SqlitePool,
    now: i64,
) -> Vec<crate::modpack_history::model::Record> {
    let source = FixturePackSource { path: None };
    refresh_with(owner, &pack_link(), disk, &source, now, pool)
        .await
        .unwrap()
        .current
        .unwrap()
        .records
}

fn files_with(
    replaced: &[(&'static str, &[u8])],
    added: &[(&'static str, &[u8])],
) -> Vec<(&'static str, Vec<u8>)> {
    let mut files: Vec<(&'static str, Vec<u8>)> = untouched_files()
        .into_iter()
        .map(|(path, bytes)| {
            let bytes = replaced
                .iter()
                .find(|(name, _)| *name == path)
                .map_or(bytes, |(_, new)| new.to_vec());
            (path, bytes)
        })
        .collect();
    files.extend(added.iter().map(|(path, bytes)| (*path, bytes.to_vec())));
    files
}

const REWRITTEN_SODIUM: &[u8] =
    b"quality = \"high\"\ntoken = \"abc\"\nextra = 1\n";

#[tokio::test]
async fn a_fresh_capture_deletes_the_history_and_a_continuing_one_keeps_it() {
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    set_update_mode(&history.id, UpdateMode::Automatic, 11, &pool)
        .await
        .unwrap();

    let kept = captured_as(&pool, &owner, Capture::Continue).await;
    assert_eq!(kept.id, history.id);
    assert_eq!(kept.update_mode, UpdateMode::Automatic);

    let fresh = captured_as(&pool, &owner, Capture::Fresh).await;
    assert_ne!(fresh.id, history.id);
    assert_eq!(fresh.update_mode, UpdateMode::Manual);
    assert!(get_history(&history.id, &pool).await.unwrap().is_none());
    assert!(inactive_histories(&owner, &pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_fresh_capture_also_deletes_the_history_kept_after_an_unlink() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    finish_history(&owner, None, 40, &pool).await.unwrap();
    assert_eq!(inactive_histories(&owner, &pool).await.unwrap().len(), 1);

    let reinstalled = captured_as(&pool, &owner, Capture::Fresh).await;
    assert_ne!(reinstalled.id, history.id);
    assert!(inactive_histories(&owner, &pool).await.unwrap().is_empty());
    assert!(get_history(&history.id, &pool).await.unwrap().is_none());
}

#[tokio::test]
async fn a_new_baseline_waits_for_the_first_run() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    assert_eq!(
        get_first_run(&history.id, &pool).await.unwrap(),
        Some(FirstRun::Pending)
    );

    set_first_run(&history.id, None, &pool).await.unwrap();
    let rebuilt = fixture_pack();
    capture_pack(&owner, &file_link("Pack"), &rebuilt, Vec::new(), 20, &pool)
        .await
        .unwrap();
    assert_eq!(get_first_run(&history.id, &pool).await.unwrap(), None);

    captured_as(&pool, &owner, Capture::Continue).await;
    assert_eq!(
        get_first_run(&history.id, &pool).await.unwrap(),
        Some(FirstRun::Pending)
    );
}

const LAUNCHED_AT: i64 = 10;
const DURING_RUN: i64 = 12;

#[tokio::test]
async fn the_files_a_mod_writes_on_the_first_run_are_not_edits() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    let content = baseline_content(&history, &pool).await;

    mark_launched(&owner, LAUNCHED_AT, &pool).await.unwrap();
    assert!(matches!(
        get_first_run(&history.id, &pool).await.unwrap(),
        Some(FirstRun::Running(_))
    ));

    let after = workspace(
        files_with(&[("config/sodium.toml", REWRITTEN_SODIUM)], &[]),
        content.clone(),
    )
    .with_file_modified("config/mod.toml", b"level = 3\n", DURING_RUN);
    settle(&owner, &after, &pool).await.unwrap();
    assert_eq!(get_first_run(&history.id, &pool).await.unwrap(), None);
    let records = records_of(&owner, &after, &pool, 30).await;
    assert!(!records.is_empty());
    assert!(
        records
            .iter()
            .all(|record| record.path == "config/sodium.toml")
    );

    let stored = get_history(&history.id, &pool).await.unwrap().unwrap();
    let baseline = load_baseline(&stored, &pool).await.unwrap().unwrap();
    assert_eq!(
        baseline.files["config/mod.toml"].origin,
        FileOrigin::Generated
    );
    assert_eq!(
        baseline.files["config/sodium.toml"].origin,
        FileOrigin::Pack
    );
    assert_eq!(baseline.files["config/plain.txt"].origin, FileOrigin::Pack);

    let edited = workspace(
        files_with(&[("config/sodium.toml", REWRITTEN_SODIUM)], &[]),
        content,
    )
    .with_file_modified("config/mod.toml", b"level = 9\n", 30);
    let records = records_of(&owner, &edited, &pool, 40).await;
    assert!(
        records
            .iter()
            .any(|record| record.path == "config/mod.toml")
    );
}

#[tokio::test]
async fn what_the_user_added_before_the_launch_stays_an_edit_after_the_run() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    let content = baseline_content(&history, &pool).await;

    mark_launched(&owner, LAUNCHED_AT, &pool).await.unwrap();
    let after = workspace(
        files_with(
            &[(
                "config/plain.txt",
                b"one\nTWO\nthree\nfour\nfive\nsix\nseven\n",
            )],
            &[("config/mine.toml", b"u = 1\n")],
        ),
        content,
    )
    .with_file_modified("config/mod.toml", b"level = 3\n", DURING_RUN);
    settle(&owner, &after, &pool).await.unwrap();

    let records = records_of(&owner, &after, &pool, 30).await;
    let paths: Vec<&str> =
        records.iter().map(|record| record.path.as_str()).collect();
    assert!(paths.contains(&"config/plain.txt"));
    assert!(paths.contains(&"config/mine.toml"));
    assert!(!paths.contains(&"config/mod.toml"));
}

#[tokio::test]
async fn a_path_the_app_wrote_during_the_run_stays_an_edit_after_the_run() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    let content = baseline_content(&history, &pool).await;

    mark_launched(&owner, LAUNCHED_AT, &pool).await.unwrap();
    let running = get_first_run(&history.id, &pool).await.unwrap();
    let noted = FirstRun::written(running, ["config/typed.toml"]);
    set_first_run(&history.id, noted.as_ref(), &pool)
        .await
        .unwrap();

    let after = workspace(untouched_files(), content)
        .with_file_modified("config/typed.toml", b"typed = 1\n", DURING_RUN)
        .with_file_modified("config/mod.toml", b"level = 3\n", DURING_RUN);
    settle(&owner, &after, &pool).await.unwrap();
    let records = records_of(&owner, &after, &pool, 30).await;
    assert!(!records.is_empty());
    assert!(
        records
            .iter()
            .all(|record| record.path == "config/typed.toml")
    );
}

#[tokio::test]
async fn a_run_that_was_never_seen_to_exit_settles_later() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    let content = baseline_content(&history, &pool).await;

    mark_launched(&owner, LAUNCHED_AT, &pool).await.unwrap();
    let later = workspace(untouched_files(), content).with_file_modified(
        "config/mod.toml",
        b"level = 3\n",
        DURING_RUN,
    );
    assert!(!records_of(&owner, &later, &pool, 30).await.is_empty());

    settle(&owner, &later, &pool).await.unwrap();
    assert!(records_of(&owner, &later, &pool, 40).await.is_empty());
    assert_eq!(get_first_run(&history.id, &pool).await.unwrap(), None);
}

#[tokio::test]
async fn a_launch_without_a_waiting_history_changes_nothing() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let disk = workspace(untouched_files(), Vec::new());
    mark_launched(&owner, LAUNCHED_AT, &pool).await.unwrap();
    settle(&owner, &disk, &pool).await.unwrap();

    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    settle(&owner, &disk, &pool).await.unwrap();
    assert_eq!(
        get_first_run(&history.id, &pool).await.unwrap(),
        Some(FirstRun::Pending)
    );
}

#[tokio::test]
async fn generated_files_stay_in_the_baseline_when_the_pack_is_updated() {
    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let history = captured_as(&pool, &owner, Capture::Fresh).await;
    let content = baseline_content(&history, &pool).await;

    mark_launched(&owner, LAUNCHED_AT, &pool).await.unwrap();
    let after = workspace(untouched_files(), content).with_file_modified(
        "config/mod.toml",
        b"level = 3\n",
        DURING_RUN,
    );
    settle(&owner, &after, &pool).await.unwrap();

    let updated = captured_as(&pool, &owner, Capture::Continue).await;
    assert_eq!(updated.id, history.id);
    let baseline = load_baseline(&updated, &pool).await.unwrap().unwrap();
    assert_eq!(
        baseline.files["config/mod.toml"].origin,
        FileOrigin::Generated
    );
    assert_eq!(
        get_first_run(&history.id, &pool).await.unwrap(),
        Some(FirstRun::Pending)
    );
    assert!(records_of(&owner, &after, &pool, 50).await.is_empty());
}
