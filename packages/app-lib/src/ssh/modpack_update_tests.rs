use super::content::model::{ContentKind, Side};
use super::content::pack::{ExportMeta, plan_export, select_items};
use super::content::pack_io::{FetchedFile, PackDownloads, collect_extras};
use super::content::reconcile::merge_scan;
use super::content::scan::scan;
use super::modpack_fixture::SftpFixture;
use super::sftp::{ProgressCallback, TransferProgress};
use crate::ErrorKind;
use crate::api::instance::ExportSelection;
use crate::api::pack::install_from::PackFile;
use crate::api::pack_history::test_support::{
    FixturePackSource, file_link, server_owner,
};
use crate::api::pack_history::{
    Gate, NewPack, OwnerLink, UpdateTrigger, capture_pack, gate, gather_merge,
    reconcile_history_full, record_server_update, refresh_records,
};
use crate::api::ssh_content::{
    ModpackMarks, SafetyNet, SafetyPlan, ServerEnv, SshWorkspace,
    apply_server_steps, change_with_safety, create_safety_backup,
    restore_safety_backup, touched_server_paths,
};
use crate::error_code;
use crate::modpack_history::apply::{ServerSteps, server_steps};
use crate::modpack_history::model::{
    ContentItem, ContentSource, Record, RecordKind, UpdateMode,
};
use crate::modpack_history::plan::{Choice, Choices, PreviewWarning};
use crate::modpack_history::snapshot::PackFileIdentity;
use crate::modpack_history::testing::{
    listed_file, pack_index, pool_with_owners, write_pack, zoom,
};
use crate::modpack_history::undo::{UndoSteps, plan_undo};
use crate::state::modpack_history::{
    active_history, list_records, load_baseline,
};
use crate::state::ssh_content;
use crate::util::fetch::IoSemaphore;
use async_trait::async_trait;
use sqlx::SqlitePool;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

const LEVEL: &str = "world";
const SODIUM_V1: &[u8] = b"sodium one";
const SODIUM_V2: &[u8] = b"sodium two";
const IRIS_V1: &[u8] = b"iris one";
const BLOB: [u8; 4] = [0, 159, 146, 150];
const A_V1: &[u8] = b"a = 1\nb = 2\nc = 3\n";
const A_V2: &[u8] = b"a = 10\nb = 2\nc = 3\n";

fn url(project: &str, version: &str) -> String {
    format!("https://cdn.modrinth.com/data/{project}/versions/{version}/f.jar")
}

fn put_v1(fixture: &SftpFixture) {
    fixture.write("mods/sodium.jar", SODIUM_V1);
    fixture.write("mods/lithium.jar", b"lithium");
    fixture.write("config/a.toml", A_V1);
    fixture.write("config/plain.txt", b"one\n");
    fixture.write("config/blob.dat", &BLOB);
}

fn pack_v1() -> tempfile::TempPath {
    write_pack(
        &pack_index(vec![
            listed_file("mods/sodium.jar", &"a".repeat(40), "AANobbMI", "v1"),
            listed_file("mods/lithium.jar", &"c".repeat(40), "gvQqBUqZ", "l1"),
        ]),
        &[
            ("overrides/config/a.toml", A_V1.to_vec()),
            ("overrides/config/plain.txt", b"one\n".to_vec()),
            ("overrides/config/blob.dat", BLOB.to_vec()),
        ],
    )
}

fn pack_v2() -> tempfile::TempPath {
    let mut index = pack_index(vec![
        listed_file("mods/sodium.jar", &"d".repeat(40), "AANobbMI", "v2"),
        listed_file("mods/iris.jar", &"e".repeat(40), "YL57xq9U", "i1"),
    ]);
    index["versionId"] = "2.0.0".into();
    write_pack(
        &index,
        &[
            ("overrides/config/a.toml", A_V2.to_vec()),
            ("overrides/config/plain.txt", b"one\n".to_vec()),
            ("overrides/config/blob.dat", BLOB.to_vec()),
            ("overrides/config/new.toml", b"n = 1\n".to_vec()),
        ],
    )
}

struct FakeDownloads {
    files: HashMap<String, Vec<u8>>,
    directory: tempfile::TempDir,
}

impl FakeDownloads {
    fn new(files: &[(String, &[u8])]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(url, bytes)| (url.clone(), bytes.to_vec()))
                .collect(),
            directory: tempfile::tempdir().unwrap(),
        }
    }
}

#[async_trait]
impl PackDownloads for FakeDownloads {
    async fn fetch(
        &self,
        file: &PackFile,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        _cancel: &CancellationToken,
    ) -> crate::Result<FetchedFile> {
        let bytes = self.files.get(&file.downloads[0]).ok_or_else(|| {
            ErrorKind::InputError(format!(
                "the download of {} failed",
                file.downloads[0]
            ))
        })?;
        let path = self
            .directory
            .path()
            .join(file.path.as_str().replace('/', "_"));
        std::fs::write(&path, bytes).unwrap();
        on_bytes(bytes.len() as u64);
        Ok(FetchedFile {
            path,
            keep_alive: Box::new(()),
        })
    }
}

fn silent() -> ProgressCallback {
    Arc::new(|_: &TransferProgress| {})
}

struct Context {
    fixture: SftpFixture,
    pool: SqlitePool,
    io: IoSemaphore,
    cancel: CancellationToken,
}

impl Context {
    async fn new() -> Self {
        Self {
            fixture: SftpFixture::new().await,
            pool: pool_with_owners().await,
            io: IoSemaphore(Semaphore::new(4)),
            cancel: CancellationToken::new(),
        }
    }

    fn env<'a>(&'a self, downloads: &'a dyn PackDownloads) -> ServerEnv<'a> {
        ServerEnv {
            server_id: "s1",
            pool: &self.pool,
            client: &self.fixture.client,
            downloads,
            io: &self.io,
            level_name: LEVEL,
            progress: silent(),
            cancel: &self.cancel,
        }
    }

    async fn install_v1(&self) -> Vec<ContentItem> {
        put_v1(&self.fixture);
        let pack = pack_v1();
        capture_pack(
            &server_owner(),
            &file_link("Pack"),
            &pack,
            Vec::new(),
            10,
            &self.pool,
        )
        .await
        .unwrap()
        .unwrap();
        self.baseline_content().await
    }

    async fn baseline_content(&self) -> Vec<ContentItem> {
        let history = active_history(&server_owner(), &self.pool)
            .await
            .unwrap()
            .unwrap();
        load_baseline(&history, &self.pool)
            .await
            .unwrap()
            .unwrap()
            .content
            .values()
            .cloned()
            .collect()
    }

    fn workspace(&self, content: Vec<ContentItem>) -> SshWorkspace {
        SshWorkspace::new(self.fixture.client.clone(), content)
    }
}

fn new_pack(path: &tempfile::TempPath) -> NewPack {
    NewPack {
        path: path.to_path_buf(),
        link: file_link("Pack"),
        identities: Vec::new(),
    }
}

fn user_content(mut content: Vec<ContentItem>) -> Vec<ContentItem> {
    for item in &mut content {
        if item.path == "mods/lithium.jar" {
            item.enabled = false;
        }
    }
    content.push(zoom());
    content
}

fn v2_downloads() -> FakeDownloads {
    FakeDownloads::new(&[
        (url("AANobbMI", "v2"), SODIUM_V2),
        (url("YL57xq9U", "i1"), IRIS_V1),
    ])
}

async fn merge_for(
    context: &Context,
    workspace: &SshWorkspace,
    pack: &tempfile::TempPath,
) -> crate::api::pack_history::Merge {
    gather_merge(
        &server_owner(),
        &OwnerLink::Pack(file_link("Pack")),
        workspace,
        &FixturePackSource { path: None },
        &new_pack(pack),
        20,
        &context.pool,
    )
    .await
    .unwrap()
}

fn customize(context: &Context) {
    let fixture = &context.fixture;
    fixture.write("config/a.toml", b"a = 1\nb = 20\nc = 3\n");
    fixture.write("config/plain.txt", b"user edited\n");
    fixture.write("mods/zoom.jar", b"zoom");
    std::fs::rename(
        fixture.path("mods/lithium.jar"),
        fixture.path("mods/lithium.jar.disabled"),
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_update_keeps_the_zoom_mod_and_merges_the_users_edits() {
    let context = Context::new().await;
    let baseline = context.install_v1().await;
    customize(&context);
    let workspace = context.workspace(user_content(baseline));
    let pack = pack_v2();

    let merge = merge_for(&context, &workspace, &pack).await;
    assert!(!merge.journal_is_empty());
    let plan = merge.plan(&Choices::new());
    assert!(plan.conflicts.is_empty());
    assert!(!plan.applied.is_empty());
    assert!(!plan.kept.is_empty());
    assert!(!plan.not_applicable.is_empty());
    let steps = server_steps(&plan, &merge.theirs, &merge.mine);

    let downloads = v2_downloads();
    let applied = apply_server_steps(
        &context.env(&downloads),
        &pack,
        &steps,
        ModpackMarks::Only,
    )
    .await
    .unwrap();

    let fixture = &context.fixture;
    assert_eq!(fixture.read("mods/sodium.jar").unwrap(), SODIUM_V2);
    assert_eq!(fixture.read("mods/iris.jar").unwrap(), IRIS_V1);
    assert_eq!(fixture.read("mods/zoom.jar").unwrap(), b"zoom");
    assert!(!fixture.exists("mods/lithium.jar"));
    assert!(!fixture.exists("mods/lithium.jar.disabled"));
    assert_eq!(
        fixture.read("config/a.toml").unwrap(),
        b"a = 10\nb = 20\nc = 3\n"
    );
    assert_eq!(fixture.read("config/plain.txt").unwrap(), b"user edited\n");
    assert_eq!(fixture.read("config/new.toml").unwrap(), b"n = 1\n");
    assert_eq!(fixture.read("config/blob.dat").unwrap(), BLOB);

    let mut from_pack: Vec<&str> = applied
        .entries
        .iter()
        .filter(|entry| entry.row.from_modpack)
        .map(|entry| entry.file.path.as_str())
        .collect();
    from_pack.sort_unstable();
    assert_eq!(from_pack, ["mods/iris.jar", "mods/sodium.jar"]);
    let rows: BTreeSet<String> = ssh_content::list("s1", &context.pool)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.path)
        .collect();
    assert!(rows.contains("mods/zoom.jar"));
    assert!(rows.contains("mods/sodium.jar"));
    assert!(rows.contains("mods/iris.jar"));
    assert!(!rows.contains("mods/lithium.jar"));
    assert_eq!(applied.content, 2);
    assert_eq!(applied.files, 1);

    record_server_update(
        &server_owner(),
        None,
        &new_pack(&pack),
        30,
        &context.pool,
    )
    .await
    .unwrap();
    let history = active_history(&server_owner(), &context.pool)
        .await
        .unwrap()
        .unwrap();
    let history_id = history.id.clone();
    assert_eq!(history.version.unwrap().label.as_deref(), Some("2.0.0"));

    let mut after = context.baseline_content().await;
    after.push(zoom());
    refresh_records(
        &history_id,
        &context.workspace(after.clone()),
        40,
        &context.pool,
    )
    .await
    .unwrap();
    let records = list_records(&history_id, &context.pool).await.unwrap();
    assert!(
        !records
            .iter()
            .any(|record| record.kind == RecordKind::ContentDisabled)
    );
    assert!(
        records
            .iter()
            .any(|record| record.kind == RecordKind::ContentAdded)
    );

    let again = merge_for(&context, &context.workspace(after), &pack).await;
    let next = again.plan(&Choices::new());
    assert!(next.conflicts.is_empty());
    assert!(
        server_steps(&next, &again.theirs, &again.mine).changes_nothing(),
        "the next update must write nothing"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_conflict_keeps_the_users_value_until_the_devs_is_chosen() {
    let context = Context::new().await;
    let baseline = context.install_v1().await;
    context
        .fixture
        .write("config/a.toml", b"a = 7\nb = 2\nc = 3\n");
    let workspace = context.workspace(baseline);
    let pack = pack_v2();
    let downloads = v2_downloads();

    let merge = merge_for(&context, &workspace, &pack).await;
    let plan = merge.plan(&Choices::new());
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].key_path.as_deref(), Some("a"));
    assert_eq!(plan.conflicts[0].default, Choice::Mine);
    let steps = server_steps(&plan, &merge.theirs, &merge.mine);
    apply_server_steps(
        &context.env(&downloads),
        &pack,
        &steps,
        ModpackMarks::Only,
    )
    .await
    .unwrap();
    assert_eq!(
        context.fixture.read("config/a.toml").unwrap(),
        b"a = 7\nb = 2\nc = 3\n"
    );

    let mut choices = Choices::new();
    choices.insert(plan.conflicts[0].id.clone(), Choice::Theirs);
    let chosen = merge.plan(&choices);
    let steps = server_steps(&chosen, &merge.theirs, &merge.mine);
    apply_server_steps(
        &context.env(&downloads),
        &pack,
        &steps,
        ModpackMarks::Only,
    )
    .await
    .unwrap();
    assert_eq!(context.fixture.read("config/a.toml").unwrap(), A_V2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_untouched_server_has_an_empty_journal_and_updates_to_the_pack() {
    let context = Context::new().await;
    let baseline = context.install_v1().await;
    let workspace = context.workspace(baseline);
    let pack = pack_v2();

    let merge = merge_for(&context, &workspace, &pack).await;
    assert!(merge.journal_is_empty());
    let plan = merge.plan(&Choices::new());
    let steps = server_steps(&plan, &merge.theirs, &merge.mine);
    let downloads = v2_downloads();
    apply_server_steps(
        &context.env(&downloads),
        &pack,
        &steps,
        ModpackMarks::Only,
    )
    .await
    .unwrap();
    let fixture = &context.fixture;
    assert_eq!(fixture.read("mods/sodium.jar").unwrap(), SODIUM_V2);
    assert!(!fixture.exists("mods/lithium.jar"));
    assert_eq!(fixture.read("config/a.toml").unwrap(), A_V2);
    assert_eq!(fixture.read("config/new.toml").unwrap(), b"n = 1\n");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn automatic_updates_never_apply_a_conflict() {
    let context = Context::new().await;
    let baseline = context.install_v1().await;
    context
        .fixture
        .write("config/a.toml", b"a = 7\nb = 2\nc = 3\n");
    let workspace = context.workspace(baseline.clone());
    let pack = pack_v2();
    let merge = merge_for(&context, &workspace, &pack).await;
    let conflicted = merge.plan(&Choices::new());

    assert_eq!(
        gate(UpdateTrigger::Automatic, UpdateMode::Automatic, &conflicted),
        Gate::NeedsReview { conflicts: 1 }
    );
    assert_eq!(
        gate(UpdateTrigger::Automatic, UpdateMode::Manual, &conflicted),
        Gate::NotAutomatic
    );
    assert_eq!(
        gate(UpdateTrigger::Manual, UpdateMode::Manual, &conflicted),
        Gate::Go
    );

    context.fixture.write("config/a.toml", A_V1);
    context.fixture.write("config/plain.txt", b"user edited\n");
    let clean_workspace = context.workspace(baseline);
    let clean = merge_for(&context, &clean_workspace, &pack).await;
    assert_eq!(
        gate(
            UpdateTrigger::Automatic,
            UpdateMode::Automatic,
            &clean.plan(&Choices::new())
        ),
        Gate::Go
    );
}

struct ClientSafety<'a> {
    context: &'a Context,
    folder: tempfile::TempDir,
    touched: BTreeSet<String>,
    refuse: bool,
}

impl ClientSafety<'_> {
    fn plan(&self) -> SafetyPlan<'_> {
        SafetyPlan {
            server_id: "s1",
            pool: &self.context.pool,
            folder: self.folder.path(),
            name: "Before modpack update 2.0.0".to_owned(),
            touched: &self.touched,
            progress: silent(),
            cancel: &self.context.cancel,
        }
    }
}

#[async_trait]
impl SafetyNet for ClientSafety<'_> {
    async fn create(
        &self,
    ) -> crate::Result<Option<crate::api::ssh_content::SafetyBackup>> {
        if self.refuse {
            return Err(ErrorKind::InputError("no backup".to_owned()).into());
        }
        create_safety_backup(&self.context.fixture.client, &self.plan()).await
    }

    async fn restore(
        &self,
        backup: &crate::api::ssh_content::SafetyBackup,
    ) -> bool {
        restore_safety_backup(
            &self.context.fixture.client,
            &self.plan(),
            backup,
        )
        .await
    }
}

async fn customized_steps(
    context: &Context,
) -> (ServerSteps, tempfile::TempPath) {
    let baseline = context.install_v1().await;
    customize(context);
    let workspace = context.workspace(user_content(baseline));
    let pack = pack_v2();
    let merge = merge_for(context, &workspace, &pack).await;
    let plan = merge.plan(&Choices::new());
    (server_steps(&plan, &merge.theirs, &merge.mine), pack)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_update_restores_the_backup_and_keeps_the_customizations() {
    let context = Context::new().await;
    let (steps, pack) = customized_steps(&context).await;
    let before_version = active_history(&server_owner(), &context.pool)
        .await
        .unwrap()
        .unwrap()
        .version
        .unwrap();
    let fixture = &context.fixture;
    let snapshot: Vec<(&str, Option<Vec<u8>>)> = [
        "mods/sodium.jar",
        "mods/lithium.jar.disabled",
        "mods/zoom.jar",
        "config/a.toml",
        "config/plain.txt",
    ]
    .into_iter()
    .map(|path| (path, fixture.read(path)))
    .collect();

    let net = ClientSafety {
        context: &context,
        folder: tempfile::tempdir().unwrap(),
        touched: touched_server_paths(&steps, LEVEL),
        refuse: false,
    };
    let broken = FakeDownloads::new(&[(url("AANobbMI", "v2"), SODIUM_V2)]);
    let result = change_with_safety(&net, async {
        apply_server_steps(
            &context.env(&broken),
            &pack,
            &steps,
            ModpackMarks::Only,
        )
        .await
    })
    .await;

    let error = result.unwrap_err();
    assert_eq!(error_code(&error), "modpack_history_apply_failed");
    assert!(error.to_string().contains("was restored"));
    for (path, bytes) in snapshot {
        assert_eq!(fixture.read(path), bytes, "{path} must be as it was");
    }
    assert!(!fixture.exists("mods/iris.jar"));
    assert!(!fixture.exists("config/new.toml"));
    let version = active_history(&server_owner(), &context.pool)
        .await
        .unwrap()
        .unwrap()
        .version
        .unwrap();
    assert_eq!(version, before_version);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_backup_stops_the_update_before_any_change() {
    let context = Context::new().await;
    let (steps, pack) = customized_steps(&context).await;
    let net = ClientSafety {
        context: &context,
        folder: tempfile::tempdir().unwrap(),
        touched: touched_server_paths(&steps, LEVEL),
        refuse: true,
    };
    let ran = AtomicBool::new(false);
    let downloads = v2_downloads();
    let result = change_with_safety(&net, async {
        ran.store(true, Ordering::SeqCst);
        apply_server_steps(
            &context.env(&downloads),
            &pack,
            &steps,
            ModpackMarks::Only,
        )
        .await
    })
    .await;
    assert!(result.is_err());
    assert!(!ran.load(Ordering::SeqCst));
    assert_eq!(context.fixture.read("mods/sodium.jar").unwrap(), SODIUM_V1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_curseforge_manual_item_is_never_touched_and_is_listed() {
    let context = Context::new().await;
    let manual = |version: &str| PackFileIdentity {
        path: Some("mods/manual.jar".to_owned()),
        sha1: None,
        source: ContentSource::Curseforge,
        project_id: "cf:9".to_owned(),
        version_id: Some(version.to_owned()),
        version_label: None,
        available: false,
    };
    put_v1(&context.fixture);
    context.fixture.write("mods/manual.jar", b"manual bytes");
    let first = pack_v1();
    capture_pack(
        &server_owner(),
        &file_link("Pack"),
        &first,
        vec![manual("cf:90")],
        10,
        &context.pool,
    )
    .await
    .unwrap()
    .unwrap();
    let mut content = context.baseline_content().await;
    let mut own = ContentItem::new("mods/manual.jar", ContentKind::Mod);
    own.sha1 = Some("9".repeat(40));
    content.retain(|item| !item.unavailable);
    content.push(own);
    let workspace = context.workspace(content);

    let pack = pack_v2();
    let merge = gather_merge(
        &server_owner(),
        &OwnerLink::Pack(file_link("Pack")),
        &workspace,
        &FixturePackSource { path: None },
        &NewPack {
            path: pack.to_path_buf(),
            link: file_link("Pack"),
            identities: vec![manual("cf:91")],
        },
        20,
        &context.pool,
    )
    .await
    .unwrap();
    let preview = merge.preview(&server_owner(), &Choices::new());
    assert!(
        preview
            .warnings
            .contains(&PreviewWarning::ManualDownloads { count: 1 })
    );
    let plan = merge.plan(&Choices::new());
    let steps = server_steps(&plan, &merge.theirs, &merge.mine);
    assert!(!steps.import_content.contains("mods/manual.jar"));
    assert!(!steps.remove_content.contains(&"mods/manual.jar".to_owned()));

    let downloads = v2_downloads();
    apply_server_steps(
        &context.env(&downloads),
        &pack,
        &steps,
        ModpackMarks::Only,
    )
    .await
    .unwrap();
    assert_eq!(
        context.fixture.read("mods/manual.jar").unwrap(),
        b"manual bytes"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_pack_built_after_the_update_holds_the_customized_state() {
    let context = Context::new().await;
    let (steps, pack) = customized_steps(&context).await;
    let downloads = v2_downloads();
    apply_server_steps(
        &context.env(&downloads),
        &pack,
        &steps,
        ModpackMarks::Only,
    )
    .await
    .unwrap();

    let client = &context.fixture.client;
    let rows = ssh_content::list("s1", &context.pool).await.unwrap();
    let entries =
        merge_scan(scan(client, LEVEL).await.unwrap(), rows, None).entries;
    let selection = ExportSelection::new(
        ["mods", "config"].map(str::to_owned).to_vec(),
        Vec::new(),
    );
    let items = select_items(&entries, &selection, |_| None);
    let extras = collect_extras(client, &selection, LEVEL).await.unwrap();
    let meta = ExportMeta {
        name: "Server".to_owned(),
        version_id: "r2".to_owned(),
        summary: None,
        game_version: "1.21.1".to_owned(),
        loader: None,
        player_only: true,
    };
    let exported = plan_export(&meta, &items, &extras).unwrap();
    let names: BTreeSet<&str> = exported
        .overrides
        .iter()
        .map(|file| file.entry_name.as_str())
        .collect();
    for wanted in [
        "overrides/mods/zoom.jar",
        "overrides/mods/sodium.jar",
        "overrides/mods/iris.jar",
        "overrides/config/a.toml",
        "overrides/config/plain.txt",
        "overrides/config/new.toml",
    ] {
        assert!(names.contains(wanted), "{wanted} is in the shared pack");
    }
    assert!(!names.iter().any(|name| name.contains("lithium")));
    let edited = exported
        .overrides
        .iter()
        .find(|file| file.entry_name == "overrides/config/a.toml")
        .unwrap();
    assert_eq!(
        context.fixture.read(&edited.remote_path).unwrap(),
        b"a = 10\nb = 20\nc = 3\n"
    );
}

async fn server_undo(
    context: &Context,
    content: Vec<ContentItem>,
    pack: &tempfile::TempPath,
    pick: impl Fn(&Record) -> bool,
) -> UndoSteps {
    let workspace = context.workspace(content);
    let history = active_history(&server_owner(), &context.pool)
        .await
        .unwrap()
        .unwrap();
    let reconciled =
        reconcile_history_full(&history, &workspace, 20, &context.pool)
            .await
            .unwrap();
    let record = reconciled
        .records
        .iter()
        .find(|record| pick(record))
        .expect("the record exists");
    let steps = plan_undo(record, &reconciled.baseline, &reconciled.mine)
        .expect("the change can be undone");
    let downloads = FakeDownloads::new(&[
        (url("AANobbMI", "v1"), SODIUM_V1),
        (url("gvQqBUqZ", "l1"), b"lithium"),
    ]);
    apply_server_steps(
        &context.env(&downloads),
        pack,
        &steps.server_steps(),
        ModpackMarks::Only,
    )
    .await
    .unwrap();
    steps
}

fn kind_and_path(
    kind: RecordKind,
    path: &'static str,
) -> impl Fn(&Record) -> bool {
    move |record| record.kind == kind && record.path == path
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undoing_each_kind_of_content_change_works_on_a_server() {
    let context = Context::new().await;
    let baseline = context.install_v1().await;
    let fixture = &context.fixture;
    let first = pack_v1();

    fixture.write("mods/zoom.jar", b"zoom");
    let mut with_zoom = baseline.clone();
    with_zoom.push(zoom());
    server_undo(
        &context,
        with_zoom,
        &first,
        kind_and_path(RecordKind::ContentAdded, "mods/zoom.jar"),
    )
    .await;
    assert!(!fixture.exists("mods/zoom.jar"));

    std::fs::remove_file(fixture.path("mods/lithium.jar")).unwrap();
    let without_lithium: Vec<ContentItem> = baseline
        .iter()
        .filter(|item| item.path != "mods/lithium.jar")
        .cloned()
        .collect();
    server_undo(
        &context,
        without_lithium,
        &first,
        kind_and_path(RecordKind::ContentRemoved, "mods/lithium.jar"),
    )
    .await;
    assert_eq!(fixture.read("mods/lithium.jar").unwrap(), b"lithium");

    std::fs::rename(
        fixture.path("mods/lithium.jar"),
        fixture.path("mods/lithium.jar.disabled"),
    )
    .unwrap();
    let mut disabled = baseline.clone();
    for item in &mut disabled {
        if item.path == "mods/lithium.jar" {
            item.enabled = false;
        }
    }
    server_undo(
        &context,
        disabled,
        &first,
        kind_and_path(RecordKind::ContentDisabled, "mods/lithium.jar"),
    )
    .await;
    assert!(fixture.exists("mods/lithium.jar"));
    assert!(!fixture.exists("mods/lithium.jar.disabled"));

    fixture.write("mods/sodium.jar", b"my own build");
    let mut sided = baseline.clone();
    for item in &mut sided {
        if item.path == "mods/sodium.jar" {
            item.side = Side::Server;
        }
    }
    server_undo(
        &context,
        sided,
        &first,
        kind_and_path(RecordKind::ContentSideChanged, "mods/sodium.jar"),
    )
    .await;
    let row = ssh_content::list("s1", &context.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.path == "mods/sodium.jar")
        .unwrap();
    assert_eq!(row.side, Side::Both);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undoing_each_kind_of_file_change_works_on_a_server() {
    let context = Context::new().await;
    let baseline = context.install_v1().await;
    let fixture = &context.fixture;
    let first = pack_v1();

    fixture.write("config/own.toml", b"mine = 1\n");
    server_undo(
        &context,
        baseline.clone(),
        &first,
        kind_and_path(RecordKind::FileAdded, "config/own.toml"),
    )
    .await;
    assert!(!fixture.exists("config/own.toml"));

    std::fs::remove_file(fixture.path("config/plain.txt")).unwrap();
    server_undo(
        &context,
        baseline.clone(),
        &first,
        kind_and_path(RecordKind::FileRemoved, "config/plain.txt"),
    )
    .await;
    assert_eq!(fixture.read("config/plain.txt").unwrap(), b"one\n");

    fixture.write("config/blob.dat", &[1, 2, 3, 4]);
    server_undo(
        &context,
        baseline.clone(),
        &first,
        kind_and_path(RecordKind::FileEdited, "config/blob.dat"),
    )
    .await;
    assert_eq!(fixture.read("config/blob.dat").unwrap(), BLOB);

    fixture.write("config/a.toml", b"a = 1\nb = 20\nc = 3\n");
    server_undo(&context, baseline.clone(), &first, |record| {
        record.kind == RecordKind::ConfigKeyChanged
            && record.key_path.as_deref() == Some("b")
    })
    .await;
    assert_eq!(fixture.read("config/a.toml").unwrap(), A_V1);
}
