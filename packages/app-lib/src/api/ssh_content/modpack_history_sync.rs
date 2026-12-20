use crate::ErrorKind;
use crate::modpack_history::model::{FileItem, OwnerKind, OwnerRef, Record};
use crate::modpack_history::sidecar::{
    MAX_SIDECAR_BYTES, RemoteSidecar, SIDECAR_FORMAT, Sidecar, SidecarAction,
    SidecarBaseline, SidecarHistory, baseline_fits, fit_for_writing,
    is_downloadable, is_pristine, parse, payload_hash, plan_history_sync,
    without_secrets,
};
use crate::ssh::sftp::SftpClient;
use crate::state::modpack_history::{
    StoredHistory, active_history, get_sync, history_for_pack, list_records,
    load_baseline, load_owner_files, replace_baseline, replace_records,
    save_owner_files, set_history_active, set_sync,
};
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

const SIDECAR_DIR: &str = ".monolith";
pub const SIDECAR_PATH: &str = ".monolith/modpack-history.json";

fn owner_of(server_id: &str) -> OwnerRef {
    OwnerRef {
        kind: OwnerKind::SshServer,
        id: server_id.to_owned(),
    }
}

pub(crate) async fn read_sidecar(
    client: &SftpClient,
) -> crate::Result<RemoteSidecar> {
    match client.read_limited(SIDECAR_PATH, MAX_SIDECAR_BYTES).await {
        Ok(bytes) => Ok(parse(&bytes)),
        Err(error) => match error.downcast_ref::<ErrorKind>() {
            Some(ErrorKind::SshPathNotFound(_)) => Ok(RemoteSidecar::Missing),
            Some(ErrorKind::SshFileTooLarge { .. }) => {
                Ok(RemoteSidecar::Corrupt)
            }
            _ => Err(error),
        },
    }
}

async fn write_sidecar(client: &SftpClient, bytes: &[u8]) -> crate::Result<()> {
    client.ensure_dir(SIDECAR_DIR).await?;
    client.write_file(SIDECAR_PATH, bytes).await
}

async fn local_history(
    server_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<(StoredHistory, SidecarHistory)>> {
    let owner = owner_of(server_id);
    let Some(history) = active_history(&owner, pool).await? else {
        return Ok(None);
    };
    let records = list_records(&history.id, pool).await?;
    let baseline =
        if is_downloadable(&history.identity) || history.version.is_none() {
            None
        } else {
            load_baseline(&history, pool)
                .await?
                .map(|snapshot| without_secrets(&snapshot))
                .filter(baseline_fits)
                .map(|snapshot| SidecarBaseline::from(&snapshot))
        };
    let sidecar = SidecarHistory {
        identity: history.identity.clone(),
        active: true,
        version: history.version.clone(),
        records,
        baseline,
        owner_files: load_owner_files(&history.id, pool)
            .await?
            .into_iter()
            .map(|(path, file)| (path, FileItem { text: None, ..file }))
            .collect(),
    };
    Ok(Some((history, sidecar)))
}

async fn adopt(
    server_id: &str,
    remote: Option<&SidecarHistory>,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let owner = owner_of(server_id);
    let active = active_history(&owner, pool).await?;
    let Some(remote) = remote.filter(|remote| remote.active) else {
        if let Some(active) = active {
            set_history_active(&active.id, false, now, pool).await?;
        }
        return Ok(());
    };
    let target = history_for_pack(&owner, &remote.identity, now, pool).await?;
    let records: Vec<Record> = remote
        .records
        .iter()
        .cloned()
        .map(|mut record| {
            record.history_id.clone_from(&target.id);
            record
        })
        .collect();
    replace_records(&target.id, &records, pool).await?;
    let known = load_owner_files(&target.id, pool).await?;
    let mut shared = remote.owner_files.clone();
    shared.retain(|path, file| {
        known.get(path).is_none_or(|known| {
            known.sha512 != file.sha512 && known.modified < file.modified
        })
    });
    save_owner_files(&target.id, &shared, pool).await?;
    if let Some(baseline) = remote.baseline.clone()
        && target.version.as_ref().map(|version| &version.version_key)
            != Some(&baseline.version.version_key)
    {
        replace_baseline(&target.id, &baseline.into_snapshot(), now, pool)
            .await?;
    }
    Ok(())
}

pub(crate) async fn sync_history(
    client: &SftpClient,
    pool: &SqlitePool,
    server_id: &str,
    now: i64,
) -> crate::Result<SidecarAction> {
    let remote = read_sidecar(client).await?;
    let local = local_history(server_id, pool).await?;
    let stored = get_sync(server_id, pool).await?;
    let local_payload = local.as_ref().map(|(_, history)| history);
    let hash = payload_hash(local_payload);
    let synced_revision =
        stored.as_ref().map_or(0, |sync| sync.synced_revision);
    let local_changed = match &stored {
        None => !is_pristine(local_payload),
        Some(sync) => sync.synced_hash.as_deref() != Some(hash.as_str()),
    };
    let action = plan_history_sync(
        synced_revision,
        local_changed,
        local.is_some(),
        &remote,
    );
    match action {
        SidecarAction::Nothing => {}
        SidecarAction::Adopt => {
            if let RemoteSidecar::Present(sidecar) = &remote {
                adopt(server_id, sidecar.history.as_ref(), now, pool).await?;
                let adopted = local_history(server_id, pool).await?;
                set_sync(
                    server_id,
                    sidecar.revision,
                    &payload_hash(adopted.as_ref().map(|(_, history)| history)),
                    pool,
                )
                .await?;
            }
        }
        SidecarAction::Rewrite { revision } => {
            let sidecar = Sidecar {
                format: SIDECAR_FORMAT,
                revision,
                updated_at: DateTime::<Utc>::from_timestamp(now, 0)
                    .unwrap_or_default(),
                history: local.map(|(_, history)| history),
            };
            write_sidecar(client, &fit_for_writing(sidecar)?).await?;
            set_sync(server_id, revision, &hash, pool).await?;
        }
    }
    Ok(action)
}
