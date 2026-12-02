//! Saved SSH servers.
//!
//! Secrets are stored encrypted (see `crate::ssh::crypto`) and never leave
//! this layer in plaintext: [`SshServer`], the type handed to the frontend,
//! only says whether a secret is set.
use crate::ssh::connection::SshCapabilities;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshAuthMethod {
    Password,
    KeyFile,
}

impl SshAuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::KeyFile => "key_file",
        }
    }

    fn from_db(value: &str) -> Self {
        match value {
            "key_file" => Self::KeyFile,
            _ => Self::Password,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SshServer {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    pub private_key_path: Option<String>,
    pub has_secret: bool,
    pub host_key_fingerprint: Option<String>,
    pub remote_root: String,
    pub capabilities: Option<SshCapabilities>,
    /// The address players join with, as typed by the user.
    pub join_address: Option<String>,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    /// The version of the loader, such as `0.16.0` for Fabric.
    pub loader_version: Option<String>,
    /// The modpack the server was set up from, while it is still linked.
    pub modpack: Option<SshServerModpack>,
    /// Identifies the invites of this server, so players who joined one are
    /// recognised when they open another. Made when the first one is.
    #[serde(skip_serializing)]
    pub invite_id: Option<String>,
    /// The content revision of the update that was published last.
    pub published_revision: Option<u64>,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
}

/// Where the modpack a server was set up from came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshModpackSource {
    Modrinth,
    /// A `.mrpack` file on this computer.
    File,
    /// A CurseForge modpack, told by its prefixed project and version ids.
    Curseforge,
}

impl SshModpackSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modrinth => "modrinth",
            Self::File => "file",
            Self::Curseforge => "curseforge",
        }
    }

    fn from_db(value: &str) -> Option<Self> {
        match value {
            "modrinth" => Some(Self::Modrinth),
            "file" => Some(Self::File),
            "curseforge" => Some(Self::Curseforge),
            _ => None,
        }
    }
}

/// The modpack a server was set up from. A Modrinth modpack is told by its
/// project and version; a file is only told by what it called itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SshServerModpack {
    pub source: SshModpackSource,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub name: String,
    pub version_number: Option<String>,
    pub file_name: Option<String>,
}

/// A saved server including its encrypted secret.
#[derive(Debug, Clone)]
pub(crate) struct SshServerRecord {
    pub server: SshServer,
    pub encrypted_secret: Option<Vec<u8>>,
}

struct SshServerRow {
    id: String,
    name: String,
    host: String,
    port: i64,
    username: String,
    auth_method: String,
    private_key_path: Option<String>,
    encrypted_secret: Option<Vec<u8>>,
    host_key_fingerprint: Option<String>,
    remote_root: String,
    capabilities: Option<String>,
    join_address: Option<String>,
    game_version: Option<String>,
    loader: Option<String>,
    loader_version: Option<String>,
    modpack_source: Option<String>,
    modpack_project_id: Option<String>,
    modpack_version_id: Option<String>,
    modpack_name: Option<String>,
    modpack_version: Option<String>,
    modpack_file_name: Option<String>,
    invite_id: Option<String>,
    published_revision: Option<i64>,
    created: i64,
    modified: i64,
}

impl From<SshServerRow> for SshServerRecord {
    fn from(row: SshServerRow) -> Self {
        let timestamp =
            |seconds| DateTime::from_timestamp(seconds, 0).unwrap_or_default();

        Self {
            server: SshServer {
                id: row.id,
                name: row.name,
                host: row.host,
                port: u16::try_from(row.port).unwrap_or(22),
                username: row.username,
                auth_method: SshAuthMethod::from_db(&row.auth_method),
                private_key_path: row.private_key_path,
                has_secret: row.encrypted_secret.is_some(),
                host_key_fingerprint: row.host_key_fingerprint,
                remote_root: row.remote_root,
                capabilities: row
                    .capabilities
                    .and_then(|value| serde_json::from_str(&value).ok()),
                join_address: row.join_address,
                game_version: row.game_version,
                loader: row.loader,
                loader_version: row.loader_version,
                modpack: row
                    .modpack_source
                    .as_deref()
                    .and_then(SshModpackSource::from_db)
                    .map(|source| SshServerModpack {
                        source,
                        project_id: row.modpack_project_id,
                        version_id: row.modpack_version_id,
                        name: row.modpack_name.unwrap_or_default(),
                        version_number: row.modpack_version,
                        file_name: row.modpack_file_name,
                    }),
                invite_id: row.invite_id,
                published_revision: row
                    .published_revision
                    .and_then(|value| u64::try_from(value).ok()),
                created: timestamp(row.created),
                modified: timestamp(row.modified),
            },
            encrypted_secret: row.encrypted_secret,
        }
    }
}

/// The saved server with the id `id`, or every saved server.
async fn select(
    id: Option<&str>,
    pool: &SqlitePool,
) -> crate::Result<Vec<SshServerRecord>> {
    let rows = sqlx::query_as!(
        SshServerRow,
        "
		SELECT
			id AS \"id!: String\",
			name AS \"name!: String\",
			host AS \"host!: String\",
			port AS \"port!: i64\",
			username AS \"username!: String\",
			auth_method AS \"auth_method!: String\",
			private_key_path,
			encrypted_secret,
			host_key_fingerprint,
			remote_root AS \"remote_root!: String\",
			capabilities,
			join_address,
			game_version,
			loader,
			loader_version,
			modpack_source,
			modpack_project_id,
			modpack_version_id,
			modpack_name,
			modpack_version,
			modpack_file_name,
			invite_id,
			published_revision,
			created AS \"created!: i64\",
			modified AS \"modified!: i64\"
		FROM ssh_servers
		WHERE ?1 IS NULL OR id = ?1
		ORDER BY name COLLATE NOCASE, created
		",
        id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows.into_iter().map(Into::into).collect())
}

pub(crate) async fn list(
    pool: &SqlitePool,
) -> crate::Result<Vec<SshServerRecord>> {
    select(None, pool).await
}

pub(crate) async fn get(
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<SshServerRecord>> {
    Ok(select(Some(id), pool).await?.into_iter().next())
}

pub(crate) async fn insert(
    record: &SshServerRecord,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let server = &record.server;
    let auth_method = server.auth_method.as_str();
    let port = i64::from(server.port);
    let capabilities = capabilities_json(server.capabilities)?;
    let created = server.created.timestamp();
    let modified = server.modified.timestamp();

    sqlx::query!(
        "
		INSERT INTO ssh_servers (
			id, name, host, port, username, auth_method, private_key_path,
			encrypted_secret, host_key_fingerprint, remote_root, capabilities,
			join_address, game_version, loader, loader_version, created, modified
		)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		",
        server.id,
        server.name,
        server.host,
        port,
        server.username,
        auth_method,
        server.private_key_path,
        record.encrypted_secret,
        server.host_key_fingerprint,
        server.remote_root,
        capabilities,
        server.join_address,
        server.game_version,
        server.loader,
        server.loader_version,
        created,
        modified,
    )
    .execute(pool)
    .await?;

    Ok(())
}

/// Overwrites every editable column. Returns whether the server exists.
pub(crate) async fn update(
    record: &SshServerRecord,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let server = &record.server;
    let auth_method = server.auth_method.as_str();
    let port = i64::from(server.port);
    let capabilities = capabilities_json(server.capabilities)?;
    let modified = server.modified.timestamp();

    let result = sqlx::query!(
        "
		UPDATE ssh_servers
		SET name = ?, host = ?, port = ?, username = ?, auth_method = ?,
			private_key_path = ?, encrypted_secret = ?,
			host_key_fingerprint = ?, remote_root = ?, capabilities = ?,
			join_address = ?, game_version = ?, loader = ?,
			loader_version = ?, modified = ?
		WHERE id = ?
		",
        server.name,
        server.host,
        port,
        server.username,
        auth_method,
        server.private_key_path,
        record.encrypted_secret,
        server.host_key_fingerprint,
        server.remote_root,
        capabilities,
        server.join_address,
        server.game_version,
        server.loader,
        server.loader_version,
        modified,
        server.id,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

pub(crate) async fn delete(id: &str, pool: &SqlitePool) -> crate::Result<bool> {
    let result = sqlx::query!("DELETE FROM ssh_servers WHERE id = ?", id)
        .execute(pool)
        .await?;

    Ok(result.rows_affected() > 0)
}

pub(crate) async fn set_host_key_fingerprint(
    id: &str,
    fingerprint: &str,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let modified = Utc::now().timestamp();
    let result = sqlx::query!(
        "
		UPDATE ssh_servers
		SET host_key_fingerprint = ?, modified = ?
		WHERE id = ?
		",
        fingerprint,
        modified,
        id,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

pub(crate) async fn set_capabilities(
    id: &str,
    capabilities: SshCapabilities,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let capabilities = capabilities_json(Some(capabilities))?;
    sqlx::query!(
        "UPDATE ssh_servers SET capabilities = ? WHERE id = ?",
        capabilities,
        id,
    )
    .execute(pool)
    .await?;

    Ok(())
}

fn capabilities_json(
    capabilities: Option<SshCapabilities>,
) -> crate::Result<Option<String>> {
    Ok(capabilities
        .map(|capabilities| serde_json::to_string(&capabilities))
        .transpose()?)
}

/// Records what a server runs, as installed or as the user confirmed it.
pub(crate) async fn set_installation(
    id: &str,
    loader: Option<&str>,
    game_version: Option<&str>,
    loader_version: Option<&str>,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let modified = Utc::now().timestamp();
    let result = sqlx::query!(
        "
		UPDATE ssh_servers
		SET loader = ?, game_version = ?, loader_version = ?, modified = ?
		WHERE id = ?
		",
        loader,
        game_version,
        loader_version,
        modified,
        id,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

/// Links a server to the modpack it was set up from, or unlinks it.
pub(crate) async fn set_modpack(
    id: &str,
    modpack: Option<&SshServerModpack>,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let source = modpack.map(|modpack| modpack.source.as_str());
    let project_id = modpack.and_then(|modpack| modpack.project_id.as_deref());
    let version_id = modpack.and_then(|modpack| modpack.version_id.as_deref());
    let name = modpack.map(|modpack| modpack.name.as_str());
    let version = modpack.and_then(|modpack| modpack.version_number.as_deref());
    let file_name = modpack.and_then(|modpack| modpack.file_name.as_deref());
    let result = sqlx::query!(
        "
		UPDATE ssh_servers
		SET modpack_source = ?, modpack_project_id = ?, modpack_version_id = ?,
			modpack_name = ?, modpack_version = ?, modpack_file_name = ?
		WHERE id = ?
		",
        source,
        project_id,
        version_id,
        name,
        version,
        file_name,
        id,
    )
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

/// The id that tells the invites of a server apart from those of others,
/// made the first time it is needed.
pub(crate) async fn ensure_invite_id(
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<String> {
    let fresh = uuid::Uuid::new_v4().simple().to_string();
    sqlx::query!(
        "
		UPDATE ssh_servers SET invite_id = COALESCE(invite_id, ?)
		WHERE id = ?
		RETURNING invite_id AS \"invite_id!: String\"
		",
        fresh,
        id,
    )
    .fetch_optional(pool)
    .await?
    .map(|row| row.invite_id)
    .ok_or_else(|| crate::ErrorKind::SshServerNotFound(id.to_owned()).into())
}

/// Records the content revision of the update that was published last.
pub(crate) async fn set_published_revision(
    id: &str,
    revision: u64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let revision = i64::try_from(revision).unwrap_or(i64::MAX);
    sqlx::query!(
        "UPDATE ssh_servers SET published_revision = ? WHERE id = ?",
        revision,
        id,
    )
    .execute(pool)
    .await?;

    Ok(())
}

pub(crate) async fn publish_key(
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<Vec<u8>>> {
    Ok(
        sqlx::query!("SELECT publish_key FROM ssh_servers WHERE id = ?", id)
            .fetch_optional(pool)
            .await?
            .and_then(|row| row.publish_key),
    )
}

pub(crate) async fn set_publish_key(
    id: &str,
    key: &[u8],
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query!(
        "UPDATE ssh_servers SET publish_key = ? WHERE id = ?",
        key,
        id,
    )
    .execute(pool)
    .await?;

    Ok(())
}

pub(crate) async fn service_synced_at(
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<i64>> {
    Ok(sqlx::query!(
        "SELECT service_synced_at FROM ssh_servers WHERE id = ?",
        id
    )
    .fetch_optional(pool)
    .await?
    .and_then(|row| row.service_synced_at))
}

pub(crate) async fn set_service_synced_at(
    id: &str,
    seconds: i64,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query!(
        "UPDATE ssh_servers SET service_synced_at = ? WHERE id = ?",
        seconds,
        id,
    )
    .execute(pool)
    .await?;

    Ok(())
}

pub(crate) async fn config_bundle(
    id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<String>> {
    Ok(
        sqlx::query!("SELECT config_bundle FROM ssh_servers WHERE id = ?", id)
            .fetch_optional(pool)
            .await?
            .and_then(|row| row.config_bundle),
    )
}

pub(crate) async fn set_config_bundle(
    id: &str,
    selection: &str,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query!(
        "UPDATE ssh_servers SET config_bundle = ? WHERE id = ?",
        selection,
        id,
    )
    .execute(pool)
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

    #[tokio::test]
    async fn a_server_links_to_a_modpack_and_unlinks() {
        let pool = pool_with_server().await;
        let link = SshServerModpack {
            source: SshModpackSource::Modrinth,
            project_id: Some("project".to_owned()),
            version_id: Some("version".to_owned()),
            name: "Pack".to_owned(),
            version_number: Some("1.2.3".to_owned()),
            file_name: None,
        };

        assert!(
            get("s1", &pool)
                .await
                .unwrap()
                .unwrap()
                .server
                .modpack
                .is_none()
        );
        assert!(set_modpack("s1", Some(&link), &pool).await.unwrap());
        assert_eq!(
            get("s1", &pool).await.unwrap().unwrap().server.modpack,
            Some(link)
        );
        assert!(set_modpack("s1", None, &pool).await.unwrap());
        assert!(
            get("s1", &pool)
                .await
                .unwrap()
                .unwrap()
                .server
                .modpack
                .is_none()
        );
        assert!(!set_modpack("nope", None, &pool).await.unwrap());

        assert!(
            set_installation(
                "s1",
                Some("fabric"),
                Some("1.21.1"),
                Some("0.16.5"),
                &pool
            )
            .await
            .unwrap()
        );
        let server = get("s1", &pool).await.unwrap().unwrap().server;
        assert_eq!(server.loader.as_deref(), Some("fabric"));
        assert_eq!(server.game_version.as_deref(), Some("1.21.1"));
        assert_eq!(server.loader_version.as_deref(), Some("0.16.5"));
    }

    #[tokio::test]
    async fn modpack_links_of_every_source_round_trip() {
        let pool = pool_with_server().await;
        let link = SshServerModpack {
            source: SshModpackSource::Curseforge,
            project_id: Some("cf:10".to_owned()),
            version_id: Some("cf:20".to_owned()),
            name: "Pack".to_owned(),
            version_number: Some("2.0".to_owned()),
            file_name: None,
        };
        set_modpack("s1", Some(&link), &pool).await.unwrap();
        assert_eq!(
            get("s1", &pool).await.unwrap().unwrap().server.modpack,
            Some(link)
        );

        let file = SshServerModpack {
            source: SshModpackSource::File,
            project_id: None,
            version_id: None,
            name: "Local".to_owned(),
            version_number: None,
            file_name: Some("local.mrpack".to_owned()),
        };
        set_modpack("s1", Some(&file), &pool).await.unwrap();
        assert_eq!(
            get("s1", &pool).await.unwrap().unwrap().server.modpack,
            Some(file)
        );
    }
}
