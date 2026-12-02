use super::{lock_owner, workspace_of};
use crate::modpack_history::engine::collect_mine;
use crate::modpack_history::first_run::{FirstRun, Settle, generated_files};
use crate::modpack_history::model::{OwnerKind, OwnerRef};
use crate::modpack_history::workspace::Workspace;
use crate::state::State;
use crate::state::modpack_history::{
    StoredHistory, active_history, get_first_run, load_baseline, set_first_run,
    upsert_baseline_files,
};
use sqlx::SqlitePool;
use std::time::Duration;

const SETTLE_CAP: Duration = Duration::from_secs(30);

fn server_owner(server_id: &str) -> OwnerRef {
    OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    }
}

fn instance_owner(instance_id: &str) -> OwnerRef {
    OwnerRef {
        kind: OwnerKind::Instance,
        id: instance_id.to_owned(),
    }
}

pub(crate) async fn arm(history: &StoredHistory, pool: &SqlitePool) {
    if let Err(error) =
        set_first_run(&history.id, Some(&FirstRun::Pending), pool).await
    {
        tracing::warn!(
            "could not wait for the first run of {}: {error}",
            history.owner.id
        );
    }
}

async fn waiting_history(
    owner: &OwnerRef,
    pool: &SqlitePool,
) -> crate::Result<Option<(StoredHistory, Option<FirstRun>)>> {
    let Some(history) = active_history(owner, pool).await? else {
        return Ok(None);
    };
    let state = get_first_run(&history.id, pool).await?;
    Ok(Some((history, state)))
}

/// Starts the waiting first run of `owner` at `at`. It only reads and writes
/// the database, so it never delays the launch.
pub(crate) async fn mark_launched(
    owner: &OwnerRef,
    at: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let Some((history, state)) = waiting_history(owner, pool).await? else {
        return Ok(());
    };
    if state != Some(FirstRun::Pending) {
        return Ok(());
    }
    let next = FirstRun::launched(state, at);
    set_first_run(&history.id, next.as_ref(), pool).await
}

pub(crate) async fn settle(
    owner: &OwnerRef,
    workspace: &dyn Workspace,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let Some((history, state)) = waiting_history(owner, pool).await? else {
        return Ok(());
    };
    let (next, settled) = FirstRun::exited(state);
    let Settle::Absorb(launch) = settled else {
        return Ok(());
    };
    if let Some(baseline) = load_baseline(&history, pool).await? {
        let after = collect_mine(workspace, &baseline).await?;
        let generated = generated_files(&baseline, &launch, &after);
        if !generated.is_empty() {
            upsert_baseline_files(&history.id, &generated, pool).await?;
        }
    }
    set_first_run(&history.id, next.as_ref(), pool).await
}

async fn is_running(owner: &OwnerRef, pool: &SqlitePool) -> bool {
    match waiting_history(owner, pool).await {
        Ok(Some((_, Some(FirstRun::Running(_))))) => true,
        Ok(_) => false,
        Err(error) => {
            tracing::warn!(
                "could not read the first run of {}: {error}",
                owner.id
            );
            false
        }
    }
}

/// Reads the files of `owner` after a first run. Nothing is opened unless a
/// run is going, so owners without one pay for a single query.
async fn settle_run(owner: &OwnerRef, state: &State) {
    if !is_running(owner, &state.pool).await {
        return;
    }
    let result = tokio::time::timeout(SETTLE_CAP, async {
        let _guard = lock_owner(owner).await;
        let workspace = workspace_of(owner, state).await?;
        settle(owner, workspace.as_ref(), &state.pool).await
    })
    .await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(
            "could not read the files of the first run of {}: {error}",
            owner.id
        ),
        Err(_) => tracing::warn!(
            "reading the files of the first run of {} took too long",
            owner.id
        ),
    }
}

pub(crate) async fn instance_launching(instance_id: &str, state: &State) {
    if let Err(error) = mark_launched(
        &instance_owner(instance_id),
        chrono::Utc::now().timestamp(),
        &state.pool,
    )
    .await
    {
        tracing::warn!(
            "could not start the first run of {instance_id}: {error}"
        );
    }
}

pub(crate) async fn instance_exited(instance_id: &str, state: &State) {
    settle_run(&instance_owner(instance_id), state).await;
}

pub(crate) async fn server_launching(server_id: &str, state: &State) {
    if let Err(error) = mark_launched(
        &server_owner(server_id),
        chrono::Utc::now().timestamp(),
        &state.pool,
    )
    .await
    {
        tracing::warn!("could not start the first run of {server_id}: {error}");
    }
}

pub(crate) async fn server_exited(server_id: &str, state: &State) {
    settle_run(&server_owner(server_id), state).await;
}

pub(crate) async fn settle_stale(owner: &OwnerRef, state: &State) {
    let running = match owner.kind {
        OwnerKind::Instance => {
            crate::state::instance_has_running_process(&owner.id, state)
                .await
                .ok()
        }
        OwnerKind::SshServer => {
            crate::api::ssh_process::inspect_running(state, &owner.id).await
        }
    };
    if running == Some(false) {
        settle_run(owner, state).await;
    }
}

async fn note_written(owner: &OwnerRef, paths: &[String], pool: &SqlitePool) {
    if paths.is_empty() {
        return;
    }
    let result: crate::Result<()> = async {
        let Some((history, current)) = waiting_history(owner, pool).await?
        else {
            return Ok(());
        };
        if !matches!(current, Some(FirstRun::Running(_))) {
            return Ok(());
        }
        let next = FirstRun::written(current, paths.iter().map(String::as_str));
        set_first_run(&history.id, next.as_ref(), pool).await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            "could not note what was written on {}: {error}",
            owner.id
        );
    }
}

pub(crate) async fn note_server_written_in(
    server_id: &str,
    paths: &[String],
    pool: &SqlitePool,
) {
    note_written(&server_owner(server_id), paths, pool).await;
}

pub(crate) async fn note_server_written(server_id: &str, paths: &[String]) {
    if let Ok(state) = State::get().await {
        note_server_written_in(server_id, paths, &state.pool).await;
    }
}

pub(crate) async fn note_instance_written(
    instance_id: &str,
    paths: &[String],
    pool: &SqlitePool,
) {
    note_written(&instance_owner(instance_id), paths, pool).await;
}
