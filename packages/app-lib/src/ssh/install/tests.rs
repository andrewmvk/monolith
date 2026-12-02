//! Installing and detecting against the in-process SFTP server. Nothing here
//! reaches the network: downloads are replaced by a fake.
use super::detect::{
    self, DetectedInstallation, EvidenceField, EvidenceSource,
};
use super::run::{JarDownloader, install_jar};
use super::source::{Checksum, JarSource};
use crate::ErrorKind;
use crate::ssh::sftp::{ProgressCallback, SftpClient, TransferProgress};
use crate::ssh::test_sftp::CWD;
use crate::ssh::tests::{
    Behavior, TestServer, connected_client, error_kind, leftover_files, silent,
    start_server,
};
use async_trait::async_trait;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

struct Fixture {
    server: TestServer,
    client: SftpClient,
}

impl Fixture {
    async fn new() -> Self {
        let server = start_server(Behavior::default()).await;
        let client = connected_client(&server).await.unwrap();
        Self { server, client }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.server
            .fs
            .host_path(&format!("{CWD}/{}", relative.trim_start_matches('/')))
    }

    fn write(&self, relative: &str, contents: &[u8]) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn read(&self, relative: &str) -> Vec<u8> {
        std::fs::read(self.path(relative)).unwrap()
    }

    fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    fn make_dir(&self, relative: &str) {
        std::fs::create_dir_all(self.path(relative)).unwrap();
    }

    fn leftovers(&self) -> Vec<String> {
        leftover_files(&self.server.fs.root)
    }
}

fn source_for(bytes: &[u8], checksum: Option<Checksum>) -> JarSource {
    JarSource {
        url: "https://example.invalid/server.jar".to_owned(),
        name: "server.jar".to_owned(),
        size: Some(bytes.len() as u64),
        checksum,
        loader_version: Some("1".to_owned()),
    }
}

/// Writes fixed bytes where the real download would, and can cancel part
/// way through.
struct FakeDownloader {
    bytes: Vec<u8>,
    cancel_while_downloading: Option<CancellationToken>,
    calls: Mutex<u32>,
}

impl FakeDownloader {
    fn new(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            cancel_while_downloading: None,
            calls: Mutex::new(0),
        }
    }
}

#[async_trait]
impl JarDownloader for FakeDownloader {
    async fn download(
        &self,
        _source: &JarSource,
        destination: &Path,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        _cancel: &CancellationToken,
    ) -> crate::Result<()> {
        *self.calls.lock() += 1;
        std::fs::write(destination, &self.bytes).unwrap();
        on_bytes(self.bytes.len() as u64);
        if let Some(token) = &self.cancel_while_downloading {
            token.cancel();
        }
        Ok(())
    }
}

fn sha256_of(bytes: &[u8]) -> String {
    crate::util::content_hash::encode_hex(Sha256::digest(bytes).as_slice())
}

#[tokio::test]
async fn a_jar_is_written_to_the_server() {
    let f = Fixture::new().await;
    let bytes = b"new jar contents".to_vec();
    let source = source_for(&bytes, Some(Checksum::Sha256(sha256_of(&bytes))));

    let reports = Arc::new(Mutex::new(Vec::<TransferProgress>::new()));
    let sink = reports.clone();
    let progress: ProgressCallback =
        Arc::new(move |report| sink.lock().push(report.clone()));
    let installed = install_jar(
        &f.client,
        &FakeDownloader::new(&bytes),
        &source,
        "server.jar",
        progress,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(installed, bytes.len() as u64);
    assert_eq!(f.read("server.jar"), bytes);
    assert!(f.leftovers().is_empty());
    let last = reports.lock().last().cloned().unwrap();
    assert_eq!(last.bytes_done, last.bytes_total);
}

#[tokio::test]
async fn replacing_a_jar_leaves_nothing_but_the_new_one() {
    let f = Fixture::new().await;
    f.write("server.jar", b"old jar");
    let bytes = b"new jar contents".to_vec();

    install_jar(
        &f.client,
        &FakeDownloader::new(&bytes),
        &source_for(&bytes, None),
        "server.jar",
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(f.read("server.jar"), bytes);
    assert!(!f.exists("server.jar.previous"));
    assert!(f.leftovers().is_empty());
}

#[tokio::test]
async fn a_jar_whose_checksum_does_not_match_never_reaches_the_server() {
    let f = Fixture::new().await;
    f.write("server.jar", b"working jar");
    let bytes = b"tampered".to_vec();
    let source = source_for(&bytes, Some(Checksum::Sha256("0".repeat(64))));

    let error = install_jar(
        &f.client,
        &FakeDownloader::new(&bytes),
        &source,
        "server.jar",
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error_kind(error),
        ErrorKind::SshInstallChecksum {
            algorithm: "SHA-256"
        }
    ));
    assert_eq!(f.read("server.jar"), b"working jar");
    assert!(f.leftovers().is_empty());
}

#[tokio::test]
async fn a_cancel_after_the_download_leaves_the_server_untouched() {
    let f = Fixture::new().await;
    f.write("server.jar", b"working jar");
    let cancel = CancellationToken::new();
    let mut downloader = FakeDownloader::new(b"new jar");
    downloader.cancel_while_downloading = Some(cancel.clone());

    let error = install_jar(
        &f.client,
        &downloader,
        &source_for(b"new jar", None),
        "server.jar",
        silent(),
        &cancel,
    )
    .await
    .unwrap_err();

    assert!(matches!(error_kind(error), ErrorKind::SshCancelled));
    assert_eq!(f.read("server.jar"), b"working jar");
    assert!(f.leftovers().is_empty());
}

#[tokio::test]
async fn a_cancelled_upload_leaves_the_old_jar_and_no_temporary_file() {
    let f = Fixture::new().await;
    f.write("server.jar", b"working jar");
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), vec![7u8; 600 * 1024]).unwrap();
    let cancel = CancellationToken::new();
    cancel.cancel();

    let error = f
        .client
        .upload_file_as(local.path(), "server.jar", silent(), &cancel)
        .await
        .unwrap_err();

    assert!(matches!(error_kind(error), ErrorKind::SshCancelled));
    assert_eq!(f.read("server.jar"), b"working jar");
    assert!(f.leftovers().is_empty());
}

#[tokio::test]
async fn a_folder_in_the_way_is_not_replaced() {
    let f = Fixture::new().await;
    f.make_dir("server.jar");
    let bytes = b"new jar".to_vec();

    let error = install_jar(
        &f.client,
        &FakeDownloader::new(&bytes),
        &source_for(&bytes, None),
        "server.jar",
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();

    assert!(matches!(error_kind(error), ErrorKind::SshPathExists(_)));
    assert!(f.path("server.jar").is_dir());
    assert!(f.leftovers().is_empty());
}

#[tokio::test]
async fn a_jar_name_cannot_leave_the_server_folder() {
    let f = Fixture::new().await;
    let bytes = b"new jar".to_vec();

    for name in ["../server.jar", "a/../../b.jar"] {
        let error = install_jar(
            &f.client,
            &FakeDownloader::new(&bytes),
            &source_for(&bytes, None),
            name,
            silent(),
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error_kind(error), ErrorKind::SshInvalidPath(_)),
            "{name}"
        );
    }
}

fn jar_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, contents) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(contents).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[tokio::test]
async fn an_entry_of_a_jar_is_read_without_the_rest() {
    let f = Fixture::new().await;
    let filler = vec![b'x'; 2 * 1024 * 1024];
    f.write(
        "server.jar",
        &jar_with(&[
            ("net/minecraft/Big.class", &filler),
            ("version.json", br#"{"id":"1.21.1"}"#),
        ]),
    );

    let found = f
        .client
        .read_zip_entry("server.jar", "version.json", 1024)
        .await
        .unwrap();
    assert_eq!(found.as_deref(), Some(&br#"{"id":"1.21.1"}"#[..]));
    assert_eq!(
        f.client
            .read_zip_entry("server.jar", "missing.json", 1024)
            .await
            .unwrap(),
        None
    );
    let error = f
        .client
        .read_zip_entry("server.jar", "net/minecraft/Big.class", 1024)
        .await
        .unwrap_err();
    assert!(matches!(
        error_kind(error),
        ErrorKind::SshFileTooLarge { .. }
    ));
}

#[tokio::test]
async fn a_file_that_is_not_a_zip_is_an_archive_error() {
    let f = Fixture::new().await;
    f.write("server.jar", b"this is not a zip file at all");
    let error = f
        .client
        .read_zip_entry("server.jar", "version.json", 1024)
        .await
        .unwrap_err();
    assert!(matches!(error_kind(error), ErrorKind::SshArchiveInvalid(_)));
}

#[tokio::test]
async fn an_empty_server_is_not_detected_as_anything() {
    let f = Fixture::new().await;
    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found, DetectedInstallation::default());
}

#[tokio::test]
async fn a_vanilla_jar_gives_the_game_version() {
    let f = Fixture::new().await;
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.20.4","name":"1.20.4"}"#)]),
    );

    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.game_version.as_deref(), Some("1.20.4"));
    assert_eq!(found.loader, None);
    assert!(found.evidence.iter().any(|item| {
        item.field == EvidenceField::GameVersion
            && item.source == EvidenceSource::JarVersionJson
            && item.detail.contains("server.jar")
    }));
}

#[tokio::test]
async fn fabric_is_found_from_its_libraries_and_the_jar() {
    let f = Fixture::new().await;
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.21.1"}"#)]),
    );
    f.write("libraries/net/fabricmc/fabric-loader/0.15.0/a.jar", b"a");
    f.write("libraries/net/fabricmc/fabric-loader/0.16.5/a.jar", b"a");
    f.make_dir(".fabric");

    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.loader.as_deref(), Some("fabric"));
    assert_eq!(found.loader_version.as_deref(), Some("0.16.5"));
    assert_eq!(found.game_version.as_deref(), Some("1.21.1"));
}

#[tokio::test]
async fn forge_and_neoforge_versions_come_from_their_library_folders() {
    let f = Fixture::new().await;
    f.write(
        "libraries/net/minecraftforge/forge/1.20.1-47.2.0/a.jar",
        b"a",
    );
    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.loader.as_deref(), Some("forge"));
    assert_eq!(found.loader_version.as_deref(), Some("47.2.0"));
    assert_eq!(found.game_version.as_deref(), Some("1.20.1"));

    let f = Fixture::new().await;
    f.write("libraries/net/neoforged/neoforge/21.1.77/a.jar", b"a");
    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.loader.as_deref(), Some("neoforge"));
    assert_eq!(found.loader_version.as_deref(), Some("21.1.77"));
    assert_eq!(found.game_version.as_deref(), Some("1.21.1"));
}

#[tokio::test]
async fn paper_is_found_from_its_config_and_log() {
    let f = Fixture::new().await;
    f.write("config/paper-global.yml", b"_version: 29\n");
    f.write(
        "logs/latest.log",
        b"[12:00:00] [Server thread/INFO]: Starting minecraft server version 1.21.1\n[12:00:02] [Server thread/INFO]: This server is running Paper version 1.21.1-133-main@7f7bc17 (2025-03-28T15:50:48Z) (Implementing API version 1.21.1-R0.1-SNAPSHOT)\n",
    );

    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.loader.as_deref(), Some("paper"));
    assert_eq!(found.game_version.as_deref(), Some("1.21.1"));
    assert_eq!(found.loader_version.as_deref(), Some("133"));
    assert!(found.evidence.iter().any(|item| {
        item.field == EvidenceField::Loader
            && item.source == EvidenceSource::LatestLog
    }));
}

#[tokio::test]
async fn a_purpur_config_wins_over_the_paper_one_it_is_built_on() {
    let f = Fixture::new().await;
    f.write("purpur.yml", b"config-version: 1\n");
    f.write("config/paper-global.yml", b"_version: 29\n");
    f.write("bukkit.yml", b"settings: {}\n");

    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.loader.as_deref(), Some("purpur"));
}

#[tokio::test]
async fn a_jar_that_is_not_a_zip_falls_back_to_its_name_and_markers() {
    let f = Fixture::new().await;
    f.write("paper-1.20.4-496.jar", b"not a zip");
    f.write("spigot.yml", b"config-version: 12\n");

    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.loader.as_deref(), Some("paper"));
    assert_eq!(found.game_version.as_deref(), Some("1.20.4"));
    assert_eq!(found.loader_version.as_deref(), Some("496"));
}

#[tokio::test]
async fn the_jar_version_wins_over_an_older_log() {
    let f = Fixture::new().await;
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.21.4"}"#)]),
    );
    f.write(
        "logs/latest.log",
        b"[12:00:00] [Server thread/INFO]: Starting minecraft server version 1.20.1\n",
    );

    let found = detect::detect(&f.client).await.unwrap();
    assert_eq!(found.game_version.as_deref(), Some("1.21.4"));
}

#[tokio::test]
async fn detection_only_reads() {
    let f = Fixture::new().await;
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.21.1"}"#)]),
    );
    f.write("libraries/net/fabricmc/fabric-loader/0.16.5/a.jar", b"a");
    let before = f.read("server.jar");
    detect::detect(&f.client).await.unwrap();
    assert_eq!(f.read("server.jar"), before);
    assert!(f.leftovers().is_empty());
}

fn manifest_json(extra: &str) -> Vec<u8> {
    format!(
        r#"{{"format":1,"revision":4,"updated_at":"2026-11-07T12:00:00Z",{extra}"entries":[]}}"#
    )
    .into_bytes()
}

#[tokio::test]
async fn discovery_reads_the_manifest_first() {
    let f = Fixture::new().await;
    f.write(
        ".monolith/manifest.json",
        &manifest_json(
            r#""loader":"fabric","loader_version":"0.16.5","game_version":"1.21.1","#,
        ),
    );
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.20.4"}"#)]),
    );

    let found = detect::discover(&f.client).await.unwrap();

    assert_eq!(found.loader.as_deref(), Some("fabric"));
    assert_eq!(found.game_version.as_deref(), Some("1.21.1"));
    assert_eq!(found.loader_version.as_deref(), Some("0.16.5"));
    assert_eq!(found.evidence.len(), 3);
    assert!(
        found
            .evidence
            .iter()
            .all(|item| item.source == EvidenceSource::Manifest)
    );
}

#[tokio::test]
async fn discovery_falls_back_to_the_markers_without_a_manifest() {
    let f = Fixture::new().await;
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.20.4"}"#)]),
    );

    let found = detect::discover(&f.client).await.unwrap();

    assert_eq!(found.game_version.as_deref(), Some("1.20.4"));
    assert!(
        found
            .evidence
            .iter()
            .all(|item| item.source != EvidenceSource::Manifest)
    );
}

#[tokio::test]
async fn discovery_rejects_hostile_values_of_the_manifest() {
    let f = Fixture::new().await;
    f.write(
        ".monolith/manifest.json",
        &manifest_json(
            r#""loader":"../fabric","loader_version":"1 2","game_version":"1.21.1; x","#,
        ),
    );

    let found = detect::discover(&f.client).await.unwrap();

    assert_eq!(found, DetectedInstallation::default());
}

#[tokio::test]
async fn a_manifest_that_names_less_is_completed_by_the_markers() {
    let f = Fixture::new().await;
    f.write(
        ".monolith/manifest.json",
        &manifest_json(r#""loader":"fabric","#),
    );
    f.write(
        "server.jar",
        &jar_with(&[("version.json", br#"{"id":"1.20.4"}"#)]),
    );

    let found = detect::discover(&f.client).await.unwrap();

    assert_eq!(found.loader.as_deref(), Some("fabric"));
    assert_eq!(found.game_version.as_deref(), Some("1.20.4"));
    let source = |field| {
        found
            .evidence
            .iter()
            .find(|item| item.field == field)
            .map(|item| item.source)
    };
    assert_eq!(
        source(EvidenceField::Loader),
        Some(EvidenceSource::Manifest)
    );
    assert_eq!(
        source(EvidenceField::GameVersion),
        Some(EvidenceSource::JarVersionJson)
    );
}

#[tokio::test]
async fn a_manifest_of_a_newer_format_is_not_trusted() {
    let f = Fixture::new().await;
    f.write(
        ".monolith/manifest.json",
        br#"{"format":2,"loader":"fabric","game_version":"1.21.1"}"#,
    );

    let found = detect::discover(&f.client).await.unwrap();

    assert_eq!(found, DetectedInstallation::default());
    assert_eq!(
        f.read(".monolith/manifest.json"),
        br#"{"format":2,"loader":"fabric","game_version":"1.21.1"}"#
    );
}

#[tokio::test]
async fn a_corrupt_manifest_is_ignored_by_discovery() {
    let f = Fixture::new().await;
    f.write(".monolith/manifest.json", b"{ not json");

    let found = detect::discover(&f.client).await.unwrap();

    assert_eq!(found, DetectedInstallation::default());
}
