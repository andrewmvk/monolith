use crate::ErrorKind;
use crate::api::instance::InstanceWorkspace;
use crate::api::pack::install_from::CreatePackFile;
use crate::api::ssh_content::{SshWorkspace, fetch_linked_pack};
use crate::api::ssh_servers::load_record;
use crate::invite::manifest::MANIFEST_ENTRY;
use crate::modpack_history::journal::{derive, reconcile};
use crate::modpack_history::model::{
    Mine, PackIdentity, PackSourceKind, PackVersionInfo, Record, Snapshot,
};
pub use crate::modpack_history::model::{OwnerKind, OwnerRef, UpdateMode};
pub use crate::modpack_history::plan::{
    Choice, Choices, ConflictId, UpdatePreview,
};
use crate::modpack_history::snapshot::{
    EntryProgress, PackArchive, PackFileIdentity, SnapshotInput,
    SnapshotTarget, build_snapshot, modrinth_identities,
    read_pack_archive_with,
};
use crate::modpack_history::workspace::Workspace;
use crate::ssh::sftp::FileStatus;
use crate::state::State;
use crate::state::instances::InstanceLink;
use crate::state::instances::adapters::sqlite::instance_rows;
use crate::state::modpack_history::{
    self as store, StoredHistory, active_history, delete_owner_histories,
    get_history, history_for_pack, insert_history, list_records, load_baseline,
    replace_baseline, replace_records, set_history_active,
};
use crate::state::ssh_servers::{SshModpackSource, SshServerModpack};
use async_trait::async_trait;
use dashmap::DashMap;
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};

const FINAL_RECONCILE_TIMEOUT: Duration = Duration::from_secs(20);

static OWNER_LOCKS: LazyLock<DashMap<OwnerRef, Arc<Mutex<()>>>> =
    LazyLock::new(DashMap::new);

async fn lock_owner(owner: &OwnerRef) -> OwnedMutexGuard<()> {
    let mutex = OWNER_LOCKS.entry(owner.clone()).or_default().clone();
    mutex.lock_owned().await
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkedPack {
    pub source: PackSourceKind,
    pub project_id: Option<String>,
    pub name: Option<String>,
    pub version_id: Option<String>,
    pub version_label: Option<String>,
}

impl LinkedPack {
    fn identity(&self, fallback_name: &str) -> PackIdentity {
        PackIdentity {
            source: self.source,
            project_id: self.project_id.clone(),
            pack_name: self
                .name
                .clone()
                .unwrap_or_else(|| fallback_name.to_owned()),
        }
    }

    pub(crate) fn is_pack_of(&self, history: &PackIdentity) -> bool {
        history.is_same_pack(&self.identity(&history.pack_name))
    }
}

impl From<&SshServerModpack> for LinkedPack {
    fn from(link: &SshServerModpack) -> Self {
        Self {
            source: match link.source {
                SshModpackSource::Modrinth => PackSourceKind::Modrinth,
                SshModpackSource::Curseforge => PackSourceKind::Curseforge,
                SshModpackSource::File => PackSourceKind::File,
            },
            project_id: link.project_id.clone(),
            name: Some(link.name.clone()),
            version_id: link.version_id.clone(),
            version_label: link.version_number.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnerLink {
    Pack(LinkedPack),
    NoPack,
    Unsupported(&'static str),
}

pub(crate) fn server_link(modpack: Option<&SshServerModpack>) -> OwnerLink {
    modpack.map_or(OwnerLink::NoPack, |link| OwnerLink::Pack(link.into()))
}

pub(crate) fn instance_link(link: &InstanceLink) -> OwnerLink {
    match link {
        InstanceLink::Unmanaged => OwnerLink::NoPack,
        InstanceLink::ModrinthModpack {
            project_id,
            version_id,
        } => OwnerLink::Pack(LinkedPack {
            source: PackSourceKind::Modrinth,
            project_id: Some(project_id.clone()),
            name: None,
            version_id: Some(version_id.clone()),
            version_label: None,
        }),
        InstanceLink::ImportedModpack {
            name,
            version_number,
            ..
        } => OwnerLink::Pack(LinkedPack {
            source: PackSourceKind::File,
            project_id: None,
            name: name.clone(),
            version_id: None,
            version_label: version_number.clone(),
        }),
        InstanceLink::ServerProject { .. }
        | InstanceLink::ServerProjectModpack { .. }
        | InstanceLink::SharedInstance { .. }
        | InstanceLink::ModrinthHosting { .. } => OwnerLink::Unsupported(
            "the owner of this modpack decides what it contains",
        ),
    }
}

async fn read_raw_owner_link(
    owner: &OwnerRef,
    state: &State,
) -> crate::Result<OwnerLink> {
    match owner.kind {
        OwnerKind::SshServer => {
            let record = load_record(state, &owner.id).await?;
            Ok(server_link(record.server.modpack.as_ref()))
        }
        OwnerKind::Instance => {
            let link = instance_rows::get_instance_link(&owner.id, &state.pool)
                .await?;
            Ok(instance_link(&link))
        }
    }
}

fn with_curseforge_identity(
    pack: LinkedPack,
    history: &StoredHistory,
) -> LinkedPack {
    if pack.source != PackSourceKind::File
        || history.identity.source != PackSourceKind::Curseforge
    {
        return pack;
    }
    LinkedPack {
        source: PackSourceKind::Curseforge,
        project_id: history.identity.project_id.clone(),
        name: Some(history.identity.pack_name.clone()),
        version_id: history
            .version
            .as_ref()
            .map(|version| version.version_key.clone()),
        version_label: pack.version_label,
    }
}

pub(crate) fn upgrade_link(
    link: &LinkedPack,
    archive: &PackArchive,
) -> LinkedPack {
    let Some(reference) = &archive.curseforge else {
        return link.clone();
    };
    let (Some(project_id), Some(file_id)) =
        (&reference.project_id, &reference.file_id)
    else {
        return link.clone();
    };
    if link.source != PackSourceKind::File {
        return link.clone();
    }
    LinkedPack {
        source: PackSourceKind::Curseforge,
        project_id: Some(project_id.clone()),
        name: link
            .name
            .clone()
            .or_else(|| Some(archive.index.name.clone())),
        version_id: Some(file_id.clone()),
        version_label: link
            .version_label
            .clone()
            .or_else(|| Some(archive.index.version_id.clone())),
    }
}

async fn read_owner_link(
    owner: &OwnerRef,
    state: &State,
) -> crate::Result<OwnerLink> {
    let link = read_raw_owner_link(owner, state).await?;
    let OwnerLink::Pack(pack) = link else {
        return Ok(link);
    };
    if owner.kind != OwnerKind::Instance || pack.source != PackSourceKind::File
    {
        return Ok(OwnerLink::Pack(pack));
    }
    let history = active_history(owner, &state.pool).await?;
    Ok(OwnerLink::Pack(match history {
        Some(history) => with_curseforge_identity(pack, &history),
        None => pack,
    }))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistorySummary {
    pub id: String,
    pub identity: PackIdentity,
    pub active: bool,
    pub update_mode: UpdateMode,
    pub version: Option<PackVersionInfo>,
    pub baseline_missing: bool,
    pub created: i64,
    pub modified: i64,
}

impl From<StoredHistory> for HistorySummary {
    fn from(history: StoredHistory) -> Self {
        Self {
            id: history.id,
            identity: history.identity,
            active: history.active,
            update_mode: history.update_mode,
            baseline_missing: history.version.is_none(),
            version: history.version,
            created: history.created,
            modified: history.modified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct History {
    pub summary: HistorySummary,
    pub records: Vec<Record>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OwnerHistory {
    pub current: Option<History>,
}

async fn details(
    history: StoredHistory,
    pool: &SqlitePool,
) -> crate::Result<History> {
    let mut records = list_records(&history.id, pool).await?;
    records.sort_by(|a, b| {
        (a.area, &a.target_key, a.kind).cmp(&(b.area, &b.target_key, b.kind))
    });
    Ok(History {
        summary: history.into(),
        records,
    })
}

pub(crate) async fn load_owner_history(
    owner: &OwnerRef,
    pool: &SqlitePool,
) -> crate::Result<OwnerHistory> {
    let current = match active_history(owner, pool).await? {
        Some(history) => Some(details(history, pool).await?),
        None => None,
    };
    Ok(OwnerHistory { current })
}

pub(crate) struct OpenedPack {
    pub path: PathBuf,
    pub identities: Vec<PackFileIdentity>,
    pub _keep_alive: Vec<Box<dyn Send + Sync>>,
}

#[async_trait]
pub(crate) trait PackSource: Send + Sync {
    async fn open(
        &self,
        pack: &LinkedPack,
    ) -> crate::Result<Option<OpenedPack>>;
}

struct NetworkPackSource {
    state: Arc<State>,
}

#[async_trait]
impl PackSource for NetworkPackSource {
    async fn open(
        &self,
        pack: &LinkedPack,
    ) -> crate::Result<Option<OpenedPack>> {
        fetch_linked_pack(&self.state, pack).await
    }
}

fn snapshot_target(owner: &OwnerRef) -> SnapshotTarget {
    match owner.kind {
        OwnerKind::SshServer => SnapshotTarget::Server,
        OwnerKind::Instance => SnapshotTarget::Instance,
    }
}

pub(crate) async fn record_baseline(
    owner: &OwnerRef,
    identity: &PackIdentity,
    snapshot: &Snapshot,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<StoredHistory> {
    let target = history_for_pack(owner, identity, now, pool).await?;
    let snapshot = match load_baseline(&target, pool).await? {
        Some(previous) => snapshot.carrying_generated_of(&previous),
        None => snapshot.clone(),
    };
    replace_baseline(&target.id, &snapshot, now, pool).await?;
    get_history(&target.id, pool)
        .await?
        .ok_or_else(|| ErrorKind::ModpackHistoryNotFound.into())
}

pub(crate) fn has_invite_entry(archive: &PackArchive) -> bool {
    archive
        .entries
        .iter()
        .any(|entry| entry.name == MANIFEST_ENTRY)
}

pub(crate) fn pack_snapshot(
    link: &LinkedPack,
    archive: &PackArchive,
    identities: Vec<PackFileIdentity>,
) -> (PackIdentity, Snapshot) {
    let link = &upgrade_link(link, archive);
    let version_key = link
        .version_id
        .clone()
        .unwrap_or_else(|| archive.pack_sha512.clone());
    let mut all_identities = modrinth_identities(&archive.index);
    if let Some(reference) = &archive.curseforge {
        all_identities.extend(reference.files.iter().cloned());
    }
    all_identities.extend(identities);
    let mut snapshot = build_snapshot(SnapshotInput {
        archive,
        version_key: &version_key,
        identities: &all_identities,
    });
    if has_invite_entry(archive) {
        snapshot.files.clear();
    }
    (link.identity(&archive.index.name), snapshot)
}

/// What a capture can use besides the pack itself.
#[derive(Default)]
pub(crate) struct CaptureDetails {
    /// Told how far the reading of the pack's files is.
    pub progress: Option<EntryProgress>,
    /// The size and time the owner has for the files the install wrote, by
    /// path.
    pub written: HashMap<String, FileStatus>,
}

pub(crate) async fn capture_pack(
    owner: &OwnerRef,
    link: &LinkedPack,
    pack_path: &Path,
    identities: Vec<PackFileIdentity>,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<Option<StoredHistory>> {
    capture_pack_with(
        owner,
        link,
        pack_path,
        identities,
        now,
        pool,
        CaptureDetails::default(),
    )
    .await
}

pub(crate) async fn capture_pack_with(
    owner: &OwnerRef,
    link: &LinkedPack,
    pack_path: &Path,
    identities: Vec<PackFileIdentity>,
    now: i64,
    pool: &SqlitePool,
    details: CaptureDetails,
) -> crate::Result<Option<StoredHistory>> {
    let archive = read_pack_archive_with(
        pack_path,
        snapshot_target(owner),
        details.progress,
    )
    .await?;
    let (identity, mut snapshot) = pack_snapshot(link, &archive, identities);
    for (path, status) in &details.written {
        if let Ok(modified) = i64::try_from(status.modified) {
            snapshot.note_modified(path, status.size, modified);
        }
    }
    record_baseline(owner, &identity, &snapshot, now, pool)
        .await
        .map(Some)
}

pub(crate) struct Reconciled {
    pub records: Vec<Record>,
    pub baseline: Snapshot,
    pub mine: Mine,
}

fn same_records(stored: &[Record], records: &[Record]) -> bool {
    let known: BTreeMap<&str, &Record> = stored
        .iter()
        .map(|record| (record.id.as_str(), record))
        .collect();
    stored.len() == records.len()
        && records
            .iter()
            .all(|record| known.get(record.id.as_str()) == Some(&record))
}

pub(crate) async fn reconcile_history_full(
    history: &StoredHistory,
    workspace: &dyn Workspace,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<Reconciled> {
    let (baseline, mine) = read_changes(history, workspace, pool).await?;
    let derived = derive(&baseline, &mine);
    let stored = list_records(&history.id, pool).await?;
    let records = reconcile(&stored, derived, &history.id, now);
    if !same_records(&stored, &records) {
        replace_records(&history.id, &records, pool).await?;
    }
    Ok(Reconciled {
        records,
        baseline,
        mine,
    })
}

/// What the owner of a server changed, read the way the history reads it.
pub(crate) async fn read_server_changes(
    history: &StoredHistory,
    workspace: &dyn Workspace,
    pool: &SqlitePool,
) -> crate::Result<(Snapshot, Mine)> {
    let _guard = lock_owner(&history.owner).await;
    read_changes(history, workspace, pool).await
}

pub(crate) async fn reconcile_history(
    history: &StoredHistory,
    workspace: &dyn Workspace,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<Vec<Record>> {
    Ok(reconcile_history_full(history, workspace, now, pool)
        .await?
        .records)
}

pub(crate) async fn follow_link(
    owner: &OwnerRef,
    link: &OwnerLink,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<Option<StoredHistory>> {
    let Some(active) = active_history(owner, pool).await? else {
        return Ok(None);
    };
    let follows = match link {
        OwnerLink::Pack(pack) => pack.is_pack_of(&active.identity),
        OwnerLink::NoPack | OwnerLink::Unsupported(_) => false,
    };
    if follows {
        return Ok(Some(active));
    }
    set_history_active(&active.id, false, now, pool).await?;
    Ok(None)
}

pub(crate) async fn reject_unsupported(
    owner: &OwnerRef,
    link: &OwnerLink,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    if let OwnerLink::Unsupported(reason) = link {
        follow_link(owner, link, now, pool).await?;
        return Err(
            ErrorKind::ModpackHistoryUnsupported((*reason).to_owned()).into()
        );
    }
    Ok(())
}

pub(crate) async fn finish_history(
    owner: &OwnerRef,
    workspace: Option<&dyn Workspace>,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let Some(active) = active_history(owner, pool).await? else {
        return Ok(());
    };
    if let Some(workspace) = workspace
        && active.version.is_some()
        && let Err(error) =
            reconcile_history(&active, workspace, now, pool).await
    {
        tracing::warn!(
            "could not record the last changes of {}: {error}",
            owner.id
        );
    }
    set_history_active(&active.id, false, now, pool).await?;
    Ok(())
}

pub(crate) async fn rebuild_baseline(
    owner: &OwnerRef,
    link: &LinkedPack,
    source: &dyn PackSource,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<StoredHistory> {
    let opened = source
        .open(link)
        .await?
        .ok_or(ErrorKind::ModpackHistoryBaselineMissing)?;
    capture_pack(owner, link, &opened.path, opened.identities, now, pool)
        .await?
        .ok_or_else(|| ErrorKind::ModpackHistoryBaselineMissing.into())
}

pub(crate) fn baseline_is_current(
    history: &StoredHistory,
    pack: &LinkedPack,
) -> bool {
    match (&pack.version_id, &history.version) {
        (Some(wanted), Some(version)) => &version.version_key == wanted,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

pub(crate) fn is_baseline_missing(error: &crate::Error) -> bool {
    matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::ModpackHistoryBaselineMissing)
    )
}

pub(crate) async fn refresh_with(
    owner: &OwnerRef,
    link: &OwnerLink,
    workspace: &dyn Workspace,
    source: &dyn PackSource,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<OwnerHistory> {
    reject_unsupported(owner, link, now, pool).await?;
    let _guard = lock_owner(owner).await;
    let active = follow_link(owner, link, now, pool).await?;
    if let OwnerLink::Pack(pack) = link {
        let current = match active {
            Some(history)
                if history.version.is_some()
                    && baseline_is_current(&history, pack) =>
            {
                history
            }
            other => match rebuild_baseline(owner, pack, source, now, pool)
                .await
            {
                Ok(history) => history,
                Err(error) if is_baseline_missing(&error) => {
                    if other.is_none() {
                        insert_history(owner, &pack.identity(""), now, pool)
                            .await?;
                    }
                    return load_owner_history(owner, pool).await;
                }
                Err(error) => return Err(error),
            },
        };
        reconcile_history(&current, workspace, now, pool).await?;
    }
    load_owner_history(owner, pool).await
}

async fn workspace_of(
    owner: &OwnerRef,
    state: &State,
) -> crate::Result<Box<dyn Workspace>> {
    match owner.kind {
        OwnerKind::SshServer => {
            Ok(Box::new(SshWorkspace::open(&owner.id, state).await?))
        }
        OwnerKind::Instance => {
            Ok(Box::new(InstanceWorkspace::open(&owner.id, state).await?))
        }
    }
}

#[tracing::instrument]
pub async fn get(owner: OwnerRef) -> crate::Result<OwnerHistory> {
    let state = State::get().await?;
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    follow_link(&owner, &link, now(), &state.pool).await?;
    load_owner_history(&owner, &state.pool).await
}

#[tracing::instrument]
pub async fn refresh(owner: OwnerRef) -> crate::Result<OwnerHistory> {
    let state = State::get().await?;
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    if link == OwnerLink::NoPack {
        follow_link(&owner, &link, now(), &state.pool).await?;
        return load_owner_history(&owner, &state.pool).await;
    }
    if owner.kind == OwnerKind::SshServer {
        sync_server_history(&owner.id).await;
    }
    if owner.kind == OwnerKind::Instance {
        first_run::settle_stale(&owner, &state).await;
    }
    let before = load_owner_history(&owner, &state.pool).await?;
    let workspace = workspace_of(&owner, &state).await?;
    let source = NetworkPackSource {
        state: Arc::clone(&state),
    };
    let refreshed = refresh_with(
        &owner,
        &link,
        workspace.as_ref(),
        &source,
        now(),
        &state.pool,
    )
    .await?;
    if owner.kind == OwnerKind::SshServer && refreshed != before {
        sync_server_history(&owner.id).await;
    }
    Ok(refreshed)
}

#[tracing::instrument]
pub async fn set_update_mode(
    owner: OwnerRef,
    mode: UpdateMode,
) -> crate::Result<()> {
    let state = State::get().await?;
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    let active = follow_link(&owner, &link, now(), &state.pool)
        .await?
        .ok_or(ErrorKind::ModpackHistoryNotFound)?;
    store::set_update_mode(&active.id, mode, now(), &state.pool).await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Capture {
    Fresh,
    Continue,
}

pub(crate) async fn capture_with(
    owner: &OwnerRef,
    link: &OwnerLink,
    pack_path: &Path,
    identities: Vec<PackFileIdentity>,
    capture: Capture,
    pool: &SqlitePool,
) -> crate::Result<Option<StoredHistory>> {
    capture_with_details(
        owner,
        link,
        pack_path,
        identities,
        capture,
        pool,
        CaptureDetails::default(),
    )
    .await
}

pub(crate) async fn capture_with_details(
    owner: &OwnerRef,
    link: &OwnerLink,
    pack_path: &Path,
    identities: Vec<PackFileIdentity>,
    capture: Capture,
    pool: &SqlitePool,
    details: CaptureDetails,
) -> crate::Result<Option<StoredHistory>> {
    let OwnerLink::Pack(pack) = link else {
        return Ok(None);
    };
    let _guard = lock_owner(owner).await;
    if capture == Capture::Fresh {
        delete_owner_histories(owner, None, pool).await?;
    }
    let captured = capture_pack_with(
        owner,
        pack,
        pack_path,
        identities,
        now(),
        pool,
        details,
    )
    .await?;
    if let Some(history) = &captured {
        first_run::arm(history, pool).await;
    }
    Ok(captured)
}

pub(crate) async fn capture_server(
    server_id: &str,
    link: &SshServerModpack,
    pack_path: &Path,
    identities: Vec<PackFileIdentity>,
    capture: Capture,
    details: CaptureDetails,
) {
    let owner = OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    };
    let result: crate::Result<()> = async {
        let state = State::get().await?;
        capture_with_details(
            &owner,
            &server_link(Some(link)),
            pack_path,
            identities,
            capture,
            &state.pool,
            details,
        )
        .await?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            "could not keep a baseline of the modpack of {server_id}: {error}"
        );
    }
}

pub(crate) async fn capture_instance(
    instance_id: &str,
    pack: &CreatePackFile,
    capture: Capture,
    state: &State,
) {
    let Some(pack_path) = pack.local_path() else {
        return;
    };
    let owner = OwnerRef {
        kind: OwnerKind::Instance,
        id: instance_id.to_owned(),
    };
    let result: crate::Result<()> = async {
        let link = read_raw_owner_link(&owner, state).await?;
        capture_with(
            &owner,
            &link,
            pack_path,
            Vec::new(),
            capture,
            &state.pool,
        )
        .await?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            "could not keep a baseline of the modpack of {instance_id}: {error}"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closing {
    WithFinalReconcile,
    WithoutReading,
}

pub(crate) async fn finish_owner(owner: &OwnerRef, closing: Closing) {
    let result: crate::Result<()> = async {
        let state = State::get().await?;
        let _guard = lock_owner(owner).await;
        if active_history(owner, &state.pool).await?.is_none() {
            return Ok(());
        }
        let workspace = match closing {
            Closing::WithFinalReconcile => tokio::time::timeout(
                FINAL_RECONCILE_TIMEOUT,
                workspace_of(owner, &state),
            )
            .await
            .ok()
            .and_then(Result::ok),
            Closing::WithoutReading => None,
        };
        finish_history(owner, workspace.as_deref(), now(), &state.pool).await?;
        if owner.kind == OwnerKind::SshServer {
            sync_server_history_locked(&owner.id, &state).await;
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            "could not close the change history of {}: {error}",
            owner.id
        );
    }
}

pub(crate) async fn sync_server_history_locked(server_id: &str, state: &State) {
    let shared = tokio::time::timeout(
        FINAL_RECONCILE_TIMEOUT,
        crate::api::ssh_files::with_client(
            server_id,
            crate::ssh::manager::Retry::Safe,
            |client| async move {
                crate::api::ssh_content::sync_history(
                    &client,
                    &state.pool,
                    server_id,
                    now(),
                )
                .await
            },
        ),
    )
    .await;
    match shared {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(
            "could not share the change history of {server_id}: {error}"
        ),
        Err(_) => tracing::warn!(
            "sharing the change history of {server_id} took too long"
        ),
    }
}

pub(crate) async fn sync_server_history(server_id: &str) {
    let Ok(state) = State::get().await else {
        return;
    };
    let _guard = lock_owner(&OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    })
    .await;
    sync_server_history_locked(server_id, &state).await;
}

pub(crate) async fn after_restore(server_id: &str) {
    let owner = OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    };
    if let Err(error) = refresh(owner).await
        && !is_baseline_missing(&error)
    {
        tracing::warn!(
            "could not reconcile the change history of {server_id} after a restore: {error}"
        );
    }
}

pub(crate) async fn instance_link_changed(
    instance_id: &str,
    link: &InstanceLink,
) {
    let closing = match instance_link(link) {
        OwnerLink::Pack(_) => return,
        OwnerLink::NoPack => Closing::WithFinalReconcile,
        OwnerLink::Unsupported(_) => Closing::WithoutReading,
    };
    finish_owner(
        &OwnerRef {
            kind: OwnerKind::Instance,
            id: instance_id.to_owned(),
        },
        closing,
    )
    .await;
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) struct FixturePackSource {
        pub path: Option<PathBuf>,
    }

    #[async_trait]
    impl PackSource for FixturePackSource {
        async fn open(
            &self,
            _pack: &LinkedPack,
        ) -> crate::Result<Option<OpenedPack>> {
            Ok(self.path.clone().map(|path| OpenedPack {
                path,
                identities: Vec::new(),
                _keep_alive: Vec::new(),
            }))
        }
    }

    pub(crate) fn file_link(name: &str) -> LinkedPack {
        LinkedPack {
            source: PackSourceKind::File,
            project_id: None,
            name: Some(name.to_owned()),
            version_id: None,
            version_label: None,
        }
    }

    pub(crate) fn modrinth_link(project: &str, version: &str) -> LinkedPack {
        LinkedPack {
            source: PackSourceKind::Modrinth,
            project_id: Some(project.to_owned()),
            name: None,
            version_id: Some(version.to_owned()),
            version_label: None,
        }
    }

    pub(crate) fn server_owner() -> OwnerRef {
        OwnerRef {
            kind: OwnerKind::SshServer,
            id: "s1".to_owned(),
        }
    }

    pub(crate) fn instance_owner() -> OwnerRef {
        OwnerRef {
            kind: OwnerKind::Instance,
            id: "i1".to_owned(),
        }
    }
}

pub(crate) mod first_run;
mod owner_files;
mod undo;
mod update;

pub(crate) use self::first_run::{
    instance_exited, instance_launching, note_instance_written,
};
use self::owner_files::read_changes;
pub(crate) use self::owner_files::{note_server_removed, note_server_written};

#[cfg(test)]
pub(crate) use self::undo::PackFiles;
pub use self::undo::{UndoEffect, UndoResult, undo};
pub use self::update::{
    AvailableUpdate, InstanceUpdateOutcome, InstanceUpdateRequest,
    ServerUpdateRequest, UpdateCheck, UpdateSource, UpdateTrigger,
    apply_instance_update, apply_server_update, check_update, preview_update,
};
#[cfg(test)]
pub(crate) use self::update::{
    Gate, Merge, NewPack, gate, gather_merge, record_server_update,
    refresh_records, restore_with,
};
pub(crate) use self::update::{default_customization, plan_instance_merge};
pub use crate::modpack_history::undo::{UndoAction, UndoFailure};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod update_tests;
