use crate::ErrorKind;
use crate::modpack_history::MAX_TEXT_BYTES;
use crate::modpack_history::attribution::{Attribution, OwnerFiles};
use crate::modpack_history::first_run::{FirstRun, Launch};
use crate::modpack_history::model::{
    ContentItem, FileItem, OwnerKind, OwnerRef, PackIdentity, PackSourceKind,
    PackVersionInfo, Record, Snapshot, UpdateMode,
};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::BTreeMap;
use std::io::{Read, Write};

const ITEM_KIND_CONTENT: &str = "content";
const ITEM_KIND_FILE: &str = "file";

fn source_name(source: PackSourceKind) -> &'static str {
    match source {
        PackSourceKind::Modrinth => "modrinth",
        PackSourceKind::Curseforge => "curseforge",
        PackSourceKind::File => "file",
    }
}

fn source_from_name(name: &str) -> crate::Result<PackSourceKind> {
    match name {
        "modrinth" => Ok(PackSourceKind::Modrinth),
        "curseforge" => Ok(PackSourceKind::Curseforge),
        "file" => Ok(PackSourceKind::File),
        other => Err(unknown_value("source", other)),
    }
}

fn mode_name(mode: UpdateMode) -> &'static str {
    match mode {
        UpdateMode::Manual => "manual",
        UpdateMode::Automatic => "automatic",
    }
}

fn mode_from_name(name: &str) -> crate::Result<UpdateMode> {
    match name {
        "manual" => Ok(UpdateMode::Manual),
        "automatic" => Ok(UpdateMode::Automatic),
        other => Err(unknown_value("update_mode", other)),
    }
}

fn unknown_value(column: &str, value: &str) -> crate::Error {
    ErrorKind::LauncherError(format!(
        "modpack history has an unknown {column}: {value}"
    ))
    .into()
}

struct OwnerColumns<'a> {
    server: Option<&'a str>,
    instance: Option<&'a str>,
}

impl<'a> From<&'a OwnerRef> for OwnerColumns<'a> {
    fn from(owner: &'a OwnerRef) -> Self {
        match owner.kind {
            OwnerKind::SshServer => Self {
                server: Some(&owner.id),
                instance: None,
            },
            OwnerKind::Instance => Self {
                server: None,
                instance: Some(&owner.id),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredHistory {
    pub id: String,
    pub owner: OwnerRef,
    pub identity: PackIdentity,
    pub active: bool,
    pub update_mode: UpdateMode,
    pub version: Option<PackVersionInfo>,
    pub created: i64,
    pub modified: i64,
    pub deactivated: Option<i64>,
}

struct HistoryRow {
    id: String,
    ssh_server_id: Option<String>,
    instance_id: Option<String>,
    source: String,
    project_id: Option<String>,
    pack_name: String,
    active: bool,
    update_mode: String,
    version_key: Option<String>,
    version_label: Option<String>,
    game_version: Option<String>,
    loader: Option<String>,
    loader_version: Option<String>,
    created: i64,
    modified: i64,
    deactivated: Option<i64>,
}

impl TryFrom<HistoryRow> for StoredHistory {
    type Error = crate::Error;

    fn try_from(row: HistoryRow) -> crate::Result<Self> {
        let owner = match (row.ssh_server_id, row.instance_id) {
            (Some(id), _) => OwnerRef {
                kind: OwnerKind::SshServer,
                id,
            },
            (None, Some(id)) => OwnerRef {
                kind: OwnerKind::Instance,
                id,
            },
            (None, None) => {
                return Err(ErrorKind::LauncherError(format!(
                    "modpack history {} has no owner",
                    row.id
                ))
                .into());
            }
        };
        let version = row.version_key.map(|version_key| PackVersionInfo {
            version_key,
            label: row.version_label,
            game_version: row.game_version,
            loader: row.loader,
            loader_version: row.loader_version,
        });
        Ok(Self {
            identity: PackIdentity {
                source: source_from_name(&row.source)?,
                project_id: row.project_id,
                pack_name: row.pack_name,
            },
            owner,
            active: row.active,
            update_mode: mode_from_name(&row.update_mode)?,
            version,
            created: row.created,
            modified: row.modified,
            deactivated: row.deactivated,
            id: row.id,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveFilter {
    Any,
    Active,
    Inactive,
}

async fn select_histories(
    id: Option<&str>,
    owner: Option<&OwnerRef>,
    filter: ActiveFilter,
    pool: &SqlitePool,
) -> crate::Result<Vec<StoredHistory>> {
    let columns = owner.map(OwnerColumns::from);
    let server = columns.as_ref().and_then(|columns| columns.server);
    let instance = columns.as_ref().and_then(|columns| columns.instance);
    let active = match filter {
        ActiveFilter::Any => None,
        ActiveFilter::Active => Some(1_i64),
        ActiveFilter::Inactive => Some(0_i64),
    };
    let rows = sqlx::query_as!(
        HistoryRow,
        "
		SELECT
			id AS \"id!: String\",
			ssh_server_id,
			instance_id,
			source AS \"source!: String\",
			project_id,
			pack_name AS \"pack_name!: String\",
			active AS \"active!: bool\",
			update_mode AS \"update_mode!: String\",
			version_key,
			version_label,
			game_version,
			loader,
			loader_version,
			created AS \"created!: i64\",
			modified AS \"modified!: i64\",
			deactivated
		FROM modpack_histories
		WHERE (?1 IS NULL OR id = ?1)
			AND (?2 IS NULL OR ssh_server_id = ?2)
			AND (?3 IS NULL OR instance_id = ?3)
			AND (?4 IS NULL OR active = ?4)
		ORDER BY active DESC, COALESCE(deactivated, created) DESC, created DESC
		",
        id,
        server,
        instance,
        active,
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(StoredHistory::try_from).collect()
}

pub(crate) async fn get_history(
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<StoredHistory>> {
    Ok(select_histories(Some(id), None, ActiveFilter::Any, pool)
        .await?
        .into_iter()
        .next())
}

pub(crate) async fn active_history(
    owner: &OwnerRef,
    pool: &SqlitePool,
) -> crate::Result<Option<StoredHistory>> {
    Ok(
        select_histories(None, Some(owner), ActiveFilter::Active, pool)
            .await?
            .into_iter()
            .next(),
    )
}

pub(crate) async fn inactive_histories(
    owner: &OwnerRef,
    pool: &SqlitePool,
) -> crate::Result<Vec<StoredHistory>> {
    select_histories(None, Some(owner), ActiveFilter::Inactive, pool).await
}

pub(crate) async fn insert_history(
    owner: &OwnerRef,
    identity: &PackIdentity,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<StoredHistory> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let columns = OwnerColumns::from(owner);
    let source = source_name(identity.source);
    sqlx::query!(
        "
		INSERT INTO modpack_histories (
			id, ssh_server_id, instance_id, source, project_id, pack_name,
			created, modified
		)
		VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
		",
        id,
        columns.server,
        columns.instance,
        source,
        identity.project_id,
        identity.pack_name,
        now,
    )
    .execute(pool)
    .await?;

    get_history(&id, pool).await?.ok_or_else(|| {
        ErrorKind::LauncherError(format!("modpack history {id} was not saved"))
            .into()
    })
}

pub(crate) async fn set_history_active(
    id: &str,
    active: bool,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let active = i64::from(active);
    let result = sqlx::query!(
        "
		UPDATE modpack_histories
		SET active = ?1,
			deactivated = CASE WHEN ?1 = 0 THEN ?2 ELSE NULL END,
			modified = ?2
		WHERE id = ?3
		",
        active,
        now,
        id,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

pub(crate) async fn delete_owner_histories(
    owner: &OwnerRef,
    except: Option<&str>,
    pool: &SqlitePool,
) -> crate::Result<u64> {
    let columns = OwnerColumns::from(owner);
    let result = sqlx::query!(
        "
		DELETE FROM modpack_histories
		WHERE ((?1 IS NOT NULL AND ssh_server_id = ?1)
			OR (?2 IS NOT NULL AND instance_id = ?2))
			AND (?3 IS NULL OR id <> ?3)
		",
        columns.server,
        columns.instance,
        except,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected())
}

pub(crate) async fn history_for_pack(
    owner: &OwnerRef,
    identity: &PackIdentity,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<StoredHistory> {
    if let Some(active) = active_history(owner, pool).await? {
        if active.identity.is_same_pack(identity) {
            return Ok(active);
        }
        delete_owner_histories(owner, None, pool).await?;
        return insert_history(owner, identity, now, pool).await;
    }
    let earlier = inactive_histories(owner, pool)
        .await?
        .into_iter()
        .find(|history| history.identity.is_same_pack(identity));
    match earlier {
        Some(history) => {
            delete_owner_histories(owner, Some(&history.id), pool).await?;
            set_history_active(&history.id, true, now, pool).await?;
            get_history(&history.id, pool)
                .await?
                .ok_or_else(|| ErrorKind::ModpackHistoryNotFound.into())
        }
        None => {
            delete_owner_histories(owner, None, pool).await?;
            insert_history(owner, identity, now, pool).await
        }
    }
}

pub(crate) async fn set_update_mode(
    id: &str,
    mode: UpdateMode,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let mode = mode_name(mode);
    let result = sqlx::query!(
        "UPDATE modpack_histories SET update_mode = ?, modified = ? WHERE id = ?",
        mode,
        now,
        id,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

fn compress(bytes: &[u8]) -> crate::Result<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

fn decompress(bytes: &[u8], limit: u64) -> crate::Result<Vec<u8>> {
    let mut decoded = Vec::new();
    DeflateDecoder::new(bytes)
        .take(limit + 1)
        .read_to_end(&mut decoded)?;
    if decoded.len() as u64 > limit {
        return Err(ErrorKind::LauncherError(
            "modpack history data is larger than its limit".to_owned(),
        )
        .into());
    }
    Ok(decoded)
}

fn compress_text(text: &str) -> crate::Result<Vec<u8>> {
    compress(text.as_bytes())
}

fn decompress_text(bytes: &[u8]) -> crate::Result<String> {
    String::from_utf8(decompress(bytes, MAX_TEXT_BYTES as u64)?).map_err(|_| {
        ErrorKind::LauncherError(
            "modpack history text is not valid UTF-8".to_owned(),
        )
        .into()
    })
}

struct BaselineItemRow {
    path: String,
    item_kind: String,
    data: String,
    text: Option<Vec<u8>>,
}

struct BaselineItemColumns<'a> {
    path: &'a str,
    item_kind: &'static str,
    data: String,
    text: Option<Vec<u8>>,
}

impl<'a> BaselineItemColumns<'a> {
    fn content(item: &'a ContentItem) -> crate::Result<Self> {
        Ok(Self {
            path: &item.path,
            item_kind: ITEM_KIND_CONTENT,
            data: serde_json::to_string(item)?,
            text: None,
        })
    }

    fn file(path: &'a str, file: &FileItem) -> crate::Result<Self> {
        let text = file.text.as_deref().map(compress_text).transpose()?;
        let without_text = FileItem {
            text: None,
            ..file.clone()
        };
        Ok(Self {
            path,
            item_kind: ITEM_KIND_FILE,
            data: serde_json::to_string(&without_text)?,
            text,
        })
    }
}

fn baseline_columns(
    snapshot: &Snapshot,
) -> crate::Result<Vec<BaselineItemColumns<'_>>> {
    let mut columns = Vec::with_capacity(
        snapshot.content.len().saturating_add(snapshot.files.len()),
    );
    for item in snapshot.content.values() {
        columns.push(BaselineItemColumns::content(item)?);
    }
    for (path, file) in &snapshot.files {
        columns.push(BaselineItemColumns::file(path, file)?);
    }
    Ok(columns)
}

pub(crate) async fn replace_baseline(
    history_id: &str,
    snapshot: &Snapshot,
    now: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let columns = baseline_columns(snapshot)?;
    let version = &snapshot.version;

    let mut transaction = pool.begin().await?;
    sqlx::query!(
        "
		UPDATE modpack_histories
		SET version_key = ?, version_label = ?, game_version = ?, loader = ?,
			loader_version = ?, modified = ?
		WHERE id = ?
		",
        version.version_key,
        version.label,
        version.game_version,
        version.loader,
        version.loader_version,
        now,
        history_id,
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query!(
        "DELETE FROM modpack_baseline_items WHERE history_id = ?",
        history_id,
    )
    .execute(&mut *transaction)
    .await?;
    for item in &columns {
        sqlx::query!(
            "
			INSERT INTO modpack_baseline_items (history_id, path, item_kind, data, text)
			VALUES (?, ?, ?, ?, ?)
			",
            history_id,
            item.path,
            item.item_kind,
            item.data,
            item.text,
        )
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;

    Ok(())
}

async fn upsert_baseline_files(
    history_id: &str,
    files: &BTreeMap<String, FileItem>,
    connection: &mut SqliteConnection,
) -> crate::Result<()> {
    for (path, file) in files {
        let item = BaselineItemColumns::file(path, file)?;
        sqlx::query!(
            "
			INSERT INTO modpack_baseline_items (history_id, path, item_kind, data, text)
			VALUES (?, ?, ?, ?, ?)
			ON CONFLICT(history_id, path) DO UPDATE SET
				item_kind = excluded.item_kind,
				data = excluded.data,
				text = excluded.text
			",
            history_id,
            item.path,
            item.item_kind,
            item.data,
            item.text,
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

pub(crate) async fn load_baseline(
    history: &StoredHistory,
    pool: &SqlitePool,
) -> crate::Result<Option<Snapshot>> {
    let Some(version) = history.version.clone() else {
        return Ok(None);
    };
    let rows = sqlx::query_as!(
        BaselineItemRow,
        "
		SELECT
			path AS \"path!: String\",
			item_kind AS \"item_kind!: String\",
			data AS \"data!: String\",
			text
		FROM modpack_baseline_items
		WHERE history_id = ?
		ORDER BY path
		",
        history.id,
    )
    .fetch_all(pool)
    .await?;

    let mut snapshot = Snapshot::new(version);
    for row in rows {
        match row.item_kind.as_str() {
            ITEM_KIND_CONTENT => {
                snapshot.insert_content(serde_json::from_str(&row.data)?);
            }
            ITEM_KIND_FILE => {
                let mut file: FileItem = serde_json::from_str(&row.data)?;
                file.text =
                    row.text.as_deref().map(decompress_text).transpose()?;
                snapshot.insert_file(row.path, file);
            }
            other => return Err(unknown_value("item_kind", other)),
        }
    }
    Ok(Some(snapshot))
}

pub(crate) async fn get_first_run(
    history_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<FirstRun>> {
    let row = sqlx::query!(
        "
		SELECT state AS \"state!: String\", launch
		FROM modpack_first_runs
		WHERE history_id = ?
		",
        history_id,
    )
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    match row.state.as_str() {
        "pending" => Ok(Some(FirstRun::Pending)),
        "running" => {
            let launch: Launch = row
                .launch
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            Ok(Some(FirstRun::Running(launch)))
        }
        other => Err(unknown_value("first run state", other)),
    }
}

pub(crate) async fn set_first_run(
    history_id: &str,
    state: Option<&FirstRun>,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let Some(state) = state else {
        sqlx::query!(
            "DELETE FROM modpack_first_runs WHERE history_id = ?",
            history_id,
        )
        .execute(pool)
        .await?;
        return Ok(());
    };
    let (name, launch) = match state {
        FirstRun::Pending => ("pending", None),
        FirstRun::Running(snapshot) => {
            ("running", Some(serde_json::to_string(snapshot)?))
        }
    };
    sqlx::query!(
        "
		INSERT INTO modpack_first_runs (history_id, state, launch)
		VALUES (?, ?, ?)
		ON CONFLICT(history_id) DO UPDATE SET
			state = excluded.state,
			launch = excluded.launch
		",
        history_id,
        name,
        launch,
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn stored_file(
    path: &str,
    file: &FileItem,
) -> crate::Result<(String, Option<Vec<u8>>)> {
    let columns = BaselineItemColumns::file(path, file)?;
    Ok((columns.data, columns.text))
}

/// The files that hold changes of the owner, as they were last seen.
pub(crate) async fn load_owner_files(
    history_id: &str,
    pool: &SqlitePool,
) -> crate::Result<OwnerFiles> {
    let rows: Vec<(String, String, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT path, data, text FROM modpack_owner_files WHERE history_id = ?",
    )
    .bind(history_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(path, data, text)| {
            let mut file: FileItem = serde_json::from_str(&data)?;
            file.text = text.as_deref().map(decompress_text).transpose()?;
            Ok((path, file))
        })
        .collect()
}

/// Writes the owner's file at `path`. With `replacing`, only over the row that
/// holds that data, or where there is none.
async fn put_owner_file(
    history_id: &str,
    path: &str,
    file: &FileItem,
    replacing: Option<&str>,
    connection: &mut SqliteConnection,
) -> crate::Result<()> {
    let (data, text) = stored_file(path, file)?;
    sqlx::query(
        "
		INSERT INTO modpack_owner_files (history_id, path, data, text)
		VALUES (?1, ?2, ?3, ?4)
		ON CONFLICT(history_id, path) DO UPDATE SET
			data = excluded.data,
			text = excluded.text
		WHERE ?5 IS NULL OR data = ?5
		",
    )
    .bind(history_id)
    .bind(path)
    .bind(data)
    .bind(text)
    .bind(replacing)
    .execute(connection)
    .await?;
    Ok(())
}

pub(crate) async fn save_owner_files(
    history_id: &str,
    files: &OwnerFiles,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let mut transaction = pool.begin().await?;
    for (path, file) in files {
        put_owner_file(history_id, path, file, None, &mut transaction).await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Forgets the owner's file at `path` and those in the folder of that name.
pub(crate) async fn forget_owner_files(
    history_id: &str,
    path: &str,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query(
        "
		DELETE FROM modpack_owner_files
		WHERE history_id = ?1
			AND (path = ?2 OR substr(path, 1, length(?2) + 1) = ?2 || '/')
		",
    )
    .bind(history_id)
    .bind(path)
    .execute(pool)
    .await?;
    Ok(())
}

/// Saves what was judged: generated files join the baseline, and the owner's
/// files replace `known`, the ones the judgement started from. A file that was
/// noted since then is left for the next judgement.
pub(crate) async fn save_attribution(
    history_id: &str,
    known: &OwnerFiles,
    attribution: &Attribution,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let mut transaction = pool.begin().await?;
    for path in &attribution.moved_from {
        sqlx::query(
            "DELETE FROM modpack_baseline_items WHERE history_id = ? AND path = ? AND item_kind = 'file'",
        )
        .bind(history_id)
        .bind(path)
        .execute(&mut *transaction)
        .await?;
    }
    upsert_baseline_files(history_id, &attribution.generated, &mut transaction)
        .await?;
    for (path, before) in known {
        if !attribution.owner.contains_key(path) {
            sqlx::query(
                "DELETE FROM modpack_owner_files WHERE history_id = ? AND path = ? AND data = ?",
            )
            .bind(history_id)
            .bind(path)
            .bind(stored_file(path, before)?.0)
            .execute(&mut *transaction)
            .await?;
        }
    }
    for (path, file) in &attribution.owner {
        let before = known.get(path);
        if before == Some(file) {
            continue;
        }
        let before = match before {
            Some(before) => stored_file(path, before)?.0,
            None => String::new(),
        };
        put_owner_file(history_id, path, file, Some(&before), &mut transaction)
            .await?;
    }
    transaction.commit().await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistorySync {
    pub synced_revision: u64,
    pub synced_hash: Option<String>,
}

pub(crate) async fn get_sync(
    server_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<HistorySync>> {
    let row = sqlx::query!(
        "
		SELECT
			synced_revision AS \"synced_revision!: i64\",
			synced_hash
		FROM modpack_history_sync
		WHERE ssh_server_id = ?
		",
        server_id,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| HistorySync {
        synced_revision: u64::try_from(row.synced_revision).unwrap_or(0),
        synced_hash: row.synced_hash,
    }))
}

pub(crate) async fn set_sync(
    server_id: &str,
    revision: u64,
    hash: &str,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let revision = i64::try_from(revision).unwrap_or(i64::MAX);
    sqlx::query!(
        "
		INSERT INTO modpack_history_sync (ssh_server_id, synced_revision, synced_hash)
		VALUES (?, ?, ?)
		ON CONFLICT(ssh_server_id) DO UPDATE SET
			synced_revision = excluded.synced_revision,
			synced_hash = excluded.synced_hash
		",
        server_id,
        revision,
        hash,
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn replace_records(
    history_id: &str,
    records: &[Record],
    pool: &SqlitePool,
) -> crate::Result<()> {
    let rows = records
        .iter()
        .map(|record| Ok((&record.id, serde_json::to_string(record)?)))
        .collect::<crate::Result<Vec<_>>>()?;

    let mut transaction = pool.begin().await?;
    sqlx::query!(
        "DELETE FROM modpack_history_records WHERE history_id = ?",
        history_id,
    )
    .execute(&mut *transaction)
    .await?;
    for (id, data) in &rows {
        sqlx::query!(
            "INSERT INTO modpack_history_records (history_id, id, data) VALUES (?, ?, ?)",
            history_id,
            id,
            data,
        )
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;

    Ok(())
}

pub(crate) async fn list_records(
    history_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Vec<Record>> {
    let rows = sqlx::query_scalar!(
        "
		SELECT data AS \"data!: String\"
		FROM modpack_history_records
		WHERE history_id = ?
		ORDER BY id
		",
        history_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|data| serde_json::from_str(data).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::model::FileOrigin;
    use crate::modpack_history::model::{
        Area, ContentSource, RecordDetail, RecordKind, RecordValue, record_id,
    };
    use crate::modpack_history::testing::pool_with_owners;
    use crate::ssh::content::model::{ContentKind, Side};

    async fn pool() -> SqlitePool {
        pool_with_owners().await
    }

    fn server() -> OwnerRef {
        OwnerRef {
            kind: OwnerKind::SshServer,
            id: "s1".to_owned(),
        }
    }

    fn instance() -> OwnerRef {
        OwnerRef {
            kind: OwnerKind::Instance,
            id: "i1".to_owned(),
        }
    }

    fn identity(name: &str) -> PackIdentity {
        PackIdentity {
            source: PackSourceKind::Modrinth,
            project_id: Some(format!("project-{name}")),
            pack_name: name.to_owned(),
        }
    }

    fn snapshot() -> Snapshot {
        let mut snapshot = Snapshot::new(PackVersionInfo {
            version_key: "v1".to_owned(),
            label: Some("1.0.0".to_owned()),
            game_version: Some("1.21.1".to_owned()),
            loader: Some("fabric".to_owned()),
            loader_version: Some("0.16.0".to_owned()),
        });
        let mut item = ContentItem::new("mods/a.jar", ContentKind::Mod);
        item.project_id = Some("p-a".to_owned());
        item.version_id = Some("v-a".to_owned());
        item.version_label = Some("2.0".to_owned());
        item.source = Some(ContentSource::Modrinth);
        item.sha1 = Some("1".repeat(40));
        item.sha512 = Some("2".repeat(128));
        item.size = 42;
        item.enabled = false;
        item.side = Side::Server;
        snapshot.insert_content(item);
        let mut missing = ContentItem::new("mods/b.jar", ContentKind::Mod);
        missing.unavailable = true;
        snapshot.insert_content(missing);
        snapshot.insert_file(
            "config/a.toml",
            FileItem::from_text("key = \"value\"\n"),
        );
        snapshot.insert_file("config/blob.bin", FileItem::opaque("3", 9));
        snapshot
    }

    fn record(history_id: &str, kind: RecordKind, key: &str) -> Record {
        Record {
            id: record_id(history_id, kind, key),
            history_id: history_id.to_owned(),
            kind,
            area: Area::Config,
            target_key: key.to_owned(),
            path: "config/a.toml".to_owned(),
            key_path: Some("key".to_owned()),
            change: None,
            label: "key".to_owned(),
            before: Some(RecordValue::text("1")),
            after: Some(RecordValue::secret("hunter2")),
            detail: RecordDetail::default(),
            first_seen: 10,
            modified: 10,
        }
    }

    #[tokio::test]
    async fn an_owner_has_one_active_history_and_many_inactive_ones() {
        let pool = pool().await;
        let first = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        assert!(first.active);
        assert_eq!(first.update_mode, UpdateMode::Manual);
        assert_eq!(first.identity, identity("a"));
        assert_eq!(first.version, None);

        assert!(
            insert_history(&server(), &identity("b"), 2, &pool)
                .await
                .is_err()
        );
        assert!(
            set_history_active(&first.id, false, 5, &pool)
                .await
                .unwrap()
        );
        let second = insert_history(&server(), &identity("b"), 6, &pool)
            .await
            .unwrap();
        assert!(
            set_history_active(&second.id, false, 7, &pool)
                .await
                .unwrap()
        );
        let third = insert_history(&server(), &identity("c"), 8, &pool)
            .await
            .unwrap();

        assert_eq!(
            active_history(&server(), &pool).await.unwrap().unwrap().id,
            third.id
        );
        let inactive = inactive_histories(&server(), &pool).await.unwrap();
        assert_eq!(
            inactive.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec![second.id.clone(), first.id.clone()]
        );
        assert_eq!(inactive[0].deactivated, Some(7));
        assert!(active_history(&instance(), &pool).await.unwrap().is_none());
        assert!(
            set_history_active(&third.id, false, 9, &pool)
                .await
                .unwrap()
        );
        assert!(
            set_history_active(&first.id, true, 10, &pool)
                .await
                .unwrap()
        );
        let reactivated = get_history(&first.id, &pool).await.unwrap().unwrap();
        assert!(reactivated.active);
        assert_eq!(reactivated.deactivated, None);
        assert!(
            set_history_active(&second.id, true, 11, &pool)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn deleting_a_server_or_an_instance_deletes_its_history() {
        let pool = pool().await;
        let on_server = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        let on_instance = insert_history(&instance(), &identity("b"), 1, &pool)
            .await
            .unwrap();
        for history in [&on_server, &on_instance] {
            replace_baseline(&history.id, &snapshot(), 1, &pool)
                .await
                .unwrap();
            replace_records(
                &history.id,
                &[record(&history.id, RecordKind::FileEdited, "file:a")],
                &pool,
            )
            .await
            .unwrap();
            set_first_run(&history.id, Some(&FirstRun::Pending), &pool)
                .await
                .unwrap();
        }
        set_sync("s1", 3, "hash", &pool).await.unwrap();

        sqlx::query("DELETE FROM ssh_servers WHERE id = 's1'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(get_history(&on_server.id, &pool).await.unwrap().is_none());
        assert!(list_records(&on_server.id, &pool).await.unwrap().is_empty());
        assert!(get_sync("s1", &pool).await.unwrap().is_none());
        assert!(get_first_run(&on_server.id, &pool).await.unwrap().is_none());
        assert!(get_history(&on_instance.id, &pool).await.unwrap().is_some());
        assert!(
            get_first_run(&on_instance.id, &pool)
                .await
                .unwrap()
                .is_some()
        );

        sqlx::query("DELETE FROM instances WHERE id = 'i1'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(get_history(&on_instance.id, &pool).await.unwrap().is_none());
        let remaining: i64 = sqlx::query_scalar(
            "SELECT
				(SELECT COUNT(*) FROM modpack_histories)
				+ (SELECT COUNT(*) FROM modpack_baseline_items)
				+ (SELECT COUNT(*) FROM modpack_history_records)
				+ (SELECT COUNT(*) FROM modpack_first_runs)
				+ (SELECT COUNT(*) FROM modpack_history_sync)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(remaining, 0);
    }

    #[tokio::test]
    async fn the_first_run_state_round_trips_and_is_replaced() {
        let pool = pool().await;
        let history = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        assert_eq!(get_first_run(&history.id, &pool).await.unwrap(), None);

        set_first_run(&history.id, Some(&FirstRun::Pending), &pool)
            .await
            .unwrap();
        assert_eq!(
            get_first_run(&history.id, &pool).await.unwrap(),
            Some(FirstRun::Pending)
        );

        let mut launch = Launch::at(7);
        launch.note_written(["config/b.toml"]);
        let running = FirstRun::Running(launch);
        set_first_run(&history.id, Some(&running), &pool)
            .await
            .unwrap();
        assert_eq!(
            get_first_run(&history.id, &pool).await.unwrap(),
            Some(running)
        );

        set_first_run(&history.id, None, &pool).await.unwrap();
        assert_eq!(get_first_run(&history.id, &pool).await.unwrap(), None);
    }

    #[tokio::test]
    async fn generated_baseline_files_are_stored_with_their_origin() {
        let pool = pool().await;
        let history = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        replace_baseline(&history.id, &snapshot(), 1, &pool)
            .await
            .unwrap();
        let mut generated = FileItem::from_text(
            "g = 1
",
        );
        generated.origin = FileOrigin::Generated;
        let rewritten = FileItem::from_text(
            "key = \"other\"
",
        );
        let mut files = BTreeMap::new();
        files.insert("config/g.toml".to_owned(), generated.clone());
        files.insert("config/a.toml".to_owned(), rewritten.clone());
        let attribution = Attribution {
            generated: files,
            ..Attribution::default()
        };
        save_attribution(&history.id, &OwnerFiles::new(), &attribution, &pool)
            .await
            .unwrap();

        let history = get_history(&history.id, &pool).await.unwrap().unwrap();
        let loaded = load_baseline(&history, &pool).await.unwrap().unwrap();
        assert_eq!(loaded.files["config/g.toml"], generated);
        assert_eq!(loaded.files["config/a.toml"], rewritten);
        assert_eq!(
            loaded.files["config/blob.bin"],
            snapshot().files["config/blob.bin"]
        );
        assert_eq!(loaded.content.len(), 2);
    }

    #[tokio::test]
    async fn a_history_is_chosen_or_replaced_for_a_pack() {
        let pool = pool().await;
        let first = history_for_pack(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        let again = history_for_pack(&server(), &identity("a"), 2, &pool)
            .await
            .unwrap();
        assert_eq!(again.id, first.id);

        let other = history_for_pack(&server(), &identity("b"), 3, &pool)
            .await
            .unwrap();
        assert_ne!(other.id, first.id);
        assert!(get_history(&first.id, &pool).await.unwrap().is_none());
        assert!(
            inactive_histories(&server(), &pool)
                .await
                .unwrap()
                .is_empty()
        );

        set_history_active(&other.id, false, 4, &pool)
            .await
            .unwrap();
        let relinked = history_for_pack(&server(), &identity("b"), 5, &pool)
            .await
            .unwrap();
        assert_eq!(relinked.id, other.id);
        assert!(relinked.active);

        set_history_active(&other.id, false, 6, &pool)
            .await
            .unwrap();
        let different = history_for_pack(&server(), &identity("c"), 7, &pool)
            .await
            .unwrap();
        assert_ne!(different.id, other.id);
        assert!(get_history(&other.id, &pool).await.unwrap().is_none());

        let on_instance =
            history_for_pack(&instance(), &identity("a"), 8, &pool)
                .await
                .unwrap();
        assert!(get_history(&on_instance.id, &pool).await.unwrap().is_some());
        assert_eq!(
            delete_owner_histories(&server(), None, &pool)
                .await
                .unwrap(),
            1
        );
        assert!(get_history(&on_instance.id, &pool).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_baseline_round_trips_with_its_text() {
        let pool = pool().await;
        let history = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        assert!(load_baseline(&history, &pool).await.unwrap().is_none());

        let saved = snapshot();
        replace_baseline(&history.id, &saved, 77, &pool)
            .await
            .unwrap();
        let history = get_history(&history.id, &pool).await.unwrap().unwrap();
        assert_eq!(history.version.as_ref(), Some(&saved.version));
        assert_eq!(history.modified, 77);
        let loaded = load_baseline(&history, &pool).await.unwrap().unwrap();
        assert_eq!(loaded, saved);

        let stored_text: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT text FROM modpack_baseline_items WHERE path = 'config/blob.bin'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(stored_text, None);
        let data: String = sqlx::query_scalar(
            "SELECT data FROM modpack_baseline_items WHERE path = 'config/a.toml'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!data.contains("value"));
    }

    #[tokio::test]
    async fn replacing_a_baseline_replaces_every_item_or_none() {
        let pool = pool().await;
        let history = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        replace_baseline(&history.id, &snapshot(), 1, &pool)
            .await
            .unwrap();

        let mut next = Snapshot::new(PackVersionInfo::new("v2"));
        next.insert_file("config/new.toml", FileItem::from_text("a = 1"));
        replace_baseline(&history.id, &next, 2, &pool)
            .await
            .unwrap();
        let stored = get_history(&history.id, &pool).await.unwrap().unwrap();
        assert_eq!(load_baseline(&stored, &pool).await.unwrap().unwrap(), next);

        let mut broken = snapshot();
        broken.insert_file("mods/a.jar", FileItem::opaque("x", 1));
        assert!(
            replace_baseline(&history.id, &broken, 3, &pool)
                .await
                .is_err()
        );
        let still = get_history(&history.id, &pool).await.unwrap().unwrap();
        assert_eq!(still.modified, 2);
        assert_eq!(still.version, Some(PackVersionInfo::new("v2")));
        assert_eq!(load_baseline(&still, &pool).await.unwrap().unwrap(), next);
    }

    #[test]
    fn text_survives_deflate_and_a_bomb_is_refused() {
        let text = "line = 1\n".repeat(5_000);
        let packed = compress_text(&text).unwrap();
        assert!(packed.len() < text.len() / 10);
        assert_eq!(decompress_text(&packed).unwrap(), text);

        let bomb = compress(&vec![b'a'; MAX_TEXT_BYTES + 10]).unwrap();
        assert!(decompress_text(&bomb).is_err());
        assert_eq!(decompress_text(&compress_text("").unwrap()).unwrap(), "");
    }

    #[tokio::test]
    async fn records_are_replaced_as_a_whole_and_keep_masked_values_masked() {
        let pool = pool().await;
        let history = insert_history(&server(), &identity("a"), 1, &pool)
            .await
            .unwrap();
        let first = record(&history.id, RecordKind::ConfigKeyChanged, "k");
        let other = record(&history.id, RecordKind::FileEdited, "k");
        replace_records(&history.id, &[first.clone(), other.clone()], &pool)
            .await
            .unwrap();
        let mut stored = list_records(&history.id, &pool).await.unwrap();
        stored.sort_by(|a, b| a.id.cmp(&b.id));
        let mut expected = vec![first.clone(), other];
        expected.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(stored, expected);

        let raw: String = sqlx::query_scalar(
            "SELECT data FROM modpack_history_records WHERE id = ?",
        )
        .bind(&first.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!raw.contains("hunter2"));
        assert!(raw.contains("masked"));

        let mut changed = first.clone();
        changed.label = "changed".to_owned();
        replace_records(&history.id, &[changed.clone()], &pool)
            .await
            .unwrap();
        assert_eq!(
            list_records(&history.id, &pool).await.unwrap(),
            vec![changed]
        );

        let duplicate = record(&history.id, RecordKind::ConfigKeyChanged, "k");
        assert!(
            replace_records(
                &history.id,
                &[duplicate.clone(), duplicate],
                &pool
            )
            .await
            .is_err()
        );
        assert_eq!(list_records(&history.id, &pool).await.unwrap().len(), 1);
    }
}
