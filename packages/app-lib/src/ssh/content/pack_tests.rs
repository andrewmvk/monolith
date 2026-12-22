//! Sharing content as a modpack, against the in-process SFTP server.
use super::inspect::needs_reading;
use super::model::{EntryState, Side};
use super::pack::{
    ExportMeta, ExportPlan, HostedFile, INVITE_CARRY_LIMIT, ImportPlan,
    OverrideFile, pick_loader_version, plan_export, plan_import, select_items,
};
use super::pack_io::{
    FetchedFile, ImportContext, ImportOutcome, PackDownloads, apply_import,
    collect_extras, import_bytes, read_index, write_pack,
};
use super::progress::TransferReporter;
use super::reconcile::{Entry, imported_entry, merge_scan};
use super::scan::scan;
use super::tests::Fixture;
use crate::ErrorKind;
use crate::api::instance::ExportSelection;
use crate::api::pack::install_from::{
    CreatePackFile, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::ssh::sftp::{ProgressCallback, SftpClient, TransferProgress};
use crate::ssh::tests::{kind, silent, zip_bytes};
use crate::util::content_hash::encode_hex;
use crate::util::fetch::IoSemaphore;
use async_trait::async_trait;
use parking_lot::Mutex;
use sha2::Digest;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

const LEVEL: &str = "My World";

fn sha1_hex(bytes: &[u8]) -> String {
    sha1_smol::Sha1::from(bytes).hexdigest()
}

fn hosted(name: &str, bytes: &[u8]) -> HostedFile {
    HostedFile {
        url: format!("https://cdn.modrinth.com/data/x/versions/y/{name}"),
        size: bytes.len() as u32,
        sha1: sha1_hex(bytes),
        sha512: encode_hex(sha2::Sha512::digest(bytes).as_slice()),
    }
}

/// Serves the files a pack lists from memory, checking their hashes.
struct FakeDownloads {
    files: HashMap<String, Vec<u8>>,
    dir: tempfile::TempDir,
    fetched: AtomicUsize,
}

#[async_trait]
impl PackDownloads for FakeDownloads {
    async fn fetch(
        &self,
        file: &PackFile,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        _cancel: &CancellationToken,
    ) -> crate::Result<FetchedFile> {
        let count = self.fetched.fetch_add(1, Ordering::SeqCst);
        let bytes = self.files.get(&file.downloads[0]).ok_or_else(|| {
            ErrorKind::InputError(format!(
                "no such download {}",
                file.downloads[0]
            ))
        })?;
        assert_eq!(
            file.hashes.get(&PackFileHash::Sha1),
            Some(&sha1_hex(bytes))
        );
        let path = self.dir.path().join(format!("download-{count}"));
        std::fs::write(&path, bytes).unwrap();
        on_bytes(bytes.len() as u64);
        Ok(FetchedFile {
            path,
            keep_alive: Box::new(()),
        })
    }
}

fn flag(entries: &mut [Entry], path: &str, side: Side, enabled: bool) {
    let entry = entries
        .iter_mut()
        .find(|entry| entry.file.path == path)
        .unwrap();
    let state = EntryState { side, enabled }.with_file(!entry.file.disabled);
    entry.row.set_state(state);
    entry.row.side_locked = true;
}

fn selection() -> ExportSelection {
    ExportSelection::new(
        ["mods", "plugins", "datapacks", "config"]
            .map(str::to_owned)
            .to_vec(),
        Vec::new(),
    )
}

async fn sample_server() -> Fixture {
    let f = Fixture::new().await;
    f.write("mods/hosted.jar", b"hosted bytes");
    f.write("mods/serveronly.jar", b"server only bytes");
    f.write("mods/clientonly.jar.disabled", b"client only bytes");
    f.write("mods/off.jar.disabled", b"switched off bytes");
    f.write("mods/notes.txt", b"not content");
    f.write("plugins/Essentials.jar", b"plugin bytes");
    f.write("My World/datapacks/vein.zip", b"datapack bytes");
    f.write("My World/level.dat", b"world data");
    f.write("config/a.toml", b"a = 1");
    f.write("config/sub/b.toml", b"b = 2");
    f.write("config/run.bat", b"echo");
    f.write("server.properties", b"level-name=My World\n");
    f.write("start.sh", b"#!/bin/sh");
    f.write("logs/latest.log", b"log");
    f.write(".monolith/manifest.json", b"{}");
    f
}

async fn sample_entries_of(f: &Fixture) -> Vec<Entry> {
    let files = scan(&f.client, LEVEL, &[]).await.unwrap();
    merge_scan(files, Vec::new(), None).entries
}

async fn sample_entries(f: &Fixture) -> Vec<Entry> {
    let mut entries = sample_entries_of(f).await;
    flag(&mut entries, "mods/hosted.jar", Side::Both, true);
    flag(&mut entries, "mods/serveronly.jar", Side::Server, true);
    flag(&mut entries, "mods/clientonly.jar", Side::Client, true);
    flag(&mut entries, "mods/off.jar", Side::Both, false);
    entries
}

fn meta() -> ExportMeta {
    ExportMeta {
        name: "My server".to_owned(),
        version_id: "2.0.0".to_owned(),
        summary: None,
        game_version: "1.21.1".to_owned(),
        loader: Some((PackDependency::FabricLoader, "0.16.0".to_owned())),
        player_only: false,
        invite: false,
    }
}

async fn export(
    client: &SftpClient,
    plan: &ExportPlan,
) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("server.mrpack");
    write_pack(client, plan, &pack, silent(), &CancellationToken::new())
        .await
        .unwrap();
    (dir, pack)
}

struct OpenPack {
    reader: MrpackZipReader,
    index: PackFormat,
}

async fn open_pack(path: &Path) -> OpenPack {
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(path.to_path_buf()))
            .await
            .unwrap();
    let index = read_index(&mut reader).await.unwrap();
    OpenPack { reader, index }
}

/// What importing a pack needs besides the server to import into.
struct Import {
    downloads: FakeDownloads,
    work: tempfile::TempDir,
    io: IoSemaphore,
    cancel: CancellationToken,
}

impl Import {
    fn new(downloads: HashMap<String, Vec<u8>>) -> Self {
        Self {
            downloads: FakeDownloads {
                files: downloads,
                dir: tempfile::tempdir().unwrap(),
                fetched: AtomicUsize::new(0),
            },
            work: tempfile::tempdir().unwrap(),
            io: IoSemaphore(Semaphore::new(4)),
            cancel: CancellationToken::new(),
        }
    }

    fn fetched(&self) -> usize {
        self.downloads.fetched.load(Ordering::SeqCst)
    }

    async fn apply(
        &self,
        client: &SftpClient,
        pack: &mut OpenPack,
        plan: &ImportPlan,
        present: &HashMap<String, String>,
    ) -> ImportOutcome {
        let (outcome, result) = self.run(client, pack, plan, present).await;
        result.unwrap();
        outcome
    }

    /// Imports and says how it ended. The progress that was reported must
    /// never go back or past the total.
    async fn run(
        &self,
        client: &SftpClient,
        pack: &mut OpenPack,
        plan: &ImportPlan,
        present: &HashMap<String, String>,
    ) -> (ImportOutcome, crate::Result<()>) {
        let seen = Arc::new(Mutex::new(Vec::<TransferProgress>::new()));
        let sink = seen.clone();
        let callback: ProgressCallback =
            Arc::new(move |progress| sink.lock().push(progress.clone()));
        let context = ImportContext {
            client,
            downloads: &self.downloads,
            level_name: LEVEL,
            present,
            work_dir: self.work.path(),
            io: &self.io,
            progress: TransferReporter::new(
                callback,
                import_bytes(plan, present, LEVEL),
                (plan.content.len() + plan.files.len()) as u64,
            ),
            cancel: &self.cancel,
        };
        let mut outcome = ImportOutcome::default();
        let result = apply_import(
            &context,
            &pack.index,
            &mut pack.reader,
            plan,
            &mut outcome,
        )
        .await;
        let seen = seen.lock();
        for progress in seen.iter() {
            assert!(
                progress.bytes_done <= progress.bytes_total,
                "{progress:?}"
            );
        }
        assert!(
            seen.windows(2)
                .all(|pair| pair[0].bytes_done <= pair[1].bytes_done
                    && pair[0].files_done <= pair[1].files_done),
            "{seen:?}"
        );
        if result.is_ok() {
            let last = seen.last().expect("progress is reported");
            assert_eq!(last.bytes_done, last.bytes_total, "{last:?}");
            assert_eq!(last.files_done, last.files_total, "{last:?}");
        }
        (outcome, result)
    }
}

fn zip_names(path: &Path) -> Vec<String> {
    let archive =
        zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut names: Vec<String> = archive
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pack_carries_content_and_its_sides_from_one_server_to_another() {
    let a = sample_server().await;
    let entries = sample_entries(&a).await;
    let hosted_files: HashMap<&str, HostedFile> = HashMap::from([
        ("mods/hosted.jar", hosted("hosted.jar", b"hosted bytes")),
        ("mods/off.jar", hosted("off.jar", b"switched off bytes")),
    ]);
    let items = select_items(&entries, &selection(), |row| {
        hosted_files.get(row.path.as_str()).cloned()
    });
    assert_eq!(items.len(), 6);
    let extras = collect_extras(&a.client, &selection(), LEVEL)
        .await
        .unwrap();
    assert_eq!(
        extras
            .iter()
            .map(|extra| extra.path.as_str())
            .collect::<Vec<_>>(),
        vec!["config/a.toml", "config/sub/b.toml"]
    );

    let plan = plan_export(&meta(), &items, &extras).unwrap();
    let (_dir, path) = export(&a.client, &plan).await;

    assert_eq!(
        zip_names(&path),
        vec![
            "client-overrides/mods/clientonly.jar",
            "modrinth.index.json",
            "overrides/config/a.toml",
            "overrides/config/sub/b.toml",
            "server-overrides/datapacks/vein.zip",
            "server-overrides/mods/serveronly.jar",
            "server-overrides/plugins/Essentials.jar",
        ]
    );

    let b = Fixture::new().await;
    let mut pack = open_pack(&path).await;
    assert_eq!(pack.index.name, "My server");
    assert_eq!(pack.index.version_id, "2.0.0");
    let import = plan_import(&pack.index, pack.reader.entries(), true);
    assert_eq!(import.content.len(), 6);
    assert_eq!(import.files.len(), 2);

    let importer = Import::new(HashMap::from([
        (
            hosted_files["mods/hosted.jar"].url.clone(),
            b"hosted bytes".to_vec(),
        ),
        (
            hosted_files["mods/off.jar"].url.clone(),
            b"switched off bytes".to_vec(),
        ),
    ]));
    let outcome = importer
        .apply(&b.client, &mut pack, &import, &HashMap::new())
        .await;

    assert_eq!(b.read("mods/hosted.jar"), b"hosted bytes");
    assert_eq!(b.read("mods/serveronly.jar"), b"server only bytes");
    assert_eq!(b.read("mods/clientonly.jar.disabled"), b"client only bytes");
    assert!(!b.exists("mods/clientonly.jar"));
    assert_eq!(b.read("mods/off.jar.disabled"), b"switched off bytes");
    assert_eq!(b.read("plugins/Essentials.jar"), b"plugin bytes");
    assert_eq!(b.read("My World/datapacks/vein.zip"), b"datapack bytes");
    assert_eq!(b.read("config/a.toml"), b"a = 1");
    assert_eq!(b.read("config/sub/b.toml"), b"b = 2");
    assert!(!b.exists("start.sh"));
    assert!(!b.exists("config/run.bat"));
    assert!(!b.exists("server.properties"));
    assert_eq!(outcome.files, 2);
    assert_eq!(importer.fetched(), 2);

    let state_of = |path: &str| {
        outcome
            .content
            .iter()
            .find(|content| content.path == path)
            .map(|content| (content.item.state, content.disabled))
            .unwrap()
    };
    let flags = |side, enabled| EntryState { side, enabled };
    assert_eq!(
        state_of("mods/hosted.jar"),
        (flags(Side::Both, true), false)
    );
    assert_eq!(
        state_of("mods/serveronly.jar"),
        (flags(Side::Server, true), false)
    );
    assert_eq!(
        state_of("mods/clientonly.jar"),
        (flags(Side::Client, true), true)
    );
    assert_eq!(state_of("mods/off.jar"), (flags(Side::Both, false), true));

    let present: HashMap<String, String> = outcome
        .content
        .iter()
        .filter_map(|content| {
            Some((content.path.clone(), content.item.sha1.clone()?))
        })
        .collect();
    let again = importer
        .apply(&b.client, &mut pack, &import, &present)
        .await;
    assert_eq!(importer.fetched(), 2);
    assert_eq!(again.content.len(), 6);
    assert_eq!(b.read("mods/off.jar.disabled"), b"switched off bytes");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn importing_switches_content_to_the_name_its_side_asks_for() {
    let a = sample_server().await;
    let entries = sample_entries(&a).await;
    let items = select_items(&entries, &selection(), |_| None);
    let plan = plan_export(&meta(), &items, &[]).unwrap();
    let (_dir, path) = export(&a.client, &plan).await;

    let b = Fixture::new().await;
    b.write("mods/serveronly.jar.disabled", b"stale");
    b.write("mods/clientonly.jar", b"stale");
    let mut pack = open_pack(&path).await;
    let import = plan_import(&pack.index, pack.reader.entries(), false);
    let outcome = Import::new(HashMap::new())
        .apply(&b.client, &mut pack, &import, &HashMap::new())
        .await;
    let imported = |path: &str| {
        outcome
            .content
            .iter()
            .find(|content| content.path == path)
            .map(|content| (content.size, content.disabled))
            .unwrap()
    };
    assert_eq!(imported("mods/serveronly.jar"), (17, false));
    assert_eq!(imported("mods/clientonly.jar"), (17, true));

    assert_eq!(b.read("mods/serveronly.jar"), b"server only bytes");
    assert!(!b.exists("mods/serveronly.jar.disabled"));
    assert_eq!(b.read("mods/clientonly.jar.disabled"), b"client only bytes");
    assert!(!b.exists("mods/clientonly.jar"));
    assert!(!b.exists("config/a.toml"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn imported_content_is_known_without_reading_it_from_the_server() {
    let mod_jar = zip_bytes(&[(
        "fabric.mod.json",
        br#"{"id":"library","name":"Library","version":"1.2"}"#,
    )]);
    let a = Fixture::new().await;
    a.write("mods/library.jar", &mod_jar);
    a.write("mods/off.jar.disabled", b"switched off bytes");
    let entries = sample_entries_of(&a).await;
    let items = select_items(&entries, &selection(), |_| None);
    let plan = plan_export(&meta(), &items, &[]).unwrap();
    let (_dir, path) = export(&a.client, &plan).await;

    let b = Fixture::new().await;
    let mut pack = open_pack(&path).await;
    let import = plan_import(&pack.index, pack.reader.entries(), true);
    b.server.fs.reset_requests();
    let outcome = Import::new(HashMap::new())
        .apply(&b.client, &mut pack, &import, &HashMap::new())
        .await;

    let rows: Vec<_> = outcome
        .content
        .iter()
        .map(|content| imported_entry(None, content).row)
        .collect();
    let files = scan(&b.client, LEVEL, &rows).await.unwrap();
    let merged = merge_scan(files, rows.clone(), None);

    assert_eq!(b.server.fs.requests("read"), 0);
    assert_eq!(rows.len(), 2);
    assert!(merged.changed.is_empty(), "{:?}", merged.changed);
    for (entry, recorded) in merged.entries.iter().zip(&rows) {
        assert!(!needs_reading(entry), "{:?}", entry.row);
        assert_eq!(entry.row.sha1, recorded.sha1);
        assert_eq!(entry.row.sha512, recorded.sha512);
        assert_eq!(entry.row.mod_id, recorded.mod_id);
        assert_eq!(entry.row.embedded_name, recorded.embedded_name);
    }
    let library = merged
        .entries
        .iter()
        .find(|entry| entry.file.path == "mods/library.jar")
        .unwrap();
    assert_eq!(library.row.mod_id.as_deref(), Some("library"));
    assert_eq!(library.row.embedded_name.as_deref(), Some("Library"));
    assert_eq!(library.row.sha1, Some(sha1_hex(&mod_jar)));
}

/// A server with `count` small files in folders of `config`, exported with
/// them as the extra files of a pack.
async fn pack_of_small_files(count: usize) -> (tempfile::TempDir, PathBuf) {
    let a = Fixture::new().await;
    for number in 0..count {
        a.write(
            &format!("config/group{}/file{number}.toml", number % 5),
            format!("value = {number}").as_bytes(),
        );
    }
    let extras = collect_extras(&a.client, &selection(), LEVEL)
        .await
        .unwrap();
    assert_eq!(extras.len(), count);
    let plan = plan_export(&meta(), &[], &extras).unwrap();
    export(&a.client, &plan).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_small_files_are_put_on_the_server_side_by_side() {
    let count = 60;
    let (_dir, path) = pack_of_small_files(count).await;
    let b = Fixture::new().await;
    let mut pack = open_pack(&path).await;
    let import = plan_import(&pack.index, pack.reader.entries(), true);
    assert_eq!(import.files.len(), count);
    b.server.fs.reset_requests();

    let outcome = Import::new(HashMap::new())
        .apply(&b.client, &mut pack, &import, &HashMap::new())
        .await;

    assert_eq!(outcome.written.len(), count);
    assert_eq!(outcome.written["config/group3/file3.toml"].size, 9);
    assert_eq!(outcome.files, count);
    for number in 0..count {
        assert_eq!(
            b.read(&format!("config/group{}/file{number}.toml", number % 5)),
            format!("value = {number}").as_bytes()
        );
    }
    assert!(b.leftovers().is_empty());
    let fs = &b.server.fs;
    assert_eq!(fs.requests("mkdir"), 6);
    assert_eq!(fs.requests("open"), count);
    assert_eq!(fs.requests("posix-rename"), count);
    assert!(
        fs.total_requests() <= count * 5 + 80,
        "{} requests for {count} files",
        fs.total_requests()
    );
    let most = fs.most_open_writes.load(Ordering::SeqCst);
    assert!((2..=8).contains(&most), "{most} files open at once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_was_put_on_the_server_stays_recorded_when_a_file_fails() {
    let count = 30;
    let (_dir, path) = pack_of_small_files(count).await;
    let b = Fixture::new().await;
    b.make_dir("config/group2/file7.toml");
    let mut pack = open_pack(&path).await;
    let import = plan_import(&pack.index, pack.reader.entries(), true);

    let (outcome, result) = Import::new(HashMap::new())
        .run(&b.client, &mut pack, &import, &HashMap::new())
        .await;

    assert!(matches!(
        kind(result),
        ErrorKind::SshPathExists(path) if path.ends_with("file7.toml")
    ));
    let written = (0..count)
        .filter(|number| {
            b.path(&format!("config/group{}/file{number}.toml", number % 5))
                .is_file()
        })
        .count();
    assert_eq!(outcome.files, written);
    assert!(outcome.files < count);
    assert!(b.path("config/group2/file7.toml").is_dir());
    assert!(b.leftovers().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_export_writes_nothing() {
    let a = sample_server().await;
    let entries = sample_entries(&a).await;
    let items = select_items(&entries, &selection(), |_| None);
    let plan = plan_export(&meta(), &items, &[]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("server.mrpack");
    let cancel = CancellationToken::new();
    cancel.cancel();

    let result = write_pack(&a.client, &plan, &pack, silent(), &cancel).await;

    assert!(matches!(
        result.unwrap_err().downcast::<ErrorKind>(),
        Ok(ErrorKind::SshCancelled)
    ));
    assert!(!pack.exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_file_that_is_not_a_pack_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("not-a-pack.mrpack");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    writer
        .start_file("readme.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut writer, b"hello").unwrap();
    writer.finish().unwrap();

    let mut reader = MrpackZipReader::new(&CreatePackFile::Path(path))
        .await
        .unwrap();

    assert!(read_index(&mut reader).await.is_err());
}

fn manifest(json: &str) -> minecraft_meta_manifest::fabriclike::Manifest {
    serde_json::from_str(json).unwrap()
}

#[test]
fn the_newest_stable_loader_version_is_picked_for_a_game_version() {
    let direct = manifest(
        r#"{"gameVersions":[{"id":"1.21.1","stable":true,"loaders":[
            {"id":"0.17.0-beta","url":"https://x.test/a","stable":false},
            {"id":"0.16.5","url":"https://x.test/b","stable":true},
            {"id":"0.16.4","url":"https://x.test/c","stable":true}]}]}"#,
    );
    assert_eq!(
        pick_loader_version(&direct, "1.21.1").as_deref(),
        Some("0.16.5")
    );
    assert_eq!(pick_loader_version(&direct, "1.20.1"), None);

    let only_unstable = manifest(
        r#"{"gameVersions":[{"id":"1.21.1","stable":true,"loaders":[
            {"id":"0.17.0-beta","url":"https://x.test/a","stable":false}]}]}"#,
    );
    assert_eq!(
        pick_loader_version(&only_unstable, "1.21.1").as_deref(),
        Some("0.17.0-beta")
    );

    let grouped = manifest(
        r#"{"gameVersions":[{"id":"1.20.4","stable":true,"versionGroup":"1.20","loaders":[]}],
            "versionGroups":[{"id":"1.20","loaders":[
            {"id":"49.0.1","url":"https://x.test/a","stable":true}]}]}"#,
    );
    assert_eq!(
        pick_loader_version(&grouped, "1.20.4").as_deref(),
        Some("49.0.1")
    );

    let placeholder = manifest(
        r#"{"gameVersions":[
            {"id":"${modrinth.gameVersion}","stable":true,"loaders":[
              {"id":"21.1.1","url":"https://x.test/a","stable":true}]},
            {"id":"1.21.1","stable":true,"loaders":[]}]}"#,
    );
    assert_eq!(
        pick_loader_version(&placeholder, "1.21.1").as_deref(),
        Some("21.1.1")
    );
    assert_eq!(pick_loader_version(&placeholder, "1.19"), None);
}
fn invite_manifest(revision: u64) -> crate::invite::manifest::InviteManifest {
    crate::invite::manifest::InviteManifest {
        format: crate::invite::manifest::MANIFEST_FORMAT,
        server_name: "My server".to_owned(),
        address: "play.example.com".to_owned(),
        game_version: Some("1.21.1".to_owned()),
        loader: Some("fabric".to_owned()),
        loader_version: Some("0.16.0".to_owned()),
        invite_id: "0123456789abcdef".to_owned(),
        revision,
        icon_url: None,
        update_service: None,
        embedded: std::collections::BTreeMap::new(),
        curseforge: Vec::new(),
        links: std::collections::BTreeMap::new(),
        modpack: None,
        removed: Vec::new(),
    }
}

async fn invite_pack(
    a: &Fixture,
    hosted_files: &HashMap<&str, HostedFile>,
) -> PathBuf {
    let entries = sample_entries(a).await;
    let everything = ExportSelection::new(
        [
            "mods",
            "plugins",
            "datapacks",
            "config",
            "server.properties",
        ]
        .map(str::to_owned)
        .to_vec(),
        Vec::new(),
    );
    let items = select_items(&entries, &everything, |row| {
        hosted_files.get(row.path.as_str()).cloned()
    });
    let extras = collect_extras(&a.client, &everything, LEVEL).await.unwrap();
    let mut export_meta = meta();
    export_meta.player_only = true;
    export_meta.invite = true;
    let mut plan = plan_export(&export_meta, &items, &extras).unwrap();
    plan.invite = Some(invite_manifest(4));
    let (dir, pack) = export(&a.client, &plan).await;
    let _kept = dir.keep();
    pack
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_invite_holds_only_what_players_need() {
    let a = sample_server().await;
    a.write("config/bot-token.toml", b"token = 'secret'");
    a.write("config/rcon.password", b"hunter2");
    a.write("config/server.key", b"key");
    let hosted_files = HashMap::from([(
        "mods/hosted.jar",
        hosted("hosted.jar", b"hosted bytes"),
    )]);

    let pack = invite_pack(&a, &hosted_files).await;

    let names = zip_names(&pack);
    assert!(names.contains(&"monolith-server.json".to_owned()));
    assert!(names.contains(&"modrinth.index.json".to_owned()));
    assert!(names.contains(&"overrides/config/a.toml".to_owned()));
    for name in &names {
        assert!(!name.starts_with("server-overrides/"), "{name}");
    }
    let joined = names.join("\n");
    for hidden in [
        "serveronly",
        "clientonly",
        "Essentials",
        "server.properties",
        "token",
        "rcon",
        "server.key",
        "off.jar",
        ".monolith",
    ] {
        assert!(!joined.contains(hidden), "{hidden} leaked into {joined}");
    }

    let read = crate::invite::read::read_invite(&pack)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.manifest.revision, 4);
    assert_eq!(read.manifest.address, "play.example.com");
    let embedded: Vec<&str> = read
        .installed
        .files
        .iter()
        .filter(|file| file.embedded)
        .map(|file| file.path.as_str())
        .collect();
    assert!(embedded.contains(&"config/a.toml"));
    assert!(read.manifest.embedded.len() >= embedded.len());
    let side_of = |path: &str| {
        read.installed
            .files
            .iter()
            .find(|file| file.path == path)
            .map(|file| file.server_side)
    };
    assert_eq!(side_of("config/a.toml"), Some(true));
    assert!(
        read.installed
            .files
            .iter()
            .filter(|file| !file.embedded && file.kind.is_some())
            .all(|file| file.server_side)
    );
    let linked = read
        .installed
        .files
        .iter()
        .find(|file| file.path == "mods/hosted.jar")
        .unwrap();
    assert_eq!(linked.host.as_deref(), Some("cdn.modrinth.com"));
    assert!(!linked.embedded);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writing_an_invite_refuses_content_and_more_than_it_may_carry() {
    let a = sample_server().await;
    let mut export_meta = meta();
    export_meta.player_only = true;
    export_meta.invite = true;
    let mut plan = plan_export(&export_meta, &[], &[]).unwrap();
    plan.invite = Some(invite_manifest(1));
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("server.mrpack");

    plan.overrides = vec![OverrideFile {
        remote_path: "mods/both.jar".to_owned(),
        entry_name: "overrides/mods/both.jar".to_owned(),
        size: 5,
    }];
    let cancel = CancellationToken::new();
    assert!(
        write_pack(&a.client, &plan, &pack, silent(), &cancel)
            .await
            .is_err()
    );

    plan.overrides = vec![OverrideFile {
        remote_path: "config/a.toml".to_owned(),
        entry_name: "overrides/config/a.toml".to_owned(),
        size: INVITE_CARRY_LIMIT + 1,
    }];
    let cancel = CancellationToken::new();
    assert!(
        write_pack(&a.client, &plan, &pack, silent(), &cancel)
            .await
            .is_err()
    );
    assert!(!pack.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_invite_that_links_to_a_host_that_is_not_allowed_is_refused() {
    let a = sample_server().await;
    let mut file = hosted("hosted.jar", b"hosted bytes");
    file.url = "https://example.com/hosted.jar".to_owned();
    let hosted_files = HashMap::from([("mods/hosted.jar", file)]);

    let pack = invite_pack(&a, &hosted_files).await;

    let error = crate::invite::read::read_invite(&pack)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("not allowed"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plain_modpack_is_not_an_invite() {
    let a = sample_server().await;
    let entries = sample_entries(&a).await;
    let items = select_items(&entries, &selection(), |_| None);
    let plan = plan_export(&meta(), &items, &[]).unwrap();
    let (_dir, pack) = export(&a.client, &plan).await;

    assert!(!crate::invite::read::is_invite(&pack).await.unwrap());
    assert!(
        crate::invite::read::read_invite(&pack)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_invite_leaves_out_stopped_and_server_only_content() {
    let a = sample_server().await;
    let entries = sample_entries(&a).await;
    let linked =
        |row: &crate::state::ssh_content::ContentRow| match row.path.as_str() {
            "mods/clientonly.jar" => {
                Some(hosted("clientonly.jar", b"client only bytes"))
            }
            _ => None,
        };
    let items = select_items(&entries, &selection(), linked);

    let mut for_players = meta();
    for_players.player_only = true;
    let invite = plan_export(&for_players, &items, &[]).unwrap();
    let names: Vec<&str> = invite
        .index
        .files
        .iter()
        .map(|file| file.path.as_str())
        .chain(invite.overrides.iter().map(|file| file.entry_name.as_str()))
        .collect();
    assert!(names.contains(&"mods/clientonly.jar"), "{names:?}");
    assert!(
        names.iter().all(|name| !name.contains("off.jar")),
        "{names:?}"
    );
    assert!(
        names.iter().all(|name| !name.contains("serveronly")),
        "{names:?}"
    );
}
