use super::{
    Capture, LinkedPack, NetworkPackSource, OwnerLink, PackSource, Reconciled,
    capture_pack, follow_link, is_baseline_missing, lock_owner, now,
    pack_snapshot, read_owner_link, rebuild_baseline, reconcile_history,
    reconcile_history_full, reject_unsupported, snapshot_target,
    sync_server_history, sync_server_history_locked, workspace_of,
};
use crate::ErrorKind;
use crate::api::instance::InstanceWorkspace;
use crate::api::pack::install_from::CreatePackLocation;
use crate::api::ssh_console;
use crate::api::ssh_content::{
    ModpackInstallReport, ModpackInstallRequest, ReplaceContent, SshWorkspace,
    install_modpack_as, sync_platform,
};
use crate::api::ssh_content::{
    Prepared, ServerUpdateRun, linked_modpack, prepare, prepare_modrinth,
    read_pack, run_server_update,
};
use crate::install::InstallJobSnapshot;
use crate::install::InstanceCustomization;
use crate::modpack_history::apply::{
    BackupSource, InstanceSteps, instance_steps,
    restore_instance_customizations, server_steps,
};
use crate::modpack_history::engine::collect_mine_against;
use crate::modpack_history::merge::plan_merge;
use crate::modpack_history::model::{
    Mine, OwnerKind, OwnerRef, PackSourceKind, Record, Snapshot, UpdateMode,
};
use crate::modpack_history::plan::{
    Choices, MergePlan, PreviewWarning, UpdatePreview,
};
use crate::modpack_history::snapshot::{PackFileIdentity, read_pack_archive};
use crate::modpack_history::workspace::{EditableWorkspace, Workspace};
use crate::ssh::sftp::ProgressCallback;
use crate::state::ReleaseChannel;
use crate::state::State;
use crate::state::instances::adapters::sqlite::instance_rows;
use crate::state::modpack_history::{
    StoredHistory, active_history, get_history,
};
use crate::state::ssh_servers::SshServerModpack;
use crate::state::{CachedEntry, ssh_servers};
use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const STASH_LIFETIME: Duration = Duration::from_secs(15 * 60);

pub use crate::api::ssh_content::ModpackSourceRequest as UpdateSource;

#[derive(Debug, Clone, Serialize)]
pub struct AvailableUpdate {
    pub project_id: String,
    pub version_id: String,
    pub version_label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheck {
    pub source: PackSourceKind,
    pub installed_version: Option<String>,
    pub available: Option<AvailableUpdate>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum UpdateTrigger {
    #[default]
    Manual,
    Automatic,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerUpdateRequest {
    pub source: UpdateSource,
    #[serde(default)]
    pub choices: Choices,
    #[serde(default = "default_true")]
    pub install_server: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstanceUpdateRequest {
    pub source: UpdateSource,
    #[serde(default)]
    pub choices: Choices,
    #[serde(default)]
    pub trigger: UpdateTrigger,
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum InstanceUpdateOutcome {
    Started { job: Box<InstallJobSnapshot> },
    NeedsReview { conflicts: usize },
    NotAutomatic,
    Running,
}

pub(crate) struct NewPack {
    pub path: PathBuf,
    pub link: LinkedPack,
    pub identities: Vec<PackFileIdentity>,
}

pub(crate) struct Merge {
    pub history: StoredHistory,
    pub base: Snapshot,
    pub theirs: Snapshot,
    pub mine: Mine,
    pub records: Vec<Record>,
    pub baseline_rebuilt: bool,
}

impl Merge {
    pub(crate) fn journal_is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub(crate) fn plan(&self, choices: &Choices) -> MergePlan {
        plan_merge(&self.base, &self.theirs, &self.mine, choices)
    }

    pub(crate) fn preview(&self, choices: &Choices) -> UpdatePreview {
        let plan = self.plan(choices);
        let mut preview = UpdatePreview::from_plan(
            &plan,
            self.base.version.clone(),
            self.theirs.version.clone(),
        );
        let manual = self
            .theirs
            .content
            .values()
            .filter(|item| item.unavailable)
            .count();
        if manual > 0 {
            preview
                .warnings
                .push(PreviewWarning::ManualDownloads { count: manual });
        }
        if self.baseline_rebuilt {
            preview.warnings.push(PreviewWarning::BaselineRebuilt);
        }
        preview
    }
}

pub(crate) async fn gather_merge(
    owner: &OwnerRef,
    link: &OwnerLink,
    workspace: &dyn Workspace,
    rebuild: &dyn PackSource,
    new_pack: &NewPack,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<Merge> {
    reject_unsupported(owner, link, now, pool).await?;
    let OwnerLink::Pack(pack) = link else {
        return Err(ErrorKind::ModpackHistoryNotFound.into());
    };
    let active = follow_link(owner, link, now, pool).await?;
    let (history, baseline_rebuilt) = match active {
        Some(history)
            if history.version.is_some()
                && super::baseline_is_current(&history, pack) =>
        {
            (history, false)
        }
        _ => (
            rebuild_baseline(owner, pack, rebuild, now, pool).await?,
            true,
        ),
    };

    let archive =
        read_pack_archive(&new_pack.path, snapshot_target(owner)).await?;
    let (identity, theirs) =
        pack_snapshot(&new_pack.link, &archive, new_pack.identities.clone());
    if !history.identity.is_same_pack(&identity) {
        return Err(ErrorKind::ModpackHistoryUnsupported(
            "this is not a version of the modpack that is linked".to_owned(),
        )
        .into());
    }

    let Reconciled {
        records,
        baseline,
        mine,
    } = reconcile_history_full(&history, workspace, now, pool).await?;
    let mine =
        if crate::modpack_history::engine::scope_for_all(&[&baseline, &theirs])
            == crate::modpack_history::engine::scope_for(&baseline)
        {
            mine
        } else {
            collect_mine_against(workspace, &baseline, &[&theirs]).await?
        };
    Ok(Merge {
        history,
        base: baseline,
        theirs,
        mine,
        records,
        baseline_rebuilt,
    })
}

pub(crate) async fn refresh_records(
    history_id: &str,
    workspace: &dyn Workspace,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    if let Some(history) = get_history(history_id, pool).await? {
        reconcile_history(&history, workspace, now, pool).await?;
    }
    Ok(())
}

fn installed_label(pack: &LinkedPack) -> Option<String> {
    pack.version_label
        .clone()
        .or_else(|| pack.version_id.clone())
}

async fn latest_modpack_version(
    project_id: &str,
    installed_version_id: &str,
    channel: ReleaseChannel,
    state: &State,
) -> crate::Result<Option<AvailableUpdate>> {
    let (installed, versions) = tokio::try_join!(
        CachedEntry::get_version(
            installed_version_id,
            None,
            &state.pool,
            &state.api_semaphore,
        ),
        CachedEntry::get_project_versions(
            project_id,
            None,
            &state.pool,
            &state.api_semaphore,
        ),
    )?;
    let Some(installed) = installed else {
        return Ok(None);
    };
    let (_, _, newest) =
        crate::state::instances::commands::check_modpack_update(
            installed_version_id,
            &installed,
            versions,
            channel,
        );
    Ok(newest.map(|version| AvailableUpdate {
        project_id: project_id.to_owned(),
        version_id: version.id,
        version_label: version.version_number,
    }))
}

#[tracing::instrument]
pub async fn check_update(owner: OwnerRef) -> crate::Result<UpdateCheck> {
    let state = State::get().await?;
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    let OwnerLink::Pack(pack) = link else {
        return Err(ErrorKind::ModpackHistoryNotFound.into());
    };
    let mut check = UpdateCheck {
        source: pack.source,
        installed_version: installed_label(&pack),
        available: None,
    };
    let (Some(project_id), Some(version_id)) =
        (&pack.project_id, &pack.version_id)
    else {
        return Ok(check);
    };
    let channel = match owner.kind {
        OwnerKind::Instance => {
            instance_rows::get_instance_by_id(&owner.id, &state.pool)
                .await?
                .map_or(ReleaseChannel::Release, |instance| {
                    instance.update_channel
                })
        }
        OwnerKind::SshServer => ReleaseChannel::Release,
    };
    check.available = match pack.source {
        PackSourceKind::Modrinth => {
            latest_modpack_version(project_id, version_id, channel, &state)
                .await?
        }
        PackSourceKind::Curseforge => {
            latest_curseforge_file(project_id, version_id, channel).await?
        }
        PackSourceKind::File => None,
    };
    Ok(check)
}

async fn server_is_online(server_id: &str) -> bool {
    let Ok(capabilities) = ssh_console::capabilities(server_id).await else {
        return false;
    };
    ssh_console::status(server_id, Some(capabilities.server_port))
        .await
        .is_ok_and(|status| status.online)
}

struct OpenedUpdate {
    new_pack: NewPack,
    prepared: Prepared,
    server_link: Option<crate::state::ssh_servers::SshServerModpack>,
}

struct Stashed {
    owner: OwnerRef,
    source: UpdateSource,
    since: Instant,
    opened: OpenedUpdate,
}

/// The pack that was prepared last, kept for a short while so that the review
/// of an update and the update itself do not prepare the same pack twice.
static STASHED: LazyLock<Mutex<Option<Stashed>>> =
    LazyLock::new(|| Mutex::new(None));

fn stash_opened(owner: &OwnerRef, source: &UpdateSource, opened: OpenedUpdate) {
    *STASHED.lock() = Some(Stashed {
        owner: owner.clone(),
        source: source.clone(),
        since: Instant::now(),
        opened,
    });
}

fn take_stashed(
    owner: &OwnerRef,
    source: &UpdateSource,
) -> Option<OpenedUpdate> {
    let mut stashed = STASHED.lock();
    let kept = stashed.take_if(|kept| {
        kept.owner == *owner
            && kept.source == *source
            && kept.since.elapsed() < STASH_LIFETIME
    });
    kept.map(|kept| kept.opened)
}

async fn open_update_pack(
    owner: &OwnerRef,
    state: &Arc<State>,
    source: &UpdateSource,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<OpenedUpdate> {
    if let Some(opened) = take_stashed(owner, source) {
        return Ok(opened);
    }
    match owner.kind {
        OwnerKind::SshServer => {
            let prepared = prepare(state, source, progress, cancel).await?;
            let index = read_pack(&prepared.path).await?;
            let server_link =
                linked_modpack(prepared.link.clone(), &index, source);
            Ok(OpenedUpdate {
                new_pack: NewPack {
                    path: prepared.path.clone(),
                    link: LinkedPack::from(&server_link),
                    identities: prepared.identities.clone(),
                },
                prepared,
                server_link: Some(server_link),
            })
        }
        OwnerKind::Instance => {
            let prepared = match source {
                UpdateSource::Modrinth {
                    project_id,
                    version_id,
                } => {
                    prepare_modrinth(
                        state, project_id, version_id, progress, cancel,
                    )
                    .await?
                }
                UpdateSource::File { path } => Prepared {
                    path: path.clone(),
                    link: None,
                    curseforge: false,
                    manual: Vec::new(),
                    identities: Vec::new(),
                    _keep_alive: Vec::new(),
                },
                UpdateSource::Curseforge { .. } => {
                    prepare(state, source, progress, cancel).await?
                }
            };
            let index = read_pack(&prepared.path).await?;
            let link = linked_modpack(prepared.link.clone(), &index, source);
            Ok(OpenedUpdate {
                new_pack: NewPack {
                    path: prepared.path.clone(),
                    link: LinkedPack::from(&link),
                    identities: prepared.identities.clone(),
                },
                prepared,
                server_link: None,
            })
        }
    }
}

#[tracing::instrument(skip(progress, cancel))]
pub async fn preview_update(
    owner: OwnerRef,
    source: UpdateSource,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<Option<UpdatePreview>> {
    let state = State::get().await?;
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    if link == OwnerLink::NoPack {
        return Err(ErrorKind::ModpackHistoryNotFound.into());
    }
    let opened =
        open_update_pack(&owner, &state, &source, progress, cancel).await?;
    let workspace = workspace_of(&owner, &state).await?;
    let rebuild = NetworkPackSource {
        state: Arc::clone(&state),
    };
    let merge = {
        let _guard = lock_owner(&owner).await;
        gather_merge(
            &owner,
            &link,
            workspace.as_ref(),
            &rebuild,
            &opened.new_pack,
            now(),
            &state.pool,
        )
        .await?
    };
    if merge.journal_is_empty() {
        return Ok(None);
    }
    let mut preview = merge.preview(&Choices::new());
    if owner.kind == OwnerKind::SshServer && server_is_online(&owner.id).await {
        preview.warnings.push(PreviewWarning::ServerOnline);
    }
    stash_opened(&owner, &source, opened);
    Ok(Some(preview))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Go,
    NotAutomatic,
    NeedsReview { conflicts: usize },
}

pub(crate) fn gate(
    trigger: UpdateTrigger,
    mode: UpdateMode,
    plan: &MergePlan,
) -> Gate {
    match trigger {
        UpdateTrigger::Manual => Gate::Go,
        UpdateTrigger::Automatic if mode != UpdateMode::Automatic => {
            Gate::NotAutomatic
        }
        UpdateTrigger::Automatic if plan.has_conflicts() => Gate::NeedsReview {
            conflicts: plan.conflicts.len(),
        },
        UpdateTrigger::Automatic => Gate::Go,
    }
}

pub(crate) async fn record_server_update(
    owner: &OwnerRef,
    server_link: Option<&SshServerModpack>,
    new_pack: &NewPack,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    if let Some(server_link) = server_link {
        ssh_servers::set_modpack(&owner.id, Some(server_link), pool).await?;
    }
    let captured = capture_pack(
        owner,
        &new_pack.link,
        &new_pack.path,
        new_pack.identities.clone(),
        now,
        pool,
    )
    .await?;
    if let Some(history) = &captured {
        super::first_run::arm(history, pool).await;
    }
    Ok(())
}

fn modpack_install_request(
    source: UpdateSource,
    install_server: bool,
) -> ModpackInstallRequest {
    ModpackInstallRequest {
        source,
        replace: ReplaceContent::Modpack,
        install_server,
    }
}

#[tracing::instrument(skip(progress, cancel))]
pub async fn apply_server_update(
    server_id: &str,
    request: ServerUpdateRequest,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<ModpackInstallReport> {
    let state = State::get().await?;
    let owner = OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    };
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    if link == OwnerLink::NoPack {
        return Err(ErrorKind::ModpackHistoryNotFound.into());
    }
    let opened = open_update_pack(
        &owner,
        &state,
        &request.source,
        progress.clone(),
        cancel,
    )
    .await?;
    let workspace = SshWorkspace::open(server_id, &state).await?;
    let rebuild = NetworkPackSource {
        state: Arc::clone(&state),
    };
    let guard = lock_owner(&owner).await;
    let merge = gather_merge(
        &owner,
        &link,
        &workspace,
        &rebuild,
        &opened.new_pack,
        now(),
        &state.pool,
    )
    .await?;
    let plan = merge.plan(&request.choices);
    if merge.journal_is_empty() {
        drop(guard);
        let report = install_modpack_as(
            server_id,
            modpack_install_request(request.source, request.install_server),
            Capture::Continue,
            progress,
            cancel,
        )
        .await?;
        sync_server_history(server_id).await;
        return Ok(report);
    }

    let steps = server_steps(&plan, &merge.theirs, &merge.mine);
    let label = merge
        .theirs
        .version
        .label
        .clone()
        .unwrap_or_else(|| merge.theirs.version.version_key.clone());
    let updated = run_server_update(ServerUpdateRun {
        state: &state,
        server_id,
        prepared: &opened.prepared,
        steps: &steps,
        backup_name: format!("Before modpack update {label}"),
        install_server: request.install_server,
        progress,
        cancel,
    })
    .await?;

    record_server_update(
        &owner,
        opened.server_link.as_ref(),
        &opened.new_pack,
        now(),
        &state.pool,
    )
    .await?;
    if let Err(error) = sync_platform(&state, server_id).await {
        tracing::warn!("could not refresh the content of {server_id}: {error}");
    }
    match SshWorkspace::open(server_id, &state).await {
        Ok(after) => {
            if let Err(error) =
                refresh_records(&merge.history.id, &after, now(), &state.pool)
                    .await
            {
                tracing::warn!(
                    "could not record what the update did for {server_id}: {error}"
                );
            }
        }
        Err(error) => tracing::warn!(
            "could not read {server_id} after the update: {error}"
        ),
    }
    sync_server_history_locked(server_id, &state).await;
    Ok(updated)
}

fn location_of(
    source: &UpdateSource,
    title: String,
    persisted: Option<PathBuf>,
) -> crate::Result<CreatePackLocation> {
    match source {
        UpdateSource::Modrinth {
            project_id,
            version_id,
        } => Ok(CreatePackLocation::FromVersionId {
            project_id: project_id.clone(),
            version_id: version_id.clone(),
            title,
            icon_url: None,
        }),
        UpdateSource::File { path } => {
            Ok(CreatePackLocation::FromFile { path: path.clone() })
        }
        UpdateSource::Curseforge { .. } => persisted
            .map(|path| CreatePackLocation::FromFile { path })
            .ok_or_else(|| {
                ErrorKind::ModpackHistoryUnsupported(
                    "the CurseForge pack could not be prepared".to_owned(),
                )
                .into()
            }),
    }
}

async fn persist_pack(path: &Path) -> crate::Result<PathBuf> {
    let (_, target) = tempfile::Builder::new()
        .suffix(".mrpack")
        .tempfile()?
        .keep()
        .map_err(|error| crate::Error::from(error.error))?;
    tokio::fs::copy(path, &target).await?;
    Ok(target)
}

#[tracing::instrument]
pub async fn apply_instance_update(
    instance_id: &str,
    request: InstanceUpdateRequest,
) -> crate::Result<InstanceUpdateOutcome> {
    let state = State::get().await?;
    let owner = OwnerRef {
        kind: OwnerKind::Instance,
        id: instance_id.to_owned(),
    };
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    if link == OwnerLink::NoPack {
        return Err(ErrorKind::ModpackHistoryNotFound.into());
    }
    if request.trigger == UpdateTrigger::Automatic
        && crate::state::instance_has_running_process(instance_id, &state)
            .await?
    {
        return Ok(InstanceUpdateOutcome::Running);
    }
    let silent: ProgressCallback = Arc::new(|_| {});
    let opened = open_update_pack(
        &owner,
        &state,
        &request.source,
        silent,
        &CancellationToken::new(),
    )
    .await?;
    let workspace = InstanceWorkspace::open(instance_id, &state).await?;
    let rebuild = NetworkPackSource {
        state: Arc::clone(&state),
    };
    let merge = {
        let _guard = lock_owner(&owner).await;
        match gather_merge(
            &owner,
            &link,
            &workspace,
            &rebuild,
            &opened.new_pack,
            now(),
            &state.pool,
        )
        .await
        {
            Ok(merge) => Some(merge),
            Err(error) if is_baseline_missing(&error) => None,
            Err(error) => return Err(error),
        }
    };
    if let Some(merge) = &merge {
        let plan = merge.plan(&request.choices);
        match gate(request.trigger, merge.history.update_mode, &plan) {
            Gate::Go => {}
            Gate::NotAutomatic => {
                return Ok(InstanceUpdateOutcome::NotAutomatic);
            }
            Gate::NeedsReview { conflicts } => {
                return Ok(InstanceUpdateOutcome::NeedsReview { conflicts });
            }
        }
    }
    let title = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .map(|instance| instance.instance.name)
        .unwrap_or_default();
    let persisted = match request.source {
        UpdateSource::Curseforge { .. } => {
            Some(persist_pack(&opened.new_pack.path).await?)
        }
        _ => None,
    };
    let location = location_of(&request.source, title, persisted)?;
    if merge.as_ref().is_none_or(Merge::journal_is_empty) {
        let job = crate::install::install_pack_update_to_existing_instance(
            instance_id.to_owned(),
            location,
        )
        .await?;
        return Ok(InstanceUpdateOutcome::Started { job: Box::new(job) });
    }
    if !matches!(request.source, UpdateSource::Curseforge { .. }) {
        stash_opened(&owner, &request.source, opened);
    }
    let job = crate::install::install_customized_pack_to_existing_instance(
        instance_id.to_owned(),
        location,
        InstanceCustomization {
            choices: request.choices,
        },
    )
    .await?;
    Ok(InstanceUpdateOutcome::Started { job: Box::new(job) })
}

pub(crate) async fn default_customization(
    instance_id: &str,
) -> Option<InstanceCustomization> {
    let owner = OwnerRef {
        kind: OwnerKind::Instance,
        id: instance_id.to_owned(),
    };
    let state = State::get().await.ok()?;
    let link = read_owner_link(&owner, &state).await.ok()?;
    if !matches!(link, OwnerLink::Pack(_)) {
        return None;
    }
    let history = active_history(&owner, &state.pool).await.ok()??;
    history
        .version
        .is_some()
        .then(InstanceCustomization::default)
}

pub(crate) struct InstanceMerge {
    pub history_id: String,
    pub steps: InstanceSteps,
}

struct StagedFiles {
    root: Option<PathBuf>,
}

#[async_trait]
impl BackupSource for StagedFiles {
    async fn read(&self, path: &str) -> crate::Result<Option<Vec<u8>>> {
        let Some(root) = &self.root else {
            return Ok(None);
        };
        if !crate::ssh::content::pack::valid_entry_path(path) {
            return Ok(None);
        }
        let file = root.join(path);
        match tokio::fs::symlink_metadata(&file).await {
            Ok(metadata) if metadata.is_file() => {
                Ok(Some(tokio::fs::read(&file).await?))
            }
            Ok(_) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

pub(crate) async fn plan_instance_merge(
    instance_id: &str,
    location: &CreatePackLocation,
    choices: &Choices,
    state: &State,
) -> crate::Result<InstanceMerge> {
    let owner = OwnerRef {
        kind: OwnerKind::Instance,
        id: instance_id.to_owned(),
    };
    let link = read_owner_link(&owner, state).await?;
    let shared = State::get().await?;
    let source = match location {
        CreatePackLocation::FromVersionId {
            project_id,
            version_id,
            ..
        } => UpdateSource::Modrinth {
            project_id: project_id.clone(),
            version_id: version_id.clone(),
        },
        CreatePackLocation::FromFile { path } => {
            UpdateSource::File { path: path.clone() }
        }
        CreatePackLocation::FromCurseForge {
            project_id,
            version_id,
            ..
        } => UpdateSource::Curseforge {
            project_id: project_id.clone(),
            version_id: version_id.clone(),
        },
    };
    let silent: ProgressCallback = Arc::new(|_| {});
    let opened = open_update_pack(
        &owner,
        &shared,
        &source,
        silent,
        &CancellationToken::new(),
    )
    .await?;
    let workspace = InstanceWorkspace::open(instance_id, state).await?;
    let rebuild = NetworkPackSource { state: shared };
    let merge = {
        let _guard = lock_owner(&owner).await;
        gather_merge(
            &owner,
            &link,
            &workspace,
            &rebuild,
            &opened.new_pack,
            now(),
            &state.pool,
        )
        .await?
    };
    let plan = merge.plan(choices);
    let steps = instance_steps(&plan, &merge.base, &merge.theirs, &merge.mine);
    Ok(InstanceMerge {
        history_id: merge.history.id,
        steps,
    })
}

impl InstanceMerge {
    pub(crate) async fn restore(
        &self,
        instance_id: &str,
        staging_dir: Option<&Path>,
        state: &State,
    ) -> crate::Result<()> {
        let workspace = InstanceWorkspace::open(instance_id, state).await?;
        restore_with(&workspace, &self.steps, staging_dir).await
    }

    pub(crate) async fn finish(&self, instance_id: &str, state: &State) {
        let result: crate::Result<()> = async {
            let workspace = InstanceWorkspace::open(instance_id, state).await?;
            let _guard = lock_owner(&OwnerRef {
                kind: OwnerKind::Instance,
                id: instance_id.to_owned(),
            })
            .await;
            refresh_records(&self.history_id, &workspace, now(), &state.pool)
                .await
        }
        .await;
        if let Err(error) = result {
            tracing::warn!(
                "could not record what the update did for {instance_id}: {error}"
            );
        }
    }
}

pub(crate) async fn restore_with(
    workspace: &dyn EditableWorkspace,
    steps: &InstanceSteps,
    staging_dir: Option<&Path>,
) -> crate::Result<()> {
    let backup = StagedFiles {
        root: staging_dir.map(crate::install::recovery::staged_instance_root),
    };
    restore_instance_customizations(workspace, steps, &backup).await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CurseForgeChoice {
    pub id: u32,
    pub name: String,
    pub date: chrono::DateTime<chrono::Utc>,
    pub channel: ReleaseChannel,
}

pub(crate) fn newest_curseforge_file(
    files: &[CurseForgeChoice],
    installed_id: u32,
    preferred: ReleaseChannel,
) -> Option<&CurseForgeChoice> {
    let installed = files.iter().find(|file| file.id == installed_id)?;
    let effective = preferred.least_stable(installed.channel);
    for types in effective.version_type_fallbacks() {
        let in_types =
            |file: &&CurseForgeChoice| types.contains(&file.channel.key());
        if !files.iter().any(|file| in_types(&file)) {
            continue;
        }
        return files
            .iter()
            .filter(|file| {
                file.id != installed_id
                    && file.date > installed.date
                    && in_types(file)
            })
            .max_by_key(|file| file.date);
    }
    None
}

async fn latest_curseforge_file(
    project_id: &str,
    installed_file_id: &str,
    channel: ReleaseChannel,
) -> crate::Result<Option<AvailableUpdate>> {
    let client = crate::curseforge::client::shared()?;
    let mod_id = crate::curseforge::require_id(project_id)?;
    let installed_id = crate::curseforge::require_id(installed_file_id)?;
    let files: Vec<CurseForgeChoice> = client
        .get_files(mod_id, None)
        .await?
        .into_iter()
        .filter(|file| file.is_usable())
        .filter_map(|file| {
            Some(CurseForgeChoice {
                id: file.id,
                name: file.display_name.clone(),
                date: file.file_date?,
                channel: match file.release_type {
                    2 => ReleaseChannel::Beta,
                    3 => ReleaseChannel::Alpha,
                    _ => ReleaseChannel::Release,
                },
            })
        })
        .collect();
    Ok(
        newest_curseforge_file(&files, installed_id, channel).map(|file| {
            AvailableUpdate {
                project_id: project_id.to_owned(),
                version_id: crate::curseforge::prefixed_id(file.id),
                version_label: file.name.clone(),
            }
        }),
    )
}
