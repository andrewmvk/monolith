//! Backups against the in-process SFTP server.
use super::plan::{self, Plan};
use super::restore::remove_extra;
use crate::ErrorKind;
use crate::ssh::sftp::{
    ArchiveReport, ProgressCallback, RestoreOutcome, TransferProgress,
};
use crate::ssh::tests::{Fixture, kind, pseudo_random, silent};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use zip::write::SimpleFileOptions;

impl Fixture {
    fn zip_path(&self) -> PathBuf {
        self.local.path().join("backup.zip")
    }

    async fn back_up(&self) -> (Plan, ArchiveReport) {
        let mut plan = plan::walk(&self.client).await.unwrap();
        let files = std::mem::take(&mut plan.files);
        let report = self
            .client
            .write_archive(
                files.clone(),
                plan.directories.clone(),
                std::fs::File::create(self.zip_path()).unwrap(),
                silent(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        plan.files = files;
        (plan, report)
    }

    async fn restore(&self, zip: &Path) -> crate::Result<RestoreOutcome> {
        self.client
            .restore_archive(zip, silent(), &CancellationToken::new())
            .await
    }
}

fn entry_names(zip: &Path) -> BTreeSet<String> {
    let archive =
        zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
    archive
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect()
}

fn entry_bytes(zip: &Path, name: &str) -> Vec<u8> {
    let mut archive =
        zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
    let mut contents = Vec::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_end(&mut contents)
        .unwrap();
    contents
}

fn evil_zip(
    path: &Path,
    build: impl FnOnce(&mut zip::ZipWriter<std::fs::File>),
) {
    let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    build(&mut writer);
    writer.finish().unwrap();
}

fn add_file(
    writer: &mut zip::ZipWriter<std::fs::File>,
    name: &str,
    contents: &[u8],
) {
    writer
        .start_file(name, SimpleFileOptions::default())
        .unwrap();
    writer.write_all(contents).unwrap();
}

fn sample_server(f: &Fixture) -> Vec<u8> {
    let large = pseudo_random(700 * 1024, 7);
    f.write("server.properties", b"level-name=world\n");
    f.write("world/level.dat", b"level data");
    f.write("world/region/r.0.0.mca", &large);
    f.write("world/datapacks/pack.zip", b"zip bytes");
    f.write("mods/a.jar", b"jar bytes");
    f.write("plugins/Essentials/config.yml", b"a: 1\n");
    f.write("logs/latest.log", b"log line\n");
    f.write("crash-reports/crash-1.txt", b"crash\n");
    f.write("cache/blob", b"cache");
    f.write(".monolith/manifest.json", b"{}");
    f.write(".ssh/authorized_keys", b"ssh-ed25519 AAAA");
    f.write("world/level.dat.monolith-tmp-0123456789abcdef", b"half");
    std::fs::create_dir_all(f.path("plugins/empty")).unwrap();
    large
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backs_up_the_server_and_restores_it_byte_for_byte() {
    let f = Fixture::new().await;
    let large = sample_server(&f);

    let (plan, report) = f.back_up().await;
    assert_eq!(report.files, 7);
    assert!(report.skipped.is_empty());
    assert!(report.changed.is_empty());
    assert!(plan.skipped.is_empty());

    let names = entry_names(&f.zip_path());
    for expected in [
        "server.properties",
        "world/level.dat",
        "world/region/r.0.0.mca",
        "world/datapacks/pack.zip",
        "mods/a.jar",
        "plugins/Essentials/config.yml",
        "plugins/empty/",
        ".monolith/manifest.json",
    ] {
        assert!(names.contains(expected), "{expected} missing in {names:?}");
    }
    for left_out in [
        "logs/latest.log",
        "crash-reports/crash-1.txt",
        "cache/blob",
        ".ssh/authorized_keys",
        "world/level.dat.monolith-tmp-0123456789abcdef",
    ] {
        assert!(!names.contains(left_out), "{left_out} should be left out");
    }
    assert_eq!(entry_bytes(&f.zip_path(), "world/region/r.0.0.mca"), large);

    f.write("world/level.dat", b"changed afterwards");
    f.write("world/region/r.0.0.mca", b"short");
    std::fs::remove_file(f.path("server.properties")).unwrap();
    std::fs::remove_dir_all(f.path("plugins")).unwrap();
    f.write("extra.txt", b"not in the backup");

    let outcome = f.restore(&f.zip_path()).await.unwrap();
    assert_eq!(outcome.files, 7);
    assert_eq!(f.read("world/level.dat"), b"level data");
    assert_eq!(f.read("world/region/r.0.0.mca"), large);
    assert_eq!(f.read("server.properties"), b"level-name=world\n");
    assert_eq!(f.read("plugins/Essentials/config.yml"), b"a: 1\n");
    assert!(f.path("plugins/empty").is_dir());
    assert!(f.exists("extra.txt"), "extra files stay unless asked");
    assert_eq!(f.read("logs/latest.log"), b"log line\n");
    assert!(f.leftovers().len() == 1, "{:?}", f.leftovers());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_can_remove_files_the_backup_does_not_have() {
    let f = Fixture::new().await;
    sample_server(&f);
    f.back_up().await;

    f.write("extra.txt", b"extra");
    f.write("world/new-chunk.mca", b"new");
    f.write("bluemap/tiles/0.png", b"tile");
    f.write("logs/other.log", b"kept: logs are not part of backups");
    f.write(".ssh/known_hosts", b"kept: credentials are never touched");

    let outcome = f.restore(&f.zip_path()).await.unwrap();
    let deleted = remove_extra(&f.client, &outcome, &CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(deleted, 5, "three files, the tile folder and its parent");
    assert!(!f.exists("extra.txt"));
    assert!(!f.exists("world/new-chunk.mca"));
    assert!(!f.exists("bluemap"));
    assert!(f.exists("world/level.dat"));
    assert!(f.exists("plugins/empty"));
    assert!(f.exists("logs/other.log"));
    assert!(f.exists(".ssh/known_hosts"));
    assert!(f.exists(".monolith/manifest.json"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreadable_files_are_skipped_and_reported_without_stopping() {
    let f = Fixture::new().await;
    sample_server(&f);
    f.write("secret.txt", b"private");
    f.write("world/big-secret.bin", &pseudo_random(600 * 1024, 3));
    f.server.fs.deny_read("/srv/minecraft/secret.txt");
    f.server.fs.deny_read("/srv/minecraft/world/big-secret.bin");

    let (_, report) = f.back_up().await;

    let skipped: BTreeSet<&str> = report
        .skipped
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(
        skipped,
        BTreeSet::from(["secret.txt", "world/big-secret.bin"])
    );
    assert_eq!(report.files, 7);
    let names = entry_names(&f.zip_path());
    assert!(!names.contains("secret.txt"));
    assert!(!names.contains("world/big-secret.bin"));
    assert!(names.contains("world/level.dat"));
    assert_eq!(f.restore(&f.zip_path()).await.unwrap().files, 7);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_backup_stops_and_its_temporary_file_is_removed() {
    let f = Fixture::new().await;
    sample_server(&f);
    let plan = plan::walk(&f.client).await.unwrap();

    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let reports: Arc<Mutex<Vec<TransferProgress>>> = Arc::default();
    let seen = reports.clone();
    let progress: ProgressCallback = Arc::new(move |progress| {
        seen.lock().push(progress.clone());
        if progress.files_done >= 2 {
            trigger.cancel();
        }
    });

    let destination = tempfile::tempdir().unwrap();
    let temp = tempfile::Builder::new()
        .prefix(".creating-")
        .suffix(".part")
        .tempfile_in(destination.path())
        .unwrap();
    let result = f
        .client
        .write_archive(
            plan.files,
            plan.directories,
            temp.as_file().try_clone().unwrap(),
            progress,
            &cancel,
        )
        .await;

    assert!(matches!(kind(result), ErrorKind::SshCancelled));
    assert!(!reports.lock().is_empty());
    drop(temp);
    assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_refuses_paths_that_climb_out_of_the_server() {
    let f = Fixture::new().await;
    f.write("keep.txt", b"original");

    for name in ["../evil.txt", "world/../../evil.txt", "/etc/evil.txt"] {
        evil_zip(&f.zip_path(), |writer| {
            add_file(writer, "keep.txt", b"overwritten");
            add_file(writer, name, b"evil");
        });
        let result = f.restore(&f.zip_path()).await;
        assert!(
            matches!(kind(result), ErrorKind::SshArchiveInvalid(_)),
            "{name} should be refused"
        );
        assert_eq!(f.read("keep.txt"), b"original", "nothing is written");
    }
    assert!(!f.exists("../evil.txt"));
    assert!(f.leftovers().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_refuses_archives_with_symbolic_links() {
    let f = Fixture::new().await;
    f.write("keep.txt", b"original");
    evil_zip(&f.zip_path(), |writer| {
        add_file(writer, "keep.txt", b"overwritten");
        writer
            .add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
    });

    let result = f.restore(&f.zip_path()).await;
    assert!(matches!(kind(result), ErrorKind::SshArchiveInvalid(_)));
    assert_eq!(f.read("keep.txt"), b"original");
    assert!(!f.exists("link"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_never_writes_credentials_or_unfinished_transfers() {
    let f = Fixture::new().await;
    f.write(".ssh/authorized_keys", b"original key");
    evil_zip(&f.zip_path(), |writer| {
        add_file(writer, "ok.txt", b"fine");
        add_file(writer, ".ssh/authorized_keys", b"attacker key");
        add_file(writer, ".monolith/.monolith-tmp-00ff", b"half");
        add_file(writer, "world/level.dat.monolith-tmp-00ff", b"half");
    });

    let outcome = f.restore(&f.zip_path()).await.unwrap();

    assert_eq!(outcome.paths, vec!["ok.txt"]);
    assert_eq!(f.read("ok.txt"), b"fine");
    assert_eq!(f.read(".ssh/authorized_keys"), b"original key");
    assert!(!f.exists(".monolith"));
    assert!(!f.exists("world"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_brings_back_the_manifest_of_monolith() {
    let f = Fixture::new().await;
    f.write(".monolith/manifest.json", b"{\"revision\":5}");
    f.back_up().await;
    f.write(".monolith/manifest.json", b"{\"revision\":8}");

    f.restore(&f.zip_path()).await.unwrap();

    assert_eq!(f.read(".monolith/manifest.json"), b"{\"revision\":5}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_will_not_follow_a_folder_symlink_out_of_the_server() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.server.fs.host_path("/srv/other")).unwrap();
    f.server
        .fs
        .add_symlink("/srv/minecraft/world", "/srv/other");
    evil_zip(&f.zip_path(), |writer| {
        add_file(writer, "world/level.dat", b"escaped");
    });

    let result = f.restore(&f.zip_path()).await;

    assert!(matches!(kind(result), ErrorKind::SshInvalidPath(_)));
    assert!(!f.server.fs.host_path("/srv/other/level.dat").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_replaces_a_file_through_a_temporary_name() {
    let f = Fixture::new().await;
    f.write("world/level.dat", b"old");
    f.write("big.bin", &pseudo_random(300 * 1024, 11));
    let big = pseudo_random(500 * 1024, 12);
    evil_zip(&f.zip_path(), |writer| {
        add_file(writer, "world/level.dat", b"new");
        add_file(writer, "big.bin", &big);
    });

    f.restore(&f.zip_path()).await.unwrap();

    assert_eq!(f.read("world/level.dat"), b"new");
    assert_eq!(f.read("big.bin"), big);
    assert!(f.leftovers().is_empty(), "{:?}", f.leftovers());
}
