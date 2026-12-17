//! Saved SSH servers: CRUD, host-key trust and connection tests.
//!
//! Secrets are write-only here. They are encrypted before they are stored and
//! never returned: [`SshServer`] only says whether one is set.
use crate::ErrorKind;
use crate::ssh::connection::{SshAuth, SshConnection, SshConnectionParams};
use crate::ssh::crypto::SecretKey;
use crate::ssh::fingerprint::parse_fingerprint;
use crate::ssh::manager::SshSessions;
use crate::ssh::sftp::SftpClient;
use crate::ssh::validation::{
    invalid, normalize_remote_path, validate_game_version, validate_host,
    validate_join_address, validate_loader, validate_loader_version,
    validate_name, validate_port, validate_username,
};
use crate::state::State;
use crate::state::ssh_servers::{self, SshServerRecord};
use chrono::Utc;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

pub use crate::ssh::connection::SshCapabilities;
pub use crate::state::ssh_servers::{SshAuthMethod, SshServer};

const MAX_KEY_PATH_LEN: usize = 4096;
const SERVER_ICON_FILE_NAME: &str = "server-icon.png";
const MAX_SERVER_ICON_BYTES: u64 = 1024 * 1024;

/// What to do with the stored secret (the password, or the key passphrase)
/// when saving or testing.
#[derive(Deserialize, Default)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SshSecretChange {
    /// Keep the stored secret, or store none for a new server.
    #[default]
    Keep,
    Clear,
    Set(SecretString),
}

#[derive(Deserialize)]
pub struct SshServerDraft {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub secret: SshSecretChange,
    pub host_key_fingerprint: Option<String>,
    pub remote_root: String,
    /// Capabilities reported by a connection test of exactly these fields.
    #[serde(default)]
    pub capabilities: Option<SshCapabilities>,
    #[serde(default)]
    pub join_address: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub loader_version: Option<String>,
}

/// The outcome of a connection test. Host-key problems are results rather
/// than errors so the UI can ask the user whether to trust the key.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SshConnectionTest {
    Success {
        host_key_fingerprint: String,
        capabilities: SshCapabilities,
    },
    HostKeyUnknown {
        host_key_fingerprint: String,
    },
    HostKeyChanged {
        host_key_fingerprint: String,
        expected_fingerprint: String,
    },
}

struct ValidatedConnection {
    host: String,
    port: u16,
    username: String,
    private_key_path: Option<String>,
    host_key_fingerprint: Option<String>,
}

pub(crate) fn not_found(id: &str) -> crate::Error {
    ErrorKind::SshServerNotFound(id.to_owned()).into()
}

pub(crate) async fn load_record(
    state: &State,
    id: &str,
) -> crate::Result<SshServerRecord> {
    ssh_servers::get(id, &state.pool)
        .await?
        .ok_or_else(|| not_found(id))
}

pub(crate) async fn require(id: &str) -> crate::Result<SshServer> {
    let state = State::get().await?;
    Ok(load_record(&state, id).await?.server)
}

fn validate_private_key_path(
    auth_method: SshAuthMethod,
    path: Option<&str>,
) -> crate::Result<Option<String>> {
    if auth_method == SshAuthMethod::Password {
        return Ok(None);
    }

    let path = path.map(str::trim).unwrap_or_default();
    if path.is_empty() {
        return Err(invalid("private key file", "must be chosen"));
    }
    if path.len() > MAX_KEY_PATH_LEN || path.contains('\0') {
        return Err(invalid("private key file", "is not a valid path"));
    }
    Ok(Some(path.to_owned()))
}

fn validate_connection(
    draft: &SshServerDraft,
) -> crate::Result<ValidatedConnection> {
    Ok(ValidatedConnection {
        host: validate_host(&draft.host)?,
        port: validate_port(draft.port)?,
        username: validate_username(&draft.username)?,
        private_key_path: validate_private_key_path(
            draft.auth_method,
            draft.private_key_path.as_deref(),
        )?,
        host_key_fingerprint: draft
            .host_key_fingerprint
            .as_deref()
            .map(parse_fingerprint)
            .transpose()?,
    })
}

fn require_password_if_needed(
    auth_method: SshAuthMethod,
    has_secret: bool,
) -> crate::Result<()> {
    if auth_method == SshAuthMethod::Password && !has_secret {
        return Err(invalid("password", "must be set"));
    }
    Ok(())
}

fn non_empty_secret(secret: SecretString) -> Option<SecretString> {
    (!secret.expose_secret().is_empty()).then_some(secret)
}

pub(crate) async fn secret_key() -> crate::Result<SecretKey> {
    let state = State::get().await?;
    SecretKey::load_or_create(&state.directories.settings_dir).await
}

async fn encrypt_secret(
    id: &str,
    secret: Option<&SecretString>,
) -> crate::Result<Option<Vec<u8>>> {
    let Some(secret) = secret else {
        return Ok(None);
    };
    Ok(Some(secret_key().await?.encrypt(id, secret)?))
}

async fn decrypt_stored_secret(
    record: &SshServerRecord,
) -> crate::Result<Option<SecretString>> {
    let Some(blob) = &record.encrypted_secret else {
        return Ok(None);
    };
    Ok(Some(secret_key().await?.decrypt(&record.server.id, blob)?))
}

fn connection_params(
    connection: ValidatedConnection,
    auth_method: SshAuthMethod,
    secret: Option<SecretString>,
) -> crate::Result<SshConnectionParams> {
    let auth = match auth_method {
        SshAuthMethod::Password => {
            SshAuth::Password(secret.ok_or(ErrorKind::SshSecretMissing)?)
        }
        SshAuthMethod::KeyFile => SshAuth::KeyFile {
            path: connection
                .private_key_path
                .ok_or_else(|| invalid("private key file", "must be chosen"))?
                .into(),
            passphrase: secret,
        },
    };

    Ok(SshConnectionParams {
        host: connection.host,
        port: connection.port,
        username: connection.username,
        auth,
        pinned_fingerprint: connection.host_key_fingerprint,
    })
}

async fn run_connection_test(
    params: SshConnectionParams,
    known: Option<SshCapabilities>,
) -> crate::Result<SshConnectionTest> {
    match SshConnection::connect(params).await {
        Ok(connection) => {
            let capabilities = connection.probe_capabilities(known).await;
            let host_key_fingerprint =
                connection.host_key_fingerprint().to_owned();
            connection.disconnect().await;
            Ok(SshConnectionTest::Success {
                host_key_fingerprint,
                capabilities,
            })
        }
        Err(error) => match error.downcast_ref::<ErrorKind>() {
            Some(ErrorKind::SshHostKeyUnknown { fingerprint }) => {
                Ok(SshConnectionTest::HostKeyUnknown {
                    host_key_fingerprint: fingerprint.clone(),
                })
            }
            Some(ErrorKind::SshHostKeyChanged { expected, actual }) => {
                Ok(SshConnectionTest::HostKeyChanged {
                    host_key_fingerprint: actual.clone(),
                    expected_fingerprint: expected.clone(),
                })
            }
            _ => Err(error),
        },
    }
}

#[tracing::instrument]
pub async fn list() -> crate::Result<Vec<SshServer>> {
    let state = State::get().await?;
    Ok(ssh_servers::list(&state.pool)
        .await?
        .into_iter()
        .map(|record| record.server)
        .collect())
}

#[tracing::instrument]
pub async fn get(id: &str) -> crate::Result<Option<SshServer>> {
    let state = State::get().await?;
    Ok(ssh_servers::get(id, &state.pool)
        .await?
        .map(|record| record.server))
}

#[tracing::instrument(skip_all)]
pub async fn create(draft: SshServerDraft) -> crate::Result<SshServer> {
    let state = State::get().await?;
    let name = validate_name(&draft.name)?;
    let remote_root = normalize_remote_path(&draft.remote_root)?;
    let connection = validate_connection(&draft)?;
    let join_address = validate_join_address(draft.join_address.as_deref())?;
    let game_version = validate_game_version(draft.game_version.as_deref())?;
    let loader = validate_loader(draft.loader.as_deref())?;
    let loader_version =
        validate_loader_version(draft.loader_version.as_deref())?;

    let secret = match draft.secret {
        SshSecretChange::Set(secret) => non_empty_secret(secret),
        SshSecretChange::Keep | SshSecretChange::Clear => None,
    };
    require_password_if_needed(draft.auth_method, secret.is_some())?;

    let id = Uuid::new_v4().to_string();
    let encrypted_secret = encrypt_secret(&id, secret.as_ref()).await?;

    let now = Utc::now();
    let record = SshServerRecord {
        server: SshServer {
            id,
            name,
            host: connection.host,
            port: connection.port,
            username: connection.username,
            auth_method: draft.auth_method,
            private_key_path: connection.private_key_path,
            has_secret: encrypted_secret.is_some(),
            host_key_fingerprint: connection.host_key_fingerprint,
            remote_root,
            capabilities: draft.capabilities,
            join_address,
            game_version,
            loader,
            loader_version,
            modpack: None,
            invite_id: None,
            published_revision: None,
            created: now,
            modified: now,
        },
        encrypted_secret,
    };
    ssh_servers::insert(&record, &state.pool).await?;
    Ok(record.server)
}

#[tracing::instrument(skip(draft))]
pub async fn update(
    id: &str,
    draft: SshServerDraft,
) -> crate::Result<SshServer> {
    let state = State::get().await?;
    let existing = load_record(&state, id).await?;
    let name = validate_name(&draft.name)?;
    let remote_root = normalize_remote_path(&draft.remote_root)?;
    let connection = validate_connection(&draft)?;
    let join_address = validate_join_address(draft.join_address.as_deref())?;
    let game_version = validate_game_version(draft.game_version.as_deref())?;
    let loader = validate_loader(draft.loader.as_deref())?;
    let loader_version =
        validate_loader_version(draft.loader_version.as_deref())?;

    let same_method = existing.server.auth_method == draft.auth_method;
    let encrypted_secret = match draft.secret {
        SshSecretChange::Keep if same_method => existing.encrypted_secret,
        SshSecretChange::Keep | SshSecretChange::Clear => None,
        SshSecretChange::Set(secret) => {
            encrypt_secret(id, non_empty_secret(secret).as_ref()).await?
        }
    };
    require_password_if_needed(draft.auth_method, encrypted_secret.is_some())?;

    let target_changed = existing.server.host != connection.host
        || existing.server.port != connection.port;
    let host_key_fingerprint = match connection.host_key_fingerprint {
        Some(fingerprint)
            if target_changed
                && existing.server.host_key_fingerprint.as_ref()
                    == Some(&fingerprint) =>
        {
            None
        }
        other => other,
    };

    let record = SshServerRecord {
        server: SshServer {
            name,
            host: connection.host,
            port: connection.port,
            username: connection.username,
            auth_method: draft.auth_method,
            private_key_path: connection.private_key_path,
            has_secret: encrypted_secret.is_some(),
            host_key_fingerprint,
            remote_root,
            capabilities: draft.capabilities.or(if target_changed {
                None
            } else {
                existing.server.capabilities
            }),
            join_address,
            game_version,
            loader,
            loader_version,
            modified: Utc::now(),
            ..existing.server
        },
        encrypted_secret,
    };
    if !ssh_servers::update(&record, &state.pool).await? {
        return Err(not_found(id));
    }
    SshSessions::global().forget(id).await;
    Ok(record.server)
}

#[tracing::instrument]
pub async fn delete(id: &str) -> crate::Result<()> {
    let state = State::get().await?;
    if !ssh_servers::delete(id, &state.pool).await? {
        return Err(not_found(id));
    }
    SshSessions::global().forget(id).await;
    crate::api::ssh_backups::remove_files(&state, id).await;
    Ok(())
}

/// Stores `fingerprint` as the trusted host key of a saved server. This is
/// also how a changed key is accepted after the user has verified it.
#[tracing::instrument]
pub async fn trust_host_key(
    id: &str,
    fingerprint: &str,
) -> crate::Result<SshServer> {
    let state = State::get().await?;
    let fingerprint = parse_fingerprint(fingerprint)?;
    if !ssh_servers::set_host_key_fingerprint(id, &fingerprint, &state.pool)
        .await?
    {
        return Err(not_found(id));
    }
    SshSessions::global().forget(id).await;
    require(id).await
}

/// Tests unsaved fields. When `server_id` is given and the secret is
/// [`SshSecretChange::Keep`], the stored secret is used. A successful test of
/// the saved server's own host, port and username also records the
/// capabilities it reports.
#[tracing::instrument(skip(draft))]
pub async fn test_connection(
    server_id: Option<&str>,
    draft: SshServerDraft,
) -> crate::Result<SshConnectionTest> {
    let state = State::get().await?;
    let connection = validate_connection(&draft)?;
    let existing = match server_id {
        Some(id) => Some(load_record(&state, id).await?),
        None => None,
    };

    let secret = match draft.secret {
        SshSecretChange::Set(secret) => non_empty_secret(secret),
        SshSecretChange::Clear => None,
        SshSecretChange::Keep => match &existing {
            Some(existing)
                if existing.server.auth_method == draft.auth_method =>
            {
                decrypt_stored_secret(existing).await?
            }
            _ => None,
        },
    };
    let tests_saved_target = existing.as_ref().is_some_and(|existing| {
        existing.server.host == connection.host
            && existing.server.port == connection.port
            && existing.server.username == connection.username
    });

    let known = existing
        .as_ref()
        .filter(|_| tests_saved_target)
        .and_then(|existing| existing.server.capabilities);
    let result = run_connection_test(
        connection_params(connection, draft.auth_method, secret)?,
        known,
    )
    .await?;

    if let (
        Some(existing),
        true,
        SshConnectionTest::Success { capabilities, .. },
    ) = (&existing, tests_saved_target, &result)
    {
        ssh_servers::set_capabilities(
            &existing.server.id,
            *capabilities,
            &state.pool,
        )
        .await?;
        SshSessions::global()
            .retry_connect(&existing.server.id)
            .await;
    }
    Ok(result)
}

fn saved_connection_params(
    record: &SshServerRecord,
    secret: Option<SecretString>,
) -> crate::Result<SshConnectionParams> {
    let server = &record.server;
    connection_params(
        ValidatedConnection {
            host: server.host.clone(),
            port: server.port,
            username: server.username.clone(),
            private_key_path: server.private_key_path.clone(),
            host_key_fingerprint: server.host_key_fingerprint.clone(),
        },
        server.auth_method,
        secret,
    )
}

/// Connects to a saved server and opens SFTP in its remote root. Used by the
/// session manager; an untrusted host key is an error, since nothing may be
/// sent to a server whose identity is not pinned. What the host offers is
/// asked only when it has never been found out.
pub(crate) async fn connect_sftp(id: &str) -> crate::Result<SftpClient> {
    let state = State::get().await?;
    let record = load_record(&state, id).await?;

    let secret = decrypt_stored_secret(&record).await?;
    let connection = Arc::new(
        SshConnection::connect(saved_connection_params(&record, secret)?)
            .await?,
    );
    if record.server.capabilities.is_none() {
        let probed = connection.probe_capabilities(None).await;
        if let Err(error) =
            ssh_servers::set_capabilities(id, probed, &state.pool).await
        {
            tracing::warn!("could not keep what {id} allows: {error}");
        }
    }
    match SftpClient::open(connection.clone(), &record.server.remote_root).await
    {
        Ok(client) => Ok(client),
        Err(error) => {
            connection.disconnect().await;
            Err(error)
        }
    }
}

/// The file that remembers which cached icon file a saved server last had.
fn icon_pointer(state: &State, id: &str) -> PathBuf {
    state
        .directories
        .caches_dir()
        .join("icons")
        .join(format!("ssh-server-{id}.txt"))
}

async fn remember_icon(state: &State, id: &str, icon: Option<&str>) {
    let pointer = icon_pointer(state, id);
    let result = match icon {
        Some(path) => {
            if let Some(folder) = pointer.parent()
                && let Err(error) = tokio::fs::create_dir_all(folder).await
            {
                tracing::warn!("could not create the icon cache: {error}");
                return;
            }
            tokio::fs::write(&pointer, path).await
        }
        None => match tokio::fs::remove_file(&pointer).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error)
            }
            _ => Ok(()),
        },
    };
    if let Err(error) = result {
        tracing::warn!("could not remember the icon of {id}: {error}");
    }
}

/// The icon the server had when it was last read with [`icon`], without
/// connecting to it. `None` when it was never read or had none.
#[tracing::instrument]
pub async fn cached_icon(id: &str) -> crate::Result<Option<String>> {
    let state = State::get().await?;
    load_record(&state, id).await?;
    let Ok(path) = tokio::fs::read_to_string(icon_pointer(&state, id)).await
    else {
        return Ok(None);
    };
    Ok(tokio::fs::try_exists(&path)
        .await
        .unwrap_or(false)
        .then_some(path))
}

/// Reads `server-icon.png` from the server folder of a saved server and
/// stores it in the app's icon cache, returning the cached file path. The
/// path is remembered for [`cached_icon`].
///
/// Returns `None` when the server has no readable icon of a sensible size.
/// An untrusted host key is an error.
#[tracing::instrument]
pub async fn icon(id: &str) -> crate::Result<Option<String>> {
    let icon = read_icon(id).await?;
    if let Ok(state) = State::get().await {
        remember_icon(&state, id, icon.as_deref()).await;
    }
    Ok(icon)
}

async fn read_icon(id: &str) -> crate::Result<Option<String>> {
    let read = crate::api::ssh_files::read_bytes_limited(
        id,
        SERVER_ICON_FILE_NAME,
        MAX_SERVER_ICON_BYTES,
    )
    .await;

    match read {
        Ok(bytes) => {
            Ok(Some(crate::api::instance::cache_icon_bytes(bytes).await?))
        }
        Err(error) => match error.downcast_ref::<ErrorKind>() {
            Some(
                ErrorKind::SshPathNotFound(_)
                | ErrorKind::SshPermissionDenied(_)
                | ErrorKind::SshFileTooLarge { .. }
                | ErrorKind::SshInvalidPath(_),
            ) => Ok(modpack_icon(id).await),
            _ => Err(error),
        },
    }
}

/// The icon of the modpack the server is linked to, which the server shows
/// when its folder has no icon of its own. Any failure leaves the default.
async fn modpack_icon(id: &str) -> Option<String> {
    let state = State::get().await.ok()?;
    let record = load_record(&state, id).await.ok()?;
    let link = record.server.modpack?;
    let url = crate::api::ssh_content::modpack_icon_url(&state, &link).await?;
    let path = crate::api::instance::cache_remote_icon(&url).await.ok()?;
    Some(path.to_string_lossy().into_owned())
}
