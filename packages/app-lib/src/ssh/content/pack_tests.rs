//! Sharing content as a modpack, against the in-process SFTP server.
use super::manifest::RemoteManifest;
use super::model::{EntryState, Side};
use super::pack::{
    ExportMeta, ExportPlan, HostedFile, ImportPlan, pick_loader_version,
    plan_export, plan_import, select_items,
};
use super::pack_io::{
    FetchedFile, ImportContext, ImportOutcome, PackDownloads, apply_import,
    collect_extras, import_bytes, list_candidates, read_index, write_pack,
};
use super::progress::TransferReporter;
use super::reconcile::{
    Entry, ManifestServer, build_manifest, merge_scan, sync_with_remote,
};
use super::scan::scan;
use super::sync::LocalRevisions;
use super::tests::Fixture;
use crate::ErrorKind;
use crate::api::instance::ExportSelection;
use crate::api::pack::install_from::{
    CreatePackFile, EnvType, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::ssh::sftp::{ProgressCallback, SftpClient, TransferProgress};
use crate::ssh::tests::silent;
use crate::state::SideType;
use crate::util::content_hash::encode_hex;
use crate::util::fetch::IoSemaphore;
use async_trait::async_trait;
use chrono::Utc;
use parking_lot::Mutex;
use sha2::Digest;
use std::collections::{HashMap, HashSet};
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

async fn sample_entries(f: &Fixture) -> Vec<Entry> {
    let files = scan(&f.client, LEVEL).await.unwrap();
    let mut entries = merge_scan(files, Vec::new()).entries;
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
        apply_import(
            &context,
            &pack.index,
            &mut pack.reader,
            plan,
            &mut outcome,
        )
        .await
        .unwrap();
        for progress in seen.lock().iter() {
            assert!(
                progress.bytes_done <= progress.bytes_total,
                "{progress:?}"
            );
        }
        outcome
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
async fn the_export_tree_follows_the_layout_of_the_pack() {
    let f = sample_server().await;
    let paths = |candidates: Vec<crate::api::instance::PackExportCandidate>| {
        let mut paths: Vec<String> = candidates
            .iter()
            .map(|candidate| candidate.path.as_str().to_owned())
            .collect();
        paths.sort();
        paths
    };

    let root = list_candidates(&f.client, LEVEL, None).await.unwrap();
    let selected = root
        .iter()
        .filter(|candidate| candidate.default_selected)
        .count();
    assert_eq!(selected, 4);
    assert_eq!(
        paths(root),
        vec![
            "config",
            "datapacks",
            "mods",
            "plugins",
            "server.properties"
        ]
    );
    assert_eq!(
        paths(
            list_candidates(&f.client, LEVEL, Some("mods"))
                .await
                .unwrap()
        ),
        vec![
            "mods/clientonly.jar",
            "mods/hosted.jar",
            "mods/off.jar",
            "mods/serveronly.jar"
        ]
    );
    assert_eq!(
        paths(
            list_candidates(&f.client, LEVEL, Some("datapacks"))
                .await
                .unwrap()
        ),
        vec!["datapacks/vein.zip"]
    );
    assert_eq!(
        paths(
            list_candidates(&f.client, LEVEL, Some("config"))
                .await
                .unwrap()
        ),
        vec!["config/a.toml", "config/sub"]
    );
    assert!(
        list_candidates(&f.client, LEVEL, Some(LEVEL))
            .await
            .unwrap()
            .is_empty()
    );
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
    Import::new(HashMap::new())
        .apply(&b.client, &mut pack, &import, &HashMap::new())
        .await;

    assert_eq!(b.read("mods/serveronly.jar"), b"server only bytes");
    assert!(!b.exists("mods/serveronly.jar.disabled"));
    assert_eq!(b.read("mods/clientonly.jar.disabled"), b"client only bytes");
    assert!(!b.exists("mods/clientonly.jar"));
    assert!(!b.exists("config/a.toml"));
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resource_packs_and_shaders_travel_as_content_for_players_only() {
    let a = Fixture::new().await;
    a.write("mods/sodium.jar", b"mod bytes");
    a.write("resourcepacks/faithful.zip", b"resource pack bytes");
    a.write("shaderpacks/complementary.zip.disabled", b"shader bytes");
    let files = scan(&a.client, LEVEL).await.unwrap();
    let merged = merge_scan(files, Vec::new()).entries;
    let flags = |path: &str| {
        let entry =
            merged.iter().find(|entry| entry.file.path == path).unwrap();
        (entry.row.side, entry.row.enabled, entry.row.state())
    };
    assert_eq!(
        flags("resourcepacks/faithful.zip").0,
        Side::Client,
        "a resource pack is for players from the start"
    );
    assert!(flags("resourcepacks/faithful.zip").1);
    assert!(!flags("resourcepacks/faithful.zip").2.server_enabled());
    assert_eq!(flags("shaderpacks/complementary.zip").0, Side::Client);
    assert!(
        !flags("shaderpacks/complementary.zip").1,
        "the disabled name switches it off for players"
    );

    let selection = ExportSelection::new(
        ["mods", "resourcepacks", "shaderpacks"]
            .map(str::to_owned)
            .to_vec(),
        Vec::new(),
    );
    let resource_pack = hosted("faithful.zip", b"resource pack bytes");
    let items = select_items(&merged, &selection, |row| {
        (row.path == "resourcepacks/faithful.zip")
            .then(|| resource_pack.clone())
    });
    assert_eq!(items.len(), 3);
    let extras = collect_extras(&a.client, &selection, LEVEL).await.unwrap();
    assert!(
        extras.is_empty(),
        "pack folders are content, not extra files"
    );

    let plan = plan_export(&meta(), &items, &extras).unwrap();
    let hosted_pack = plan
        .index
        .files
        .iter()
        .find(|file| file.path.as_str() == "resourcepacks/faithful.zip")
        .unwrap();
    let env = hosted_pack.env.as_ref().unwrap();
    assert_eq!(env.get(&EnvType::Client), Some(&SideType::Required));
    assert_eq!(env.get(&EnvType::Server), Some(&SideType::Unsupported));

    let (_dir, path) = export(&a.client, &plan).await;
    assert_eq!(
        zip_names(&path),
        vec![
            "client-overrides/shaderpacks/complementary.zip.disabled",
            "modrinth.index.json",
            "overrides/mods/sodium.jar",
        ]
    );

    let b = Fixture::new().await;
    let mut pack = open_pack(&path).await;
    let import = plan_import(&pack.index, pack.reader.entries(), false);
    assert_eq!(import.content.len(), 3);
    for content in import
        .content
        .iter()
        .filter(|content| content.kind.player_only())
    {
        assert_eq!(content.state.side, Side::Client, "{}", content.file_name);
    }

    Import::new(HashMap::from([(
        resource_pack.url.clone(),
        b"resource pack bytes".to_vec(),
    )]))
    .apply(&b.client, &mut pack, &import, &HashMap::new())
    .await;

    assert_eq!(b.read("resourcepacks/faithful.zip"), b"resource pack bytes");
    assert_eq!(
        b.read("shaderpacks/complementary.zip.disabled"),
        b"shader bytes"
    );
    assert_eq!(b.read("mods/sodium.jar"), b"mod bytes");
    assert!(!b.exists("resourcepacks/faithful.zip.disabled"));
}

/// The entries a computer that never saw the server builds when the manifest
/// of `flagged` is on it and a change of its own is still pending.
async fn restored_from_manifest(f: &Fixture, flagged: &[Entry]) -> Vec<Entry> {
    let no_paths = HashSet::new();
    let written = build_manifest(
        flagged.iter().map(|entry| &entry.row),
        5,
        ManifestServer {
            loader: None,
            loader_version: None,
            game_version: None,
            modpack: None,
            modpack_paths: &no_paths,
        },
        Utc::now(),
    );
    let files = scan(&f.client, LEVEL).await.unwrap();
    let mut merged = merge_scan(files, Vec::new());
    sync_with_remote(
        &mut merged.entries,
        Vec::new(),
        LocalRevisions {
            revision: 1,
            synced: 0,
        },
        &RemoteManifest::Present(written),
        &merged.created,
    );
    merged.entries
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn player_content_with_a_stopped_file_is_exported_after_a_restore() {
    let a = sample_server().await;
    let flagged = sample_entries(&a).await;
    let restored = restored_from_manifest(&a, &flagged).await;
    let state_of = |path: &str| {
        restored
            .iter()
            .find(|entry| entry.file.path == path)
            .unwrap()
            .row
            .state()
    };
    assert_eq!(
        state_of("mods/clientonly.jar"),
        EntryState {
            side: Side::Client,
            enabled: true
        }
    );
    assert!(!state_of("mods/off.jar").enabled);

    let linked =
        |row: &crate::state::ssh_content::ContentRow| match row.path.as_str() {
            "mods/clientonly.jar" => {
                Some(hosted("clientonly.jar", b"client only bytes"))
            }
            _ => None,
        };
    let items = select_items(&restored, &selection(), linked);

    let plan = plan_export(&meta(), &items, &[]).unwrap();
    let listed = plan
        .index
        .files
        .iter()
        .find(|file| file.path.as_str() == "mods/clientonly.jar")
        .expect("player content is listed active, not as switched off");
    let env = listed.env.as_ref().unwrap();
    assert_eq!(env.get(&EnvType::Client), Some(&SideType::Required));
    assert_eq!(env.get(&EnvType::Server), Some(&SideType::Unsupported));
    assert!(
        plan.overrides
            .iter()
            .any(|file| file.entry_name == "overrides/mods/off.jar.disabled"),
        "switched off content keeps the stopped name"
    );
}
