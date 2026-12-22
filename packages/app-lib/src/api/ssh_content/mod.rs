//! The content of saved SSH servers: the mods, plugins and data packs found
//! over SFTP, the flags that say which side each is meant for, and how they
//! are found, installed and updated through Modrinth.
//!
//! Paths are POSIX paths relative to the server's remote root. The path of
//! a piece of content is the path its file has when it is active, so it does
//! not change when the content is disabled.
mod change;
mod curseforge;
mod identify;
mod install;
mod invite;
mod invite_base;
mod invite_config;
mod list;
mod modpack;
mod modpack_history;
mod modpack_history_sync;
mod modpack_update;
mod platform;
mod refresh;
mod requires;
mod run_logs;
mod share;

use crate::state::{
    ContentItemOwner, ContentItemProject, ContentItemVersion,
    VersionEnvironment,
};
use serde::Serialize;

pub use self::change::{delete, set_enabled, set_sides};
pub use self::install::{
    InstallItem, ResolveRequest, UpdateItem, add_files, install, resolve,
    update,
};
pub use self::invite::{
    InviteExport, InviteState, PublishReport, create_invite, invite_state,
    publish_update, stage_own_invite,
};
#[cfg(test)]
pub(crate) use self::invite_config::{config_paths, read_bundle};
pub use self::invite_config::{config_sharing, set_config_sharing};
pub use self::list::{ListMode, list};
pub(crate) use self::modpack::modpack_icon_url;
pub use self::modpack::{
    ModpackInstallReport, ModpackInstallRequest, ModpackSourceRequest,
    install_modpack, unlink_modpack, update_modpack,
};
pub(crate) use self::modpack::{
    Prepared, fetch_linked_pack, linked_modpack, prepare, prepare_modrinth,
    read_pack,
};
pub(crate) use self::modpack_history::SshWorkspace;
#[cfg(test)]
pub(crate) use self::modpack_history::content_items as ssh_content_items;
pub(crate) use self::modpack_history_sync::sync_history;
#[cfg(test)]
pub(crate) use self::modpack_history_sync::{SIDECAR_PATH, read_sidecar};
pub(crate) use self::modpack_update::{
    ModpackMarks, ServerUpdateRun, apply_steps_to_server, run_server_update,
};
#[cfg(test)]
pub(crate) use self::modpack_update::{
    SafetyBackup, SafetyNet, SafetyPlan, ServerEnv, apply_server_steps,
    change_with_safety, create_safety_backup, restore_safety_backup,
    touched_server_paths,
};
pub(crate) use self::platform::sync_platform;
pub(crate) use self::share::ALLOWED_DOWNLOAD_PREFIXES;
pub use self::share::{
    ExportRequest, PackExportCandidate, export_candidates, export_pack,
    preview_pack,
};
pub use crate::ssh::content::model::{ContentKind, Side};
pub use crate::ssh::content::pack::{LeftOut, LeftOutReason, PackPreview};
pub use crate::ssh::sftp::{ProgressCallback, TransferProgress};
pub use modrinth_content_management::ResolveContentPlan;

/// One piece of content on a server, as the content tab shows it.
#[derive(Debug, Clone, Serialize)]
pub struct SshContentItem {
    pub path: String,
    /// The file's name when it is active.
    pub file_name: String,
    pub kind: ContentKind,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: u64,
    pub side: Side,
    /// The user chose the side, so it is not derived from the project.
    pub side_locked: bool,
    /// Whether the content is switched on at all.
    pub enabled: bool,
    /// Whether the file is active on the server.
    pub server_enabled: bool,
    /// Whether the content is part of the pack players download.
    pub player_enabled: bool,
    pub source: String,
    /// The project the content is known as, with a `cf:` prefix for
    /// CurseForge. Set even when the site could not be asked about it.
    pub project_id: Option<String>,
    /// The projects the content needs, as its version said when it was
    /// installed. Empty when that is not known.
    pub requires: Vec<String>,
    pub project: Option<ContentItemProject>,
    pub version: Option<ContentItemVersion>,
    pub owner: Option<ContentItemOwner>,
    pub environment: Option<VersionEnvironment>,
    pub has_update: bool,
    pub update_version_id: Option<String>,
    /// What the file says about itself, for content that is not on Modrinth.
    pub embedded_name: Option<String>,
    pub embedded_version: Option<String>,
    /// The file's own icon as a data URL.
    pub embedded_icon: Option<String>,
    /// The content came with the modpack the server is linked to.
    pub from_modpack: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SshContent {
    pub items: Vec<SshContentItem>,
    pub modpack: Option<SshContentModpack>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SshContentModpack {
    pub name: String,
    pub version: Option<String>,
}
