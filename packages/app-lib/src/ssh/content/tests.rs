//! Content operations against the in-process SFTP server.
use super::inspect::fingerprint;
use super::manifest::{self, MANIFEST_PATH, Manifest, RemoteManifest};
use super::model::{ContentKind, Side};
use super::ops;
use super::reconcile::{
    ManifestServer, build_manifest, merge_scan, sync_with_remote,
};
use super::scan::{ScannedFile, scan};
use super::sync::LocalRevisions;
use crate::ErrorKind;
use crate::ssh::sftp::{ProgressCallback, SftpClient, TransferProgress};
use crate::ssh::test_sftp::CWD;
use crate::ssh::tests::{
    Behavior, TestServer, connected_client, error_kind, silent, start_server,
};
use crate::state::ssh_content::ContentRow;
use chrono::Utc;
use parking_lot::Mutex;
use sha2::Digest;
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio_util::sync::CancellationToken;
use zip::write::SimpleFileOptions;

fn plain_server(paths: &HashSet<String>) -> ManifestServer<'_> {
    ManifestServer {
        loader: None,
        loader_version: None,
        game_version: None,
        modpack: None,
        modpack_paths: paths,
    }
}

pub(super) struct Fixture {
    server: TestServer,
    pub(super) client: Arc<SftpClient>,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let server = start_server(Behavior::default()).await;
        let client = Arc::new(connected_client(&server).await.unwrap());
        Self { server, client }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.server
            .fs
            .host_path(&format!("{CWD}/{}", relative.trim_start_matches('/')))
    }

    pub(super) fn write(&self, relative: &str, contents: &[u8]) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub(super) fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    pub(super) fn read(&self, relative: &str) -> Vec<u8> {
        std::fs::read(self.path(relative)).unwrap()
    }
}

fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, contents) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn plugin_jar(name: &str) -> Vec<u8> {
    jar(&[(
        "plugin.yml",
        format!("name: {name}\nversion: 1.2.3\nmain: a.B\n").as_bytes(),
    )])
}

fn kind<T>(result: crate::Result<T>) -> ErrorKind {
    error_kind(result.err().expect("expected an error"))
}

fn paths(files: &[ScannedFile]) -> Vec<(&str, bool)> {
    files
        .iter()
        .map(|file| (file.path.as_str(), file.disabled))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scans_every_content_folder_with_disabled_files() {
    let f = Fixture::new().await;
    f.write("mods/sodium.jar", b"one");
    f.write("mods/lithium.jar.disabled", b"two");
    f.write("mods/readme.txt", b"ignored");
    f.write("mods/nested/deep.jar", b"ignored");
    f.write("plugins/Essentials.jar", b"three");
    f.write("My World/datapacks/vein.zip", b"four");
    f.write("My World/datapacks/old.zip.disabled", b"five");
    f.write("My World/datapacks/folder-pack/pack.mcmeta", b"{}");
    f.write("world/datapacks/elsewhere.zip", b"six");

    let files = scan(&f.client, "My World").await.unwrap();

    assert_eq!(
        paths(&files),
        vec![
            ("My World/datapacks/old.zip", true),
            ("My World/datapacks/vein.zip", false),
            ("mods/lithium.jar", true),
            ("mods/sodium.jar", false),
            ("plugins/Essentials.jar", false),
        ]
    );
    let sodium = files.iter().find(|file| file.path == "mods/sodium.jar");
    let sodium = sodium.unwrap();
    assert_eq!(sodium.kind, ContentKind::Mod);
    assert_eq!(sodium.size, 3);
    assert_eq!(sodium.actual_path(), "mods/sodium.jar");
    let lithium = files.iter().find(|file| file.path == "mods/lithium.jar");
    assert_eq!(lithium.unwrap().actual_path(), "mods/lithium.jar.disabled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scanning_a_server_without_content_folders_finds_nothing() {
    let f = Fixture::new().await;
    f.write("server.properties", b"level-name=world\n");
    assert!(scan(&f.client, "world").await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_active_file_wins_over_its_disabled_twin() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"active");
    f.write("mods/a.jar.disabled", b"twin");
    let files = scan(&f.client, "world").await.unwrap();
    assert_eq!(paths(&files), vec![("mods/a.jar", false)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disabling_and_enabling_renames_the_file() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"bytes");

    ops::set_disabled(&f.client, "mods/a.jar", true)
        .await
        .unwrap();
    assert!(!f.exists("mods/a.jar"));
    assert_eq!(f.read("mods/a.jar.disabled"), b"bytes");

    ops::set_disabled(&f.client, "mods/a.jar", true)
        .await
        .unwrap();
    assert!(f.exists("mods/a.jar.disabled"));

    ops::set_disabled(&f.client, "mods/a.jar", false)
        .await
        .unwrap();
    assert_eq!(f.read("mods/a.jar"), b"bytes");
    assert!(!f.exists("mods/a.jar.disabled"));

    ops::set_disabled(&f.client, "mods/a.jar", false)
        .await
        .unwrap();
    assert!(f.exists("mods/a.jar"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disabling_a_missing_file_fails() {
    let f = Fixture::new().await;
    assert!(matches!(
        kind(ops::set_disabled(&f.client, "mods/nope.jar", true).await),
        ErrorKind::SshPathNotFound(_)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_deletes_either_name_and_ignores_missing_files() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"1");
    f.write("mods/b.jar.disabled", b"2");

    ops::remove(&f.client, "mods/a.jar").await.unwrap();
    ops::remove(&f.client, "mods/b.jar").await.unwrap();
    ops::remove(&f.client, "mods/gone.jar").await.unwrap();

    assert!(!f.exists("mods/a.jar"));
    assert!(!f.exists("mods/b.jar.disabled"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fingerprints_a_file_by_its_bytes_and_reads_its_name() {
    let f = Fixture::new().await;
    let bytes = plugin_jar("Essentials");
    f.write("plugins/Essentials.jar.disabled", &bytes);
    let file = ScannedFile {
        kind: ContentKind::Plugin,
        path: "plugins/Essentials.jar".to_owned(),
        disabled: true,
        size: bytes.len() as u64,
        modified: 0,
    };
    let read = AtomicU64::new(0);
    let on_bytes = |count: u64| {
        read.fetch_add(count, Ordering::Relaxed);
    };

    let fingerprint =
        fingerprint(&f.client, &file, &CancellationToken::new(), &on_bytes)
            .await
            .unwrap();

    assert_eq!(
        fingerprint.sha1,
        sha1_smol::Sha1::from(&bytes[..]).hexdigest()
    );
    assert_eq!(
        fingerprint.sha512,
        crate::util::content_hash::encode_hex(
            sha2::Sha512::digest(&bytes).as_slice()
        )
    );
    assert_eq!(read.load(Ordering::Relaxed), bytes.len() as u64);
    let embedded = fingerprint.embedded.unwrap();
    assert_eq!(embedded.name.as_deref(), Some("Essentials"));
    assert_eq!(embedded.version.as_deref(), Some("1.2.3"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fingerprinting_stops_when_cancelled() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", &vec![7u8; 100_000]);
    let file = ScannedFile {
        kind: ContentKind::Mod,
        path: "mods/a.jar".to_owned(),
        disabled: false,
        size: 100_000,
        modified: 0,
    };
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(matches!(
        kind(fingerprint(&f.client, &file, &cancel, &|_| {}).await),
        ErrorKind::SshCancelled
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploads_content_creating_folders_and_keeping_it_disabled() {
    let f = Fixture::new().await;
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), b"new bytes").unwrap();
    let reports: Arc<Mutex<Vec<TransferProgress>>> = Arc::default();
    let sink = reports.clone();
    let progress: ProgressCallback =
        Arc::new(move |progress| sink.lock().push(progress.clone()));

    let located = ops::put_file(
        &f.client,
        local.path(),
        "My World/datapacks/vein.zip",
        None,
        progress,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(located.path, "My World/datapacks/vein.zip");
    assert!(!located.disabled);
    assert_eq!(f.read("My World/datapacks/vein.zip"), b"new bytes");
    assert_eq!(reports.lock().last().unwrap().bytes_done, 9);

    ops::set_disabled(&f.client, "My World/datapacks/vein.zip", true)
        .await
        .unwrap();
    std::fs::write(local.path(), b"updated").unwrap();
    let located = ops::put_file(
        &f.client,
        local.path(),
        "My World/datapacks/vein.zip",
        None,
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert!(located.disabled);
    assert_eq!(f.read("My World/datapacks/vein.zip.disabled"), b"updated");
    assert!(!f.exists("My World/datapacks/vein.zip"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_can_force_the_disabled_state() {
    let f = Fixture::new().await;
    f.write("mods/b.jar", b"old");
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), b"fresh").unwrap();

    let located = ops::put_file(
        &f.client,
        local.path(),
        "mods/a.jar",
        Some(true),
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(located.path, "mods/a.jar.disabled");
    assert_eq!(f.read("mods/a.jar.disabled"), b"fresh");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_manifest_round_trips_and_missing_or_damaged_ones_are_reported() {
    let f = Fixture::new().await;
    assert_eq!(
        manifest::read(&f.client).await.unwrap(),
        RemoteManifest::Missing
    );

    let rows = [row("mods/a.jar", Side::Server)];
    let written = build_manifest(
        rows.iter(),
        1,
        ManifestServer {
            loader: Some("fabric"),
            loader_version: Some("0.16.0"),
            game_version: Some("1.21.1"),
            ..plain_server(&HashSet::new())
        },
        Utc::now(),
    );
    manifest::write(&f.client, &written).await.unwrap();
    assert!(f.exists(MANIFEST_PATH));
    let text = String::from_utf8(f.read(MANIFEST_PATH)).unwrap();
    assert!(text.contains("\"revision\": 1"));
    assert_eq!(
        manifest::read(&f.client).await.unwrap(),
        RemoteManifest::Present(written.clone())
    );

    f.write(MANIFEST_PATH, b"{\"format\": 1, \"rev");
    assert_eq!(
        manifest::read(&f.client).await.unwrap(),
        RemoteManifest::Corrupt
    );

    f.write(MANIFEST_PATH, br#"{"format": 9}"#);
    assert_eq!(
        manifest::read(&f.client).await.unwrap(),
        RemoteManifest::Unsupported
    );

    manifest::write(&f.client, &written).await.unwrap();
    assert!(matches!(
        manifest::read(&f.client).await.unwrap(),
        RemoteManifest::Present(_)
    ));
}

fn row(path: &str, side: Side) -> ContentRow {
    let mut row = super::reconcile::new_row(&ScannedFile {
        kind: ContentKind::Mod,
        path: path.to_owned(),
        disabled: false,
        size: 3,
        modified: 1,
    });
    row.side = side;
    row.side_locked = true;
    row
}

/// One computer's view of a server: its rows and revisions.
struct Machine {
    rows: Vec<ContentRow>,
    revisions: LocalRevisions,
}

impl Machine {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            revisions: LocalRevisions {
                revision: 0,
                synced: 0,
            },
        }
    }

    /// What opening the content tab does on this computer.
    async fn open(&mut self, client: &SftpClient) {
        let files = scan(client, "world").await.unwrap();
        let remote = manifest::read(client).await.unwrap();
        let mut merged = merge_scan(files, std::mem::take(&mut self.rows));
        let outcome = sync_with_remote(
            &mut merged.entries,
            Vec::new(),
            self.revisions,
            &remote,
            &merged.created,
        );
        self.revisions = outcome.revisions;
        self.rows = merged.entries.into_iter().map(|entry| entry.row).collect();
        if let Some(revision) = outcome.rewrite {
            self.push(client, revision).await;
        }
    }

    async fn push(&mut self, client: &SftpClient, revision: u64) {
        let manifest: Manifest = build_manifest(
            self.rows.iter(),
            revision,
            plain_server(&HashSet::new()),
            Utc::now(),
        );
        manifest::write(client, &manifest).await.unwrap();
        self.revisions = LocalRevisions {
            revision,
            synced: revision,
        };
    }

    /// A change made here, followed by writing the manifest.
    async fn change_side(
        &mut self,
        client: &SftpClient,
        path: &str,
        side: Side,
    ) {
        let row = self.rows.iter_mut().find(|row| row.path == path).unwrap();
        row.side = side;
        row.side_locked = true;
        let revision = self.revisions.revision.max(self.revisions.synced) + 1;
        self.push(client, revision).await;
    }

    fn side(&self, path: &str) -> Side {
        self.rows.iter().find(|row| row.path == path).unwrap().side
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flags_follow_the_server_between_computers() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"1");
    f.write("mods/b.jar", b"2");
    let mut first = Machine::new();
    let mut second = Machine::new();

    first.open(&f.client).await;
    assert_eq!(first.revisions.revision, 1);
    assert!(f.exists(MANIFEST_PATH));

    first
        .change_side(&f.client, "mods/a.jar", Side::Server)
        .await;
    assert_eq!(first.revisions.revision, 2);

    second.open(&f.client).await;
    assert_eq!(second.side("mods/a.jar"), Side::Server);
    assert_eq!(second.revisions.synced, 2);

    second
        .change_side(&f.client, "mods/b.jar", Side::Server)
        .await;
    first.open(&f.client).await;
    assert_eq!(first.side("mods/b.jar"), Side::Server);
    assert_eq!(first.side("mods/a.jar"), Side::Server);
    assert_eq!(first.revisions.synced, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_changes_win_when_both_computers_changed_the_same_revision() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"1");
    let mut first = Machine::new();
    let mut second = Machine::new();
    first.open(&f.client).await;
    second.open(&f.client).await;

    second
        .change_side(&f.client, "mods/a.jar", Side::Client)
        .await;
    first.rows[0].side = Side::Server;
    first.revisions.revision += 1;

    first.open(&f.client).await;

    assert_eq!(first.side("mods/a.jar"), Side::Server);
    assert_eq!(first.revisions.synced, first.revisions.revision);
    assert_eq!(first.revisions.revision, 3);
    let RemoteManifest::Present(remote) =
        manifest::read(&f.client).await.unwrap()
    else {
        panic!("expected a manifest");
    };
    assert_eq!(remote.revision, 3);
    assert_eq!(remote.entries[0].side, Side::Server);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_damaged_manifest_is_regenerated_from_the_local_rows() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"1");
    let mut machine = Machine::new();
    machine.open(&f.client).await;
    machine
        .change_side(&f.client, "mods/a.jar", Side::Server)
        .await;

    f.write(MANIFEST_PATH, b"not json at all");
    machine.open(&f.client).await;

    let RemoteManifest::Present(remote) =
        manifest::read(&f.client).await.unwrap()
    else {
        panic!("expected a manifest");
    };
    assert_eq!(remote.revision, 1);
    assert_eq!(remote.entries[0].side, Side::Server);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_manifest_is_replaced_by_the_local_state() {
    let f = Fixture::new().await;
    f.write("mods/a.jar", b"1");
    let mut machine = Machine::new();
    machine.open(&f.client).await;
    machine
        .change_side(&f.client, "mods/a.jar", Side::Server)
        .await;
    let newer = f.read(MANIFEST_PATH);

    let mut older = machine.rows.clone();
    older[0].side = Side::Both;
    let stale = build_manifest(
        older.iter(),
        1,
        plain_server(&HashSet::new()),
        Utc::now(),
    );
    manifest::write(&f.client, &stale).await.unwrap();
    machine.open(&f.client).await;

    let RemoteManifest::Present(remote) =
        manifest::read(&f.client).await.unwrap()
    else {
        panic!("expected a manifest");
    };
    assert_eq!(remote.revision, 3);
    assert_eq!(remote.entries[0].side, Side::Server);
    assert_ne!(f.read(MANIFEST_PATH), newer);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_without_content_gets_no_manifest() {
    let f = Fixture::new().await;
    let mut machine = Machine::new();
    machine.open(&f.client).await;
    assert!(!f.exists(MANIFEST_PATH));
    assert!(!f.exists(".monolith"));
}
