use super::*;
use crate::api::pack_history::test_support::{
    FixturePackSource, file_link, instance_owner,
};
use crate::api::pack_history::{
    OwnerLink, capture_pack, finish_history, load_owner_history, refresh_with,
};
use crate::modpack_history::model::{Record, RecordKind};
use crate::modpack_history::testing::{
    listed_file, pack_index, pool_with_owners, write_pack,
};
use crate::state::instances::ContentRequirement;
use crate::state::{ContentSourceKind, ProjectType};
use chrono::Utc;

const SODIUM_TOML: &[u8] = b"quality = \"high\"\n";

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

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
            (
                "overrides/config/lines.txt",
                b"one\ntwo\nthree\nfour\nfive\nsix\n".to_vec(),
            ),
            ("overrides/options.txt", b"fov:70\n".to_vec()),
            ("overrides/servers.dat", vec![1, 2, 3]),
            ("overrides/icon.png", vec![4, 5, 6]),
            ("client-overrides/config/client.toml", b"c = 1\n".to_vec()),
            ("server-overrides/config/server.toml", b"s = 1\n".to_vec()),
        ],
    )
}

fn kinds(records: &[Record]) -> Vec<RecordKind> {
    let mut kinds: Vec<RecordKind> =
        records.iter().map(|record| record.kind).collect();
    kinds.sort();
    kinds
}

fn instance_file(id: &str, path: &str, enabled: bool) -> InstanceFile {
    InstanceFile {
        id: id.to_owned(),
        instance_id: "i1".to_owned(),
        relative_path: path.to_owned(),
        file_name: path.rsplit('/').next().unwrap().to_owned(),
        enabled,
        sha1: "1".repeat(40),
        size: 5,
        missing: false,
        added_at: Utc::now(),
        modified_at: Utc::now(),
    }
}

fn entry_of(
    file_id: &str,
    project: Option<&str>,
    enabled: bool,
) -> ContentEntry {
    ContentEntry {
        id: format!("entry-{file_id}"),
        instance_id: "i1".to_owned(),
        content_set_id: "set".to_owned(),
        file_id: Some(file_id.to_owned()),
        project_type: ProjectType::Mod,
        project_id: project.map(str::to_owned),
        version_id: project.map(|_| "V".to_owned()),
        source_kind: ContentSourceKind::ModrinthModpack,
        server_requirement: ContentRequirement::Required,
        client_requirement: ContentRequirement::Required,
        enabled,
        added_at: Utc::now(),
        modified_at: Utc::now(),
    }
}

#[test]
fn files_and_entries_become_content_items() {
    let files = vec![
        instance_file("f1", "mods/a.jar", true),
        instance_file("f2", "mods/b.jar.disabled", false),
        instance_file("f3", "resourcepacks/r.zip", true),
        instance_file("f4", "mods/c.jar", true),
        InstanceFile {
            missing: true,
            ..instance_file("f5", "mods/gone.jar", true)
        },
        instance_file("f6", "shaderpacks/s.zip", true),
    ];
    let entries =
        vec![entry_of("f1", Some("P"), true), entry_of("f4", None, false)];
    let items = content_items(&files, &entries);
    let paths: Vec<&str> =
        items.iter().map(|item| item.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "mods/a.jar",
            "mods/b.jar",
            "resourcepacks/r.zip",
            "mods/c.jar",
            "shaderpacks/s.zip"
        ]
    );
    assert_eq!(items[0].project_id.as_deref(), Some("P"));
    assert_eq!(items[0].version_id.as_deref(), Some("V"));
    assert_eq!(items[0].source, Some(ContentSource::Modrinth));
    assert!(!items[1].enabled);
    assert_eq!(items[1].project_id, None);
    assert_eq!(items[2].kind, ContentKind::ResourcePack);
    assert!(!items[3].enabled);
    assert_eq!(items[0].sha1.as_deref(), Some("1".repeat(40).as_str()));
}

#[tokio::test]
async fn an_instance_pack_is_tracked_through_a_temp_folder() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    write(root, "config/sodium.toml", SODIUM_TOML);
    write(root, "config/client.toml", b"c = 1\n");
    write(
        root,
        "config/lines.txt",
        b"one\ntwo\nthree\nfour\nfive\nsix\n",
    );
    write(root, "options.txt", b"fov:90\n");
    write(root, "servers.dat", &[9]);
    write(root, "icon.png", &[9]);
    write(root, "saves/world/level.dat", &[1, 2]);
    write(root, "logs/latest.log", b"log\n");

    let pool = pool_with_owners().await;
    let owner = instance_owner();
    let pack = fixture_pack();
    let history =
        capture_pack(&owner, &file_link("Pack"), &pack, Vec::new(), 10, &pool)
            .await
            .unwrap()
            .unwrap();
    let baseline =
        crate::state::modpack_history::load_baseline(&history, &pool)
            .await
            .unwrap()
            .unwrap();
    for ignored in ["options.txt", "servers.dat", "icon.png"] {
        assert!(!baseline.files.contains_key(ignored));
    }
    assert!(!baseline.files.contains_key("config/server.toml"));
    assert!(baseline.files.contains_key("config/client.toml"));
    let content: Vec<ContentItem> =
        baseline.content.values().cloned().collect();
    assert_eq!(content.len(), 2);

    let link = OwnerLink::Pack(file_link("Pack"));
    let source = FixturePackSource { path: None };
    let clean = refresh_with(
        &owner,
        &link,
        &InstanceWorkspace::new(root.to_path_buf(), content.clone()),
        &source,
        20,
        &pool,
    )
    .await
    .unwrap();
    assert!(clean.current.unwrap().records.is_empty());

    write(root, "config/sodium.toml", b"quality = \"low\"\n");
    write(root, "config/new.toml", b"extra = 1\n");
    write(
        root,
        "config/lines.txt",
        b"one\ntwo\nTHREE\nfour\nfive\nsix\n",
    );
    let mut edited = content;
    edited.retain(|item| item.path != "mods/lithium.jar");
    edited
        .iter_mut()
        .find(|item| item.path == "mods/sodium.jar")
        .unwrap()
        .enabled = false;
    let mut zoom = ContentItem::new("mods/zoom.jar", ContentKind::Mod);
    zoom.sha1 = Some("f".repeat(40));
    edited.push(zoom);
    let workspace = InstanceWorkspace::new(root.to_path_buf(), edited);

    let view = refresh_with(&owner, &link, &workspace, &source, 30, &pool)
        .await
        .unwrap();
    let records = view.current.unwrap().records;
    let mut expected = vec![
        RecordKind::ContentAdded,
        RecordKind::ContentRemoved,
        RecordKind::ContentDisabled,
        RecordKind::FileAdded,
        RecordKind::ConfigKeyChanged,
        RecordKind::ConfigLinesChanged,
    ];
    expected.sort();
    assert_eq!(kinds(&records), expected);
    assert!(records.iter().all(|record| {
        !["options.txt", "servers.dat", "icon.png"]
            .contains(&record.path.as_str())
    }));

    finish_history(&owner, Some(&workspace), 40, &pool)
        .await
        .unwrap();
    let view = load_owner_history(&owner, &pool).await.unwrap();
    assert!(view.current.is_none());
    let inactive =
        crate::state::modpack_history::inactive_histories(&owner, &pool)
            .await
            .unwrap();
    let kept =
        crate::state::modpack_history::list_records(&inactive[0].id, &pool)
            .await
            .unwrap();
    assert_eq!(kept.len(), records.len());
}

fn stat_of(path: &str) -> FileStat {
    FileStat {
        path: path.to_owned(),
        size: 2,
        modified: None,
    }
}

#[tokio::test]
async fn ignored_files_and_unsafe_paths_are_never_read() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    write(root, "options.txt", b"fov\n");
    write(root, "servers.dat", &[1]);
    write(root, "icon.png", &[1]);
    write(root, "config/a.toml", b"a = 1\n");
    write(root, "config/.hidden", b"h\n");
    write(root, "outside/secret.txt", b"s\n");
    let workspace = InstanceWorkspace::new(root.to_path_buf(), Vec::new());
    let scope = FileScope {
        paths: [
            "options.txt",
            "servers.dat",
            "icon.png",
            "../outside.txt",
            "config/../options.txt",
            "/etc/passwd",
        ]
        .map(str::to_owned)
        .into_iter()
        .collect(),
        roots: vec!["config".to_owned(), "../x".to_owned()],
    };
    let paths: Vec<String> = workspace
        .files(&scope)
        .await
        .unwrap()
        .into_iter()
        .map(|stat| stat.path)
        .collect();
    assert_eq!(paths, ["config/a.toml"]);

    for unsafe_path in [
        "../outside/secret.txt",
        "/etc/passwd",
        "config/../options.txt",
    ] {
        assert_eq!(
            workspace.read(&stat_of(unsafe_path), 1024).await.unwrap(),
            FileRead::Missing
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_inside_the_folder_is_not_followed() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    write(root, "outside/secret.txt", b"s\n");
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::os::unix::fs::symlink(
        root.join("outside"),
        root.join("config/linked"),
    )
    .unwrap();
    let workspace = InstanceWorkspace::new(root.to_path_buf(), Vec::new());
    let scope = FileScope {
        paths: ["config/linked/secret.txt".to_owned()].into(),
        roots: vec!["config".to_owned()],
    };
    assert!(workspace.files(&scope).await.unwrap().is_empty());
    assert_eq!(
        workspace
            .read(&stat_of("config/linked/secret.txt"), 1024)
            .await
            .unwrap(),
        FileRead::Missing
    );
}
