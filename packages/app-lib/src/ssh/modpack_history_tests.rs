use super::content::model::{ContentKind, Side};
use super::content::reconcile::{Entry, new_row};
use super::content::scan::ScannedFile;
use super::modpack_fixture::SftpFixture;
use crate::api::pack_history::test_support::{
    FixturePackSource, file_link, server_owner,
};
use crate::api::pack_history::{
    OwnerLink, capture_pack, finish_history, load_owner_history,
    note_server_written, refresh_with,
};
use crate::api::ssh_content::{config_paths, read_bundle, ssh_content_items};
use crate::invite::config_publication::ConfigPublication;
use crate::modpack_history::model::{
    ContentItem, ContentSource, RecordKind, RecordValue,
};
use crate::modpack_history::testing::{
    kinds, listed_file, pack_index, pool_with_owners, write_pack,
};
use crate::modpack_history::workspace::{
    FileRead, FileScope, FileStat, Workspace,
};
use std::collections::BTreeSet;

const SODIUM_TOML: &[u8] = b"quality = \"high\"\ntoken = \"abc\"\n";
const PLAIN_TXT: &[u8] = b"one\ntwo\nthree\nfour\nfive\nsix\n";
const BLOB: [u8; 4] = [0, 159, 146, 150];

fn put_pack_files(fixture: &SftpFixture) {
    fixture.write("config/sodium.toml", SODIUM_TOML);
    fixture.write("config/plain.txt", PLAIN_TXT);
    fixture.write("config/blob.dat", &BLOB);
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
            ("overrides/config/plain.txt", PLAIN_TXT.to_vec()),
            ("overrides/config/blob.dat", BLOB.to_vec()),
            ("overrides/mods/local.jar", b"PK-jar".to_vec()),
            (
                "server-overrides/config/server-only.toml",
                b"s = 1\n".to_vec(),
            ),
        ],
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_pack_is_tracked_through_sftp_edits_unlink_and_relink() {
    let fixture = SftpFixture::new().await;
    put_pack_files(&fixture);
    fixture.write("config/server-only.toml", b"s = 1\n");
    let pool = pool_with_owners().await;
    let owner = server_owner();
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
    assert!(baseline.files.contains_key("config/server-only.toml"));
    let content: Vec<ContentItem> =
        baseline.content.values().cloned().collect();
    let source = FixturePackSource { path: None };
    let link = OwnerLink::Pack(file_link("Pack"));

    let clean = refresh_with(
        &owner,
        &link,
        &fixture.workspace(content.clone()),
        &source,
        20,
        &pool,
    )
    .await
    .unwrap();
    assert!(clean.current.unwrap().records.is_empty());

    fixture.write(
        "config/sodium.toml",
        b"quality = \"low\"\ntoken = \"xyz\"\n",
    );
    fixture.write("config/plain.txt", b"one\ntwo\nTHREE\nfour\nfive\nsix\n");
    fixture.write("config/new.toml", b"extra = 1\n");
    fixture.write("kubejs/server_scripts/a.js", b"//\n");
    fixture.write("logs/debug.log", b"not tracked\n");
    let mut edited = content;
    edited.retain(|item| item.path != "mods/lithium.jar");
    edited
        .iter_mut()
        .find(|item| item.path == "mods/local.jar")
        .unwrap()
        .enabled = false;
    let sodium = edited
        .iter_mut()
        .find(|item| item.path == "mods/sodium.jar")
        .unwrap();
    sodium.version_id = Some("v-new".to_owned());
    sodium.sha1 = Some("d".repeat(40));
    let workspace = fixture.workspace(edited.clone());

    let first = refresh_with(&owner, &link, &workspace, &source, 30, &pool)
        .await
        .unwrap();
    let records = first.current.unwrap().records;
    let mut expected = vec![
        RecordKind::ContentRemoved,
        RecordKind::ContentDisabled,
        RecordKind::FileAdded,
        RecordKind::FileAdded,
        RecordKind::ConfigKeyChanged,
        RecordKind::ConfigKeyChanged,
        RecordKind::ConfigLinesChanged,
    ];
    expected.sort();
    assert_eq!(kinds(&records), expected);
    let masked = records
        .iter()
        .find(|record| record.key_path.as_deref() == Some("token"))
        .unwrap();
    assert!(matches!(masked.after, Some(RecordValue::Masked { .. })));
    assert!(!serde_json::to_string(&records).unwrap().contains("xyz"));

    let second = refresh_with(&owner, &link, &workspace, &source, 40, &pool)
        .await
        .unwrap();
    assert_eq!(records, second.current.unwrap().records);

    fixture.remove("config/new.toml");
    finish_history(&owner, Some(&workspace), 50, &pool)
        .await
        .unwrap();
    let view = load_owner_history(&owner, &pool).await.unwrap();
    assert!(view.current.is_none());
    let inactive =
        crate::state::modpack_history::inactive_histories(&owner, &pool)
            .await
            .unwrap();
    assert!(!inactive[0].active);
    let kept =
        crate::state::modpack_history::list_records(&inactive[0].id, &pool)
            .await
            .unwrap();
    assert!(!kept.iter().any(|record| record.path == "config/new.toml"));

    let relinked =
        capture_pack(&owner, &file_link("Pack"), &pack, Vec::new(), 60, &pool)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(relinked.id, history.id);
    assert!(relinked.active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_workspace_reads_only_what_is_safe_and_classifies_files() {
    let fixture = SftpFixture::new().await;
    fixture.write("config/a.toml", b"a = 1\n");
    fixture.write("config/.hidden", b"h\n");
    fixture.write("config/sub/b.json", b"{}");
    fixture.write("config/blob.dat", &BLOB);
    fixture.write("config/big.txt", &vec![b'x'; 2 * 1024 * 1024]);
    fixture.write("elsewhere/c.txt", b"c\n");
    fixture
        .server
        .fs
        .add_symlink("/srv/minecraft/config/link", "/srv/minecraft/elsewhere");
    let workspace = fixture.workspace(Vec::new());

    let scope = FileScope {
        paths: ["elsewhere/c.txt", "missing.txt"]
            .map(str::to_owned)
            .into_iter()
            .collect(),
        roots: vec!["config".to_owned(), "nothing".to_owned()],
    };
    let mut paths: Vec<String> = workspace
        .files(&scope)
        .await
        .unwrap()
        .into_iter()
        .map(|stat| stat.path)
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "config/a.toml",
            "config/big.txt",
            "config/blob.dat",
            "config/sub/b.json",
            "elsewhere/c.txt"
        ]
    );

    let stat_of = |path: &str, size: u64| FileStat {
        path: path.to_owned(),
        size,
        modified: None,
    };
    assert_eq!(
        workspace
            .read(&stat_of("config/a.toml", 6), 1 << 20)
            .await
            .unwrap(),
        FileRead::Text("a = 1\n".to_owned())
    );
    assert!(matches!(
        workspace
            .read(&stat_of("config/blob.dat", 4), 1 << 20)
            .await
            .unwrap(),
        FileRead::Binary { size: 4, .. }
    ));
    let big = 2 * 1024 * 1024;
    assert!(matches!(
        workspace
            .read(&stat_of("config/big.txt", big), 1 << 20)
            .await
            .unwrap(),
        FileRead::TooLarge { .. }
    ));
    assert!(matches!(
        workspace
            .read(&stat_of("config/big.txt", big), 4 << 20)
            .await
            .unwrap(),
        FileRead::Binary { .. }
    ));
    assert_eq!(
        workspace
            .read(&stat_of("config/gone.toml", 4), 1 << 20)
            .await
            .unwrap(),
        FileRead::Missing
    );
}

#[test]
fn content_rows_become_items_with_pack_paths() {
    let scanned = |kind: ContentKind, path: &str, disabled: bool| ScannedFile {
        kind,
        path: path.to_owned(),
        disabled,
        size: 7,
        modified: 1,
    };
    let mut mod_entry = Entry {
        file: scanned(ContentKind::Mod, "mods/a.jar", false),
        row: new_row(&scanned(ContentKind::Mod, "mods/a.jar", false)),
    };
    mod_entry.row.project_id = Some("P".to_owned());
    mod_entry.row.version_id = Some("V".to_owned());
    mod_entry.row.sha1 = Some("1".repeat(40));
    mod_entry.row.side = Side::Server;
    mod_entry.row.dependency_of = vec!["Q".to_owned()];
    let mut curseforge_entry = Entry {
        file: scanned(ContentKind::Mod, "mods/b.jar", true),
        row: new_row(&scanned(ContentKind::Mod, "mods/b.jar", true)),
    };
    curseforge_entry.row.project_id = Some("cf:5".to_owned());
    curseforge_entry.row.source = "curseforge".to_owned();
    let datapack = Entry {
        file: scanned(ContentKind::Datapack, "world/datapacks/d.zip", false),
        row: new_row(&scanned(
            ContentKind::Datapack,
            "world/datapacks/d.zip",
            false,
        )),
    };

    let items = ssh_content_items(&[mod_entry, curseforge_entry, datapack]);
    assert_eq!(items[0].path, "mods/a.jar");
    assert_eq!(items[0].project_id.as_deref(), Some("P"));
    assert_eq!(items[0].source, Some(ContentSource::Modrinth));
    assert_eq!(items[0].side, Side::Server);
    assert!(items[0].dependency);
    assert_eq!(items[0].size, 7);
    assert!(!items[1].enabled);
    assert_eq!(items[1].source, Some(ContentSource::Curseforge));
    assert_eq!(items[2].path, "datapacks/d.zip");
    assert_eq!(items[2].project_id, None);
    assert_eq!(items[2].source, None);
}

/// The install, at 07:00 on the clock of a host three hours behind UTC.
const INSTALLED: i64 = 1_797_760_800;

fn write_at(fixture: &SftpFixture, path: &str, bytes: &[u8], after: i64) {
    fixture.write(path, bytes);
    let time = std::time::UNIX_EPOCH
        + std::time::Duration::from_secs((INSTALLED + after) as u64);
    std::fs::File::options()
        .write(true)
        .open(fixture.path(path))
        .unwrap()
        .set_modified(time)
        .unwrap();
}

fn gzip(text: &str) -> Vec<u8> {
    use std::io::Write;
    let mut packed = flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    );
    packed.write_all(text.as_bytes()).unwrap();
    packed.finish().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_every_run_of_a_server_generated_is_told_apart_from_its_logs() {
    let fixture = SftpFixture::new().await;
    write_at(&fixture, "config/sodium.toml", SODIUM_TOML, -60);
    write_at(&fixture, "config/plain.txt", PLAIN_TXT, -60);
    write_at(&fixture, "config/blob.dat", &BLOB, -60);
    write_at(&fixture, "config/server-only.toml", b"s = 1\n", -60);
    let pool = pool_with_owners().await;
    let owner = server_owner();
    let pack = fixture_pack();
    let history = capture_pack(
        &owner,
        &file_link("Pack"),
        &pack,
        Vec::new(),
        INSTALLED,
        &pool,
    )
    .await
    .unwrap()
    .unwrap();
    let content: Vec<ContentItem> =
        crate::state::modpack_history::load_baseline(&history, &pool)
            .await
            .unwrap()
            .unwrap()
            .content
            .into_values()
            .collect();
    let workspace = fixture.workspace(content);
    let note = async |path: &str| {
        note_server_written("s1", &fixture.client, &[path.to_owned()], &pool)
            .await;
    };
    let changed = async || {
        let source = FixturePackSource { path: None };
        let link = OwnerLink::Pack(file_link("Pack"));
        let view = refresh_with(&owner, &link, &workspace, &source, 1, &pool)
            .await
            .unwrap();
        let mut keys: Vec<String> = view
            .current
            .unwrap()
            .records
            .into_iter()
            .map(|record| record.target_key)
            .collect();
        keys.sort();
        keys
    };

    write_at(
        &fixture,
        "config/sodium.toml",
        b"quality = \"low\"\ntoken = \"abc\"\n",
        300,
    );
    note("/config/sodium.toml").await;

    write_at(
        &fixture,
        "logs/2026-12-20-1.log.gz",
        &gzip(
            "[07:10:00] [main/INFO]: Loading\n[20Dec2026 07:20:00.123] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Stopping server\n",
        ),
        6000,
    );
    write_at(
        &fixture,
        "config/sodium.toml",
        b"#Rewritten\ntoken = \"def\"\n#Quality\nquality = \"low\"\nextra = 1\n",
        900,
    );
    write_at(&fixture, "config/plain.txt", b"one\n2\nthree\n", 850);
    write_at(&fixture, "config/first-run.toml", b"g = 1\n", 850);
    write_at(&fixture, "kubejs/server_scripts/mine.js", b"//\n", 3000);
    write_at(
        &fixture,
        "logs/latest.log",
        b"[08:40:00] [main/INFO]: Loading\n[08:50:00] [Server thread/INFO]: Done\n",
        6600,
    );
    write_at(&fixture, "config/second-run.toml", b"g = 2\n", 6100);

    let edits = [
        "config:config/sodium.toml#quality",
        "file:kubejs/server_scripts/mine.js",
    ];
    assert_eq!(changed().await, edits);
    assert_eq!(changed().await, edits);

    write_at(&fixture, "config/server-only.toml", b"s = 2\n", 6700);
    note("config/server-only.toml").await;
    write_at(&fixture, "config/first-run.toml", b"g = 9\n", 6700);
    assert_eq!(
        changed().await,
        [
            "config:config/server-only.toml#s",
            "config:config/sodium.toml#quality",
            "file:kubejs/server_scripts/mine.js",
        ]
    );
}

fn paths(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

async fn bundled(
    server: &SftpFixture,
    changed: Option<&[&str]>,
    published: &[&str],
) -> Vec<String> {
    let changed = changed.map(|names| config_paths(&paths(names)));
    let publication = ConfigPublication {
        published: paths(published),
        private: paths(&["config/private.toml"]),
        ..ConfigPublication::default()
    };
    read_bundle(&server.client, changed.as_ref(), &publication)
        .await
        .unwrap()
        .bundle
        .map(|bundle| {
            bundle
                .reference
                .files
                .into_iter()
                .map(|file| file.path)
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_update_carries_the_config_files_the_owner_changed() {
    let server = SftpFixture::new().await;
    for path in [
        "a.toml",
        "sub/b.toml",
        "pack.toml",
        "bot-token.toml",
        "private.toml",
    ] {
        server.write(&format!("config/{path}"), b"x = 1\n");
    }
    let changed = [
        "config/a.toml",
        "config/bot-token.toml",
        "config/private.toml",
        "config/gone.toml",
        "kubejs/x.js",
    ];
    assert_eq!(bundled(&server, Some(&changed), &[]).await, ["a.toml"]);
    assert_eq!(
        bundled(&server, Some(&changed), &["sub/b.toml"]).await,
        ["a.toml", "sub/b.toml"]
    );
    assert!(bundled(&server, Some(&[]), &[]).await.is_empty());
    assert_eq!(
        bundled(&server, None, &[]).await,
        ["a.toml", "pack.toml", "sub/b.toml"]
    );
}
