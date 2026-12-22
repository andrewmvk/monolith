//! The invites a player has joined: which instance each one created, the
//! address it plays on, which update service publishes it and what is
//! installed.
use crate::invite::config_sync::ConfigState;
use crate::invite::service::UpdateService;
use chrono::Utc;
use serde::Serialize;
use sqlx::SqlitePool;

/// An instance made from the invite to a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InviteLink {
    pub invite_id: String,
    pub instance_id: String,
    pub server_name: String,
    pub address: String,
    pub service_id: Option<String>,
    #[serde(skip)]
    pub service_key: Option<String>,
    /// The revision of the pack that is installed.
    pub revision: u64,
    pub auto_update: bool,
    /// What the installed pack holds, as JSON.
    #[serde(skip)]
    pub installed: String,
    #[serde(skip)]
    pub config_state: String,
    pub config_pending: Vec<String>,
}

impl InviteLink {
    pub fn with_config_state(mut self, config_state: String) -> Self {
        self.config_pending = ConfigState::parse(&config_state).pending_paths();
        self.config_state = config_state;
        self
    }
}

impl InviteLink {
    pub fn service(&self) -> Option<UpdateService> {
        Some(UpdateService {
            id: self.service_id.clone()?,
            public_key: self.service_key.clone()?,
        })
    }
}

/// The invites with the given instance and invite, where `None` matches any.
async fn select(
    instance_id: Option<&str>,
    invite_id: Option<&str>,
    pool: &SqlitePool,
) -> crate::Result<Vec<InviteLink>> {
    Ok(sqlx::query!(
        "
		SELECT
			invite_id AS \"invite_id!: String\",
			instance_id AS \"instance_id!: String\",
			server_name AS \"server_name!: String\",
			address AS \"address!: String\",
			service_id,
			service_key,
			revision AS \"revision!: u64\",
			auto_update AS \"auto_update!: bool\",
			installed AS \"installed!: String\",
			config_state AS \"config_state!: String\"
		FROM server_invites
		WHERE (?1 IS NULL OR instance_id = ?1) AND (?2 IS NULL OR invite_id = ?2)
		ORDER BY created
		",
        instance_id,
        invite_id,
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| {
        InviteLink {
            invite_id: row.invite_id,
            instance_id: row.instance_id,
            server_name: row.server_name,
            address: row.address,
            service_id: row.service_id,
            service_key: row.service_key,
            revision: row.revision,
            auto_update: row.auto_update,
            installed: row.installed,
            config_state: String::new(),
            config_pending: Vec::new(),
        }
        .with_config_state(row.config_state)
    })
    .collect())
}

#[cfg(test)]
pub(crate) async fn list(pool: &SqlitePool) -> crate::Result<Vec<InviteLink>> {
    select(None, None, pool).await
}

pub(crate) async fn get_by_instance(
    instance_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<InviteLink>> {
    Ok(select(Some(instance_id), None, pool)
        .await?
        .into_iter()
        .next())
}

pub(crate) async fn get_by_invite(
    invite_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<InviteLink>> {
    Ok(select(None, Some(invite_id), pool)
        .await?
        .into_iter()
        .next())
}

/// Records that an instance was made from an invite, or that the invite's
/// instance was updated. The player's choice of updating automatically is
/// kept.
pub(crate) async fn upsert(
    row: &InviteLink,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let revision = i64::try_from(row.revision).unwrap_or(i64::MAX);
    let auto_update = i64::from(row.auto_update);
    let created = Utc::now().timestamp();
    let mut transaction = pool.begin().await?;
    sqlx::query!(
        "DELETE FROM server_invites WHERE instance_id = ? AND invite_id != ?",
        row.instance_id,
        row.invite_id,
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query!(
        "
		INSERT INTO server_invites (
			invite_id, instance_id, server_name, address, service_id,
			service_key, revision, auto_update, installed, config_state,
			created
		)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (invite_id) DO UPDATE SET
			config_state = CASE
				WHEN server_invites.instance_id != excluded.instance_id
				THEN excluded.config_state
				ELSE server_invites.config_state
			END,
			instance_id = excluded.instance_id,
			server_name = excluded.server_name,
			address = excluded.address,
			service_id = COALESCE(excluded.service_id, service_id),
			service_key = COALESCE(excluded.service_key, service_key),
			revision = excluded.revision,
			installed = excluded.installed
		",
        row.invite_id,
        row.instance_id,
        row.server_name,
        row.address,
        row.service_id,
        row.service_key,
        revision,
        auto_update,
        row.installed,
        row.config_state,
        created,
    )
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
}

pub(crate) async fn set_auto_update(
    instance_id: &str,
    auto_update: bool,
    pool: &SqlitePool,
) -> crate::Result<()> {
    let auto_update = i64::from(auto_update);
    sqlx::query!(
        "UPDATE server_invites SET auto_update = ? WHERE instance_id = ?",
        auto_update,
        instance_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn set_address(
    instance_id: &str,
    address: &str,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query!(
        "UPDATE server_invites SET address = ? WHERE instance_id = ?",
        address,
        instance_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn set_config_state(
    instance_id: &str,
    config_state: &str,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query!(
        "UPDATE server_invites SET config_state = ? WHERE instance_id = ?",
        config_state,
        instance_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The files of the modpack the instance is built on, as JSON.
pub(crate) async fn modpack_files(
    instance_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<String>> {
    let row: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT modpack_files FROM server_invites WHERE instance_id = ?",
    )
    .bind(instance_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(files,)| files))
}

pub(crate) async fn set_modpack_files(
    instance_id: &str,
    files: Option<&str>,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query(
        "UPDATE server_invites SET modpack_files = ? WHERE instance_id = ?",
    )
    .bind(files)
    .bind(instance_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn forget_instance(
    instance_id: &str,
    pool: &SqlitePool,
) -> crate::Result<()> {
    sqlx::query!(
        "DELETE FROM server_invites WHERE instance_id = ?",
        instance_id
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        pool
    }

    fn row(invite: &str, instance: &str, revision: u64) -> InviteLink {
        InviteLink {
            invite_id: invite.to_owned(),
            instance_id: instance.to_owned(),
            server_name: "Server".to_owned(),
            address: "play.example.com".to_owned(),
            service_id: Some("0123456789abcdef012345".to_owned()),
            service_key: Some("k".to_owned()),
            revision,
            auto_update: false,
            installed: "{}".to_owned(),
            config_state: "{}".to_owned(),
            config_pending: Vec::new(),
        }
    }

    #[tokio::test]
    async fn importing_a_newer_invite_updates_the_same_instance_in_place() {
        let pool = pool().await;
        upsert(&row("a", "i1", 1), &pool).await.unwrap();

        let mut newer = row("a", "i1", 5);
        newer.service_id = None;
        newer.service_key = None;
        upsert(&newer, &pool).await.unwrap();

        assert_eq!(list(&pool).await.unwrap().len(), 1);
        let stored = get_by_invite("a", &pool).await.unwrap().unwrap();
        assert_eq!(stored.revision, 5);
        assert_eq!(stored.service_id, row("a", "i1", 1).service_id);
        assert_eq!(stored.service_key, row("a", "i1", 1).service_key);
    }

    #[tokio::test]
    async fn an_invite_maps_to_one_instance_and_keeps_the_players_choices() {
        let pool = pool().await;
        upsert(&row("a", "i1", 1), &pool).await.unwrap();
        set_auto_update("i1", true, &pool).await.unwrap();

        upsert(&row("a", "i1", 4), &pool).await.unwrap();
        let stored = get_by_invite("a", &pool).await.unwrap().unwrap();
        assert_eq!(stored.revision, 4);
        assert!(stored.auto_update);
        assert_eq!(
            get_by_instance("i1", &pool)
                .await
                .unwrap()
                .unwrap()
                .invite_id,
            "a"
        );

        upsert(&row("b", "i1", 2), &pool).await.unwrap();
        assert!(get_by_invite("a", &pool).await.unwrap().is_none());
        assert_eq!(list(&pool).await.unwrap().len(), 1);

        forget_instance("i1", &pool).await.unwrap();
        assert!(list(&pool).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_config_state_follows_the_instance_and_lists_what_waits() {
        let pool = pool().await;
        upsert(&row("a", "i1", 1), &pool).await.unwrap();
        let state = ConfigState {
            files: std::collections::BTreeMap::from([(
                "a.toml".to_owned(),
                crate::invite::config_sync::ConfigRecord {
                    offered: "x".to_owned(),
                    written: None,
                    pending: true,
                },
            )]),
        };
        set_config_state("i1", &state.to_json().unwrap(), &pool)
            .await
            .unwrap();
        let stored = get_by_instance("i1", &pool).await.unwrap().unwrap();
        assert_eq!(stored.config_pending, vec!["a.toml".to_owned()]);

        upsert(&row("a", "i1", 2), &pool).await.unwrap();
        let stored = get_by_instance("i1", &pool).await.unwrap().unwrap();
        assert_eq!(ConfigState::parse(&stored.config_state), state);

        let mut moved = row("a", "i2", 3);
        moved.config_state = "{}".to_owned();
        upsert(&moved, &pool).await.unwrap();
        let stored = get_by_instance("i2", &pool).await.unwrap().unwrap();
        assert!(stored.config_pending.is_empty());
    }
}
