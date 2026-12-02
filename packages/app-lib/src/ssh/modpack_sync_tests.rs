use super::content::pack_io::{FetchedFile, PackDownloads};
use super::modpack_fixture::SftpFixture;
use super::sftp::{ProgressCallback, TransferProgress};
use crate::api::pack::install_from::PackFile;
use crate::api::pack_history::test_support::{
    FixturePackSource, file_link, modrinth_link, server_owner,
};
use crate::api::pack_history::{
    NewPack, OwnerLink, capture_pack, gather_merge, load_owner_history,
    record_server_update, refresh_with,
};
use crate::api::ssh_content::{
    ModpackMarks, SIDECAR_PATH, ServerEnv, apply_server_steps, read_sidecar,
    sync_history,
};
use crate::modpack_history::apply::server_steps;
use crate::modpack_history::model::{
    ContentItem, PackSourceKind, Record, RecordKind, UpdateMode,
};
use crate::modpack_history::plan::Choices;
use crate::modpack_history::sidecar::{
    RemoteSidecar, SIDECAR_FORMAT, SidecarAction,
};
use crate::modpack_history::testing::{
    listed_file, pack_index, pool_with_owners, write_pack, zoom,
};
use crate::state::modpack_history::{active_history, load_baseline};
use crate::util::fetch::IoSemaphore;
use sqlx::SqlitePool;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

const A_V1: &[u8] = b"a = 1\nb = 2\nc = 3\n";

fn put_v1(server: &SftpFixture) {
    server.write("mods/sodium.jar", b"sodium one");
    server.write("config/a.toml", A_V1);
    server.write("config/plain.txt", b"one\n");
}

fn pack_v1() -> tempfile::TempPath {
    write_pack(
        &pack_index(vec![listed_file(
            "mods/sodium.jar",
            &"a".repeat(40),
            "AANobbMI",
            "v1",
        )]),
        &[
            ("overrides/config/a.toml", A_V1.to_vec()),
            ("overrides/config/plain.txt", b"one\n".to_vec()),
        ],
    )
}

async fn baseline_content(pool: &SqlitePool) -> Vec<ContentItem> {
    let history = active_history(&server_owner(), pool)
        .await
        .unwrap()
        .unwrap();
    load_baseline(&history, pool)
        .await
        .unwrap()
        .unwrap()
        .content
        .values()
        .cloned()
        .collect()
}

async fn owner_edits(
    server: &SftpFixture,
    pool: &SqlitePool,
    link: &OwnerLink,
    pack: &tempfile::TempPath,
) -> Vec<Record> {
    server.write("config/a.toml", b"a = 1\nb = 20\nc = 3\n");
    server.write("mods/zoom.jar", b"zoom");
    let mut content = baseline_content(pool).await;
    content.push(zoom());
    let source = FixturePackSource {
        path: Some(pack.to_path_buf()),
    };
    refresh_with(
        &server_owner(),
        link,
        &server.workspace(content),
        &source,
        50,
        pool,
    )
    .await
    .unwrap()
    .current
    .unwrap()
    .records
}

fn comparable(records: &[Record]) -> Vec<(RecordKind, String)> {
    let mut items: Vec<_> = records
        .iter()
        .map(|record| (record.kind, record.target_key.clone()))
        .collect();
    items.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    items
}

async fn second_computer() -> SqlitePool {
    pool_with_owners().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_computer_adopts_the_history_of_a_file_pack_with_its_baseline()
{
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    let pack = pack_v1();
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        10,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    let link = OwnerLink::Pack(file_link("Pack"));
    let records = owner_edits(&server, &first, &link, &pack).await;
    assert!(!records.is_empty());

    assert_eq!(
        sync_history(&server.client, &first, "s1", 100)
            .await
            .unwrap(),
        SidecarAction::Rewrite { revision: 1 }
    );
    let written =
        String::from_utf8(server.read(SIDECAR_PATH).unwrap()).unwrap();
    assert!(written.contains("\"revision\": 1"));
    assert!(!written.contains("zoom\\n"));

    let second = second_computer().await;
    assert_eq!(
        sync_history(&server.client, &second, "s1", 200)
            .await
            .unwrap(),
        SidecarAction::Adopt
    );
    let adopted = load_owner_history(&server_owner(), &second)
        .await
        .unwrap()
        .current
        .unwrap();
    assert_eq!(adopted.summary.identity.pack_name, "Pack");
    assert!(!adopted.summary.baseline_missing);
    assert_eq!(comparable(&adopted.records), comparable(&records));
    let baseline = baseline_content(&second).await;
    assert_eq!(baseline.len(), 1);

    assert_eq!(
        sync_history(&server.client, &second, "s1", 210)
            .await
            .unwrap(),
        SidecarAction::Nothing
    );
    assert_eq!(
        sync_history(&server.client, &first, "s1", 110)
            .await
            .unwrap(),
        SidecarAction::Nothing
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_downloadable_pack_is_rebuilt_on_the_second_computer_and_keeps_the_journal()
 {
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    let pack = pack_v1();
    capture_pack(
        &server_owner(),
        &modrinth_link("AANobbMI", "v1"),
        &pack,
        Vec::new(),
        10,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    let link = OwnerLink::Pack(modrinth_link("AANobbMI", "v1"));
    let records = owner_edits(&server, &first, &link, &pack).await;
    sync_history(&server.client, &first, "s1", 100)
        .await
        .unwrap();
    let written =
        String::from_utf8(server.read(SIDECAR_PATH).unwrap()).unwrap();
    assert!(!written.contains("\"baseline\""));

    let second = second_computer().await;
    sync_history(&server.client, &second, "s1", 200)
        .await
        .unwrap();
    let adopted = load_owner_history(&server_owner(), &second)
        .await
        .unwrap()
        .current
        .unwrap();
    assert!(adopted.summary.baseline_missing);
    assert_eq!(adopted.summary.identity.source, PackSourceKind::Modrinth);
    assert_eq!(comparable(&adopted.records), comparable(&records));

    let source = FixturePackSource {
        path: Some(pack.to_path_buf()),
    };
    let content = vec![zoom()];
    let rebuilt = refresh_with(
        &server_owner(),
        &link,
        &server.workspace(content),
        &source,
        300,
        &second,
    )
    .await
    .unwrap()
    .current
    .unwrap();
    assert!(!rebuilt.summary.baseline_missing);
    assert!(
        rebuilt
            .records
            .iter()
            .any(|record| record.target_key.contains("a.toml"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unpushed_local_work_is_never_overwritten_by_a_newer_copy() {
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    let pack = pack_v1();
    let link = OwnerLink::Pack(file_link("Pack"));
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        10,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    owner_edits(&server, &first, &link, &pack).await;
    sync_history(&server.client, &first, "s1", 100)
        .await
        .unwrap();
    let second = second_computer().await;
    sync_history(&server.client, &second, "s1", 110)
        .await
        .unwrap();

    let history = active_history(&server_owner(), &second)
        .await
        .unwrap()
        .unwrap();
    crate::state::modpack_history::set_update_mode(
        &history.id,
        UpdateMode::Automatic,
        120,
        &second,
    )
    .await
    .unwrap();
    assert_eq!(
        sync_history(&server.client, &second, "s1", 130)
            .await
            .unwrap(),
        SidecarAction::Rewrite { revision: 2 }
    );

    let mine = active_history(&server_owner(), &first)
        .await
        .unwrap()
        .unwrap();
    crate::state::modpack_history::set_update_mode(
        &mine.id,
        UpdateMode::Manual,
        140,
        &first,
    )
    .await
    .unwrap();
    crate::state::modpack_history::replace_records(&mine.id, &[], &first)
        .await
        .unwrap();
    assert_eq!(
        sync_history(&server.client, &first, "s1", 150)
            .await
            .unwrap(),
        SidecarAction::Rewrite { revision: 3 }
    );
    let RemoteSidecar::Present(remote) =
        read_sidecar(&server.client).await.unwrap()
    else {
        panic!("the file is there");
    };
    assert_eq!(remote.revision, 3);
    assert!(remote.history.unwrap().records.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_newer_format_is_never_touched_and_a_restore_is_overwritten() {
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    let pack = pack_v1();
    let link = OwnerLink::Pack(file_link("Pack"));
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        10,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    owner_edits(&server, &first, &link, &pack).await;

    let newer =
        format!("{{\"format\": {}, \"revision\": 9}}", SIDECAR_FORMAT + 1);
    server.write(SIDECAR_PATH, newer.as_bytes());
    assert_eq!(
        sync_history(&server.client, &first, "s1", 100)
            .await
            .unwrap(),
        SidecarAction::Nothing
    );
    assert_eq!(server.read(SIDECAR_PATH).unwrap(), newer.as_bytes());

    server.write(SIDECAR_PATH, b"{ broken");
    assert_eq!(
        sync_history(&server.client, &first, "s1", 110)
            .await
            .unwrap(),
        SidecarAction::Rewrite { revision: 1 }
    );
    let kept = server.read(SIDECAR_PATH).unwrap();
    sync_history(&server.client, &first, "s1", 120)
        .await
        .unwrap();

    let history = active_history(&server_owner(), &first)
        .await
        .unwrap()
        .unwrap();
    crate::state::modpack_history::set_update_mode(
        &history.id,
        UpdateMode::Automatic,
        130,
        &first,
    )
    .await
    .unwrap();
    sync_history(&server.client, &first, "s1", 140)
        .await
        .unwrap();
    server.write(SIDECAR_PATH, &kept);
    assert_eq!(
        sync_history(&server.client, &first, "s1", 150)
            .await
            .unwrap(),
        SidecarAction::Rewrite { revision: 3 }
    );
    let RemoteSidecar::Present(remote) =
        read_sidecar(&server.client).await.unwrap()
    else {
        panic!("the file is there");
    };
    assert_eq!(remote.history.unwrap().update_mode, UpdateMode::Automatic);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_written_when_there_is_nothing_to_share() {
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    assert_eq!(
        sync_history(&server.client, &first, "s1", 10)
            .await
            .unwrap(),
        SidecarAction::Nothing
    );
    let pack = pack_v1();
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        20,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        sync_history(&server.client, &first, "s1", 30)
            .await
            .unwrap(),
        SidecarAction::Nothing
    );
    assert!(server.read(SIDECAR_PATH).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_computer_with_an_untouched_history_takes_the_shared_one() {
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    let pack = pack_v1();
    let link = OwnerLink::Pack(file_link("Pack"));
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        10,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    let records = owner_edits(&server, &first, &link, &pack).await;
    sync_history(&server.client, &first, "s1", 100)
        .await
        .unwrap();

    let second = second_computer().await;
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        150,
        &second,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        sync_history(&server.client, &second, "s1", 200)
            .await
            .unwrap(),
        SidecarAction::Adopt
    );
    let adopted = load_owner_history(&server_owner(), &second)
        .await
        .unwrap()
        .current
        .unwrap();
    assert_eq!(comparable(&adopted.records), comparable(&records));
}

struct NoDownloads;

#[async_trait::async_trait]
impl PackDownloads for NoDownloads {
    async fn fetch(
        &self,
        file: &PackFile,
        _on_bytes: &(dyn Fn(u64) + Send + Sync),
        _cancel: &CancellationToken,
    ) -> crate::Result<FetchedFile> {
        Err(crate::ErrorKind::InputError(format!(
            "unexpected download of {}",
            file.path
        ))
        .into())
    }
}

fn pack_v2() -> tempfile::TempPath {
    let mut index = pack_index(vec![listed_file(
        "mods/sodium.jar",
        &"a".repeat(40),
        "AANobbMI",
        "v1",
    )]);
    index["versionId"] = "2.0.0".into();
    write_pack(
        &index,
        &[
            (
                "overrides/config/a.toml",
                b"a = 10\nb = 2\nc = 3\n".to_vec(),
            ),
            ("overrides/config/plain.txt", b"one\n".to_vec()),
        ],
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_update_by_the_second_computer_keeps_the_first_owners_changes() {
    let server = SftpFixture::new().await;
    put_v1(&server);
    let first = pool_with_owners().await;
    let pack = pack_v1();
    let link = OwnerLink::Pack(file_link("Pack"));
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &pack,
        Vec::new(),
        10,
        &first,
    )
    .await
    .unwrap()
    .unwrap();
    owner_edits(&server, &first, &link, &pack).await;
    sync_history(&server.client, &first, "s1", 100)
        .await
        .unwrap();

    let second = second_computer().await;
    sync_history(&server.client, &second, "s1", 200)
        .await
        .unwrap();
    let mut content = baseline_content(&second).await;
    content.push(zoom());
    let workspace = server.workspace(content.clone());
    let update = pack_v2();
    let new_pack = NewPack {
        path: update.to_path_buf(),
        link: file_link("Pack"),
        identities: Vec::new(),
    };
    let merge = gather_merge(
        &server_owner(),
        &link,
        &workspace,
        &FixturePackSource { path: None },
        &new_pack,
        300,
        &second,
    )
    .await
    .unwrap();
    assert!(!merge.journal_is_empty());
    let plan = merge.plan(&Choices::new());
    assert!(plan.conflicts.is_empty());
    let steps = server_steps(&plan, &merge.theirs, &merge.mine);

    let io = IoSemaphore(Semaphore::new(2));
    let cancel = CancellationToken::new();
    let progress: ProgressCallback = Arc::new(|_: &TransferProgress| {});
    let env = ServerEnv {
        server_id: "s1",
        pool: &second,
        client: &server.client,
        downloads: &NoDownloads,
        io: &io,
        level_name: "world",
        progress,
        cancel: &cancel,
    };
    apply_server_steps(&env, &update, &steps, ModpackMarks::Only)
        .await
        .unwrap();
    record_server_update(&server_owner(), None, &new_pack, 310, &second)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(server.path("config/a.toml")).unwrap(),
        b"a = 10\nb = 20\nc = 3\n"
    );
    assert!(server.path("mods/zoom.jar").exists());

    assert_eq!(
        sync_history(&server.client, &second, "s1", 320)
            .await
            .unwrap(),
        SidecarAction::Rewrite { revision: 2 }
    );
    assert_eq!(
        sync_history(&server.client, &first, "s1", 330)
            .await
            .unwrap(),
        SidecarAction::Adopt
    );
    let history = active_history(&server_owner(), &first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        history.version.as_ref().unwrap().label.as_deref(),
        Some("2.0.0")
    );
    let baseline = load_baseline(&history, &first).await.unwrap().unwrap();
    assert_eq!(
        baseline.files["config/a.toml"].text.as_deref(),
        Some("a = 10\nb = 2\nc = 3\n")
    );
}
