use super::{lock_owner, workspace_of};
use crate::modpack_history::engine::collect_mine;
use crate::modpack_history::first_run::{
    FirstRun, LaunchSnapshot, Settle, generated_files,
};
use crate::modpack_history::model::{OwnerKind, OwnerRef};
use crate::modpack_history::workspace::Workspace;
use crate::state::State;
use crate::state::modpack_history::{
    StoredHistory, active_history, get_first_run, load_baseline, set_first_run,
    upsert_baseline_files,
};
use sqlx::SqlitePool;
use std::time::Duration;

const INSTANCE_LAUNCH_CAP: Duration = Duration::from_secs(3);
const LONG_CAP: Duration = Duration::from_secs(30);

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

pub(crate) async fn take_launch_snapshot(
    owner: &OwnerRef,
    workspace: &dyn Workspace,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let Some((history, state)) = waiting_history(owner, pool).await? else {
        return Ok(());
    };
    if state != Some(FirstRun::Pending) {
        return Ok(());
    }
    let Some(baseline) = load_baseline(&history, pool).await? else {
        return Ok(());
    };
    let mine = collect_mine(workspace, &baseline).await?;
    let next = FirstRun::launched(state, LaunchSnapshot::of(&mine));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FirstRunStep {
    Launch,
    Exit,
}

impl FirstRunStep {
    fn description(self) -> &'static str {
        match self {
            Self::Launch => "take the snapshot of the first run",
            Self::Exit => "read the files of the first run",
        }
    }
}

pub(crate) async fn run_bounded(
    owner: &OwnerRef,
    step: FirstRunStep,
    cap: Duration,
    state: &State,
) {
    let what = step.description();
    let result = tokio::time::timeout(cap, async {
        let _guard = lock_owner(owner).await;
        let workspace = workspace_of(owner, state).await?;
        match step {
            FirstRunStep::Launch => {
                take_launch_snapshot(owner, workspace.as_ref(), &state.pool)
                    .await
            }
            FirstRunStep::Exit => {
                settle(owner, workspace.as_ref(), &state.pool).await
            }
        }
    })
    .await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(
            "could not {what} for the change history of {}: {error}",
            owner.id
        ),
        Err(_) => tracing::warn!(
            "{what} for the change history of {} took too long",
            owner.id
        ),
    }
}

pub(crate) async fn instance_launching(instance_id: &str, state: &State) {
    let owner = instance_owner(instance_id);
    if matches!(
        crate::api::server_invite::is_invite_instance(instance_id, state).await,
        Ok(true)
    ) {
        return;
    }
    run_bounded(&owner, FirstRunStep::Launch, INSTANCE_LAUNCH_CAP, state).await;
}

pub(crate) async fn instance_exited(instance_id: &str, state: &State) {
    run_bounded(
        &instance_owner(instance_id),
        FirstRunStep::Exit,
        LONG_CAP,
        state,
    )
    .await;
}

pub(crate) async fn settle_stale(owner: &OwnerRef, state: &State) {
    let running = match owner.kind {
        OwnerKind::Instance => {
            crate::state::instance_has_running_process(&owner.id, state)
                .await
                .ok()
        }
        OwnerKind::SshServer => None,
    };
    if running != Some(false) {
        return;
    }
    let waiting = match waiting_history(owner, &state.pool).await {
        Ok(Some((_, Some(FirstRun::Running(_))))) => true,
        Ok(_) => false,
        Err(error) => {
            tracing::warn!(
                "could not read the first run of {}: {error}",
                owner.id
            );
            false
        }
    };
    if waiting {
        run_bounded(owner, FirstRunStep::Exit, LONG_CAP, state).await;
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
