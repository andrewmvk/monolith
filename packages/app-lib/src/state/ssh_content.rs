//! What is remembered about the content of saved SSH servers: what was
//! learned by hashing each file. Rows disappear with their server. The flags
//! of the content live in the manifest on the server, not here.
use crate::ssh::content::model::{ContentKind, EntryState, Side};
use sqlx::SqlitePool;

/// The remembered facts about one content file. `size` and `modified` say
/// which version of the file the hashes belong to.
///
/// `side`, `enabled`, `side_locked` and `from_modpack` are not stored. They
/// come from the manifest on the server and from the file name each time the
/// content is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ContentRow {
    /// The path the file has when active, relative to the remote root.
    pub path: String,
    pub kind: ContentKind,
    pub size: u64,
    pub modified: u64,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    /// A newer version of the project that fits the server, as last found.
    pub update_version_id: Option<String>,
    pub source: String,
    pub side: Side,
    pub enabled: bool,
    /// The user chose the side, so it is not derived from the project.
    pub side_locked: bool,
    /// The content came with the modpack the server is linked to.
    pub from_modpack: bool,
    pub embedded_name: Option<String>,
    pub embedded_version: Option<String>,
    pub embedded_icon: Option<Vec<u8>>,
    /// The fingerprint CurseForge identifies the file by, when it was read.
    pub curseforge_fingerprint: Option<u32>,
    /// The id the file declares for itself, which is the same whichever
    /// site it was downloaded from, in lower case. Empty once the file was
    /// opened and declared none; `None` until it was opened.
    pub mod_id: Option<String>,
    /// The projects this content needs, as its version said when it was
    /// installed or last looked up. `None` when that was never recorded.
    pub requires: Option<Vec<String>>,
    /// The projects whose installation brought this content in as a
    /// dependency. Empty when the user added it themselves.
    pub dependency_of: Vec<String>,
}

fn encode_ids(ids: &[String]) -> Option<String> {
    serde_json::to_string(ids).ok()
}

fn decode_ids(text: Option<&str>) -> Option<Vec<String>> {
    serde_json::from_str(text?).ok()
}

impl ContentRow {
    pub fn state(&self) -> EntryState {
        EntryState {
            side: self.side,
            enabled: self.enabled,
        }
    }

    pub fn set_state(&mut self, state: EntryState) {
        self.side = state.side;
        self.enabled = state.enabled;
    }

    /// The id the file declares for itself, when it declares one.
    pub fn declared_id(&self) -> Option<&str> {
        self.mod_id.as_deref().filter(|id| !id.is_empty())
    }

    /// Whether the hashes were computed for the file as it is now.
    pub fn hashes_match(&self, size: u64, modified: u64) -> bool {
        self.sha1.is_some()
            && self.sha512.is_some()
            && self.size == size
            && self.modified == modified
    }

    /// Forgets everything learned from the file's bytes, which no longer
    /// apply. The flags stay.
    pub fn forget_contents(&mut self) {
        self.sha1 = None;
        self.sha512 = None;
        self.project_id = None;
        self.version_id = None;
        self.update_version_id = None;
        self.embedded_name = None;
        self.embedded_version = None;
        self.embedded_icon = None;
        self.curseforge_fingerprint = None;
        self.mod_id = None;
        self.requires = None;
        self.dependency_of.clear();
    }
}

struct ContentRowRaw {
    path: String,
    kind: String,
    size: i64,
    modified: i64,
    sha1: Option<String>,
    sha512: Option<String>,
    project_id: Option<String>,
    version_id: Option<String>,
    update_version_id: Option<String>,
    source: String,
    embedded_name: Option<String>,
    embedded_version: Option<String>,
    embedded_icon: Option<Vec<u8>>,
    curseforge_fingerprint: Option<i64>,
    mod_id: Option<String>,
    requires: Option<String>,
    dependency_of: Option<String>,
}

impl From<ContentRowRaw> for ContentRow {
    fn from(row: ContentRowRaw) -> Self {
        Self {
            path: row.path,
            kind: ContentKind::from_name(&row.kind).unwrap_or(ContentKind::Mod),
            size: u64::try_from(row.size).unwrap_or(0),
            modified: u64::try_from(row.modified).unwrap_or(0),
            sha1: row.sha1,
            sha512: row.sha512,
            project_id: row.project_id,
            version_id: row.version_id,
            update_version_id: row.update_version_id,
            source: row.source,
            side: Side::Both,
            enabled: true,
            side_locked: false,
            from_modpack: false,
            embedded_name: row.embedded_name,
            embedded_version: row.embedded_version,
            embedded_icon: row.embedded_icon,
            curseforge_fingerprint: row
                .curseforge_fingerprint
                .and_then(|value| u32::try_from(value).ok()),
            mod_id: row.mod_id,
            requires: decode_ids(row.requires.as_deref()),
            dependency_of: decode_ids(row.dependency_of.as_deref())
                .unwrap_or_default(),
        }
    }
}

pub(crate) async fn list(
    server_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Vec<ContentRow>> {
    let rows = sqlx::query_as!(
        ContentRowRaw,
        "
		SELECT
			path AS \"path!: String\",
			kind AS \"kind!: String\",
			size AS \"size!: i64\",
			modified AS \"modified!: i64\",
			sha1,
			sha512,
			project_id,
			version_id,
			update_version_id,
			source AS \"source!: String\",
			embedded_name,
			embedded_version,
			embedded_icon,
			curseforge_fingerprint,
			mod_id,
			requires,
			dependency_of
		FROM ssh_server_content
		WHERE server_id = ?
		ORDER BY path
		",
        server_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows.into_iter().map(Into::into).collect())
}

/// Stores `row`, replacing the row of the same path.
pub(crate) async fn upsert(
    server_id: &str,
    row: &ContentRow,
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
) -> crate::Result<()> {
    let kind = row.kind.as_str();
    let size = i64::try_from(row.size).unwrap_or(i64::MAX);
    let modified = i64::try_from(row.modified).unwrap_or(i64::MAX);
    let curseforge_fingerprint = row.curseforge_fingerprint.map(i64::from);
    let requires = row.requires.as_deref().and_then(encode_ids);
    let dependency_of = if row.dependency_of.is_empty() {
        None
    } else {
        encode_ids(&row.dependency_of)
    };

    sqlx::query!(
        "
		INSERT INTO ssh_server_content (
			server_id, path, kind, size, modified, sha1, sha512, project_id,
			version_id, update_version_id, source,
			embedded_name, embedded_version, embedded_icon,
			curseforge_fingerprint, mod_id, requires, dependency_of
		)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (server_id, path) DO UPDATE SET
			kind = excluded.kind,
			size = excluded.size,
			modified = excluded.modified,
			sha1 = excluded.sha1,
			sha512 = excluded.sha512,
			project_id = excluded.project_id,
			version_id = excluded.version_id,
			update_version_id = excluded.update_version_id,
			source = excluded.source,
			embedded_name = excluded.embedded_name,
			embedded_version = excluded.embedded_version,
			embedded_icon = excluded.embedded_icon,
			curseforge_fingerprint = excluded.curseforge_fingerprint,
			mod_id = excluded.mod_id,
			requires = excluded.requires,
			dependency_of = excluded.dependency_of
		",
        server_id,
        row.path,
        kind,
        size,
        modified,
        row.sha1,
        row.sha512,
        row.project_id,
        row.version_id,
        row.update_version_id,
        row.source,
        row.embedded_name,
        row.embedded_version,
        row.embedded_icon,
        curseforge_fingerprint,
        row.mod_id,
        requires,
        dependency_of,
    )
    .execute(executor)
    .await?;

    Ok(())
}

pub(crate) async fn delete(
    server_id: &str,
    path: &str,
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
) -> crate::Result<()> {
    sqlx::query!(
        "DELETE FROM ssh_server_content WHERE server_id = ? AND path = ?",
        server_id,
        path,
    )
    .execute(executor)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool_with_server() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO ssh_servers (id, name, host, username, auth_method, created, modified)
			VALUES ('s1', 'One', 'host', 'user', 'password', 0, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    fn row(path: &str) -> ContentRow {
        ContentRow {
            path: path.to_owned(),
            size: 10,
            modified: 20,
            sha1: Some("a".repeat(40)),
            sha512: Some("b".repeat(128)),
            project_id: Some("project".to_owned()),
            version_id: Some("version".to_owned()),
            source: "modrinth".to_owned(),
            side: Side::Client,
            enabled: true,
            side_locked: true,
            embedded_name: Some("Name".to_owned()),
            embedded_version: Some("1.0".to_owned()),
            embedded_icon: Some(vec![1, 2, 3]),
            curseforge_fingerprint: Some(4_000_000_000),
            mod_id: Some("modid".to_owned()),
            requires: Some(vec!["library".to_owned()]),
            dependency_of: vec!["parent".to_owned()],
            ..ContentRow::default()
        }
    }

    #[tokio::test]
    async fn rows_round_trip_upsert_replaces_and_go_with_the_server() {
        let pool = pool_with_server().await;
        let mut stored = row("mods/a.jar");
        upsert("s1", &stored, &pool).await.unwrap();
        upsert("s1", &row("mods/b.jar"), &pool).await.unwrap();

        stored.update_version_id = Some("newer".to_owned());
        upsert("s1", &stored, &pool).await.unwrap();

        let rows = list("s1", &pool).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].update_version_id, stored.update_version_id);
        assert_eq!(rows[0].sha1, stored.sha1);
        assert_eq!(rows[0].dependency_of, stored.dependency_of);
        assert!(!rows[0].side_locked && rows[0].enabled);

        delete("s1", "mods/a.jar", &pool).await.unwrap();
        assert_eq!(list("s1", &pool).await.unwrap().len(), 1);
        assert!(upsert("nope", &row("mods/a.jar"), &pool).await.is_err());

        sqlx::query("DELETE FROM ssh_servers WHERE id = 's1'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(list("s1", &pool).await.unwrap().is_empty());
    }

    #[test]
    fn hashes_only_apply_to_the_file_they_were_made_for() {
        let mut stored = row("mods/a.jar");
        assert!(stored.hashes_match(10, 20));
        assert!(!stored.hashes_match(11, 20));
        assert!(!stored.hashes_match(10, 21));
        stored.forget_contents();
        assert!(!stored.hashes_match(10, 20));
        assert!(stored.project_id.is_none());
        assert!(stored.curseforge_fingerprint.is_none());
        assert!(stored.mod_id.is_none());
        assert!(stored.requires.is_none());
        assert!(stored.dependency_of.is_empty());
        assert!(stored.side_locked);
        assert_eq!(stored.side, Side::Client);
    }
}
