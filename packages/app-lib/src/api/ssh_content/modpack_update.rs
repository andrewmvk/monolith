use super::change::{remove_entry_file, set_entry_state};
use super::modpack::{
    ModpackInstallReport, Prepared, apply_platform, read_pack,
    server_jar_replaced,
};
use super::refresh::{level_name, load_server, lock};
use super::share::{ModrinthDownloads, present_hashes, store_imported};
use super::{ProgressCallback, TransferProgress};
use crate::ErrorKind;
use crate::api::pack::install_from::CreatePackFile;
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::ssh_backups::{self, BackupTarget};
use crate::api::ssh_files::with_client;
use crate::modpack_history::apply::{FlagChange, ServerSteps};
use crate::ssh::content::manifest::{self, RemoteManifest};
use crate::ssh::content::model::{EntryState, file_name};
use crate::ssh::content::ops;
use crate::ssh::content::pack::{
    PackPath, classify, pack_path, plan_import, plan_import_excluding,
};
use crate::ssh::content::pack_io::{
    ImportContext, ImportOutcome, PackDownloads, apply_import, import_bytes,
    read_index,
};
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::publish::{ManifestServer, publish};
use crate::ssh::content::reconcile::{Entry, merge_scan};
use crate::ssh::content::scan::scan;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::{SftpClient, local_error};
use crate::state::State;
use crate::state::ssh_content::{self, ContentRow};
use crate::state::ssh_servers;
use crate::util::fetch::IoSemaphore;
use async_trait::async_trait;
use sqlx::SqlitePool;
use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) struct ServerEnv<'a> {
    pub server_id: &'a str,
    pub pool: &'a SqlitePool,
    pub client: &'a SftpClient,
    pub downloads: &'a dyn PackDownloads,
    pub io: &'a IoSemaphore,
    pub level_name: &'a str,
    pub progress: ProgressCallback,
    pub cancel: &'a CancellationToken,
}

/// How the content that came with the pack is marked once the steps ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModpackMarks {
    /// Exactly the pack content of the steps is marked, as when the server is
    /// updated to another version of the pack.
    Only,
    /// The pack content of the steps is marked on top of what already is.
    Also,
}

/// What applying the steps did, with the content as it is on the server now.
/// `touched` are the paths of the entries that changed, which the manifest
/// has to be told about.
#[derive(Debug, Default)]
pub(crate) struct AppliedServer {
    pub content: usize,
    pub files: usize,
    pub entries: Vec<Entry>,
    pub touched: BTreeSet<String>,
}

fn pack_path_of(entry: &Entry) -> String {
    pack_path(entry.file.kind, file_name(&entry.file.path))
}

fn find_entry<'a>(entries: &'a [Entry], path: &str) -> Option<&'a Entry> {
    entries.iter().find(|entry| pack_path_of(entry) == path)
}

async fn current_entries(env: &ServerEnv<'_>) -> crate::Result<Vec<Entry>> {
    let files = scan(env.client, env.level_name).await?;
    let manifest = match manifest::read(env.client).await? {
        RemoteManifest::Present(manifest) => Some(manifest),
        _ => None,
    };
    let rows = ssh_content::list(env.server_id, env.pool).await?;
    let merged = merge_scan(files, rows, manifest.as_ref());
    for row in &merged.changed {
        ssh_content::upsert(env.server_id, row, env.pool).await?;
    }
    for path in &merged.removed {
        ssh_content::delete(env.server_id, path, env.pool).await?;
    }
    Ok(merged.entries)
}

async fn import_selected(
    env: &ServerEnv<'_>,
    pack: &Path,
    steps: &ServerSteps,
    entries: &[Entry],
    outcome: &mut ImportOutcome,
) -> crate::Result<()> {
    if steps.import_content.is_empty() && steps.import_files.is_empty() {
        return Ok(());
    }
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(pack.to_path_buf())).await?;
    let index = read_index(&mut reader).await?;
    let everything = plan_import(&index, reader.entries(), true);
    let excluded: BTreeSet<String> = everything
        .content
        .iter()
        .map(|item| pack_path(item.kind, &item.file_name))
        .filter(|path| !steps.import_content.contains(path))
        .chain(
            everything
                .files
                .iter()
                .map(|file| file.path.clone())
                .filter(|path| !steps.import_files.contains(path)),
        )
        .collect();
    let plan = plan_import_excluding(&index, reader.entries(), true, &excluded);
    if plan.content.is_empty() && plan.files.is_empty() {
        return Ok(());
    }
    let present = present_hashes(entries);
    let work_dir = tempfile::tempdir().map_err(local_error)?;
    let report = TransferReporter::new(
        env.progress.clone(),
        import_bytes(&plan, &present, env.level_name).max(1),
        (plan.content.len() + plan.files.len()) as u64,
    );
    let context = ImportContext {
        client: env.client,
        downloads: env.downloads,
        level_name: env.level_name,
        present: &present,
        work_dir: work_dir.path(),
        io: env.io,
        progress: report,
        cancel: env.cancel,
    };
    apply_import(&context, &index, &mut reader, &plan, outcome).await
}

async fn set_flags(
    env: &ServerEnv<'_>,
    entries: &mut [Entry],
    flag: &FlagChange,
) -> crate::Result<Option<String>> {
    let Some(entry) = entries
        .iter_mut()
        .find(|entry| pack_path_of(entry) == flag.path)
    else {
        return Ok(None);
    };
    let state = EntryState {
        side: flag.side,
        enabled: flag.enabled,
    };
    set_entry_state(env.client, entry, state, true).await?;
    Ok(Some(entry.file.path.clone()))
}

fn mark_from_modpack(
    entries: &mut [Entry],
    pack_content: &HashSet<String>,
    marks: ModpackMarks,
) -> Vec<String> {
    let mut touched = Vec::new();
    for entry in entries {
        let wanted = pack_content.contains(&entry.file.path)
            || (marks == ModpackMarks::Also && entry.row.from_modpack);
        if entry.row.from_modpack != wanted {
            entry.row.from_modpack = wanted;
            touched.push(entry.file.path.clone());
        }
    }
    touched
}

pub(crate) async fn apply_server_steps(
    env: &ServerEnv<'_>,
    pack: &Path,
    steps: &ServerSteps,
    marks: ModpackMarks,
) -> crate::Result<AppliedServer> {
    let mut entries = current_entries(env).await?;
    let mut touched = BTreeSet::new();
    for path in &steps.remove_content {
        let Some(entry) = find_entry(&entries, path) else {
            continue;
        };
        let active_path = entry.file.path.clone();
        touched.extend(
            remove_entry_file(
                env.client,
                env.pool,
                env.server_id,
                &mut entries,
                &active_path,
            )
            .await?,
        );
    }

    let mut outcome = ImportOutcome::default();
    import_selected(env, pack, steps, &entries, &mut outcome).await?;
    let content = outcome.content.len();
    let files = outcome.files;
    touched.extend(outcome.content.iter().map(|item| item.path.clone()));
    store_imported(env.server_id, env.pool, outcome.content, &mut entries)
        .await?;

    for flag in &steps.flags {
        touched.extend(set_flags(env, &mut entries, flag).await?);
    }
    for (path, text) in &steps.write_files {
        ops::ensure_parents(env.client, path).await?;
        env.client.write_file(path, text.as_bytes()).await?;
    }
    for path in &steps.remove_files {
        if env.client.file_status(path).await?.is_some() {
            ops::delete_file(env.client, path).await?;
        }
    }

    let written: Vec<String> = steps
        .import_files
        .iter()
        .chain(steps.write_files.keys())
        .chain(&steps.remove_files)
        .cloned()
        .collect();
    crate::api::pack_history::note_server_written_in(
        env.server_id,
        &written,
        env.pool,
    )
    .await;

    let pack_content: HashSet<String> = steps
        .pack_content
        .iter()
        .filter_map(|path| find_entry(&entries, path))
        .map(|entry| entry.file.path.clone())
        .collect();
    touched.extend(mark_from_modpack(&mut entries, &pack_content, marks));
    Ok(AppliedServer {
        content,
        files,
        entries,
        touched,
    })
}

pub(crate) fn touched_server_paths(
    steps: &ServerSteps,
    level_name: &str,
) -> BTreeSet<String> {
    let mut touched = BTreeSet::new();
    let content_paths = steps
        .remove_content
        .iter()
        .chain(&steps.import_content)
        .chain(steps.flags.iter().map(|flag| &flag.path));
    for path in content_paths {
        if let PackPath::Content {
            kind, file_name, ..
        } = classify(path)
        {
            let active = format!("{}/{file_name}", kind.folder(level_name));
            touched.insert(format!("{active}.disabled"));
            touched.insert(active);
        }
    }
    touched.extend(steps.import_files.iter().cloned());
    touched.extend(steps.write_files.keys().cloned());
    touched.extend(steps.remove_files.iter().cloned());
    touched
}

pub(crate) struct SafetyBackup {
    pub id: String,
    pub name: String,
    pub saved_rows: Vec<ContentRow>,
}

pub(crate) struct SafetyPlan<'a> {
    pub server_id: &'a str,
    pub pool: &'a SqlitePool,
    pub folder: &'a Path,
    pub name: String,
    pub touched: &'a BTreeSet<String>,
    pub progress: ProgressCallback,
    pub cancel: &'a CancellationToken,
}

pub(crate) async fn create_safety_backup(
    client: &Arc<SftpClient>,
    plan: &SafetyPlan<'_>,
) -> crate::Result<Option<SafetyBackup>> {
    let mut any_exists = false;
    for path in plan.touched {
        if client.file_status(path).await?.is_some() {
            any_exists = true;
            break;
        }
    }
    if !any_exists {
        return Ok(None);
    }
    let rows = ssh_content::list(plan.server_id, plan.pool).await?;
    let saved_rows = rows
        .into_iter()
        .filter(|row| {
            plan.touched.contains(&row.path)
                || plan.touched.contains(&format!("{}.disabled", row.path))
        })
        .collect();
    let created = ssh_backups::create_on(
        client,
        BackupTarget {
            pool: plan.pool,
            folder: plan.folder,
            server_id: plan.server_id,
        },
        plan.name.clone(),
        plan.progress.clone(),
        plan.cancel,
    )
    .await?;
    if !created.skipped.is_empty() {
        ssh_backups::discard(
            BackupTarget {
                pool: plan.pool,
                folder: plan.folder,
                server_id: plan.server_id,
            },
            &created.backup.id,
        )
        .await;
        return Err(ErrorKind::InputError(
            "some files could not be read for the safety backup, so the modpack was not updated"
                .to_owned(),
        )
        .into());
    }
    Ok(Some(SafetyBackup {
        id: created.backup.id,
        name: created.backup.name,
        saved_rows,
    }))
}

pub(crate) async fn restore_safety_backup(
    client: &Arc<SftpClient>,
    plan: &SafetyPlan<'_>,
    backup: &SafetyBackup,
) -> bool {
    let silent: ProgressCallback = Arc::new(|_: &TransferProgress| {});
    let restored = ssh_backups::restore_on(
        client,
        BackupTarget {
            pool: plan.pool,
            folder: plan.folder,
            server_id: plan.server_id,
        },
        &backup.id,
        true,
        silent,
        &CancellationToken::new(),
    )
    .await;
    if let Err(error) = restored {
        tracing::warn!(
            "could not restore the safety backup of {}: {error}",
            plan.server_id
        );
        return false;
    }
    for row in &backup.saved_rows {
        if let Err(error) =
            ssh_content::upsert(plan.server_id, row, plan.pool).await
        {
            tracing::warn!("could not bring a content row back: {error}");
        }
    }
    true
}

#[async_trait]
pub(crate) trait SafetyNet: Send + Sync {
    async fn create(&self) -> crate::Result<Option<SafetyBackup>>;

    async fn restore(&self, backup: &SafetyBackup) -> bool;
}

pub(crate) async fn change_with_safety<T>(
    net: &dyn SafetyNet,
    change: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let backup = net.create().await?;
    match change.await {
        Ok(value) => Ok(value),
        Err(error) => {
            let restored = match &backup {
                Some(backup) => net.restore(backup).await,
                None => false,
            };
            Err(ErrorKind::ModpackHistoryApplyFailed {
                reason: error.to_string(),
                backup: backup.map(|backup| backup.name),
                restored,
            }
            .into())
        }
    }
}

pub(crate) struct ServerUpdateRun<'a> {
    pub state: &'a Arc<State>,
    pub server_id: &'a str,
    pub prepared: &'a Prepared,
    pub steps: &'a ServerSteps,
    pub backup_name: String,
    pub install_server: bool,
    pub progress: ProgressCallback,
    pub cancel: &'a CancellationToken,
}

/// What the server's record said it runs before an update.
struct RecordedPlatform {
    loader: Option<String>,
    game_version: Option<String>,
    loader_version: Option<String>,
}

/// What a change to a server's content is guarded by: a backup of `touched`
/// that is restored when the change fails.
pub(crate) struct SafeChange<'a> {
    pub state: &'a Arc<State>,
    pub server_id: &'a str,
    pub backup_name: String,
    pub progress: ProgressCallback,
    pub cancel: &'a CancellationToken,
    pub touched: BTreeSet<String>,
}

struct GlobalSafetyNet<'a> {
    change: &'a SafeChange<'a>,
    platform: RecordedPlatform,
    made: parking_lot::Mutex<Option<String>>,
}

impl GlobalSafetyNet<'_> {
    fn plan<'p>(&'p self, folder: &'p Path) -> SafetyPlan<'p> {
        SafetyPlan {
            server_id: self.change.server_id,
            pool: &self.change.state.pool,
            folder,
            name: self.change.backup_name.clone(),
            touched: &self.change.touched,
            progress: self.change.progress.clone(),
            cancel: self.change.cancel,
        }
    }
}

#[async_trait]
impl SafetyNet for GlobalSafetyNet<'_> {
    async fn create(&self) -> crate::Result<Option<SafetyBackup>> {
        let folder = ssh_backups::server_folder(
            self.change.state,
            self.change.server_id,
        );
        let plan = self.plan(&folder);
        let backup =
            with_client(self.change.server_id, Retry::Never, |client| {
                let plan = &plan;
                async move { create_safety_backup(&client, plan).await }
            })
            .await?;
        *self.made.lock() = backup.as_ref().map(|backup| backup.name.clone());
        Ok(backup)
    }

    async fn restore(&self, backup: &SafetyBackup) -> bool {
        let folder = ssh_backups::server_folder(
            self.change.state,
            self.change.server_id,
        );
        let plan = self.plan(&folder);
        let restored =
            with_client(self.change.server_id, Retry::Never, |client| {
                let plan = &plan;
                async move {
                    Ok(restore_safety_backup(&client, plan, backup).await)
                }
            })
            .await
            .unwrap_or(false);
        if restored {
            let before = &self.platform;
            if let Err(error) = ssh_servers::set_installation(
                self.change.server_id,
                before.loader.as_deref(),
                before.game_version.as_deref(),
                before.loader_version.as_deref(),
                &self.change.state.pool,
            )
            .await
            {
                tracing::warn!(
                    "could not bring back the loader of {}: {error}",
                    self.change.server_id
                );
            }
        }
        restored
    }
}

/// Runs `work` after a backup of what it touches. When it fails, the backup
/// is restored together with the loader the server's record named before.
/// Returns what `work` returned and the name of the backup that was made,
/// which is none when nothing it touches existed.
pub(crate) async fn with_safety_backup<T>(
    change: SafeChange<'_>,
    work: impl Future<Output = crate::Result<T>>,
) -> crate::Result<(T, Option<String>)> {
    let server = load_server(change.state, change.server_id).await?;
    let net = GlobalSafetyNet {
        platform: RecordedPlatform {
            loader: server.loader,
            game_version: server.game_version,
            loader_version: server.loader_version,
        },
        change: &change,
        made: parking_lot::Mutex::new(None),
    };
    let value = change_with_safety(&net, work).await?;
    Ok((value, net.made.lock().take()))
}

/// The paths that putting `pack` on a server writes, and `replaced`, the
/// paths of content that is removed afterwards.
pub(crate) async fn touched_by_pack(
    pack: &Path,
    level_name: &str,
    replaced: &[String],
) -> crate::Result<BTreeSet<String>> {
    let mut reader =
        MrpackZipReader::new(&CreatePackFile::Path(pack.to_path_buf())).await?;
    let index = read_index(&mut reader).await?;
    let plan = plan_import(&index, reader.entries(), true);
    let mut touched = BTreeSet::new();
    for item in &plan.content {
        let active =
            format!("{}/{}", item.kind.folder(level_name), item.file_name);
        touched.insert(format!("{active}.disabled"));
        touched.insert(active);
    }
    touched.extend(plan.files.into_iter().map(|file| file.path));
    for path in replaced {
        touched.insert(format!("{path}.disabled"));
        touched.insert(path.clone());
    }
    Ok(touched)
}

async fn change_server(
    run: &ServerUpdateRun<'_>,
) -> crate::Result<ModpackInstallReport> {
    let state = run.state;
    let id = run.server_id;
    let index = read_pack(&run.prepared.path).await?;
    let platform = apply_platform(
        state,
        id,
        &index,
        run.install_server,
        run.progress.clone(),
        run.cancel,
    )
    .await?;
    let applied = apply_steps_to_server(
        state,
        id,
        &run.prepared.path,
        run.steps,
        run.prepared.curseforge,
        ModpackMarks::Only,
        run.progress.clone(),
        run.cancel,
    )
    .await?;
    Ok(ModpackInstallReport {
        name: index.name,
        game_version: platform.game_version,
        loader: platform.loader,
        loader_version: platform.loader_version,
        content: applied.content,
        files: applied.files,
        server_jar: platform.server_jar,
        installer_jar: platform.installer_jar,
        start_script: platform.start_script,
        backup: None,
        loader_unsupported: platform.loader_unsupported,
        manual_downloads: run.prepared.manual.clone(),
    })
}

pub(crate) async fn run_server_update(
    run: ServerUpdateRun<'_>,
) -> crate::Result<ModpackInstallReport> {
    let level_name = level_name(run.server_id).await?;
    let server = load_server(run.state, run.server_id).await?;
    let index = read_pack(&run.prepared.path).await?;
    let mut touched = touched_server_paths(run.steps, &level_name);
    touched.extend(
        server_jar_replaced(&server, &index, run.install_server)
            .map(str::to_owned),
    );
    let change = SafeChange {
        state: run.state,
        server_id: run.server_id,
        backup_name: run.backup_name.clone(),
        progress: run.progress.clone(),
        cancel: run.cancel,
        touched,
    };
    let (mut report, backup) =
        with_safety_backup(change, change_server(&run)).await?;
    report.backup = backup;
    Ok(report)
}

pub(crate) async fn apply_steps_to_server(
    state: &Arc<State>,
    id: &str,
    pack: &Path,
    steps: &ServerSteps,
    curseforge: bool,
    marks: ModpackMarks,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<AppliedServer> {
    let _content_lock = lock(id).await;
    let server = load_server(state, id).await?;
    let header = ManifestServer {
        loader: server.loader.as_deref(),
        loader_version: server.loader_version.as_deref(),
        game_version: server.game_version.as_deref(),
        modpack: server.modpack.as_ref(),
    };
    let level = level_name(id).await?;
    let downloads = ModrinthDownloads {
        state,
        meta: super::install::download_meta(&server),
        curseforge,
    };
    with_client(id, Retry::Never, |client| {
        let (downloads, level) = (&downloads, level.as_str());
        let progress = progress.clone();
        async move {
            let env = ServerEnv {
                server_id: id,
                pool: &state.pool,
                client: &client,
                downloads,
                io: &state.io_semaphore,
                level_name: level,
                progress,
                cancel,
            };
            let applied = apply_server_steps(&env, pack, steps, marks).await?;
            let touched: Vec<String> =
                applied.touched.iter().cloned().collect();
            publish(&client, header, &applied.entries, &touched).await?;
            Ok(applied)
        }
    })
    .await
}
