//! Installing against the in-process SFTP server. Nothing here
//! reaches the network: downloads are replaced by a fake.
use super::run::{
    JarDownloader, has_any_file, install_jar, needs_server_install,
};
use super::source::JarSource;
use crate::ErrorKind;
use crate::ssh::sftp::{ProgressCallback, TransferProgress};
use crate::ssh::tests::{Fixture, error_kind, silent};
use async_trait::async_trait;
use parking_lot::Mutex;
use sha1_smol::Sha1;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn source_for(bytes: &[u8], sha1: Option<String>) -> JarSource {
    JarSource {
        url: "https://example.invalid/server.jar".to_owned(),
        name: "server.jar".to_owned(),
        size: Some(bytes.len() as u64),
        sha1,
        loader_version: Some("1".to_owned()),
    }
}

/// Writes fixed bytes where the real download would, and can cancel part
/// way through.
pub(super) struct FakeDownloader {
    bytes: Vec<u8>,
    cancel_while_downloading: Option<CancellationToken>,
    pub(super) calls: Mutex<u32>,
}

impl FakeDownloader {
    pub(super) fn new(bytes: &[u8]) -> Self {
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

fn sha1_of(bytes: &[u8]) -> String {
    Sha1::from(bytes).digest().to_string()
}

#[tokio::test]
async fn a_jar_is_written_to_the_server() {
    let f = Fixture::new().await;
    let bytes = b"new jar contents".to_vec();
    let source = source_for(&bytes, Some(sha1_of(&bytes)));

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
    let source = source_for(&bytes, Some("0".repeat(40)));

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
        ErrorKind::SshInstallChecksum { algorithm: "SHA-1" }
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
#[test]
fn a_recorded_platform_without_its_start_file_is_installed() {
    assert!(needs_server_install(true, false, false));
    assert!(needs_server_install(true, false, true));
    assert!(needs_server_install(true, true, false));
    assert!(!needs_server_install(true, true, true));
    assert!(!needs_server_install(false, true, false));
    assert!(!needs_server_install(false, false, false));
}

#[tokio::test]
async fn the_start_file_tells_an_installed_server_from_a_recorded_one() {
    let f = Fixture::new().await;
    let fabric = vec!["fabric-server-launch.jar".to_owned()];
    assert!(!has_any_file(&f.client, &fabric).await.unwrap());

    f.write("server.jar", b"vanilla");
    assert!(!has_any_file(&f.client, &fabric).await.unwrap());

    f.write("fabric-server-launch.jar", b"fabric");
    assert!(has_any_file(&f.client, &fabric).await.unwrap());
    assert!(
        has_any_file(
            &f.client,
            &["missing.jar".to_owned(), "server.jar".to_owned()]
        )
        .await
        .unwrap()
    );
    assert!(!has_any_file(&f.client, &[]).await.unwrap());
}
