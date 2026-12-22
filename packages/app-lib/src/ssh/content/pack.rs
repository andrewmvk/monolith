//! Sharing the content of a server as a Modrinth modpack (`.mrpack`) and
//! reading one back.
//!
//! The side flags map onto the per-file `env` of the pack: content for the
//! server only is `client: unsupported`, content for players only is
//! `server: unsupported`. Files that are not on Modrinth travel inside the
//! archive, in `overrides/`, `server-overrides/` or `client-overrides/`
//! depending on their side. Everything here is pure; [`super::pack_io`] does
//! the transfers.
use super::model::{ContentKind, EntryState, Side, actual_path, file_name};
use super::reconcile::Entry;
use crate::api::instance::ExportSelection;
use crate::api::pack::install_from::{
    EnvType, PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::api::pack::install_mrpack::MrpackZipEntry;
use crate::error::input_error;
use crate::invite::manifest::InviteManifest;
use crate::ssh::remote_path::validate_entry_name;
use crate::state::ssh_content::ContentRow;
use crate::state::{ModLoader, SideType};
use path_util::SafeRelativeUtf8UnixPathBuf;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

pub const INDEX_ENTRY: &str = "modrinth.index.json";
const FORMAT_VERSION: i32 = 1;
const OVERRIDES: &str = "overrides";
const SERVER_OVERRIDES: &str = "server-overrides";
const CLIENT_OVERRIDES: &str = "client-overrides";

/// Folders at the top of the server that are never shared or imported:
/// the manifest of Monolith, credentials, tooling state and what the server
/// regenerates by itself.
const HIDDEN_ROOTS: [&str; 11] = [
    ".monolith",
    ".ssh",
    ".git",
    ".gnupg",
    ".cache",
    ".fabric",
    "logs",
    "crash-reports",
    "cache",
    "libraries",
    "versions",
];

/// Folders whose files go into `overrides/`, because players need them too.
const SHARED_ROOTS: [&str; 3] = ["config", "defaultconfigs", "kubejs"];

/// How many bytes an invite carries at most, whatever it is asked to carry.
pub const INVITE_CARRY_LIMIT: u64 = 10 * 1024 * 1024;

/// Folders of a server that hold content, which an invite never carries:
/// players get it from the site that hosts it.
const CONTENT_ROOTS: [&str; 5] = [
    "mods",
    "plugins",
    "resourcepacks",
    "shaderpacks",
    "datapacks",
];

/// Folders of `kubejs` that are generated or only used by the server, so
/// players have no use for what is in them.
const KUBEJS_SERVER_FOLDERS: [&str; 6] = [
    "server_scripts",
    "data",
    "exported",
    "probe",
    "cache",
    "local",
];

/// Extensions of files that mods and the game write by themselves.
const GENERATED_EXTENSIONS: [&str; 5] = ["log", "tmp", "lock", "bak", "old"];

/// File types that are never copied as extra files: they would run on the
/// server or its host.
pub(crate) const EXECUTABLE_EXTENSIONS: [&str; 9] =
    ["jar", "sh", "bat", "cmd", "ps1", "exe", "dll", "so", "py"];

/// File types allowed directly in the top folder of the server.
const ROOT_FILE_EXTENSIONS: [&str; 8] = [
    "properties",
    "json",
    "yml",
    "yaml",
    "toml",
    "txt",
    "cfg",
    "conf",
];

/// The path a piece of content has in a pack, given the path its file has
/// on the server when active.
pub fn pack_path(kind: ContentKind, active_path: &str) -> String {
    format!("{}/{}", kind.pack_folder(), file_name(active_path))
}

/// What a path inside a pack is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackPath {
    Content {
        kind: ContentKind,
        /// The file name when active.
        file_name: String,
        disabled: bool,
    },
    Other,
}

/// Tells content from other files by where it sits: `mods/*.jar`,
/// `plugins/*.jar`, `<world>/datapacks/*.zip` or `datapacks/*.zip`,
/// `resourcepacks/*.zip` and `shaderpacks/*.zip`.
pub fn classify(path: &str) -> PackPath {
    let segments: Vec<&str> = path.split('/').collect();
    let (kind, name) = match segments.as_slice() {
        ["mods", name] => (ContentKind::Mod, *name),
        ["plugins", name] => (ContentKind::Plugin, *name),
        ["resourcepacks", name] => (ContentKind::ResourcePack, *name),
        ["shaderpacks", name] => (ContentKind::Shader, *name),
        ["datapacks", name] | [_, "datapacks", name] => {
            (ContentKind::Datapack, *name)
        }
        _ => return PackPath::Other,
    };
    match kind.split_file_name(name) {
        Some((file_name, disabled)) => PackPath::Content {
            kind,
            file_name: file_name.to_owned(),
            disabled,
        },
        None => PackPath::Other,
    }
}

/// The `env` of a file for content meant for `side`.
pub fn env_for_side(side: Side) -> HashMap<EnvType, SideType> {
    let (client, server) = match side {
        Side::Both => (SideType::Required, SideType::Required),
        Side::Server => (SideType::Unsupported, SideType::Required),
        Side::Client => (SideType::Required, SideType::Unsupported),
    };
    HashMap::from([(EnvType::Client, client), (EnvType::Server, server)])
}

/// The side a file's `env` asks for. A file that says nothing, or that
/// neither side supports, is for both.
pub fn side_from_env(env: Option<&HashMap<EnvType, SideType>>) -> Side {
    let unsupported = |side: EnvType| {
        env.is_some_and(|env| env.get(&side) == Some(&SideType::Unsupported))
    };
    match (unsupported(EnvType::Client), unsupported(EnvType::Server)) {
        (true, false) => Side::Server,
        (false, true) => Side::Client,
        _ => Side::Both,
    }
}

fn override_root(side: Side) -> &'static str {
    match side {
        Side::Both => OVERRIDES,
        Side::Server => SERVER_OVERRIDES,
        Side::Client => CLIENT_OVERRIDES,
    }
}

fn first_segment(path: &str) -> &str {
    path.split('/').next().unwrap_or(path)
}

pub fn extension_of(path: &str) -> Option<String> {
    file_name(path)
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, extension)| extension.to_ascii_lowercase())
}

/// Whether a file that is not content may be copied between a server and a
/// pack. Hosts and credentials are never touched, nor anything that runs.
pub fn is_shareable_file(path: &str) -> bool {
    if path.is_empty() || HIDDEN_ROOTS.contains(&first_segment(path)) {
        return false;
    }
    let extension = extension_of(path);
    if extension
        .as_deref()
        .is_some_and(|extension| EXECUTABLE_EXTENSIONS.contains(&extension))
    {
        return false;
    }
    if path.contains('/') {
        return true;
    }
    extension.is_some_and(|extension| {
        ROOT_FILE_EXTENSIONS.contains(&extension.as_str())
    })
}

/// Whether a folder of the server may be looked into for files to share.
pub fn is_shareable_folder(path: &str) -> bool {
    !path.is_empty() && !HIDDEN_ROOTS.contains(&first_segment(path))
}

/// Whether `path` is where content lives, which an invite never carries.
pub fn is_content_path(path: &str) -> bool {
    CONTENT_ROOTS.contains(&first_segment(path))
        || path.split('/').any(|segment| segment == "datapacks")
        || matches!(classify(path), PackPath::Content { .. })
}

/// Whether `path` is somewhere an invite puts files or takes them away from
/// the modpack it is built on: a content folder or a folder players share.
pub fn is_invite_path(path: &str) -> bool {
    let root = first_segment(path);
    CONTENT_ROOTS.contains(&root) || SHARED_ROOTS.contains(&root)
}

/// Whether a file of the server is generated or only used by the server,
/// so players have no use for it.
pub fn is_generated_file(path: &str) -> bool {
    let mut segments = path.split('/');
    let in_server_folder = segments.next() == Some("kubejs")
        && segments
            .next()
            .is_some_and(|folder| KUBEJS_SERVER_FOLDERS.contains(&folder));
    in_server_folder
        || extension_of(path).is_some_and(|extension| {
            GENERATED_EXTENSIONS.contains(&extension.as_str())
        })
}

/// Where a file that is not content goes in the archive: players need the
/// configuration of mods, the rest only matters to the server.
pub fn extra_entry_name(path: &str) -> String {
    let root = if SHARED_ROOTS.contains(&first_segment(path)) {
        OVERRIDES
    } else {
        SERVER_OVERRIDES
    };
    format!("{root}/{path}")
}

/// A file of Modrinth that a pack can download instead of carrying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedFile {
    pub url: String,
    pub size: u32,
    pub sha1: String,
    pub sha512: String,
}

/// One piece of content of the server that goes into the pack.
#[derive(Debug, Clone)]
pub struct ExportItem {
    pub kind: ContentKind,
    /// The path of the file when active.
    pub path: String,
    /// The path of the file on the server now.
    pub remote_path: String,
    pub state: EntryState,
    pub size: u64,
    /// Set when the file is the one Modrinth hosts for this content, so the
    /// pack points to it instead of carrying it.
    pub hosted: Option<HostedFile>,
}

/// The content the selection includes, as the pack lays it out. `hosted`
/// tells which file Modrinth hosts for a row, if any.
pub fn select_items(
    entries: &[Entry],
    selection: &ExportSelection,
    hosted: impl Fn(&ContentRow) -> Option<HostedFile>,
) -> Vec<ExportItem> {
    entries
        .iter()
        .filter(|entry| {
            SafeRelativeUtf8UnixPathBuf::try_from(pack_path(
                entry.file.kind,
                &entry.file.path,
            ))
            .is_ok_and(|path| selection.is_included(&path))
        })
        .map(|entry| ExportItem {
            kind: entry.file.kind,
            path: entry.file.path.clone(),
            remote_path: entry.file.actual_path(),
            state: entry.row.state(),
            size: entry.file.size,
            hosted: hosted(&entry.row),
        })
        .collect()
}

/// A file that is not content, chosen by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraFile {
    /// The path on the server, relative to its root.
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ExportMeta {
    pub name: String,
    pub version_id: String,
    pub summary: Option<String>,
    pub game_version: String,
    pub loader: Option<(PackDependency, String)>,
    /// Leaves out everything players do not use: content for the server
    /// only, plugins, switched off content and files that are not shared
    /// with players. Such a pack has no `server-overrides`.
    pub player_only: bool,
    /// An invite never carries content, and carries the files that are not
    /// content smallest first, up to [`INVITE_CARRY_LIMIT`].
    pub invite: bool,
}

/// Why something was left out of an invite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOutReason {
    /// Content that no site hosts, which an invite never carries.
    Content,
    /// Files that did not fit in what an invite may carry.
    OverBudget,
}

/// Something an invite does not carry that its owner may want to know of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    pub path: String,
    pub size: u64,
    pub reason: LeftOutReason,
}

/// A file of the server that must be copied into the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideFile {
    pub remote_path: String,
    pub entry_name: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ExportPlan {
    pub index: PackFormat,
    pub overrides: Vec<OverrideFile>,
    /// The invite entry the archive gets, for packs that are invites.
    pub invite: Option<InviteManifest>,
    /// What an invite leaves out that its owner may want to know of.
    pub left_out: Vec<LeftOut>,
}

fn safe_path(path: &str) -> crate::Result<SafeRelativeUtf8UnixPathBuf> {
    SafeRelativeUtf8UnixPathBuf::try_from(path.to_owned())
        .map_err(|_| input_error(format!("{path} cannot be shared")))
}

/// Words in a file name that mark it as holding secrets or credentials.
pub(crate) const SECRET_WORDS: [&str; 10] = [
    "secret",
    "password",
    "passwd",
    "token",
    "credential",
    "rcon",
    "apikey",
    "api-key",
    "api_key",
    "private",
];

/// File types that hold keys or databases, which players never get.
const SECRET_EXTENSIONS: [&str; 10] = [
    "pem", "key", "p12", "pfx", "env", "keystore", "jks", "sqlite", "db", "ppk",
];

/// Whether a file of the server may be put in a pack for players: only
/// the shared folders, and never a file that looks like it holds secrets.
pub fn is_player_file(path: &str) -> bool {
    SHARED_ROOTS.contains(&first_segment(path)) && !has_secret_name(path)
}

fn has_secret_name(path: &str) -> bool {
    let name = file_name(path).to_ascii_lowercase();
    name.starts_with(".env")
        || SECRET_WORDS.iter().any(|word| name.contains(word))
        || extension_of(path).is_some_and(|extension| {
            SECRET_EXTENSIONS.contains(&extension.as_str())
        })
}

/// Whether content is part of what players get.
fn for_players(item: &ExportItem) -> bool {
    item.state.player_enabled() && item.kind != ContentKind::Plugin
}

/// The extras an invite carries: never content, and within
/// [`INVITE_CARRY_LIMIT`].
/// The smallest ones come first. What does not fit is returned as left out.
fn carried_extras<'a>(
    extras: impl Iterator<Item = &'a ExtraFile>,
    left_out: &mut Vec<LeftOut>,
) -> Vec<&'a ExtraFile> {
    let mut candidates = Vec::new();
    for extra in extras {
        if is_content_path(&extra.path) {
            left_out.push(LeftOut {
                path: extra.path.clone(),
                size: extra.size,
                reason: LeftOutReason::Content,
            });
        } else if !is_generated_file(&extra.path) {
            candidates.push(extra);
        }
    }
    candidates.sort_by(|a, b| (a.size, &a.path).cmp(&(b.size, &b.path)));
    let mut used = 0_u64;
    let mut carried = Vec::new();
    for extra in candidates {
        let total = used.checked_add(extra.size);
        match total.filter(|total| *total <= INVITE_CARRY_LIMIT) {
            Some(total) => {
                used = total;
                carried.push(extra);
            }
            None => left_out.push(LeftOut {
                path: extra.path.clone(),
                size: extra.size,
                reason: LeftOutReason::OverBudget,
            }),
        }
    }
    carried
}

/// Works out what the pack holds: content that Modrinth hosts is listed in
/// the index with the side as its `env`, content that it does not host is
/// carried in the override folder of its side, and the extra files are
/// carried as well. A disabled item keeps its side and gets the
/// `.disabled` suffix the app uses for it. An invite
/// carries no content at all and only what fits its limit.
pub fn plan_export(
    meta: &ExportMeta,
    items: &[ExportItem],
    extras: &[ExtraFile],
) -> crate::Result<ExportPlan> {
    let mut files = Vec::new();
    let mut overrides = Vec::new();
    let mut left_out = Vec::new();

    for item in items
        .iter()
        .filter(|item| !meta.player_only || for_players(item))
    {
        let path = safe_path(&actual_path(
            &pack_path(item.kind, &item.path),
            !item.state.enabled,
        ))?;
        match &item.hosted {
            Some(hosted) => files.push(PackFile {
                path,
                hashes: HashMap::from([
                    (PackFileHash::Sha1, hosted.sha1.clone()),
                    (PackFileHash::Sha512, hosted.sha512.clone()),
                ]),
                env: Some(env_for_side(item.state.side)),
                downloads: vec![hosted.url.clone()],
                file_size: hosted.size,
            }),
            None if meta.invite => left_out.push(LeftOut {
                path: path.as_str().to_owned(),
                size: item.size,
                reason: LeftOutReason::Content,
            }),
            None => overrides.push(OverrideFile {
                remote_path: item.remote_path.clone(),
                entry_name: format!(
                    "{}/{}",
                    override_root(item.state.side),
                    path.as_str()
                ),
                size: item.size,
            }),
        }
    }
    let wanted = extras
        .iter()
        .filter(|extra| !meta.player_only || is_player_file(&extra.path));
    let carried: Vec<&ExtraFile> = if meta.invite {
        carried_extras(wanted, &mut left_out)
    } else {
        wanted.collect()
    };
    for extra in carried {
        safe_path(&extra.path)?;
        overrides.push(OverrideFile {
            remote_path: extra.path.clone(),
            entry_name: extra_entry_name(&extra.path),
            size: extra.size,
        });
    }
    left_out.sort_by(|a, b| a.path.cmp(&b.path));

    let mut dependencies =
        HashMap::from([(PackDependency::Minecraft, meta.game_version.clone())]);
    if let Some((loader, version)) = &meta.loader {
        dependencies.insert(*loader, version.clone());
    }
    files.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    overrides.sort_by(|a, b| a.entry_name.cmp(&b.entry_name));
    Ok(ExportPlan {
        index: PackFormat {
            game: "minecraft".to_owned(),
            format_version: FORMAT_VERSION,
            version_id: meta.version_id.clone(),
            name: meta.name.clone(),
            summary: meta.summary.clone().filter(|text| !text.is_empty()),
            files,
            dependencies,
        },
        overrides,
        invite: None,
        left_out,
    })
}

/// Refuses an invite plan that carries content or more than an invite may
/// carry. The plan is made to respect this already; this is what makes it
/// impossible to get around, whatever asked for the files.
pub fn check_invite_carry(plan: &ExportPlan) -> crate::Result<()> {
    let mut total = 0_u64;
    for file in &plan.overrides {
        let path = file
            .entry_name
            .split_once('/')
            .map_or(file.entry_name.as_str(), |(_, path)| path);
        if is_content_path(path) {
            return Err(input_error(format!(
                "{path} is content, which an invite never carries"
            )));
        }
        total = total.saturating_add(file.size);
    }
    if total > INVITE_CARRY_LIMIT {
        return Err(input_error(
            "an invite cannot carry more than 10 MB of files",
        ));
    }
    Ok(())
}

/// The loader dependencies a pack can name, in the order they are looked for.
const LOADER_DEPENDENCIES: [PackDependency; 4] = [
    PackDependency::FabricLoader,
    PackDependency::QuiltLoader,
    PackDependency::NeoForge,
    PackDependency::Forge,
];

/// The loader and its version that a pack's dependencies ask for.
pub fn loader_of(
    dependencies: &HashMap<PackDependency, String>,
) -> Option<(&'static str, String)> {
    LOADER_DEPENDENCIES.iter().find_map(|dependency| {
        let loader = dependency.loader()?;
        dependencies
            .get(dependency)
            .map(|version| (loader.as_str(), version.clone()))
    })
}

/// The pack dependency a server's loader corresponds to, when packs can name
/// it.
pub fn pack_dependency_for(loader: &str) -> Option<PackDependency> {
    PackDependency::for_loader(ModLoader::from_string(
        &loader.to_ascii_lowercase(),
    ))
}

/// The newest stable loader version for a Minecraft version, out of a loader
/// manifest. Manifests list the versions of a game version directly, share
/// them between the versions of a group, or list them once for every game
/// version they support.
pub fn pick_loader_version(
    manifest: &minecraft_meta_manifest::fabriclike::Manifest,
    game_version: &str,
) -> Option<String> {
    let entry = manifest
        .game_versions
        .iter()
        .find(|entry| entry.id == game_version);
    let loaders = match entry.and_then(|entry| entry.version_group.as_deref()) {
        Some(group) => {
            &manifest
                .version_groups
                .iter()
                .find(|candidate| candidate.id == group)?
                .loaders
        }
        None => match manifest
            .game_versions
            .iter()
            .find(|candidate| candidate.id == "${modrinth.gameVersion}")
        {
            Some(placeholder) => {
                entry?;
                &placeholder.loaders
            }
            None => &entry?.loaders,
        },
    };
    loaders
        .iter()
        .find(|loader| loader.stable)
        .or_else(|| loaders.first())
        .map(|loader| loader.id.clone())
}

/// Where the bytes of something to import come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSource {
    /// The file at this position of the index, downloaded.
    Download(usize),
    /// The entry at this position of the archive.
    Entry(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportContent {
    pub kind: ContentKind,
    /// The file name when active.
    pub file_name: String,
    pub state: EntryState,
    pub source: ImportSource,
    pub size: u64,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFile {
    /// The path on the server, relative to its root.
    pub path: String,
    pub source: ImportSource,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportPlan {
    pub content: Vec<ImportContent>,
    pub files: Vec<ImportFile>,
    /// Entries that were left out because their path is not allowed.
    pub skipped: usize,
}

impl ImportPlan {
    fn put_content(&mut self, content: ImportContent) {
        match self.content.iter_mut().find(|existing| {
            existing.kind == content.kind
                && existing.file_name == content.file_name
        }) {
            Some(existing) => *existing = content,
            None => self.content.push(content),
        }
    }

    fn put_file(&mut self, file: ImportFile) {
        match self
            .files
            .iter_mut()
            .find(|existing| existing.path == file.path)
        {
            Some(existing) => *existing = file,
            None => self.files.push(file),
        }
    }
}

fn override_side(name: &str) -> Option<(Side, &str)> {
    let (root, path) = name.split_once('/')?;
    let side = match root {
        OVERRIDES => Side::Both,
        SERVER_OVERRIDES => Side::Server,
        CLIENT_OVERRIDES => Side::Client,
        _ => return None,
    };
    Some((side, path))
}

/// Whether `path` can be written under the server's root: it stays inside
/// it and every segment is a valid name, so none is empty, `.` or `..`.
pub(crate) fn valid_entry_path(path: &str) -> bool {
    SafeRelativeUtf8UnixPathBuf::try_from(path.to_owned()).is_ok()
        && path
            .split('/')
            .all(|segment| validate_entry_name(segment).is_ok())
}

/// Works out what importing a pack puts on a server. Content keeps the side
/// the pack gives it. The files of the index come first and the archive's
/// override folders replace them, as they do when a pack is installed.
/// Extra files are only planned when `include_files` is set, and files for
/// players only are never planned.
pub fn plan_import(
    index: &PackFormat,
    entries: &[MrpackZipEntry],
    include_files: bool,
) -> ImportPlan {
    plan_import_excluding(index, entries, include_files, &BTreeSet::new())
}

pub fn plan_import_excluding(
    index: &PackFormat,
    entries: &[MrpackZipEntry],
    include_files: bool,
    excluded: &BTreeSet<String>,
) -> ImportPlan {
    let listed =
        index
            .files
            .iter()
            .enumerate()
            .map(|(position, file)| Candidate {
                path: file.path.as_str(),
                side: side_from_env(file.env.as_ref()),
                source: ImportSource::Download(position),
                size: u64::from(file.file_size),
                hashes: Some(&file.hashes),
            });
    let carried = entries.iter().enumerate().filter_map(|(position, entry)| {
        let (side, path) = override_side(&entry.name)?;
        (!entry.name.ends_with('/')).then_some(Candidate {
            path,
            side,
            source: ImportSource::Entry(position),
            size: entry.size,
            hashes: None,
        })
    });

    let mut plan = ImportPlan::default();
    for candidate in listed.chain(carried) {
        if !valid_entry_path(candidate.path) {
            plan.skipped += 1;
            continue;
        }
        let Candidate {
            path,
            side,
            source,
            size,
            hashes,
        } = candidate;
        match classify(path) {
            PackPath::Content {
                kind,
                file_name,
                disabled,
            } => {
                if excluded.contains(&pack_path(kind, &file_name)) {
                    continue;
                }
                plan.put_content(ImportContent {
                    kind,
                    file_name,
                    state: EntryState {
                        side,
                        enabled: !disabled,
                    }
                    .for_kind(kind),
                    source,
                    size,
                    sha1: hashes
                        .and_then(|hashes| hashes.get(&PackFileHash::Sha1))
                        .cloned(),
                    sha512: hashes
                        .and_then(|hashes| hashes.get(&PackFileHash::Sha512))
                        .cloned(),
                });
            }
            PackPath::Other => {
                if include_files
                    && side != Side::Client
                    && is_shareable_file(path)
                    && !excluded.contains(path)
                {
                    plan.put_file(ImportFile {
                        path: path.to_owned(),
                        source,
                        size,
                    });
                }
            }
        }
    }
    plan
}

/// A file of a pack, listed in its index or carried in its archive.
struct Candidate<'a> {
    path: &'a str,
    side: Side,
    source: ImportSource,
    size: u64,
    hashes: Option<&'a HashMap<PackFileHash, String>>,
}

/// What the user is told about a pack before importing it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PackPreview {
    pub name: String,
    pub version_id: String,
    pub summary: Option<String>,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub mods: usize,
    pub plugins: usize,
    pub datapacks: usize,
    pub resourcepacks: usize,
    pub shaders: usize,
    pub server_only: usize,
    pub client_only: usize,
    pub both: usize,
    /// Files that are not content, such as configuration.
    pub files: usize,
}

pub fn preview(index: &PackFormat, entries: &[MrpackZipEntry]) -> PackPreview {
    let plan = plan_import(index, entries, true);
    let count = |kind: ContentKind| {
        plan.content.iter().filter(|item| item.kind == kind).count()
    };
    let count_side = |side: Side| {
        plan.content
            .iter()
            .filter(|item| item.state.side == side)
            .count()
    };
    let loader = loader_of(&index.dependencies);
    PackPreview {
        name: index.name.clone(),
        version_id: index.version_id.clone(),
        summary: index.summary.clone(),
        game_version: index
            .dependencies
            .get(&PackDependency::Minecraft)
            .cloned(),
        loader: loader.as_ref().map(|(name, _)| (*name).to_owned()),
        loader_version: loader.map(|(_, version)| version),
        mods: count(ContentKind::Mod),
        plugins: count(ContentKind::Plugin),
        datapacks: count(ContentKind::Datapack),
        resourcepacks: count(ContentKind::ResourcePack),
        shaders: count(ContentKind::Shader),
        server_only: count_side(Side::Server),
        client_only: count_side(Side::Client),
        both: count_side(Side::Both),
        files: plan.files.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> MrpackZipEntry {
        MrpackZipEntry {
            name: name.to_owned(),
            size: 3,
        }
    }

    fn meta() -> ExportMeta {
        ExportMeta {
            name: "My server".to_owned(),
            version_id: "1.0.0".to_owned(),
            summary: Some(String::new()),
            game_version: "1.21.1".to_owned(),
            loader: Some((PackDependency::FabricLoader, "0.16.0".to_owned())),
            player_only: false,
            invite: false,
        }
    }

    fn hosted(sha: &str) -> HostedFile {
        HostedFile {
            url: format!(
                "https://cdn.modrinth.com/data/a/versions/b/{sha}.jar"
            ),
            size: 12,
            sha1: sha.repeat(40),
            sha512: sha.repeat(128),
        }
    }

    fn item(
        path: &str,
        side: Side,
        enabled: bool,
        hosted: Option<HostedFile>,
    ) -> ExportItem {
        let state = EntryState { side, enabled };
        ExportItem {
            kind: ContentKind::Mod,
            path: path.to_owned(),
            size: 7,
            remote_path: actual_path(path, !state.server_enabled()),
            state,
            hosted,
        }
    }

    #[test]
    fn sides_map_to_the_env_of_a_pack_file() {
        for side in [Side::Server, Side::Client, Side::Both] {
            assert_eq!(side_from_env(Some(&env_for_side(side))), side);
        }
        assert_eq!(side_from_env(None), Side::Both);
        let both_unsupported = HashMap::from([
            (EnvType::Client, SideType::Unsupported),
            (EnvType::Server, SideType::Unsupported),
        ]);
        assert_eq!(side_from_env(Some(&both_unsupported)), Side::Both);
        let optional = HashMap::from([
            (EnvType::Client, SideType::Optional),
            (EnvType::Server, SideType::Required),
        ]);
        assert_eq!(side_from_env(Some(&optional)), Side::Both);
    }

    #[test]
    fn paths_are_told_apart_by_folder_and_type() {
        let content = |kind, name: &str, disabled| PackPath::Content {
            kind,
            file_name: name.to_owned(),
            disabled,
        };
        assert_eq!(
            classify("mods/a.jar"),
            content(ContentKind::Mod, "a.jar", false)
        );
        assert_eq!(
            classify("mods/a.jar.disabled"),
            content(ContentKind::Mod, "a.jar", true)
        );
        assert_eq!(
            classify("plugins/A.JAR"),
            content(ContentKind::Plugin, "A.JAR", false)
        );
        assert_eq!(
            classify("datapacks/p.zip"),
            content(ContentKind::Datapack, "p.zip", false)
        );
        assert_eq!(
            classify("world/datapacks/p.zip"),
            content(ContentKind::Datapack, "p.zip", false)
        );
        assert_eq!(classify("mods/a.zip"), PackPath::Other);
        assert_eq!(classify("mods/sub/a.jar"), PackPath::Other);
        assert_eq!(classify("config/a.jar"), PackPath::Other);
        assert_eq!(classify("a/b/datapacks/p.zip"), PackPath::Other);
    }

    #[test]
    fn only_safe_files_are_shared() {
        assert!(is_shareable_file("config/sodium.json"));
        assert!(is_shareable_file("plugins/Essentials/config.yml"));
        assert!(is_shareable_file("server.properties"));
        assert!(!is_shareable_file("start.sh"));
        assert!(!is_shareable_file("config/run.bat"));
        assert!(!is_shareable_file("config/extra.jar"));
        assert!(!is_shareable_file("server.jar"));
        assert!(!is_shareable_file(".monolith/manifest.json"));
        assert!(!is_shareable_file(".ssh/authorized_keys"));
        assert!(!is_shareable_file("noextension"));
        assert!(!is_shareable_file(""));
    }

    #[test]
    fn extra_files_go_to_the_folder_players_need() {
        assert_eq!(
            extra_entry_name("config/a.toml"),
            "overrides/config/a.toml"
        );
        assert_eq!(
            extra_entry_name("plugins/X/config.yml"),
            "server-overrides/plugins/X/config.yml"
        );
        assert_eq!(
            extra_entry_name("server.properties"),
            "server-overrides/server.properties"
        );
    }

    #[test]
    fn an_export_plan_lists_hosted_files_and_carries_the_rest() {
        let items = vec![
            item("mods/sodium.jar", Side::Both, true, Some(hosted("a"))),
            item("mods/lithium.jar", Side::Server, false, Some(hosted("b"))),
            item("mods/iris.jar", Side::Client, true, Some(hosted("c"))),
            item("mods/own.jar", Side::Server, true, None),
            item("mods/mine.jar", Side::Client, true, None),
            item("mods/both.jar", Side::Both, false, None),
        ];
        let extras = vec![ExtraFile {
            path: "config/sodium.json".to_owned(),
            size: 5,
        }];

        let plan = plan_export(&meta(), &items, &extras).unwrap();

        let listed: Vec<(&str, Option<Side>)> = plan
            .index
            .files
            .iter()
            .map(|file| {
                (file.path.as_str(), Some(side_from_env(file.env.as_ref())))
            })
            .collect();
        assert_eq!(
            listed,
            vec![
                ("mods/iris.jar", Some(Side::Client)),
                ("mods/lithium.jar.disabled", Some(Side::Server)),
                ("mods/sodium.jar", Some(Side::Both)),
            ]
        );
        let carried: Vec<(&str, &str)> = plan
            .overrides
            .iter()
            .map(|file| (file.entry_name.as_str(), file.remote_path.as_str()))
            .collect();
        assert_eq!(
            carried,
            vec![
                ("client-overrides/mods/mine.jar", "mods/mine.jar.disabled"),
                ("overrides/config/sodium.json", "config/sodium.json"),
                ("overrides/mods/both.jar.disabled", "mods/both.jar.disabled"),
                ("server-overrides/mods/own.jar", "mods/own.jar"),
            ]
        );
        assert_eq!(plan.index.summary, None);
        assert_eq!(
            plan.index.dependencies.get(&PackDependency::Minecraft),
            Some(&"1.21.1".to_owned())
        );
        assert_eq!(
            plan.index.dependencies.get(&PackDependency::FabricLoader),
            Some(&"0.16.0".to_owned())
        );
    }

    #[test]
    fn importing_gives_content_the_side_of_the_pack() {
        let items = vec![
            item("mods/sodium.jar", Side::Both, true, Some(hosted("a"))),
            item("mods/lithium.jar", Side::Server, false, Some(hosted("b"))),
            item("mods/iris.jar", Side::Client, true, Some(hosted("c"))),
        ];
        let extras = vec![ExtraFile {
            path: "config/a.toml".to_owned(),
            size: 3,
        }];
        let mut plan = plan_export(&meta(), &items, &extras).unwrap();
        plan.overrides.push(OverrideFile {
            remote_path: String::new(),
            entry_name: "client-overrides/config/players-only.toml".to_owned(),
            size: 1,
        });
        let entries: Vec<MrpackZipEntry> = plan
            .overrides
            .iter()
            .map(|file| entry(&file.entry_name))
            .collect();

        let imported = plan_import(&plan.index, &entries, true);

        let state = |name: &str| {
            imported
                .content
                .iter()
                .find(|content| content.file_name == name)
                .map(|content| content.state)
        };
        assert_eq!(
            state("sodium.jar"),
            Some(EntryState {
                side: Side::Both,
                enabled: true
            })
        );
        assert_eq!(
            state("lithium.jar"),
            Some(EntryState {
                side: Side::Server,
                enabled: false
            })
        );
        assert_eq!(
            state("iris.jar"),
            Some(EntryState {
                side: Side::Client,
                enabled: true
            })
        );
        let files: Vec<&str> = imported
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(files, vec!["config/a.toml"]);
        assert_eq!(plan_import(&plan.index, &entries, false).files.len(), 0);
    }

    #[test]
    fn override_folders_replace_what_the_index_lists() {
        let items =
            vec![item("mods/sodium.jar", Side::Both, true, Some(hosted("a")))];
        let plan = plan_export(&meta(), &items, &[]).unwrap();
        let entries = vec![entry("server-overrides/mods/sodium.jar")];

        let imported = plan_import(&plan.index, &entries, false);

        assert_eq!(imported.content.len(), 1);
        assert_eq!(imported.content[0].state.side, Side::Server);
        assert_eq!(imported.content[0].source, ImportSource::Entry(0));
    }

    #[test]
    fn unsafe_entries_are_skipped() {
        let entries = vec![
            entry("overrides/../evil.properties"),
            entry("overrides/mods/../../x.jar"),
            entry("overrides/mods/a\\b.jar"),
            entry("overrides/C:/x.txt"),
            entry("overrides/mods/ok.jar"),
            entry("overrides/folder/"),
            entry("icon.png"),
        ];
        let index = plan_export(&meta(), &[], &[]).unwrap().index;

        let imported = plan_import(&index, &entries, true);

        assert_eq!(imported.skipped, 4);
        assert_eq!(imported.content.len(), 1);
        assert_eq!(imported.content[0].file_name, "ok.jar");
    }

    #[test]
    fn files_that_look_like_secrets_are_not_for_players() {
        assert!(is_player_file("config/sodium.json"));
        for path in [
            "server.properties",
            "config/.env",
            "config/.env.local",
            "config/rcon.password",
            "config/ApiKey.toml",
            "config/discord-token.json",
            "config/tls.PEM",
            "config/data.sqlite",
            "world/level.dat",
        ] {
            assert!(!is_player_file(path), "{path:?}");
        }
    }

    fn extra(path: &str) -> ExtraFile {
        ExtraFile {
            path: path.to_owned(),
            size: 4,
        }
    }

    #[test]
    fn a_pack_for_players_leaves_out_what_may_hold_secrets() {
        let mut for_players = meta();
        for_players.player_only = true;
        let extras = vec![
            extra("config/a.toml"),
            extra("config/rcon-settings.toml"),
            extra("config/bot-token.toml"),
            extra("server.properties"),
            extra("config/ApiKey.toml"),
        ];

        let plan = plan_export(&for_players, &[], &extras).unwrap();

        let names: Vec<&str> = plan
            .overrides
            .iter()
            .map(|file| file.entry_name.as_str())
            .collect();
        assert_eq!(names, ["overrides/config/a.toml"]);

        let everyone = plan_export(&meta(), &[], &extras).unwrap();
        assert_eq!(everyone.overrides.len(), extras.len());
    }

    #[test]
    fn entry_paths_need_valid_segments() {
        for path in ["mods/a.jar", "config/sub dir/a.toml", "a.jar"] {
            assert!(valid_entry_path(path), "{path:?}");
        }
        for path in [
            "",
            "/",
            "mods/",
            "/mods/a.jar",
            "mods//a.jar",
            "./a.jar",
            "mods/./a.jar",
            "mods/.",
            "../a.jar",
            "mods/../a.jar",
            "mods\\a.jar",
            "mods/a\0.jar",
        ] {
            assert!(!valid_entry_path(path), "{path:?}");
        }
    }

    #[test]
    fn a_preview_counts_content_by_kind_and_side() {
        let items = vec![
            item("mods/a.jar", Side::Both, true, Some(hosted("a"))),
            item("mods/b.jar", Side::Server, true, Some(hosted("b"))),
            item("mods/c.jar", Side::Client, true, None),
        ];
        let plan = plan_export(&meta(), &items, &[]).unwrap();
        let entries: Vec<MrpackZipEntry> = plan
            .overrides
            .iter()
            .map(|file| entry(&file.entry_name))
            .collect();

        let preview = preview(&plan.index, &entries);

        assert_eq!(preview.mods, 3);
        assert_eq!(preview.plugins, 0);
        assert_eq!(
            (preview.both, preview.server_only, preview.client_only),
            (1, 1, 1)
        );
        assert_eq!(preview.loader.as_deref(), Some("fabric"));
        assert_eq!(preview.loader_version.as_deref(), Some("0.16.0"));
        assert_eq!(preview.game_version.as_deref(), Some("1.21.1"));
    }

    fn invite_meta() -> ExportMeta {
        ExportMeta {
            player_only: true,
            invite: true,
            ..meta()
        }
    }

    fn sized(path: &str, size: u64) -> ExtraFile {
        ExtraFile {
            path: path.to_owned(),
            size,
        }
    }

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn an_invite_never_carries_content_and_says_what_it_left_out() {
        let items = [
            item("mods/hosted.jar", Side::Both, true, Some(hosted("a"))),
            item("mods/custom.jar", Side::Both, true, None),
            item("mods/client.jar", Side::Client, true, None),
        ];

        let plan = plan_export(&invite_meta(), &items, &[]).unwrap();

        assert_eq!(plan.index.files.len(), 1);
        assert!(plan.overrides.is_empty());
        let left: Vec<(&str, LeftOutReason)> = plan
            .left_out
            .iter()
            .map(|file| (file.path.as_str(), file.reason))
            .collect();
        assert_eq!(
            left,
            [
                ("mods/client.jar", LeftOutReason::Content),
                ("mods/custom.jar", LeftOutReason::Content)
            ]
        );
        assert!(check_invite_carry(&plan).is_ok());

        let carried = plan_export(&meta(), &items, &[]).unwrap();
        assert_eq!(carried.overrides.len(), 2);
        assert!(carried.left_out.is_empty());
    }

    #[test]
    fn the_budget_of_an_invite_keeps_the_smallest_files_and_reports_the_rest() {
        let extras = [
            sized("config/big.png", 9 * MIB),
            sized("config/small.toml", 10),
            sized("config/medium.json", MIB),
            sized("kubejs/assets/huge.png", 20 * MIB),
        ];

        let plan = plan_export(&invite_meta(), &[], &extras).unwrap();

        let carried: Vec<&str> = plan
            .overrides
            .iter()
            .map(|file| file.remote_path.as_str())
            .collect();
        assert_eq!(carried, ["config/medium.json", "config/small.toml"]);
        assert_eq!(
            plan.left_out,
            [
                LeftOut {
                    path: "config/big.png".to_owned(),
                    size: 9 * MIB,
                    reason: LeftOutReason::OverBudget,
                },
                LeftOut {
                    path: "kubejs/assets/huge.png".to_owned(),
                    size: 20 * MIB,
                    reason: LeftOutReason::OverBudget,
                }
            ]
        );
        let total: u64 = plan.overrides.iter().map(|file| file.size).sum();
        assert!(total <= INVITE_CARRY_LIMIT);
        assert!(check_invite_carry(&plan).is_ok());
    }

    #[test]
    fn generated_and_server_only_files_are_not_carried() {
        let extras = [
            sized("kubejs/server_scripts/a.js", 10),
            sized("kubejs/data/x/recipes/a.json", 10),
            sized("kubejs/exported/dump.json", 10),
            sized("kubejs/startup_scripts/a.js", 10),
            sized("kubejs/assets/a/lang/en_us.json", 10),
            sized("config/mod.toml", 10),
            sized("config/mod.toml.bak", 10),
            sized("config/debug.log", 10),
        ];

        let plan = plan_export(&invite_meta(), &[], &extras).unwrap();

        let carried: Vec<&str> = plan
            .overrides
            .iter()
            .map(|file| file.remote_path.as_str())
            .collect();
        assert_eq!(
            carried,
            [
                "config/mod.toml",
                "kubejs/assets/a/lang/en_us.json",
                "kubejs/startup_scripts/a.js"
            ]
        );
        assert!(plan.left_out.is_empty());
    }

    #[test]
    fn a_plan_that_carries_content_or_too_much_is_refused() {
        let mut plan = plan_export(&invite_meta(), &[], &[]).unwrap();
        plan.overrides.push(OverrideFile {
            remote_path: "mods/a.jar".to_owned(),
            entry_name: "overrides/mods/a.jar".to_owned(),
            size: 5,
        });
        assert!(check_invite_carry(&plan).is_err());

        plan.overrides = vec![OverrideFile {
            remote_path: "config/a.toml".to_owned(),
            entry_name: "client-overrides/config/a.toml".to_owned(),
            size: INVITE_CARRY_LIMIT + 1,
        }];
        assert!(check_invite_carry(&plan).is_err());
        plan.overrides[0].size = INVITE_CARRY_LIMIT;
        assert!(check_invite_carry(&plan).is_ok());
    }

    #[test]
    fn loaders_and_dependencies_correspond() {
        assert_eq!(
            pack_dependency_for("Fabric"),
            Some(PackDependency::FabricLoader)
        );
        assert_eq!(pack_dependency_for("paper"), None);
        assert_eq!(pack_dependency_for("vanilla"), None);
        let dependencies =
            HashMap::from([(PackDependency::NeoForge, "21.1.0".to_owned())]);
        assert_eq!(
            loader_of(&dependencies),
            Some(("neoforge", "21.1.0".to_owned()))
        );
    }
}
