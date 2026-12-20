//! File operations against the in-process SFTP server.
use super::connection::SshConnection;
use super::manager::{Retry, SshSessions};
use super::metrics::{MetricsState, collect};
use super::sftp::{
    EntryKind, ProgressCallback, SftpClient, TransferProgress,
    is_protected_path,
};
use super::test_sftp::CWD;
use super::tests::{
    Behavior, Fixture, PASSWORD, connected_client, kind, leftover_files,
    password_params, pseudo_random, silent, start_server, zip_bytes,
};
use crate::ErrorKind;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[test]
fn credentials_and_temporary_files_are_protected() {
    for path in [
        ".ssh",
        ".ssh/authorized_keys",
        ".monolith/.monolith-tmp-00ff",
        ".monolith/manifest.json.monolith-part",
        "world/level.dat.monolith-tmp-00ff",
        "mods/a.jar.monolith-part",
        "config/.monolith-tmp-1/x",
    ] {
        assert!(is_protected_path(path), "{path}");
    }
    for path in [
        "world/level.dat",
        "logs/latest.log",
        "mods/.ssh.jar",
        ".monolith",
        ".monolith/manifest.json",
        "server.properties",
        "plugins/.monolith.yml",
    ] {
        assert!(!is_protected_path(path), "{path}");
    }
}

type Reports = Arc<Mutex<Vec<TransferProgress>>>;

fn recorder() -> (ProgressCallback, Reports) {
    let reports = Reports::default();
    let sink = reports.clone();
    (
        Arc::new(move |progress| sink.lock().push(progress.clone())),
        reports,
    )
}

macro_rules! sftp_test {
    ($(#[$meta:meta])* async fn $name:ident() $body:block) => {
        $(#[$meta])*
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn $name() $body
    };
}

sftp_test! {
    async fn lists_folders_first_with_kinds_sizes_and_symlinks() {
        let f = Fixture::new().await;
        f.write("b.txt", b"bb");
        f.write("A.txt", b"a");
        f.write("mods/x.jar", b"jar");
        std::fs::create_dir_all(f.server.fs.host_path("/srv/other")).unwrap();
        f.server.fs.add_symlink("/srv/minecraft/world-link", "/srv/minecraft/mods");
        f.server.fs.add_symlink("/srv/minecraft/a-link", "/srv/minecraft/A.txt");
        f.server.fs.add_symlink("/srv/minecraft/outside", "/srv/other");

        let entries = f.client.list("/").await.unwrap();
        let summary: Vec<(&str, EntryKind)> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.kind))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("mods", EntryKind::Directory),
                ("world-link", EntryKind::Directory),
                ("a-link", EntryKind::Symlink),
                ("A.txt", EntryKind::File),
                ("b.txt", EntryKind::File),
                ("outside", EntryKind::Symlink),
            ]
        );
        let by_name = |name: &str| entries.iter().find(|e| e.name == name).unwrap();
        assert_eq!(by_name("A.txt").size, Some(1));
        assert_eq!(by_name("A.txt").path, "/A.txt");
        assert_eq!(by_name("mods").size, None);
        assert_eq!(by_name("world-link").target.as_deref(), Some("/srv/minecraft/mods"));
        assert_eq!(by_name("a-link").permissions, Some(0o777));

        let nested = f.client.list("mods").await.unwrap();
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].path, "/mods/x.jar");
        let through_link = f.client.list("/world-link").await.unwrap();
        assert_eq!(through_link.len(), 1);
    }
}

sftp_test! {
    async fn a_plain_failure_for_a_missing_path_is_a_missing_path() {
        let f = Fixture::new().await;
        f.server.fs.answer_missing_with_failure();
        f.write("server.properties", b"level-name=world\n");

        assert!(f.client.list_if_exists("mods").await.unwrap().is_empty());
        assert!(f.client.list_if_exists("world/datapacks").await.unwrap().is_empty());
        assert_eq!(f.client.file_status("logs/latest.log").await.unwrap(), None);
        assert!(f.client.file_status("server.properties").await.unwrap().is_some());
        assert!(matches!(
            f.client.list("mods").await.unwrap_err().downcast_ref::<ErrorKind>(),
            Some(ErrorKind::SshPathNotFound(_))
        ));

        f.client.ensure_dir("mods").await.unwrap();
        f.write("mods/a.jar", b"jar");
        assert_eq!(f.client.list_if_exists("mods").await.unwrap().len(), 1);
    }
}

sftp_test! {
    async fn listing_reports_missing_folders_and_files() {
        let f = Fixture::new().await;
        f.write("file.txt", b"x");
        assert!(matches!(
            kind(f.client.list("/nope").await),
            ErrorKind::SshPathNotFound(path) if path == "/nope"
        ));
        assert!(matches!(
            kind(f.client.list("/file.txt").await),
            ErrorKind::SshNotADirectory(_)
        ));
    }
}

sftp_test! {
    async fn creates_files_and_folders_and_refuses_existing_ones() {
        let f = Fixture::new().await;
        f.client.create_file("/new.txt").await.unwrap();
        f.client.create_dir("/dir").await.unwrap();
        f.client.create_file("/dir/inner.txt").await.unwrap();
        assert!(f.path("new.txt").is_file());
        assert!(f.path("dir/inner.txt").is_file());

        assert!(matches!(kind(f.client.create_file("/new.txt").await), ErrorKind::SshPathExists(_)));
        assert!(matches!(kind(f.client.create_dir("/dir").await), ErrorKind::SshPathExists(_)));
        assert!(matches!(kind(f.client.create_file("/x/y/z.txt").await), ErrorKind::SshPathNotFound(_)));
        assert!(matches!(kind(f.client.create_dir("/").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.create_file("/a\0b").await), ErrorKind::SshInvalidPath(_)));
        assert_eq!(f.client.list("/dir").await.unwrap().len(), 1);
    }
}

sftp_test! {
    async fn renames_and_moves_without_replacing() {
        let f = Fixture::new().await;
        f.write("a.txt", b"a");
        f.write("b.txt", b"b");
        f.write("sub/keep.txt", b"k");

        f.client.rename("/a.txt", "/renamed.txt").await.unwrap();
        assert!(!f.path("a.txt").exists());
        assert_eq!(f.read("renamed.txt"), b"a");

        f.client.rename("/renamed.txt", "/sub/moved.txt").await.unwrap();
        assert_eq!(f.read("sub/moved.txt"), b"a");

        assert!(matches!(kind(f.client.rename("/b.txt", "/sub/moved.txt").await), ErrorKind::SshPathExists(_)));
        assert_eq!(f.read("b.txt"), b"b");
        assert!(matches!(kind(f.client.rename("/sub", "/sub/inner").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.rename("/", "/other").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.rename("/missing", "/y").await), ErrorKind::SshPathNotFound(_)));
        f.client.rename("/sub", "/folder").await.unwrap();
        assert_eq!(f.read("folder/keep.txt"), b"k");
    }
}

sftp_test! {
    async fn deletes_trees_without_following_symlinks() {
        let f = Fixture::new().await;
        f.write("tree/a.txt", b"a");
        f.write("tree/sub/b.txt", b"b");
        f.write("tree/sub/deeper/c.txt", b"c");
        f.write("../other/precious.txt", b"keep");
        f.server.fs.add_symlink("/srv/minecraft/tree/escape", "/srv/other");

        let (callback, reports) = recorder();
        let removed = f
            .client
            .delete("/tree", true, callback, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(removed, 7);
        assert!(!f.path("tree").exists());
        assert_eq!(std::fs::read(f.server.fs.host_path("/srv/other/precious.txt")).unwrap(), b"keep");
        assert_eq!(reports.lock().last().unwrap().files_done, 7);
    }
}

sftp_test! {
    async fn deletes_single_items_and_reports_problems() {
        let f = Fixture::new().await;
        f.write("file.txt", b"x");
        f.write("full/inner.txt", b"x");
        std::fs::create_dir(f.path("empty")).unwrap();
        let cancel = CancellationToken::new();

        f.client.delete("/file.txt", false, silent(), &cancel).await.unwrap();
        assert!(!f.path("file.txt").exists());
        f.client.delete("/empty", false, silent(), &cancel).await.unwrap();
        assert!(!f.path("empty").exists());

        assert!(matches!(
            kind(f.client.delete("/full", false, silent(), &cancel).await),
            ErrorKind::SshSftpFailed(_)
        ));
        assert!(f.path("full/inner.txt").exists());
        assert!(matches!(kind(f.client.delete("/missing", true, silent(), &cancel).await), ErrorKind::SshPathNotFound(_)));
        assert!(matches!(kind(f.client.delete("/", true, silent(), &cancel).await), ErrorKind::SshInvalidPath(_)));

        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(matches!(
            kind(f.client.delete("/full", true, silent(), &cancelled).await),
            ErrorKind::SshCancelled
        ));
        assert!(f.path("full/inner.txt").exists());
    }
}

sftp_test! {
    async fn reads_files_with_a_size_limit_and_keeps_raw_bytes() {
        let f = Fixture::new().await;
        let raw = b"line one\r\nline two\n\xFF\xFEbinary\r".to_vec();
        f.write("raw.txt", &raw);
        f.write("sub/x", b"x");

        assert_eq!(f.client.read_limited("/raw.txt", 1024).await.unwrap(), raw);
        assert_eq!(f.client.read_limited("raw.txt", raw.len() as u64).await.unwrap(), raw);
        assert!(matches!(
            kind(f.client.read_limited("/raw.txt", raw.len() as u64 - 1).await),
            ErrorKind::SshFileTooLarge { size, max } if size == raw.len() as u64 && max == size - 1
        ));
        assert!(matches!(kind(f.client.read_limited("/missing", 10).await), ErrorKind::SshPathNotFound(_)));
        assert!(matches!(kind(f.client.read_limited("/sub", 10).await), ErrorKind::SshInvalidPath(_)));
    }
}

sftp_test! {
    async fn writes_atomically_keeping_permissions_and_syncing() {
        let f = Fixture::new().await;
        f.write("server.properties", b"old=1\n");
        f.server.fs.set_mode("/srv/minecraft/server.properties", 0o600);

        f.client.write_file("/server.properties", b"new=2\r\n").await.unwrap();

        assert_eq!(f.read("server.properties"), b"new=2\r\n");
        assert_eq!(f.server.fs.mode("/srv/minecraft/server.properties"), Some(0o600));
        assert_eq!(f.server.fs.posix_renames.load(Ordering::SeqCst), 1);
        assert!(f.leftovers().is_empty());

        f.client.write_file("/created.txt", b"fresh").await.unwrap();
        assert_eq!(f.read("created.txt"), b"fresh");
        f.client.write_file("/created.txt", b"").await.unwrap();
        assert_eq!(f.read("created.txt"), b"");
    }
}

sftp_test! {
    async fn writes_without_posix_rename_by_replacing_the_target() {
        let f = Fixture::with(Behavior {
            advertise_posix_rename: false,
            ..Behavior::default()
        })
        .await;
        f.write("a.txt", b"old");

        f.client.write_file("/a.txt", b"new").await.unwrap();

        assert_eq!(f.read("a.txt"), b"new");
        assert_eq!(f.server.fs.posix_renames.load(Ordering::SeqCst), 0);
        assert!(f.leftovers().is_empty());
    }
}

sftp_test! {
    async fn a_failed_write_cleans_up_and_keeps_the_original() {
        let f = Fixture::new().await;
        f.write("a.txt", b"original");
        f.server.fs.fail_writes.store(true, Ordering::SeqCst);

        let result = f.client.write_file("/a.txt", &pseudo_random(100_000, 1)).await;
        assert!(matches!(kind(result), ErrorKind::SshNoSpace));
        assert_eq!(f.read("a.txt"), b"original");
        assert!(f.leftovers().is_empty());

        let result = f.client.write_file("/fresh.txt", b"data").await;
        assert!(matches!(kind(result), ErrorKind::SshNoSpace));
        assert!(!f.path("fresh.txt").exists());
        assert!(f.leftovers().is_empty());

        f.server.fs.fail_writes.store(false, Ordering::SeqCst);
        f.client.write_file("/a.txt", b"recovered").await.unwrap();
        assert_eq!(f.read("a.txt"), b"recovered");
    }
}

sftp_test! {
    async fn writing_reports_folders_denied_paths_and_follows_inner_links() {
        let f = Fixture::new().await;
        f.write("locked.txt", b"locked");
        f.write("target.txt", b"before");
        std::fs::create_dir(f.path("folder")).unwrap();
        f.server.fs.deny("/srv/minecraft/locked.txt");
        f.server.fs.add_symlink("/srv/minecraft/link.txt", "/srv/minecraft/target.txt");

        assert!(matches!(kind(f.client.write_file("/folder", b"x").await), ErrorKind::SshPathExists(_)));
        assert!(matches!(
            kind(f.client.write_file("/locked.txt", b"x").await),
            ErrorKind::SshPermissionDenied(path) if path == "/locked.txt"
        ));
        assert_eq!(f.read("locked.txt"), b"locked");
        assert!(f.leftovers().is_empty());
        assert!(matches!(
            kind(f.client.delete("/locked.txt", false, silent(), &CancellationToken::new()).await),
            ErrorKind::SshPermissionDenied(_)
        ));

        f.client.write_file("/link.txt", b"after").await.unwrap();
        assert_eq!(f.read("target.txt"), b"after");
        assert!(f.client.list("/").await.unwrap().iter().any(|e| e.name == "link.txt" && e.kind == EntryKind::Symlink));
    }
}

sftp_test! {
    async fn paths_cannot_leave_the_server_folder() {
        let f = Fixture::new().await;
        f.write("inside.txt", b"in");
        f.write("../other/secret.txt", b"secret");
        f.server.fs.add_symlink("/srv/minecraft/out", "/srv/other");
        f.server.fs.add_symlink("/srv/minecraft/out-file", "/srv/other/secret.txt");
        let cancel = CancellationToken::new();

        for path in ["..", "/..", "/a/../..", "../other"] {
            assert!(matches!(kind(f.client.list(path).await), ErrorKind::SshInvalidPath(_)), "{path}");
            assert!(matches!(kind(f.client.read_limited(path, 10).await), ErrorKind::SshInvalidPath(_)), "{path}");
            assert!(matches!(kind(f.client.write_file(path, b"x").await), ErrorKind::SshInvalidPath(_)), "{path}");
            assert!(matches!(kind(f.client.delete(path, true, silent(), &cancel).await), ErrorKind::SshInvalidPath(_)), "{path}");
        }
        assert!(matches!(kind(f.client.rename("/inside.txt", "/../x").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.rename("/../inside.txt", "/x").await), ErrorKind::SshInvalidPath(_)));

        assert!(matches!(kind(f.client.list("/out").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.read_limited("/out/secret.txt", 100).await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.read_limited("/out-file", 100).await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.write_file("/out/new.txt", b"x").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.write_file("/out-file", b"x").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.create_file("/out/new.txt").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.rename("/inside.txt", "/out/inside.txt").await), ErrorKind::SshInvalidPath(_)));
        assert!(matches!(kind(f.client.delete("/out/secret.txt", false, silent(), &cancel).await), ErrorKind::SshInvalidPath(_)));
        assert_eq!(std::fs::read(f.server.fs.host_path("/srv/other/secret.txt")).unwrap(), b"secret");

        f.client.delete("/out", true, silent(), &cancel).await.unwrap();
        assert_eq!(std::fs::read(f.server.fs.host_path("/srv/other/secret.txt")).unwrap(), b"secret");
        assert_eq!(f.read("inside.txt"), b"in");
    }
}

sftp_test! {
    async fn uploads_and_downloads_files_and_folders_with_progress() {
        let f = Fixture::new().await;
        let local = tempfile::tempdir().unwrap();
        let big = pseudo_random(3 * 1024 * 1024 + 17, 7);
        std::fs::write(local.path().join("big.bin"), &big).unwrap();
        std::fs::create_dir_all(local.path().join("tree/sub")).unwrap();
        std::fs::create_dir_all(local.path().join("tree/empty")).unwrap();
        std::fs::write(local.path().join("tree/a.txt"), b"alpha").unwrap();
        std::fs::write(local.path().join("tree/sub/b.txt"), b"beta").unwrap();
        f.write("uploads/big.bin", b"old contents");

        let (callback, reports) = recorder();
        let summary = f
            .client
            .upload(
                vec![local.path().join("big.bin"), local.path().join("tree")],
                "/uploads",
                callback,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let total = big.len() as u64 + 9;
        assert_eq!((summary.files, summary.bytes), (3, total));
        assert_eq!(f.read("uploads/big.bin"), big);
        assert_eq!(f.read("uploads/tree/a.txt"), b"alpha");
        assert_eq!(f.read("uploads/tree/sub/b.txt"), b"beta");
        assert!(f.path("uploads/tree/empty").is_dir());
        assert!(f.leftovers().is_empty());

        {
            let reports = reports.lock();
            let last = reports.last().unwrap();
            assert_eq!((last.bytes_done, last.bytes_total), (total, total));
            assert_eq!((last.files_done, last.files_total), (3, 3));
            assert!(reports.windows(2).all(|pair| pair[0].bytes_done <= pair[1].bytes_done));
        }

        let downloaded = local.path().join("downloaded.bin");
        let summary = f
            .client
            .download("/uploads/big.bin", &downloaded, silent(), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!((summary.files, summary.bytes), (1, big.len() as u64));
        assert_eq!(std::fs::read(&downloaded).unwrap(), big);

        let folder = local.path().join("copy");
        let summary = f
            .client
            .download("/uploads/tree", &folder, silent(), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!((summary.files, summary.bytes), (2, 9));
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(std::fs::read(folder.join("sub/b.txt")).unwrap(), b"beta");
        assert!(folder.join("empty").is_dir());
        assert!(leftover_files(local.path()).is_empty());
    }
}

sftp_test! {
    async fn many_files_are_uploaded_side_by_side_into_folders_checked_once() {
        let f = Fixture::new().await;
        let local = tempfile::tempdir().unwrap();
        let folders = super::sftp::UploadFolders::default();
        let cancel = CancellationToken::new();
        let mut names = Vec::new();
        for number in 0..24 {
            let name = format!("{number}.toml");
            std::fs::write(local.path().join(&name), format!("value = {number}")).unwrap();
            let folder = if number % 2 == 0 { "config/a" } else { "config/b" };
            names.push((local.path().join(&name), format!("{folder}/{name}"), number));
        }
        f.server.fs.reset_requests();

        let uploads = names.iter().map(|(from, to, _)| {
            f.client.upload_file_into(&folders, from, to, silent(), &cancel)
        });
        for result in futures::future::join_all(uploads).await {
            result.unwrap();
        }

        for (_, to, number) in &names {
            assert_eq!(f.read(to), format!("value = {number}").into_bytes());
        }
        assert!(f.leftovers().is_empty());
        let fs = &f.server.fs;
        assert_eq!(fs.requests("mkdir"), 3);
        assert_eq!(fs.requests("open"), 24);
        assert_eq!(fs.requests("posix-rename"), 24);
        assert_eq!(fs.requests("close"), 24);
        assert!(fs.requests("realpath") <= 3 + 3, "{}", fs.requests("realpath"));
        assert!(fs.total_requests() <= 24 * 5 + 20, "{}", fs.total_requests());
        assert!(fs.most_open_writes.load(Ordering::SeqCst) > 1);
    }
}

sftp_test! {
    async fn an_upload_into_a_known_folder_keeps_the_mode_of_the_file_it_replaces() {
        let f = Fixture::new().await;
        f.write("mods/a.jar", b"old");
        f.server.fs.set_mode("/srv/minecraft/mods/a.jar", 0o640);
        let local = tempfile::tempdir().unwrap();
        std::fs::write(local.path().join("a.jar"), b"new").unwrap();
        let folders = super::sftp::UploadFolders::default();

        f.client
            .upload_file_into(&folders, &local.path().join("a.jar"), "/mods/a.jar", silent(), &CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(f.read("mods/a.jar"), b"new");
        assert_eq!(f.server.fs.mode("/srv/minecraft/mods/a.jar"), Some(0o640));
        assert!(f.leftovers().is_empty());
    }
}

sftp_test! {
    async fn uploads_into_known_folders_cannot_leave_the_server_folder() {
        let f = Fixture::new().await;
        f.write("../other/secret.txt", b"secret");
        f.write("target.txt", b"before");
        f.server.fs.add_symlink("/srv/minecraft/out", "/srv/other");
        f.server.fs.add_symlink("/srv/minecraft/out-file", "/srv/other/secret.txt");
        f.server.fs.add_symlink("/srv/minecraft/link.txt", "/srv/minecraft/target.txt");
        let local = tempfile::tempdir().unwrap();
        std::fs::write(local.path().join("x.txt"), b"x").unwrap();
        let from = local.path().join("x.txt");
        let folders = super::sftp::UploadFolders::default();
        let cancel = CancellationToken::new();

        for path in ["/out/new.txt", "/out-file", "/../x.txt", "/a/../../x.txt"] {
            let result = f.client.upload_file_into(&folders, &from, path, silent(), &cancel).await;
            assert!(matches!(kind(result), ErrorKind::SshInvalidPath(_)), "{path}");
        }
        assert_eq!(std::fs::read(f.server.fs.host_path("/srv/other/secret.txt")).unwrap(), b"secret");
        assert!(!f.server.fs.host_path("/srv/other/new.txt").exists());

        f.client.upload_file_into(&folders, &from, "/link.txt", silent(), &cancel).await.unwrap();
        assert_eq!(f.read("target.txt"), b"x");
        assert!(f.leftovers().is_empty());
    }
}

sftp_test! {
    async fn a_cancelled_upload_leaves_no_partial_file_and_keeps_the_original() {
        let f = Fixture::new().await;
        let local = tempfile::tempdir().unwrap();
        std::fs::write(local.path().join("big.bin"), pseudo_random(2 * 1024 * 1024, 3)).unwrap();
        f.write("big.bin", b"original");

        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let callback: ProgressCallback = Arc::new(move |progress| {
            if progress.current_file.is_some() {
                trigger.cancel();
            }
        });
        let result = f
            .client
            .upload(vec![local.path().join("big.bin")], "/", callback, &cancel)
            .await;
        assert!(matches!(kind(result), ErrorKind::SshCancelled));
        assert_eq!(f.read("big.bin"), b"original");
        assert!(f.leftovers().is_empty());
    }
}

sftp_test! {
    async fn a_cancelled_download_leaves_no_partial_file() {
        let f = Fixture::new().await;
        let local = tempfile::tempdir().unwrap();
        f.write("big.bin", &pseudo_random(2 * 1024 * 1024, 4));

        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let callback: ProgressCallback = Arc::new(move |progress| {
            if progress.current_file.is_some() {
                trigger.cancel();
            }
        });
        let destination = local.path().join("big.bin");
        let result = f.client.download("/big.bin", &destination, callback, &cancel).await;
        assert!(matches!(kind(result), ErrorKind::SshCancelled));
        assert!(!destination.exists());
        assert!(leftover_files(local.path()).is_empty());
    }
}

sftp_test! {
    async fn extracts_zip_archives_with_conflict_detection() {
        let f = Fixture::new().await;
        let big = pseudo_random(400 * 1024, 5);
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("pack/readme.txt".into(), b"hello".to_vec()),
            ("pack/config/a.json".into(), b"{}".to_vec()),
            ("pack/big.bin".into(), big.clone()),
            ("empty/".into(), Vec::new()),
        ];
        for index in 0..40 {
            entries.push((format!("pack/many/f{index}.txt"), format!("file {index}").into_bytes()));
        }
        let borrowed: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, contents)| (name.as_str(), contents.as_slice()))
            .collect();
        let archive = zip_bytes(&borrowed);
        f.write("pack.zip", &archive);
        f.write("out/pack/readme.txt", b"old");

        let report = f.client.extract_dry_run("/pack.zip", "/out").await.unwrap();
        assert_eq!(report.conflicting_files, vec!["/out/pack/readme.txt".to_owned()]);
        assert_eq!(report.files, 43);
        assert_eq!(f.read("out/pack/readme.txt"), b"old");

        let fresh = f.client.extract_dry_run("/pack.zip", "/fresh").await.unwrap();
        assert!(fresh.conflicting_files.is_empty());

        let (callback, reports) = recorder();
        let report = f
            .client
            .extract("/pack.zip", "/out", false, callback, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(report.files, 43);
        assert_eq!(f.read("out/pack/readme.txt"), b"old", "conflicts are kept when not overwriting");
        assert_eq!(f.read("out/pack/big.bin"), big);
        assert_eq!(f.read("out/pack/config/a.json"), b"{}");
        assert_eq!(f.read("out/pack/many/f39.txt"), b"file 39");
        assert!(f.path("out/empty").is_dir());
        let last = reports.lock().last().unwrap().clone();
        assert_eq!(last.bytes_done, last.bytes_total);

        f.client
            .extract("/pack.zip", "/out", true, silent(), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(f.read("out/pack/readme.txt"), b"hello");
        assert!(f.leftovers().is_empty());
    }
}

sftp_test! {
    async fn extraction_refuses_unsafe_and_broken_archives() {
        let f = Fixture::new().await;
        f.write("slip.zip", &zip_bytes(&[("ok.txt", b"x"), ("../evil.txt", b"evil")]));
        f.write("broken.zip", b"this is not a zip archive at all");
        f.write("linked.zip", &zip_bytes(&[("link/evil.txt", b"evil")]));
        std::fs::create_dir_all(f.server.fs.host_path("/srv/other")).unwrap();
        f.server.fs.add_symlink("/srv/minecraft/out/link", "/srv/other");
        std::fs::create_dir_all(f.path("out")).unwrap();
        let cancel = CancellationToken::new();

        for archive in ["/slip.zip", "/broken.zip"] {
            let result = f.client.extract(archive, "/out", true, silent(), &cancel).await;
            assert!(matches!(kind(result), ErrorKind::SshArchiveInvalid(_)), "{archive}");
        }
        assert!(!f.path("out/ok.txt").exists());
        assert!(!f.path("evil.txt").exists());
        assert!(matches!(
            kind(f.client.extract("/missing.zip", "/out", true, silent(), &cancel).await),
            ErrorKind::SshPathNotFound(_)
        ));

        let result = f.client.extract("/linked.zip", "/out", true, silent(), &cancel).await;
        assert!(matches!(kind(result), ErrorKind::SshInvalidPath(_)));
        assert!(!f.server.fs.host_path("/srv/other/evil.txt").exists());
    }
}

sftp_test! {
    async fn a_server_without_sftp_is_reported() {
        let server = start_server(Behavior {
            allow_sftp: false,
            ..Behavior::default()
        })
        .await;
        assert!(matches!(
            kind(connected_client(&server).await),
            ErrorKind::SshSftpUnavailable
        ));
    }
}

sftp_test! {
    async fn the_root_must_be_an_existing_folder() {
        let server = start_server(Behavior::default()).await;
        std::fs::write(server.fs.host_path("/srv/a-file"), b"x").unwrap();
        let connection = Arc::new(
            SshConnection::connect(password_params(&server, PASSWORD, Some(&server.fingerprint)))
                .await
                .unwrap(),
        );
        assert!(matches!(
            kind(SftpClient::open(connection.clone(), "/srv/missing").await),
            ErrorKind::SshPathNotFound(_)
        ));
        assert!(matches!(
            kind(SftpClient::open(connection, "/srv/a-file").await),
            ErrorKind::SshNotADirectory(_)
        ));
    }
}

sftp_test! {
    async fn reconnects_when_the_session_dies() {
        let server = start_server(Behavior::default()).await;
        let sessions = SshSessions::default();
        let connects = AtomicUsize::new(0);
        let pinned = Mutex::new(server.fingerprint.clone());
        let server_ref = &server;
        let connect = || {
            connects.fetch_add(1, Ordering::SeqCst);
            let pinned = pinned.lock().clone();
            async move {
                let connection = SshConnection::connect(password_params(
                    server_ref,
                    PASSWORD,
                    Some(&pinned),
                ))
                .await?;
                SftpClient::open(Arc::new(connection), CWD).await
            }
        };
        let list = |client: Arc<SftpClient>| async move { client.list("/").await };

        sessions.run("one", Retry::Safe, &connect, list).await.unwrap();
        sessions.run("one", Retry::Safe, &connect, list).await.unwrap();
        assert_eq!(connects.load(Ordering::SeqCst), 1, "the session is reused");

        let first = sessions.client("one", &connect).await.unwrap();
        server.kill_connections();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !first.is_closed() {
            assert!(Instant::now() < deadline, "the dead session was never noticed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        sessions.run("one", Retry::Never, &connect, list).await.unwrap();
        assert_eq!(connects.load(Ordering::SeqCst), 2);

        server.kill_connections();
        sessions.run("one", Retry::Safe, &connect, list).await.unwrap();
        assert!(connects.load(Ordering::SeqCst) >= 3);

        let before = connects.load(Ordering::SeqCst);
        sessions.forget("one").await;
        sessions.run("one", Retry::Safe, &connect, list).await.unwrap();
        assert_eq!(connects.load(Ordering::SeqCst), before + 1);

        server.kill_connections();
        *pinned.lock() = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_owned();
        let result = sessions.run("one", Retry::Safe, &connect, list).await;
        assert!(matches!(kind(result), ErrorKind::SshHostKeyChanged { .. }));
        sessions.close_all().await;
    }
}

fn put_host_file(f: &Fixture, virtual_path: &str, contents: &[u8]) {
    let path = f.server.fs.host_path(virtual_path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn proc_stat(utime: u64, stime: u64, start: u64) -> String {
    format!(
        "4242 (java) S 1 4242 4242 0 -1 0 0 0 0 0 {utime} {stime} 0 0 20 0 1 0 {start} 0 0\n"
    )
}

fn cpu_stat(idle: u64) -> String {
    format!("cpu  1000 0 1000 {idle} 0 0 0 0 0 0\ncpu0 1 1 1 1 0 0 0 0 0 0\n")
}

fn fake_proc(f: &Fixture) {
    put_host_file(f, "/proc/stat", cpu_stat(8000).as_bytes());
    put_host_file(
        f,
        "/proc/meminfo",
        b"MemTotal:  8388608 kB\nMemFree: 1 kB\n",
    );
    put_host_file(f, "/proc/1/cmdline", b"/sbin/init\0");
    put_host_file(f, "/proc/77/cmdline", b"java\0-jar\0other.jar\0");
    f.server.fs.add_symlink("/proc/77/cwd", "/srv/other");
    put_host_file(
        f,
        "/proc/4242/cmdline",
        b"java\0-Xmx4G\0-jar\0paper.jar\0nogui\0",
    );
    put_host_file(f, "/proc/4242/stat", proc_stat(1000, 0, 555).as_bytes());
    put_host_file(
        f,
        "/proc/4242/status",
        b"Name:\tjava\nVmRSS:\t  524288 kB\n",
    );
    f.server.fs.add_symlink("/proc/4242/cwd", "/srv/minecraft");
}

sftp_test! {
    async fn reads_the_server_process_from_proc() {
        let f = Fixture::new().await;
        fake_proc(&f);
        let mut state = MetricsState::default();

        let first = collect(&f.client, &mut state).await.unwrap().unwrap();
        assert!(first.running);
        assert_eq!(first.cpu_percent, 0.0);
        assert_eq!(first.ram_usage_bytes, 524_288 * 1024);
        assert_eq!(first.ram_total_bytes, 8_388_608 * 1024);

        put_host_file(&f, "/proc/stat", cpu_stat(8400).as_bytes());
        put_host_file(&f, "/proc/4242/stat", proc_stat(1100, 0, 555).as_bytes());
        put_host_file(&f, "/sys/fs/cgroup/memory.max", b"2147483648\n");
        let second = collect(&f.client, &mut state).await.unwrap().unwrap();
        assert!(second.running);
        assert!((second.cpu_percent - 25.0).abs() < 1e-9);
        assert_eq!(second.ram_total_bytes, 2_147_483_648);

        std::fs::remove_dir_all(f.server.fs.host_path("/proc/4242")).unwrap();
        let gone = collect(&f.client, &mut state).await.unwrap().unwrap();
        assert!(!gone.running);
        assert_eq!(gone.cpu_percent, 0.0);
        assert_eq!(gone.ram_usage_bytes, 0);
    }
}

sftp_test! {
    async fn a_reused_process_id_is_not_the_server() {
        let f = Fixture::new().await;
        fake_proc(&f);
        let mut state = MetricsState::default();
        assert!(collect(&f.client, &mut state).await.unwrap().unwrap().running);

        put_host_file(&f, "/proc/4242/stat", proc_stat(5, 0, 9999).as_bytes());
        let reused = collect(&f.client, &mut state).await.unwrap().unwrap();
        assert!(!reused.running);
    }
}

sftp_test! {
    async fn finds_the_server_by_its_jar_when_the_folder_is_unreadable() {
        let f = Fixture::new().await;
        fake_proc(&f);
        put_host_file(&f, "/proc/4242/cmdline", b"java\0-jar\0/srv/minecraft/paper.jar\0");
        f.server.fs.add_symlink("/proc/4242/cwd", "/nowhere");
        let mut state = MetricsState::default();
        assert!(collect(&f.client, &mut state).await.unwrap().unwrap().running);
    }
}

sftp_test! {
    async fn metrics_are_unavailable_without_proc() {
        let f = Fixture::new().await;
        let mut state = MetricsState::default();
        assert!(collect(&f.client, &mut state).await.unwrap().is_none());
    }
}

sftp_test! {
    async fn measures_the_server_folder_without_following_links() {
        let f = Fixture::new().await;
        f.write("a.txt", b"abc");
        f.write("world/region/r.mca", b"12345");
        f.write("world/level.dat", b"12");
        put_host_file(&f, "/srv/other/big.bin", &vec![0; 4096]);
        f.server.fs.add_symlink("/srv/minecraft/outside", "/srv/other");

        let size = f.client.directory_size(1000, Duration::from_secs(5)).await.unwrap();
        assert_eq!(size.bytes, 10);
        assert!(size.complete);

        let partial = f.client.directory_size(1, Duration::from_secs(5)).await.unwrap();
        assert!(!partial.complete);
    }
}

sftp_test! {
    async fn a_digest_waits_while_a_request_is_waited_for() {
        let f = Fixture::new().await;
        let bytes = pseudo_random(1024 * 1024, 11);
        f.write("mods/big.jar", &bytes);
        let fs = &f.server.fs;
        fs.reset_requests();

        let guard = f.client.foreground();
        let client = f.client.clone();
        let digest = tokio::spawn(async move {
            client
                .digest_file(
                    "mods/big.jar",
                    0,
                    &CancellationToken::new(),
                    &|_| {},
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(fs.requests("read"), 0);
        assert!(!digest.is_finished());

        drop(guard);
        let digest = digest.await.unwrap().unwrap();
        assert!(fs.requests("read") > 0);
        assert_eq!(
            digest.sha1,
            sha1_smol::Sha1::from(bytes.as_slice()).hexdigest()
        );
    }
}
