use super::fresh::wipe;
use super::test_sftp::CWD;
use super::tests::{
    Behavior, TestServer, connected_client, error_kind, silent, start_server,
};
use crate::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio_util::sync::CancellationToken;

fn path(server: &TestServer, name: &str) -> std::path::PathBuf {
    server.fs.host_path(&format!("{CWD}/{name}"))
}

fn populate(server: &TestServer) {
    for folder in [
        ".monolith",
        ".ssh",
        "world",
        "world_nether",
        "logs",
        "crash-reports",
        "mods",
        "config",
    ] {
        std::fs::create_dir_all(path(server, folder)).unwrap();
        std::fs::write(path(server, &format!("{folder}/a.txt")), b"a").unwrap();
    }
    for file in [
        "server.properties",
        "eula.txt",
        "ops.json",
        "whitelist.json",
        "banned-players.json",
        "banned-ips.json",
        "ops.txt",
        "server.jar",
        "start.sh",
        "usercache.json",
        ".monolith-tmp-abc",
    ] {
        std::fs::write(path(server, file), b"x").unwrap();
    }
}

const KEPT: [&str; 12] = [
    ".monolith",
    ".ssh",
    "server.properties",
    "eula.txt",
    "ops.json",
    "whitelist.json",
    "banned-players.json",
    "banned-ips.json",
    "ops.txt",
    ".monolith-tmp-abc",
    ".monolith/a.txt",
    ".ssh/a.txt",
];

const GONE: [&str; 8] = [
    "world",
    "world_nether",
    "logs",
    "crash-reports",
    "mods",
    "config",
    "server.jar",
    "start.sh",
];

#[tokio::test]
async fn a_fresh_install_clears_everything_but_the_kept_files() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    populate(&server);
    let backed_up = AtomicBool::new(false);

    let removed = wipe(
        &client,
        |targets| {
            assert!(targets.contains(&"world".to_owned()));
            assert!(!targets.contains(&"server.properties".to_owned()));
            backed_up.store(true, Ordering::SeqCst);
            async { Ok(()) }
        },
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert!(backed_up.load(Ordering::SeqCst));
    assert!(removed >= GONE.len());
    for kept in KEPT {
        assert!(path(&server, kept).exists(), "{kept} was removed");
    }
    for gone in GONE {
        assert!(!path(&server, gone).exists(), "{gone} is still there");
    }
    assert!(!path(&server, "usercache.json").exists());
}

#[tokio::test]
async fn nothing_is_deleted_when_the_backup_fails() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    populate(&server);

    let error = wipe(
        &client,
        |_| async { Err(crate::error::input_error("the backup failed")) },
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();

    assert!(matches!(error_kind(error), ErrorKind::InputError(_)));
    for name in GONE.into_iter().chain(KEPT) {
        assert!(path(&server, name).exists(), "{name} was removed");
    }
}

#[tokio::test]
async fn a_server_with_only_logs_is_cleared_without_a_backup() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    std::fs::create_dir_all(path(&server, "logs")).unwrap();
    std::fs::write(path(&server, "logs/latest.log"), b"log").unwrap();
    std::fs::write(path(&server, "server.properties"), b"x").unwrap();

    let removed = wipe(
        &client,
        |_| async { Err(crate::error::input_error("no backup expected")) },
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(removed, 1);
    assert!(!path(&server, "logs").exists());
    assert!(path(&server, "server.properties").exists());
}

#[tokio::test]
async fn an_empty_server_has_nothing_to_clear() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();

    let removed = wipe(
        &client,
        |_| async { Err(crate::error::input_error("no backup expected")) },
        silent(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(removed, 0);
}
