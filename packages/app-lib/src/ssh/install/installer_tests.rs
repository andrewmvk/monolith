use super::installer::download_installer;
use super::source::JarSource;
use super::tests::FakeDownloader;
use crate::ErrorKind;
use crate::ssh::content::pack::is_shareable_file;
use crate::ssh::tests::{Behavior, ExecReply, Fixture, error_kind, silent};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const INSTALLER_NAME: &str = "forge-1.20.1-47.2.0-installer.jar";

fn installer_source(bytes: &[u8]) -> JarSource {
    JarSource {
        url: format!(
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.2.0/{INSTALLER_NAME}"
        ),
        name: INSTALLER_NAME.to_owned(),
        size: Some(bytes.len() as u64),
        sha1: Some(sha1_smol::Sha1::from(bytes).digest().to_string()),
        loader_version: Some("47.2.0".to_owned()),
    }
}

fn recording_host() -> Behavior {
    Behavior {
        exec_script: Some(Arc::new(|_| ExecReply::ok(""))),
        ..Behavior::default()
    }
}

#[tokio::test]
async fn an_installer_is_downloaded_under_its_own_name_and_never_run() {
    let f = Fixture::with(recording_host()).await;
    let bytes = b"installer jar".to_vec();

    let download = download_installer(
        &f.client,
        &FakeDownloader::new(&bytes),
        &installer_source(&bytes),
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(download.file_name, INSTALLER_NAME);
    assert_eq!(download.bytes, bytes.len() as u64);
    assert_eq!(f.read(INSTALLER_NAME), bytes);
    assert!(f.leftovers().is_empty());
    assert!(f.server.executed.lock().is_empty());
}

#[tokio::test]
async fn a_damaged_installer_is_not_put_on_the_server() {
    let f = Fixture::new().await;
    let mut source = installer_source(b"expected bytes");
    source.sha1 = Some("0".repeat(40));

    let error = download_installer(
        &f.client,
        &FakeDownloader::new(b"other bytes"),
        &source,
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error_kind(error),
        ErrorKind::SshInstallChecksum { .. }
    ));
    assert!(!f.exists(INSTALLER_NAME));
}

#[test]
fn an_installer_jar_is_never_shared() {
    assert!(!is_shareable_file(INSTALLER_NAME));
    assert!(!is_shareable_file("neoforge-21.1.77-installer.jar"));
    assert!(!is_shareable_file("quilt-installer-0.9.1.jar"));
}
