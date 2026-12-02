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
mod list;
mod modpack;
mod platform;
mod refresh;
mod share;

#[cfg(test)]
mod payload_tests;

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
pub use self::list::{ListMode, list};
pub(crate) use self::modpack::modpack_icon_url;
pub use self::modpack::{
    ModpackInstallReport, ModpackInstallRequest, ModpackSourceRequest,
    ReplaceContent, install_modpack, unlink_modpack,
};
pub(crate) use self::platform::{
    note_platform_change, reassert_manifest, sync_platform,
};
pub(crate) use self::refresh::level_name;
pub use self::share::{
    ExportRequest, ImportReport, ImportRequest, PackExportCandidate,
    export_candidates, export_pack, import_pack, preview_pack,
};
pub use crate::ssh::content::model::{ContentKind, Side};
pub use crate::ssh::content::pack::PackPreview;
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
    /// The folder of the world, where data packs live.
    pub level_name: String,
    /// The revision of the manifest on this computer.
    pub revision: u64,
}
