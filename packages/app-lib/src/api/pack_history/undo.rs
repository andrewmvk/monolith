use super::{
    LinkedPack, NetworkPackSource, OwnerHistory, OwnerLink, PackSource,
    Reconciled, follow_link, load_owner_history, lock_owner, now,
    read_owner_link, reconcile_history, reconcile_history_full,
    reject_unsupported, sync_server_history_locked,
};
use crate::ErrorKind;
use crate::api::instance::InstanceWorkspace;
use crate::api::ssh_content::{
    ModpackMarks, SshWorkspace, apply_steps_to_server, sync_platform,
};
use crate::event::InstancePayloadType;
use crate::event::emit::emit_instance;
use crate::modpack_history::apply::{
    BackupSource, restore_instance_customizations,
};
use crate::modpack_history::model::{
    Mine, OwnerKind, OwnerRef, PackSourceKind, Record, Snapshot,
};
use crate::modpack_history::undo::{
    UndoAction, UndoFailure, UndoSteps, plan_undo,
};
use crate::modpack_history::workspace::Workspace;
use crate::ssh::sftp::ProgressCallback;
use crate::state::State;
use crate::state::modpack_history::StoredHistory;
use async_trait::async_trait;
use serde::Serialize;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const MAX_PACK_FILE_BYTES: u64 = 64 * 1024 * 1024;
const OVERRIDE_ROOTS: [&str; 2] = ["client-overrides", "overrides"];

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum UndoEffect {
    Done {
        action: UndoAction,
        label: String,
        path: String,
    },
    Failed {
        reason: UndoFailure,
        label: String,
        path: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct UndoResult {
    pub effect: UndoEffect,
    pub history: OwnerHistory,
}

struct UndoContext {
    baseline: Snapshot,
    mine: Mine,
    record: Record,
}

fn failed(reason: UndoFailure, record: Option<&Record>) -> UndoEffect {
    UndoEffect::Failed {
        reason,
        label: record
            .map(|record| record.label.clone())
            .unwrap_or_default(),
        path: record.map(|record| record.path.clone()).unwrap_or_default(),
    }
}

fn done(action: UndoAction, record: &Record) -> UndoEffect {
    UndoEffect::Done {
        action,
        label: record.label.clone(),
        path: record.path.clone(),
    }
}

async fn undo_context(
    history: &StoredHistory,
    workspace: &dyn Workspace,
    record_id: &str,
    now: i64,
    pool: &sqlx::SqlitePool,
) -> crate::Result<Result<UndoContext, UndoFailure>> {
    if history.version.is_none() {
        return Ok(Err(UndoFailure::BaselineMissing));
    }
    let Reconciled {
        records,
        baseline,
        mine,
    } = reconcile_history_full(history, workspace, now, pool).await?;
    let found = records.into_iter().find(|record| record.id == record_id);
    Ok(match found {
        Some(record) => Ok(UndoContext {
            baseline,
            mine,
            record,
        }),
        None => Err(UndoFailure::RecordNotFound),
    })
}

pub(crate) struct PackFiles {
    pub(crate) path: PathBuf,
}

#[async_trait]
impl BackupSource for PackFiles {
    async fn read(&self, path: &str) -> crate::Result<Option<Vec<u8>>> {
        if !crate::ssh::content::pack::valid_entry_path(path) {
            return Ok(None);
        }
        let pack = self.path.clone();
        let wanted = OVERRIDE_ROOTS.map(|root| format!("{root}/{path}"));
        tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(pack)?;
            let mut archive = zip::ZipArchive::new(file)?;
            for name in wanted {
                let Ok(entry) = archive.by_name(&name) else {
                    continue;
                };
                let mut bytes = Vec::new();
                entry
                    .take(MAX_PACK_FILE_BYTES + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_PACK_FILE_BYTES {
                    return Ok(None);
                }
                return Ok(Some(bytes));
            }
            Ok(None)
        })
        .await?
    }
}

async fn open_pack(
    pack: &LinkedPack,
    state: &Arc<State>,
) -> crate::Result<Option<crate::api::pack_history::OpenedPack>> {
    NetworkPackSource {
        state: Arc::clone(state),
    }
    .open(pack)
    .await
}

async fn undo_server(
    state: &Arc<State>,
    owner: &OwnerRef,
    history: &StoredHistory,
    pack: &LinkedPack,
    record_id: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<UndoEffect> {
    let workspace = SshWorkspace::open(&owner.id, state).await?;
    let context =
        match undo_context(history, &workspace, record_id, now(), &state.pool)
            .await?
        {
            Ok(context) => context,
            Err(reason) => return Ok(failed(reason, None)),
        };
    let record = &context.record;
    let steps = match plan_undo(record, &context.baseline, &context.mine) {
        Ok(steps) => steps,
        Err(reason) => return Ok(failed(reason, Some(record))),
    };
    let opened = if steps.server_needs_pack() {
        match open_pack(pack, state).await? {
            Some(opened) => Some(opened),
            None => {
                return Ok(failed(UndoFailure::PackUnavailable, Some(record)));
            }
        }
    } else {
        None
    };
    let pack_path = opened
        .as_ref()
        .map_or_else(PathBuf::new, |opened| opened.path.clone());
    apply_steps_to_server(
        state,
        &owner.id,
        &pack_path,
        &steps.server_steps(),
        pack.source == PackSourceKind::Curseforge,
        ModpackMarks::Also,
        progress,
        cancel,
    )
    .await?;
    if let Err(error) = sync_platform(state, &owner.id).await {
        tracing::warn!(
            "could not refresh the content of {}: {error}",
            owner.id
        );
    }
    Ok(done(steps.action, record))
}

async fn undo_instance(
    state: &Arc<State>,
    owner: &OwnerRef,
    history: &StoredHistory,
    pack: &LinkedPack,
    record_id: &str,
) -> crate::Result<UndoEffect> {
    if crate::state::instance_has_running_process(&owner.id, state).await? {
        return Err(ErrorKind::ModpackHistoryInstanceRunning.into());
    }
    let workspace = InstanceWorkspace::open(&owner.id, state).await?;
    let context =
        match undo_context(history, &workspace, record_id, now(), &state.pool)
            .await?
        {
            Ok(context) => context,
            Err(reason) => return Ok(failed(reason, None)),
        };
    let record = &context.record;
    let steps: UndoSteps =
        match plan_undo(record, &context.baseline, &context.mine) {
            Ok(steps) => steps,
            Err(reason) => return Ok(failed(reason, Some(record))),
        };
    let instance_steps = match steps.instance_steps() {
        Ok(instance_steps) => instance_steps,
        Err(reason) => return Ok(failed(reason, Some(record))),
    };
    let opened = if steps.instance_needs_pack() {
        match open_pack(pack, state).await? {
            Some(opened) => Some(opened),
            None => {
                return Ok(failed(UndoFailure::PackUnavailable, Some(record)));
            }
        }
    } else {
        None
    };
    let source = PackFiles {
        path: opened
            .as_ref()
            .map_or_else(PathBuf::new, |opened| opened.path.clone()),
    };
    let missing =
        restore_instance_customizations(&workspace, &instance_steps, &source)
            .await?;
    if !missing.is_empty() {
        return Ok(failed(UndoFailure::FileNotInPack, Some(record)));
    }
    emit_instance(&owner.id, InstancePayloadType::Edited).await?;
    Ok(done(steps.action, record))
}

#[tracing::instrument(skip(progress, cancel))]
pub async fn undo(
    owner: OwnerRef,
    record_id: String,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<UndoResult> {
    let state = State::get().await?;
    let link = read_owner_link(&owner, &state).await?;
    reject_unsupported(&owner, &link, now(), &state.pool).await?;
    let OwnerLink::Pack(pack) = &link else {
        return Err(ErrorKind::ModpackHistoryNotFound.into());
    };
    let _guard = lock_owner(&owner).await;
    let history = follow_link(&owner, &link, now(), &state.pool)
        .await?
        .ok_or(ErrorKind::ModpackHistoryNotFound)?;
    let effect = match owner.kind {
        OwnerKind::SshServer => {
            undo_server(
                &state, &owner, &history, pack, &record_id, progress, cancel,
            )
            .await?
        }
        OwnerKind::Instance => {
            undo_instance(&state, &owner, &history, pack, &record_id).await?
        }
    };
    if matches!(effect, UndoEffect::Done { .. }) {
        let after = super::workspace_of(&owner, &state).await?;
        reconcile_history(&history, after.as_ref(), now(), &state.pool).await?;
    }
    if owner.kind == OwnerKind::SshServer {
        sync_server_history_locked(&owner.id, &state).await;
    }
    Ok(UndoResult {
        effect,
        history: load_owner_history(&owner, &state.pool).await?,
    })
}
