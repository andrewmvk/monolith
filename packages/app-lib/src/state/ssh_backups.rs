//! What is remembered about the backups of saved SSH servers. The archive
//! itself is a file on this computer; this says what it is called, what it
//! covers and when it was made. Rows disappear with their server.
use crate::ssh::backup::rules::BackupSelection;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

#[derive(Debug, Clone)]
pub(crate) struct BackupRow {
    pub id: String,
    pub name: String,
    pub created: DateTime<Utc>,
    pub selection: BackupSelection,
}

struct BackupRowRaw {
    id: String,
    name: String,
    created: i64,
    selection: String,
}

impl From<BackupRowRaw> for BackupRow {
    fn from(row: BackupRowRaw) -> Self {
        Self {
            id: row.id,
            name: row.name,
            created: DateTime::from_timestamp(row.created, 0)
                .unwrap_or_default(),
            selection: serde_json::from_str(&row.selection)
                .unwrap_or(BackupSelection::Server),
        }
    }
}

pub(crate) async fn list(
    server_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Vec<BackupRow>> {
    let rows = sqlx::query_as!(
        BackupRowRaw,
        "
		SELECT
			id AS \"id!: String\",
			name AS \"name!: String\",
			created AS \"created!: i64\",
			selection AS \"selection!: String\"
		FROM ssh_server_backups
		WHERE server_id = ?
		ORDER BY created DESC, id
		",
        server_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub(crate) async fn get(
    server_id: &str,
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<BackupRow>> {
    let row = sqlx::query_as!(
        BackupRowRaw,
        "
		SELECT
			id AS \"id!: String\",
			name AS \"name!: String\",
			created AS \"created!: i64\",
			selection AS \"selection!: String\"
		FROM ssh_server_backups
		WHERE server_id = ? AND id = ?
		",
        server_id,
        id,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(Into::into))
}

pub(crate) async fn insert(
    server_id: &str,
    row: &BackupRow,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let created = row.created.timestamp();
    let selection = serde_json::to_string(&row.selection)?;
    sqlx::query!(
        "
		INSERT INTO ssh_server_backups (id, server_id, name, created, selection)
		VALUES (?, ?, ?, ?, ?)
		",
        row.id,
        server_id,
        row.name,
        created,
        selection,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Returns whether the backup exists.
pub(crate) async fn rename(
    server_id: &str,
    id: &str,
    name: &str,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let result = sqlx::query!(
        "UPDATE ssh_server_backups SET name = ? WHERE server_id = ? AND id = ?",
        name,
        server_id,
        id,
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Returns whether the backup existed.
pub(crate) async fn delete(
    server_id: &str,
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let result = sqlx::query!(
        "DELETE FROM ssh_server_backups WHERE server_id = ? AND id = ?",
        server_id,
        id,
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}
