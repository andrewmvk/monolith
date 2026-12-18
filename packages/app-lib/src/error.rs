//! Theseus error type
use crate::data::ModLoader;
use crate::state::MinecraftAuthenticationError;
use crate::util;
use crate::util::io::IOError;
use crate::util::jre::JREError;
use async_tungstenite::tungstenite;
use data_url::DataUrlError;
use hickory_resolver::net::NetError;
use serde::{Deserialize, Serialize};
use sqlx::migrate::MigrateError;
use std::path::StripPrefixError;
use std::time::Duration;
use zip::result::ZipError;

#[derive(Serialize, Deserialize, Debug, thiserror::Error)]
#[error("{}", self.message())]
pub struct LabrinthError {
    pub error: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

impl LabrinthError {
    /// Prefers the most specific validation detail over the generic description.
    fn message(&self) -> &str {
        self.details
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .and_then(|details| {
                details
                    .iter()
                    .rev()
                    .filter_map(serde_json::Value::as_str)
                    .find(|message| !message.trim().is_empty())
            })
            .unwrap_or(&self.description)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SharedInstanceUnavailableReason {
    Deleted,
    AccessRevoked,
    Quarantined,
}

impl std::fmt::Display for SharedInstanceUnavailableReason {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Deleted => write!(fmt, "deleted"),
            Self::AccessRevoked => write!(fmt, "access_revoked"),
            Self::Quarantined => write!(fmt, "quarantined"),
        }
    }
}

#[derive(thiserror::Error, Debug)]
pub enum ErrorKind {
    #[error("pack sync inputs changed during preparation")]
    PackSyncChanged,

    #[error("filesystem error: {0}")]
    FSError(String),

    #[error("serialization error (INI): {0}")]
    INIError(#[from] serde_ini::de::Error),

    #[error("serialization error (JSON): {0}")]
    JSONError(#[from] serde_json::Error),

    #[error("serialization error (NBT): {0}")]
    NBTError(#[from] quartz_nbt::io::NbtIoError),

    #[error("NBT data structure error: {0}")]
    NBTReprError(#[from] quartz_nbt::NbtReprError),

    #[error("serialization error (websocket): {0}")]
    WebsocketSerializationError(
        #[from] ariadne::networking::serialization::SerializationError,
    ),

    #[error("error parsing UUID: {0}")]
    UUIDError(#[from] uuid::Error),

    #[error("error parsing URL: {0}")]
    URLError(#[from] url::ParseError),

    #[error("unable to read {0} from any source")]
    NoValueFor(String),

    #[error("metadata error: {0}")]
    MetadataError(#[from] anyhow::Error),

    #[error("I/O error: {0}")]
    IOError(#[from] util::io::IOError),

    #[error("I/O (std) error: {0}")]
    StdIOError(#[from] std::io::Error),

    #[error("launcher error: {0}")]
    LauncherError(String),

    #[error("error fetching URL: {0}")]
    FetchError(#[from] reqwest::Error),

    #[error("too many API errors, try again in {0} minutes")]
    ApiIsDownError(u32),

    #[error("too many requests, retry in {}", format_duration(*.retry_in))]
    RateLimited { retry_in: Duration },

    #[error("websocket error: {0}")]
    WSError(#[from] async_tungstenite::tungstenite::Error),

    #[error("websocket closed before {0} could be received")]
    WSClosedError(String),

    #[error("incorrect SHA1 hash for download: {0} != {1}")]
    HashError(String, String),

    #[error("regex error: {0}")]
    RegexError(#[from] regex::Error),

    #[error("paths stored in the database need to be valid UTF-8: {0}")]
    UTFError(std::path::PathBuf),

    #[error("invalid input: {0}")]
    InputError(String),

    #[error("shared instance unavailable: {0}")]
    SharedInstanceUnavailable(SharedInstanceUnavailableReason),

    #[error("shared instances api request failed")]
    SharedInstancesApiError,

    #[error("you are not allowed to share {0}")]
    SharedInstanceFileNotAllowed(String),

    #[error(
        "a newer version of this shared instance was pushed from another Modrinth App installation"
    )]
    SharedInstanceOwnerBehind,

    #[error(
        "you have reached the maximum number of shared instances you can own"
    )]
    SharedInstanceLimitReached,

    #[error("join handle error: {0}")]
    JoinError(#[from] tokio::task::JoinError),

    #[error("recv error: {0}")]
    RecvError(#[from] tokio::sync::oneshot::error::RecvError),

    #[error("error acquiring semaphore: {0}")]
    AcquireError(#[from] tokio::sync::AcquireError),

    #[error("instance {0} is not managed by the app")]
    UnmanagedInstanceError(String),

    #[error("not logged in")]
    NotLoggedIn,

    #[error("JRE error: {0}")]
    JREError(#[from] crate::util::jre::JREError),

    #[error("error parsing date: {0}")]
    ChronoParseError(#[from] chrono::ParseError),

    #[error("event error: {0}")]
    EventError(#[from] crate::event::EventError),

    #[error("zip error: {0}")]
    ZipError(#[from] ZipError),

    #[error("file watching error: {0}")]
    NotifyError(#[from] notify::Error),

    #[error("error stripping prefix: {0}")]
    StripPrefixError(#[from] std::path::StripPrefixError),

    #[cfg(feature = "tauri")]
    #[error("Tauri error: {0}")]
    TauriError(#[from] tauri::Error),

    #[error("error interacting with database: {0}")]
    Sqlx(#[from] sqlx::Error),

    #[error("error while applying migrations: {0}")]
    SqlxMigrate(#[from] sqlx::migrate::MigrateError),

    #[error("error resolving DNS: {0}")]
    DNSError(#[from] NetError),

    #[error("an online profile for {user_name} is not available")]
    OnlineMinecraftProfileUnavailable { user_name: String },

    #[error("invalid data URL: {0}")]
    InvalidDataUrl(#[from] DataUrlError),

    #[error("invalid data URL: {0}")]
    InvalidDataUrlBase64(#[from] data_url::forgiving_base64::InvalidBase64),

    #[error("invalid PNG")]
    InvalidPng,

    #[error("invalid PNG: {0}")]
    PngDecodingError(#[from] png::DecodingError),

    #[error("PNG encoding error: {0}")]
    PngEncodingError(#[from] png::EncodingError),

    #[error(
        "a skin texture must have a dimension of either 64x64 or 64x32 pixels"
    )]
    InvalidSkinTexture,

    #[cfg(windows)]
    #[error("Windows error: {0}")]
    WindowsError(#[from] windows_core::Error),

    #[error("zbus error: {0}")]
    ZbusError(#[from] zbus::Error),

    #[error("deserialization error: {0}")]
    DeserializationError(#[from] serde::de::value::Error),

    #[error("Discord IPC error: {0}")]
    DiscordRichPresenceError(#[from] discord_rich_presence::error::Error),

    #[error("login canceled")]
    LoginCanceled,

    #[error("no loader version selected for {}", .loader.as_str())]
    NoLoaderVersion { loader: ModLoader },

    #[error("failed to fetch player profile")]
    NoMinecraftProfile,

    #[error(
        "offline usernames must be 3 to 16 characters long and only contain letters, numbers and underscores"
    )]
    InvalidOfflineUsername,

    #[error("offline accounts cannot use Minecraft skins or capes")]
    OfflineAccountUnsupported,

    #[error("moving app directory")]
    DirectoryMoveFailed,

    #[error(
        "not enough space: the destination needs at least {required} bytes plus working space for the app-directory move"
    )]
    NotEnoughSpace { required: u64 },

    #[error("{0}")]
    ContentStoreError(String),

    #[error("{0}")]
    InvalidPack(InvalidPack),

    #[error("invalid SSH server {field}: {reason}")]
    SshInvalidInput {
        field: &'static str,
        reason: &'static str,
    },

    #[error("SSH server not found: {0}")]
    SshServerNotFound(String),

    #[error("could not connect to the SSH server: {0}")]
    SshConnectionFailed(String),

    #[error(
        "the server presented a host key that has not been trusted yet ({fingerprint})"
    )]
    SshHostKeyUnknown { fingerprint: String },

    #[error(
        "the host key of this server changed (trusted {expected}, server presented {actual}); someone may be intercepting the connection"
    )]
    SshHostKeyChanged { expected: String, actual: String },

    #[error("the server rejected the credentials")]
    SshAuthFailed,

    #[error("no password is saved for this SSH server")]
    SshSecretMissing,

    #[error(
        "the saved SSH credentials cannot be decrypted on this device; enter them again"
    )]
    SshSecretUnreadable,

    #[error("could not read the private key file: {0}")]
    SshKeyFileUnreadable(String),

    #[error("the private key is encrypted and needs a passphrase")]
    SshKeyPassphraseRequired,

    #[error("the private key is invalid or the passphrase is wrong")]
    SshKeyInvalid,

    #[error("the server does not provide SFTP")]
    SshSftpUnavailable,

    #[error("the connection to the server was lost")]
    SshDisconnected,

    #[error("{0} was not found on the server")]
    SshPathNotFound(String),

    #[error("the server denied access to {0}")]
    SshPermissionDenied(String),

    #[error("{0} already exists on the server")]
    SshPathExists(String),

    #[error("{0} is not a folder")]
    SshNotADirectory(String),

    #[error("the server has no space left or the account is over its quota")]
    SshNoSpace,

    #[error("invalid path: {0}")]
    SshInvalidPath(&'static str),

    #[error("the file is too large to open ({size} bytes, the limit is {max})")]
    SshFileTooLarge { size: u64, max: u64 },

    #[error("the file is not valid UTF-8 text")]
    SshNotUtf8,

    #[error("the transfer was cancelled")]
    SshCancelled,

    #[error("the server reported an SFTP error: {0}")]
    SshSftpFailed(String),

    #[error("could not access the local file: {0}")]
    SshLocalFile(String),

    #[error("could not read the archive: {0}")]
    SshArchiveInvalid(String),

    #[error(
        "RCON is not enabled on this server; set enable-rcon=true and an rcon.password in server.properties"
    )]
    SshRconDisabled,

    #[error("the server rejected the RCON password")]
    SshRconAuthFailed,

    #[error("could not reach the RCON port of the server: {0}")]
    SshRconUnreachable(String),

    #[error(
        "the SSH host does not allow port forwarding, which RCON needs to stay encrypted, and its RCON port cannot be reached directly on a local network"
    )]
    SshRconTunnelRefused,

    #[error("the RCON command failed: {0}")]
    SshRconFailed(String),

    #[error("{0} cannot be installed from here")]
    SshInstallUnsupported(String),

    #[error("there is no server download for {0}")]
    SshInstallUnavailable(String),

    #[error(
        "the downloaded server file is damaged: its {algorithm} checksum does not match"
    )]
    SshInstallChecksum { algorithm: &'static str },

    #[error("this server does not allow commands or a terminal")]
    SshShellUnavailable,

    #[error("this SSH account was not allowed to run commands")]
    SshExecUnavailable,

    #[error("the command did not finish within {seconds} seconds{}", output_suffix(.output))]
    SshExecTimedOut { seconds: u64, output: String },

    #[error("the command failed with exit status {code}{}", output_suffix(.output))]
    SshCommandFailed { code: u32, output: String },

    #[error(
        "no start file was found in the server folder: add a start.sh, a run.sh or a server jar"
    )]
    SshStartFileMissing,

    #[error(
        "the folder only has the installer {installer}, which sets a server up and does not start one: run it, or add a start.sh, a run.sh or a server jar"
    )]
    SshStartInstallerOnly { installer: String },

    #[error("the server stopped right after it was started{}", output_suffix(.output))]
    SshServerStartFailed { output: String },

    #[error("the server did not start because its EULA is not accepted")]
    SshServerEulaNotAccepted,

    #[error("the server is running, so it has to be stopped first")]
    SshServerRunning,

    #[error(
        "the server is being set up from a modpack, so it cannot be started yet"
    )]
    SshServerInstalling,

    #[error("this SSH account cannot open a terminal")]
    SshPtyUnavailable,

    #[error("the terminal session has ended")]
    SshTerminalClosed,

    #[error(
        "CurseForge is not set up in this build; add MONOLITH_CURSEFORGE_URL to packages/app-lib/.env and rebuild"
    )]
    CurseForgeUnavailable,

    #[error("CurseForge refused access for this build")]
    CurseForgeKeyRejected,

    #[error("{0} was not found on CurseForge")]
    CurseForgeNotFound(String),

    #[error("CurseForge is limiting requests, try again in a moment")]
    CurseForgeRateLimited,

    #[error("CurseForge could not be reached: {0}")]
    CurseForgeRequest(String),

    #[error("{items} looks already installed")]
    SshContentDuplicate { items: String },

    #[error("needs manual download from CurseForge: {items}")]
    CurseForgeManualDownload { items: String },

    #[error(
        "the file downloaded from CurseForge is damaged: its {algorithm} checksum does not match"
    )]
    CurseForgeChecksum { algorithm: &'static str },

    #[error("{0}")]
    InviteInvalid(String),

    #[error("{0}")]
    InviteUpdateFailed(String),

    #[error("{0}")]
    InviteConfigReviewRequired(String),

    #[error("no change history was found for this modpack")]
    ModpackHistoryNotFound,

    #[error("{0}")]
    ModpackHistoryUnsupported(String),

    #[error("the pack this history started from is not available")]
    ModpackHistoryBaselineMissing,

    #[error("stop this instance before undoing a change")]
    ModpackHistoryInstanceRunning,

    #[error("the modpack change failed: {reason}. {}", apply_failed_outcome(.backup, *.restored))]
    ModpackHistoryApplyFailed {
        reason: String,
        backup: Option<String>,
        restored: bool,
    },
}

fn output_suffix(output: &str) -> String {
    if output.is_empty() {
        String::new()
    } else {
        format!(": {output}")
    }
}

fn apply_failed_outcome(backup: &Option<String>, restored: bool) -> String {
    match (backup, restored) {
        (Some(name), true) => {
            format!("The backup \"{name}\" was restored and nothing changed.")
        }
        (Some(name), false) => format!(
            "The backup \"{name}\" could not be restored. Restore it from the Backups tab."
        ),
        (None, _) => "No backup was needed.".to_owned(),
    }
}

#[derive(Debug, derive_more::Display)]
pub enum InvalidPack {
    #[display("only resource packs and data packs can be synced")]
    UnsupportedType,
    #[display("data pack syncing is currently disabled")]
    DataPacksDisabled,
    #[display("invalid pack file path")]
    InvalidPath,
    #[display("the pack is not registered")]
    NotRegistered,
    #[display("the pack's compatibility could not be verified")]
    UnverifiedCompatibility,
    #[display("choose a valid pack zip file")]
    NotZip,
    #[display("choose a pack zip containing pack.mcmeta")]
    MissingMetadata,
    #[display("the pack metadata is too large")]
    MetadataTooLarge,
    #[display("this file is not a pack of the selected type")]
    WrongType,
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration
        .as_secs()
        .saturating_add(u64::from(duration.subsec_nanos() > 0));
    let plural = |unit: u64| if unit == 1 { "" } else { "s" };

    if seconds <= 59 {
        return format!("{seconds} second{}", plural(seconds));
    }

    let minutes = seconds / 60;
    let rem_seconds = seconds % 60;

    if rem_seconds == 0 {
        return format!("{minutes} minutes");
    }

    format!(
        "{minutes} minute{} and {rem_seconds} second{}",
        plural(minutes),
        plural(rem_seconds)
    )
}

pub type Error = anyhow::Error;

impl ErrorKind {
    /// Whether an SSH operation that failed with this error fails again until
    /// the user changes something, so retrying it only adds load.
    pub fn is_permanent_ssh_failure(&self) -> bool {
        matches!(
            self,
            Self::SshHostKeyUnknown { .. }
                | Self::SshHostKeyChanged { .. }
                | Self::SshAuthFailed
                | Self::SshSecretMissing
                | Self::SshSecretUnreadable
                | Self::SshKeyFileUnreadable(_)
                | Self::SshKeyPassphraseRequired
                | Self::SshKeyInvalid
                | Self::SshSftpUnavailable
                | Self::SshServerNotFound(_)
                | Self::SshNotADirectory(_)
                | Self::SshPermissionDenied(_)
        )
    }

    fn code(&self) -> &'static str {
        match self {
            Self::SharedInstanceUnavailable(reason) => match reason {
                SharedInstanceUnavailableReason::Deleted => {
                    "shared_instance_deleted"
                }
                SharedInstanceUnavailableReason::AccessRevoked => {
                    "shared_instance_access_revoked"
                }
                SharedInstanceUnavailableReason::Quarantined => {
                    "shared_instance_quarantined"
                }
            },
            Self::SharedInstancesApiError => "shared_instances_api_error",
            Self::SharedInstanceFileNotAllowed(_) => {
                "shared_instance_file_not_allowed"
            }
            Self::SharedInstanceOwnerBehind => "shared_instance_owner_behind",
            Self::SharedInstanceLimitReached => "shared_instance_limit_reached",
            Self::HashError(_, _) => "hash_error",
            Self::LoginCanceled => "login_canceled",
            Self::NotLoggedIn => "not_logged_in",
            Self::NoLoaderVersion { .. } => "no_loader_version",
            Self::NoMinecraftProfile => "minecraft_auth_no_profile",
            Self::InvalidOfflineUsername => "offline_account_invalid_username",
            Self::OfflineAccountUnsupported => "offline_account_unsupported",
            Self::SshInvalidInput { .. } => "ssh_invalid_input",
            Self::SshServerNotFound(_) => "ssh_server_not_found",
            Self::SshConnectionFailed(_) => "ssh_connection_failed",
            Self::SshHostKeyUnknown { .. } => "ssh_host_key_unknown",
            Self::SshHostKeyChanged { .. } => "ssh_host_key_changed",
            Self::SshAuthFailed => "ssh_auth_failed",
            Self::SshSecretMissing => "ssh_secret_missing",
            Self::SshSecretUnreadable => "ssh_secret_unreadable",
            Self::SshKeyFileUnreadable(_) => "ssh_key_file_unreadable",
            Self::SshKeyPassphraseRequired => "ssh_key_passphrase_required",
            Self::SshKeyInvalid => "ssh_key_invalid",
            Self::SshSftpUnavailable => "ssh_sftp_unavailable",
            Self::SshDisconnected => "ssh_disconnected",
            Self::SshPathNotFound(_) => "ssh_path_not_found",
            Self::SshPermissionDenied(_) => "ssh_permission_denied",
            Self::SshPathExists(_) => "ssh_path_exists",
            Self::SshNotADirectory(_) => "ssh_not_a_directory",
            Self::SshNoSpace => "ssh_no_space",
            Self::SshInvalidPath(_) => "ssh_invalid_path",
            Self::SshFileTooLarge { .. } => "ssh_file_too_large",
            Self::SshNotUtf8 => "ssh_not_utf8",
            Self::SshCancelled => "ssh_cancelled",
            Self::SshSftpFailed(_) => "ssh_sftp_failed",
            Self::SshLocalFile(_) => "ssh_local_file",
            Self::SshArchiveInvalid(_) => "ssh_archive_invalid",
            Self::SshRconDisabled => "ssh_rcon_disabled",
            Self::SshRconAuthFailed => "ssh_rcon_auth_failed",
            Self::SshRconUnreachable(_) => "ssh_rcon_unreachable",
            Self::SshRconTunnelRefused => "ssh_rcon_tunnel_refused",
            Self::SshRconFailed(_) => "ssh_rcon_failed",
            Self::SshInstallUnsupported(_) => "ssh_install_unsupported",
            Self::SshInstallUnavailable(_) => "ssh_install_unavailable",
            Self::SshInstallChecksum { .. } => "ssh_install_checksum",
            Self::SshShellUnavailable => "ssh_shell_unavailable",
            Self::SshExecUnavailable => "ssh_exec_unavailable",
            Self::SshExecTimedOut { .. } => "ssh_exec_timed_out",
            Self::SshCommandFailed { .. } => "ssh_command_failed",
            Self::SshStartFileMissing => "ssh_start_file_missing",
            Self::SshStartInstallerOnly { .. } => "ssh_start_installer_only",
            Self::SshServerStartFailed { .. } => "ssh_server_start_failed",
            Self::SshServerEulaNotAccepted => "ssh_server_eula_not_accepted",
            Self::SshServerRunning => "ssh_server_running",
            Self::SshServerInstalling => "ssh_server_installing",
            Self::SshPtyUnavailable => "ssh_pty_unavailable",
            Self::SshTerminalClosed => "ssh_terminal_closed",
            Self::CurseForgeUnavailable => "curseforge_unavailable",
            Self::CurseForgeKeyRejected => "curseforge_key_rejected",
            Self::CurseForgeNotFound(_) => "curseforge_not_found",
            Self::CurseForgeRateLimited => "curseforge_rate_limited",
            Self::CurseForgeRequest(_) => "curseforge_request",
            Self::SshContentDuplicate { .. } => "ssh_content_duplicate",
            Self::CurseForgeManualDownload { .. } => {
                "curseforge_manual_download"
            }
            Self::CurseForgeChecksum { .. } => "curseforge_checksum",
            Self::InviteInvalid(_) => "invite_invalid",
            Self::InviteUpdateFailed(_) => "invite_update_failed",
            Self::InviteConfigReviewRequired(_) => {
                "invite_config_review_required"
            }
            Self::ModpackHistoryNotFound => "modpack_history_not_found",
            Self::ModpackHistoryUnsupported(_) => "modpack_history_unsupported",
            Self::ModpackHistoryBaselineMissing => {
                "modpack_history_baseline_missing"
            }
            Self::ModpackHistoryInstanceRunning => {
                "modpack_history_instance_running"
            }
            Self::ModpackHistoryApplyFailed { .. } => {
                "modpack_history_apply_failed"
            }
            Self::LauncherError(_) => "launcher_error",
            Self::JREError(_) => "java_error",
            Self::NoValueFor(_) | Self::MetadataError(_) => "metadata_error",
            Self::FetchError(_)
            | Self::ApiIsDownError(_)
            | Self::WSError(_)
            | Self::WSClosedError(_)
            | Self::DNSError(_)
            | Self::RateLimited { .. } => "network_error",
            Self::ZipError(_) => "archive_error",
            Self::DeserializationError(_) | Self::StripPrefixError(_) => {
                "path_error"
            }
            Self::FSError(_)
            | Self::IOError(_)
            | Self::StdIOError(_)
            | Self::UTFError(_) => "filesystem_error",
            Self::INIError(_) | Self::JSONError(_) => "parse_error",
            Self::Sqlx(_) | Self::SqlxMigrate(_) => "database_error",
            _ => "internal_error",
        }
    }
}

pub(crate) fn input_error(message: impl Into<String>) -> Error {
    ErrorKind::InputError(message.into()).into()
}

/// `downcast_ref` stops at the outermost kind, so this also yields kinds
/// further down the chain.
pub fn error_kinds(error: &Error) -> impl Iterator<Item = &ErrorKind> {
    error
        .downcast_ref::<ErrorKind>()
        .into_iter()
        .chain(error.chain().filter_map(|cause| cause.downcast_ref()))
}

pub fn error_code(error: &Error) -> &'static str {
    let permission_denied = error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|error| {
            error.kind() == std::io::ErrorKind::PermissionDenied
        })
    });

    if error_kinds(error)
        .any(|kind| matches!(kind, ErrorKind::DirectoryMoveFailed))
    {
        if error_kinds(error)
            .any(|kind| matches!(kind, ErrorKind::NotEnoughSpace { .. }))
        {
            "directory_move_no_space"
        } else if permission_denied {
            "directory_move_permission_denied"
        } else {
            "directory_move_failed"
        }
    } else if permission_denied {
        "permission_denied"
    } else if let Some(kind) = error.downcast_ref::<ErrorKind>() {
        kind.code()
    } else if let Some(error) =
        error.downcast_ref::<MinecraftAuthenticationError>()
    {
        error.code()
    } else if error.is::<LabrinthError>() {
        "api_error"
    } else if error.is::<reqwest::Error>()
        || error.is::<tungstenite::Error>()
        || error.is::<NetError>()
    {
        "network_error"
    } else if error.is::<JREError>() {
        "java_error"
    } else if error.is::<ZipError>() {
        "archive_error"
    } else if error.is::<serde::de::value::Error>()
        || error.is::<StripPrefixError>()
    {
        "path_error"
    } else if error.is::<IOError>() || error.is::<std::io::Error>() {
        "filesystem_error"
    } else if error.is::<serde_ini::de::Error>()
        || error.is::<serde_json::Error>()
    {
        "parse_error"
    } else if error.is::<sqlx::Error>() || error.is::<MigrateError>() {
        "database_error"
    } else {
        "internal_error"
    }
}

pub type Result<T> = core::result::Result<T, Error>;
