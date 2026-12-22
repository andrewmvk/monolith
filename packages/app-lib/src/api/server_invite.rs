//! Joining a self-hosted server from an invite and keeping the instance it
//! made up to date. Nothing here involves an account: the app reads the
//! file, installs what it lists, and later fetches the `update.json` the
//! owner published to the update service the invite names.
use crate::ErrorKind;
use crate::api::pack::install_from::{
    CreatePackFile, CreatePackLocation, PackDependency, PackFile, PackFileHash,
};
use crate::api::pack::install_mrpack::MrpackZipReader;
use crate::api::pack_history::{LinkedPack, OpenedPack};
use crate::invite::compose::compose;
use crate::invite::config_bundle::{self, ConfigBundleRef};
use crate::invite::config_sync::{self, ConfigState};
pub use crate::invite::config_sync::{ConfigChoices, ConfigPlan, ConfigReport};
use crate::invite::delta::PackDelta;
use crate::invite::diff::{InviteDiff, diff_packs};
use crate::invite::manifest::{
    InviteManifest, InviteModpack, ItemLinks, LinkedItem, MANIFEST_FORMAT,
    curseforge_items, is_allowed_icon,
};
use crate::invite::read::{
    InstalledPack, InviteFile, ReadInvite, is_invite, read_invite,
    read_manifest,
};
use crate::invite::service::{UpdateService, fetch_bundle, fetch_update};
use crate::invite::stage::{
    StagedPack, is_staged, pack_file_name, remove_old, remove_staged,
    stage_file,
};
use crate::invite::tree::{ChangePack, ModpackFiles, StagedRecord, next_pack};
use crate::invite::update::UpdateDescriptor;
use crate::modpack_history::model::PackSourceKind;
use crate::ssh::content::model::{SOURCE_CURSEFORGE, Side};
use crate::ssh::content::pack::{env_for_side, pack_dependency_for};
use crate::ssh::content::pack_io::read_index;
use crate::state::State;
use crate::state::server_invites;
pub use crate::state::server_invites::InviteLink;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

fn input_error(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteInvalid(message.into()).into()
}

/// What the player is shown before an invite is installed.
#[derive(Debug, Clone, Serialize)]
pub struct InvitePreview {
    /// The copy of the invite the app owns, which is what gets installed.
    /// An update is built only when the player confirms it, so the preview
    /// of one has none.
    pub staged_path: Option<PathBuf>,
    pub invite_id: String,
    pub server_name: String,
    pub address: String,
    pub revision: u64,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub files: Vec<InviteFile>,
    /// How many files of each kind the invite holds.
    pub summary: InviteSummary,
    /// Whether the staged pack is what gets installed. One that is built on a
    /// modpack, or that updates an instance, goes through [`prepare`] first.
    pub whole: bool,
    /// The modpack the invite is built on, which the app downloads and puts
    /// the owner's changes on.
    pub modpack: Option<InviteModpack>,
    /// CurseForge content its author does not allow to be linked, to get
    /// by hand.
    pub manual: Vec<LinkedItem>,
    /// The instance this invite was installed as before, if it was.
    pub instance_id: Option<String>,
    pub installed_revision: Option<u64>,
    /// What installing it changes in that instance.
    pub diffs: Vec<InviteDiff>,
}

/// What an invite holds, by kind. For an invite built on a modpack these are
/// the owner's changes to it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct InviteSummary {
    pub mods: usize,
    pub resource_packs: usize,
    pub shaders: usize,
    pub datapacks: usize,
    pub config_files: usize,
    pub other_files: usize,
    /// Files of the modpack that the invite takes away.
    pub removed: usize,
}

impl InviteSummary {
    fn of(files: &[InviteFile], removed: usize) -> Self {
        let mut summary = Self {
            removed,
            ..Self::default()
        };
        for file in files {
            match file.kind.as_deref() {
                Some("mod") => summary.mods += 1,
                Some("resourcepack") => summary.resource_packs += 1,
                Some("shader") => summary.shaders += 1,
                Some("datapack") => summary.datapacks += 1,
                _ if file.path.starts_with("config/")
                    || file.path.starts_with("defaultconfigs/") =>
                {
                    summary.config_files += 1;
                }
                _ => summary.other_files += 1,
            }
        }
        summary
    }
}

/// A newer revision of an invite, ready to be installed.
#[derive(Debug, Clone, Serialize)]
pub struct InviteUpdate {
    pub revision: u64,
    pub preview: InvitePreview,
    pub config: Option<ConfigPlan>,
}

/// What a look at the update link found.
#[derive(Debug, Clone, Default, Serialize)]
pub struct InviteCheck {
    /// The revision the owner has published, when the link was read.
    pub latest_revision: Option<u64>,
    /// The newer revision, when there is one.
    pub update: Option<InviteUpdate>,
}

fn installed_of(row: &InviteLink) -> InstalledPack {
    serde_json::from_str(&row.installed).unwrap_or_else(|error| {
        tracing::warn!(
            "the list of installed files of an invite is damaged: {error}"
        );
        InstalledPack::default()
    })
}

/// Whether an invite for a server that is already joined comes from the owner
/// it was joined with. The invite id is known to every player, so only the
/// key of the update service tells the owner's invite from a copy.
fn is_same_owner(
    joined: Option<&InviteLink>,
    incoming: Option<&UpdateService>,
) -> bool {
    match (joined.and_then(InviteLink::service), incoming) {
        (Some(known), Some(incoming)) => known == *incoming,
        _ => true,
    }
}

fn refuse_other_owner(
    joined: Option<&InviteLink>,
    incoming: Option<&UpdateService>,
) -> crate::Result<()> {
    if is_same_owner(joined, incoming) {
        Ok(())
    } else {
        Err(input_error(
            "this invite comes from another owner than the one you joined this server with",
        ))
    }
}

async fn preview_of(
    staged: &StagedPack,
    read: ReadInvite,
    state: &State,
) -> crate::Result<InvitePreview> {
    let linked =
        server_invites::get_by_invite(&read.manifest.invite_id, &state.pool)
            .await?;
    refuse_other_owner(linked.as_ref(), read.manifest.update_service.as_ref())?;
    let diffs = match &linked {
        Some(row) => {
            let base = known_modpack(&row.instance_id, state).await?;
            let next = next_pack(
                base.as_ref().filter(|_| read.manifest.modpack.is_some()),
                &read.manifest.removed,
                read.installed.clone(),
            );
            diff_packs(&installed_of(row), &next)
        }
        None => Vec::new(),
    };
    let manifest = read.manifest;
    Ok(InvitePreview {
        summary: InviteSummary::of(
            &read.installed.files,
            manifest.removed.len(),
        ),
        whole: manifest.modpack.is_none() && linked.is_none(),
        modpack: manifest.modpack.clone(),
        staged_path: Some(staged.path.clone()),
        invite_id: manifest.invite_id,
        server_name: manifest.server_name.trim().to_owned(),
        address: manifest.address.trim().to_owned(),
        revision: manifest.revision,
        game_version: read.installed.game_version.clone(),
        loader: read.installed.loader.clone(),
        loader_version: read.installed.loader_version.clone(),
        files: read.installed.files,
        manual: manifest
            .curseforge
            .into_iter()
            .filter(|item| item.url.is_none())
            .map(LinkedItem::with_trusted_page_url)
            .collect(),
        instance_id: linked.as_ref().map(|row| row.instance_id.clone()),
        installed_revision: linked.as_ref().map(|row| row.revision),
        diffs,
    })
}

/// Reads the invite in the file at `path`: checks everything it names and
/// keeps a copy that cannot change before it is installed. `None` means
/// the file is a plain modpack, not an invite.
#[tracing::instrument]
pub async fn read(path: PathBuf) -> crate::Result<Option<InvitePreview>> {
    if !is_invite(&path).await? {
        return Ok(None);
    }
    let state = State::get().await?;
    let invites_dir = state.directories.invites_dir();
    remove_old(&invites_dir).await;
    let staged = stage_file(&path, &name_hint(&path), &invites_dir).await?;
    let Some(read) = read_invite(&staged.path).await? else {
        return Ok(None);
    };
    Ok(Some(preview_of(&staged, read, &state).await?))
}

/// The path of a pack [`read`] or [`prepare_update`] staged, which is the only
/// kind that is installed.
fn staged_pack(path: &Path, state: &State) -> crate::Result<PathBuf> {
    if is_staged(path, &state.directories.invites_dir()) {
        Ok(dunce::canonicalize(path)?)
    } else {
        Err(input_error("this invite was not read by the app"))
    }
}

fn name_hint(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Makes the staged invite of a [`read`] ready to be installed. For a server
/// that is already joined that is the change to its instance. For another one
/// it is the whole pack, which downloads the modpack the invite is built on.
#[tracing::instrument]
pub async fn prepare(staged_path: PathBuf) -> crate::Result<PathBuf> {
    let state = State::get().await?;
    let staged_path = staged_pack(&staged_path, &state)?;
    let read = read_invite(&staged_path)
        .await?
        .ok_or_else(|| input_error("this file is not an invite"))?;
    let joined =
        server_invites::get_by_invite(&read.manifest.invite_id, &state.pool)
            .await?;
    refuse_other_owner(joined.as_ref(), read.manifest.update_service.as_ref())?;
    if let Some(row) = joined {
        let mut reader =
            MrpackZipReader::new(&CreatePackFile::Path(staged_path.clone()))
                .await?;
        let index = read_index(&mut reader).await?;
        let changes = OwnerChanges {
            linked: by_path(index.files),
            dependencies: index.dependencies,
            pack: read.installed,
            manifest: read.manifest,
            archive: Some(staged_path),
        };
        return Ok(stage_change(&row, changes, &state).await?.0.path);
    }
    let Some(modpack) = read.manifest.modpack.clone() else {
        return Ok(staged_path);
    };

    let opened = open_modpack(&state, &modpack).await?;
    let base = ModpackFiles::read(&opened.path, modpack).await?;
    let installed =
        next_pack(Some(&base), &read.manifest.removed, read.installed);
    let output = temporary_pack()?;
    let (modpack, invite, target) = (
        opened.path.clone(),
        staged_path.clone(),
        output.to_path_buf(),
    );
    let removed = read.manifest.removed;
    tokio::task::spawn_blocking(move || {
        compose(&modpack, &invite, &removed, &target)
    })
    .await??;
    drop(opened);
    let whole = stage_file(
        &output,
        &name_hint(&staged_path),
        &state.directories.invites_dir(),
    )
    .await?;
    StagedRecord {
        installed,
        modpack: Some(base),
        delta: None,
    }
    .write(&whole.path)
    .await?;
    Ok(whole.path)
}

fn temporary_pack() -> crate::Result<tempfile::TempPath> {
    Ok(tempfile::Builder::new()
        .suffix(".mrpack")
        .tempfile()?
        .into_temp_path())
}

/// Downloads a modpack. The file is gone once the result is dropped.
async fn open_modpack(
    state: &Arc<State>,
    modpack: &InviteModpack,
) -> crate::Result<OpenedPack> {
    let link = LinkedPack {
        source: if modpack.source == SOURCE_CURSEFORGE {
            PackSourceKind::Curseforge
        } else {
            PackSourceKind::Modrinth
        },
        project_id: Some(modpack.project_id.clone()),
        name: Some(modpack.name.clone()),
        version_id: Some(modpack.version_id.clone()),
        version_label: None,
    };
    let unavailable = |reason: String| {
        input_error(format!(
            "the modpack {} that this invite is built on could not be downloaded: {reason}",
            modpack.name
        ))
    };
    crate::api::ssh_content::fetch_linked_pack(state, &link)
        .await
        .map_err(|error| unavailable(error.to_string()))?
        .ok_or_else(|| unavailable("it is not on its site".to_owned()))
}

async fn known_modpack(
    instance_id: &str,
    state: &State,
) -> crate::Result<Option<ModpackFiles>> {
    let Some(files) =
        server_invites::modpack_files(instance_id, &state.pool).await?
    else {
        return Ok(None);
    };
    Ok(serde_json::from_str(&files)
        .inspect_err(|error| {
            tracing::warn!("the file list of a modpack is damaged: {error}");
        })
        .ok())
}

/// Everything the owner changed against the modpack of the server, as an
/// invite or an update says it.
struct OwnerChanges {
    pack: InstalledPack,
    /// The files that are downloaded, by path.
    linked: HashMap<String, PackFile>,
    dependencies: HashMap<PackDependency, String>,
    manifest: InviteManifest,
    /// The invite that carries the other files, for an invite.
    archive: Option<PathBuf>,
}

fn by_path(files: Vec<PackFile>) -> HashMap<String, PackFile> {
    files
        .into_iter()
        .map(|file| (file.path.to_string(), file))
        .collect()
}

/// Stages what turns the instance of `row` into the modpack with `changes` on
/// top. The modpack is only downloaded when the instance is on another version
/// of it, or misses a file that nothing else has. The config files the owner
/// publishes go through [`apply_config`], which asks before it replaces an
/// edited one, so an update leaves them alone.
async fn stage_change(
    row: &InviteLink,
    changes: OwnerChanges,
    state: &Arc<State>,
) -> crate::Result<(StagedPack, InstalledPack)> {
    let OwnerChanges {
        pack,
        linked,
        dependencies,
        manifest,
        archive,
    } = changes;
    let known = known_modpack(&row.instance_id, state).await?;
    let mut opened = None;
    let base = match (&manifest.modpack, known) {
        (Some(modpack), Some(known)) if known.is_version(modpack) => {
            Some(known)
        }
        (Some(modpack), _) => {
            let pack = open_modpack(state, modpack).await?;
            let files = ModpackFiles::read(&pack.path, modpack.clone()).await?;
            opened = Some(pack);
            Some(files)
        }
        (None, known) => known.map(ModpackFiles::without_content),
    };
    let next = next_pack(base.as_ref(), &manifest.removed, pack);
    let mut delta = PackDelta::between(&installed_of(row), &next);
    if archive.is_none() {
        for path in ConfigState::parse(&row.config_state).files.keys() {
            delta.leave(&format!("{}/{path}", config_bundle::CONFIG_ROOT));
        }
    }

    let change = ChangePack {
        name: row.server_name.clone(),
        dependencies,
        manifest,
        base,
        linked,
        next,
        delta,
    };
    if change.needs_modpack()
        && opened.is_none()
        && let Some(base) = &change.base
    {
        opened = Some(open_modpack(state, &base.modpack).await?);
    }
    let output = temporary_pack()?;
    let target = output.to_path_buf();
    let archives: Vec<PathBuf> = archive
        .into_iter()
        .chain(opened.as_ref().map(|opened| opened.path.clone()))
        .collect();
    let change = tokio::task::spawn_blocking(move || {
        change.write(&archives, &target).map(|()| change)
    })
    .await??;
    drop(opened);

    let staged = stage_file(
        &output,
        &pack_file_name(&row.server_name),
        &state.directories.invites_dir(),
    )
    .await?;
    let record = StagedRecord {
        installed: change.next,
        modpack: change.base,
        delta: Some(change.delta),
    };
    record.write(&staged.path).await?;
    Ok((staged, record.installed))
}

/// What to change in the instance to install the pack at `path`, or `None`
/// when it is installed as a whole.
pub(crate) async fn staged_delta(
    path: &Path,
    state: &State,
) -> crate::Result<Option<PackDelta>> {
    let Ok(path) = staged_pack(path, state) else {
        return Ok(None);
    };
    Ok(StagedRecord::read(&path)
        .await?
        .and_then(|record| record.delta))
}

/// Records that the instance was made from, or updated to, the invite in
/// `staged_path`, which must be one [`read`] returned.
#[tracing::instrument]
pub async fn link(
    instance_id: String,
    staged_path: PathBuf,
) -> crate::Result<InviteLink> {
    let state = State::get().await?;
    let staged_path = staged_pack(&staged_path, &state)?;
    let (manifest, installed, modpack) =
        match StagedRecord::read(&staged_path).await? {
            Some(record) => (
                read_manifest(&staged_path).await?,
                record.installed,
                record.modpack,
            ),
            None => {
                let read = read_invite(&staged_path)
                    .await?
                    .ok_or_else(|| input_error("this file is not an invite"))?;
                (read.manifest, read.installed, None)
            }
        };
    let existing =
        server_invites::get_by_invite(&manifest.invite_id, &state.pool).await?;
    refuse_other_owner(existing.as_ref(), manifest.update_service.as_ref())?;
    let config_state = if existing
        .as_ref()
        .is_none_or(|row| row.instance_id != instance_id)
    {
        ConfigState::seed(&installed.files).to_json()?
    } else {
        "{}".to_owned()
    };
    let row = InviteLink {
        invite_id: manifest.invite_id.clone(),
        instance_id,
        server_name: manifest.server_name.trim().to_owned(),
        address: manifest.address.trim().to_owned(),
        service_id: manifest
            .update_service
            .as_ref()
            .map(|service| service.id.clone()),
        service_key: manifest
            .update_service
            .as_ref()
            .map(|service| service.public_key.clone()),
        revision: manifest.revision,
        auto_update: existing.is_some_and(|row| row.auto_update),
        installed: serde_json::to_string(&installed)?,
        config_state: String::new(),
        config_pending: Vec::new(),
    }
    .with_config_state(config_state);
    server_invites::upsert(&row, &state.pool).await?;
    let modpack = modpack.as_ref().map(serde_json::to_string).transpose()?;
    server_invites::set_modpack_files(
        &row.instance_id,
        modpack.as_deref(),
        &state.pool,
    )
    .await?;
    remove_staged(&staged_path).await;
    use_pack_icon(&row.instance_id, manifest.icon_url.as_deref(), &state).await;
    Ok(
        server_invites::get_by_instance(&row.instance_id, &state.pool)
            .await?
            .unwrap_or(row),
    )
}

/// Gives the instance the icon of the server's modpack, unless the player
/// chose an icon. A icon that cannot be fetched leaves the default.
async fn use_pack_icon(
    instance_id: &str,
    icon_url: Option<&str>,
    state: &State,
) {
    let Some(url) = icon_url.filter(|url| is_allowed_icon(url)) else {
        return;
    };
    let chosen =
        match crate::state::get_instance(instance_id, &state.pool).await {
            Ok(Some(instance)) => instance.instance.icon_path.is_some(),
            _ => return,
        };
    if chosen {
        return;
    }
    let Ok(path) = crate::api::instance::cache_remote_icon(url).await else {
        return;
    };
    if let Err(error) =
        crate::api::instance::edit_icon(instance_id, Some(&path)).await
    {
        tracing::debug!("could not use the icon of the modpack: {error}");
    }
}

pub async fn get(instance_id: &str) -> crate::Result<Option<InviteLink>> {
    let state = State::get().await?;
    server_invites::get_by_instance(instance_id, &state.pool).await
}

pub async fn set_auto_update(
    instance_id: &str,
    auto_update: bool,
) -> crate::Result<()> {
    let state = State::get().await?;
    server_invites::set_auto_update(instance_id, auto_update, &state.pool)
        .await?;
    Ok(())
}

/// Puts the update staged by [`prepare_update`] on the instance, touching only
/// the files that change. The player's own changes to the content (mods
/// removed, disabled or added) are kept through the change history of the
/// instance.
#[tracing::instrument]
pub async fn install_update(
    instance_id: &str,
    staged_path: PathBuf,
) -> crate::Result<crate::install::InstallJobSnapshot> {
    let state = State::get().await?;
    let location = CreatePackLocation::FromFile {
        path: staged_pack(&staged_path, &state)?,
    };
    match super::pack_history::default_customization(instance_id).await {
        Some(customization) => {
            crate::install::install_customized_pack_to_existing_instance(
                instance_id.to_owned(),
                location,
                customization,
            )
            .await
        }
        None => {
            crate::install::install_pack_update_to_existing_instance(
                instance_id.to_owned(),
                location,
            )
            .await
        }
    }
}

/// The content of an invite instance that the owner's server needs too,
/// as paths in the instance without the `.disabled` suffix. Removing or
/// disabling it can keep the player from joining.
pub async fn server_side_paths(
    instance_id: &str,
) -> crate::Result<Vec<String>> {
    let state = State::get().await?;
    let Some(row) =
        server_invites::get_by_instance(instance_id, &state.pool).await?
    else {
        return Ok(Vec::new());
    };
    Ok(installed_of(&row)
        .files
        .into_iter()
        .filter(|file| file.server_side && file.kind.is_some())
        .map(|file| file.path.trim_end_matches(".disabled").to_owned())
        .collect())
}

/// Whether an instance was made from an invite, which is then not part of
/// anything that is reported to Modrinth.
pub(crate) async fn is_invite_instance(
    instance_id: &str,
    state: &State,
) -> crate::Result<bool> {
    Ok(server_invites::get_by_instance(instance_id, &state.pool)
        .await?
        .is_some())
}

fn pack_file(item: &LinkedItem) -> Option<PackFile> {
    let url = item.url.clone()?;
    let side = if item.side == "client" {
        Side::Client
    } else {
        Side::Both
    };
    Some(PackFile {
        path: path_util::SafeRelativeUtf8UnixPathBuf::try_from(
            item.path.clone(),
        )
        .ok()?,
        hashes: HashMap::from([
            (PackFileHash::Sha1, item.sha1.clone()?),
            (PackFileHash::Sha512, item.sha512.clone()?),
        ]),
        env: Some(env_for_side(side)),
        downloads: vec![url],
        file_size: u32::try_from(item.size).ok()?,
    })
}

/// What the items of an update are to each other, for the pack that is built
/// from it: the pack lists the files but not that.
pub(crate) fn item_links(items: &[LinkedItem]) -> BTreeMap<String, ItemLinks> {
    items
        .iter()
        .map(|item| (item.path.clone(), ItemLinks::from(item)))
        .filter(|(_, links)| !links.is_empty())
        .collect()
}

/// The changes an `update.json` lists. It has no room for files that are
/// carried, so the ones the invite brought stay as they are.
fn update_changes(
    row: &InviteLink,
    descriptor: &UpdateDescriptor,
) -> crate::Result<OwnerChanges> {
    let mut dependencies = HashMap::from([(
        PackDependency::Minecraft,
        descriptor.game_version.clone().ok_or_else(|| {
            input_error("the update has no Minecraft version")
        })?,
    )]);
    if let (Some(loader), Some(version)) = (
        descriptor.loader.as_deref(),
        descriptor.loader_version.clone(),
    ) && let Some(dependency) = pack_dependency_for(loader)
    {
        dependencies.insert(dependency, version);
    }
    let manifest = InviteManifest {
        format: MANIFEST_FORMAT,
        server_name: row.server_name.clone(),
        address: row.address.clone(),
        game_version: descriptor.game_version.clone(),
        loader: descriptor.loader.clone(),
        loader_version: descriptor.loader_version.clone(),
        invite_id: row.invite_id.clone(),
        revision: descriptor.revision,
        icon_url: descriptor.icon_url.clone(),
        update_service: row.service(),
        embedded: BTreeMap::new(),
        curseforge: curseforge_items(&descriptor.items),
        links: item_links(&descriptor.items),
        modpack: descriptor.modpack.clone(),
        removed: descriptor.removed.clone(),
    };
    manifest.validate()?;
    let linked =
        by_path(descriptor.items.iter().filter_map(pack_file).collect());
    let mut pack = descriptor.installed_pack();
    pack.files.retain(|file| linked.contains_key(&file.path));
    pack.files.extend(
        installed_of(row)
            .files
            .into_iter()
            .filter(|file| file.embedded && !linked.contains_key(&file.path)),
    );
    Ok(OwnerChanges {
        pack,
        linked,
        dependencies,
        manifest,
        archive: None,
    })
}

/// How long a check may wait for the update link, so a link that is down
/// never keeps the game from starting.
const CHECK_TIMEOUT: Duration = Duration::from_secs(6);
const DESCRIPTOR_TIMEOUT: Duration = Duration::from_secs(20);
const BUNDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What an update changes in an instance that holds `next` afterwards.
fn update_preview(
    row: &InviteLink,
    descriptor: &UpdateDescriptor,
    next: InstalledPack,
) -> InvitePreview {
    let diffs = diff_packs(&installed_of(row), &next);
    let address = descriptor.address.as_deref().map_or_else(
        || row.address.clone(),
        |address| address.trim().to_owned(),
    );
    InvitePreview {
        summary: InviteSummary::of(&next.files, descriptor.removed.len()),
        whole: true,
        modpack: descriptor.modpack.clone(),
        staged_path: None,
        invite_id: row.invite_id.clone(),
        server_name: row.server_name.clone(),
        address,
        revision: descriptor.revision,
        game_version: next.game_version,
        loader: next.loader,
        loader_version: next.loader_version,
        files: next.files,
        manual: descriptor
            .items
            .iter()
            .filter(|item| item.url.is_none())
            .cloned()
            .map(LinkedItem::with_trusted_page_url)
            .collect(),
        instance_id: Some(row.instance_id.clone()),
        installed_revision: Some(row.revision),
        diffs,
    }
}

/// Whether an update has a higher revision than what is installed.
fn is_newer(descriptor: &UpdateDescriptor, row: &InviteLink) -> bool {
    descriptor.revision > row.revision
}

/// Looks at the `update.json` of an invite. When it is a newer revision, says
/// what it changes. What another version of the modpack changes is only known
/// once the player confirms, see [`prepare_update`].
#[tracing::instrument]
pub async fn check_update(instance_id: &str) -> crate::Result<InviteCheck> {
    let state = State::get().await?;
    let Some(mut row) =
        server_invites::get_by_instance(instance_id, &state.pool).await?
    else {
        return Ok(InviteCheck::default());
    };
    let Some(service) = row.service() else {
        return Ok(InviteCheck::default());
    };
    let Some(descriptor) =
        fetch_update(&service, &row.invite_id, CHECK_TIMEOUT).await?
    else {
        return Ok(InviteCheck::default());
    };
    if let Some(address) = descriptor
        .address
        .as_deref()
        .map(str::trim)
        .filter(|address| *address != row.address)
    {
        server_invites::set_address(instance_id, address, &state.pool).await?;
        row.address = address.to_owned();
    }
    let newer = is_newer(&descriptor, &row);
    tracing::info!(
        instance = instance_id,
        installed_revision = row.revision,
        fetched_revision = descriptor.revision,
        newer,
        "checked the update link of an invite"
    );
    if !newer {
        return Ok(InviteCheck {
            latest_revision: Some(descriptor.revision),
            update: None,
        });
    }
    let config = match &descriptor.config_bundle {
        Some(bundle) => {
            let instance_dir =
                crate::api::instance::get_full_path(instance_id).await?;
            config_plan_for(&row, bundle, &instance_dir)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(
                        "could not compare the config files: {error}"
                    );
                    None
                })
        }
        None => None,
    };
    let base = known_modpack(instance_id, &state).await?;
    let changes = update_changes(&row, &descriptor)?;
    let next = next_pack(
        base.as_ref().filter(|_| descriptor.modpack.is_some()),
        &descriptor.removed,
        changes.pack,
    );
    Ok(InviteCheck {
        latest_revision: Some(descriptor.revision),
        update: Some(InviteUpdate {
            revision: descriptor.revision,
            preview: update_preview(&row, &descriptor, next),
            config,
        }),
    })
}

/// Stages the change that brings the instance to `revision` of the update the
/// owner published, ready to be installed.
#[tracing::instrument]
pub async fn prepare_update(
    instance_id: &str,
    revision: u64,
) -> crate::Result<InvitePreview> {
    let state = State::get().await?;
    let row = server_invites::get_by_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| input_error("this instance is not an invite"))?;
    let service = row
        .service()
        .ok_or_else(|| input_error("this invite has no update service"))?;
    let descriptor = fetch_update(&service, &row.invite_id, DESCRIPTOR_TIMEOUT)
        .await?
        .filter(|descriptor| descriptor.revision == revision)
        .ok_or_else(|| {
            input_error(
                "the owner published another update; check for updates again",
            )
        })?;
    let changes = update_changes(&row, &descriptor)?;
    let (staged, next) = stage_change(&row, changes, &state).await?;
    Ok(InvitePreview {
        staged_path: Some(staged.path),
        ..update_preview(&row, &descriptor, next)
    })
}

/// What the files of the bundle would change in the instance, or `None`
/// when nothing would.
async fn config_plan_for(
    row: &InviteLink,
    bundle: &ConfigBundleRef,
    instance_dir: &Path,
) -> crate::Result<Option<ConfigPlan>> {
    let plan = config_sync::plan(
        instance_dir,
        &ConfigState::parse(&row.config_state),
        bundle,
    )
    .await?;
    Ok((!plan.changes.is_empty()).then_some(plan))
}

async fn published_bundle(
    row: &InviteLink,
) -> crate::Result<Option<ConfigBundleRef>> {
    let Some(service) = row.service() else {
        return Ok(None);
    };
    Ok(fetch_update(&service, &row.invite_id, DESCRIPTOR_TIMEOUT)
        .await?
        .and_then(|descriptor| descriptor.config_bundle))
}

#[tracing::instrument]
pub async fn config_plan(
    instance_id: &str,
) -> crate::Result<Option<ConfigPlan>> {
    let state = State::get().await?;
    let Some(row) =
        server_invites::get_by_instance(instance_id, &state.pool).await?
    else {
        return Ok(None);
    };
    let Some(bundle) = published_bundle(&row).await? else {
        return Ok(None);
    };
    let instance_dir = crate::api::instance::get_full_path(instance_id).await?;
    config_plan_for(&row, &bundle, &instance_dir).await
}

#[tracing::instrument]
pub async fn apply_config(
    instance_id: &str,
    bundle: &str,
    choices: ConfigChoices,
) -> crate::Result<ConfigReport> {
    let state = State::get().await?;
    let row = server_invites::get_by_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| input_error("this instance is not an invite"))?;
    let reference = published_bundle(&row).await?.ok_or_else(|| {
        input_error("the owner no longer publishes config files")
    })?;
    if reference.sha512 != bundle {
        return Err(input_error(
            "the owner published other config files; check for updates again",
        ));
    }
    let instance_dir = crate::api::instance::get_full_path(instance_id).await?;
    let config_state = ConfigState::parse(&row.config_state);
    let prepared = config_sync::prepare(
        &instance_dir,
        &config_state,
        &reference,
        choices.clone(),
    )
    .await?;
    let (prepared, files) = if prepared.wanted().is_empty() {
        (prepared, Vec::new())
    } else {
        let service = row
            .service()
            .ok_or_else(|| input_error("this invite has no update service"))?;
        let fetched = match fetch_bundle(
            &service,
            &row.invite_id,
            &reference,
            BUNDLE_TIMEOUT,
        )
        .await
        {
            Ok(fetched) => fetched,
            Err(error) => {
                let (config_state, _) = config_sync::commit(
                    instance_dir,
                    config_state,
                    prepared,
                    Vec::new(),
                )
                .await?;
                server_invites::set_config_state(
                    instance_id,
                    &config_state.to_json()?,
                    &state.pool,
                )
                .await?;
                return Err(error);
            }
        };
        let prepared = if fetched.reference.sha512 == reference.sha512 {
            prepared
        } else {
            config_sync::prepare(
                &instance_dir,
                &config_state,
                &fetched.reference,
                choices,
            )
            .await?
        };
        let files = config_bundle::read(
            &fetched.archive,
            &fetched.reference,
            Some(&prepared.wanted()),
        )?;
        (prepared, files)
    };
    let (config_state, report) =
        config_sync::commit(instance_dir, config_state, prepared, files)
            .await?;
    server_invites::set_config_state(
        instance_id,
        &config_state.to_json()?,
        &state.pool,
    )
    .await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::service::PublishKey;

    #[test]
    fn a_check_that_read_nothing_says_nothing() {
        let check = InviteCheck::default();
        assert!(check.latest_revision.is_none());
        assert!(check.update.is_none());
    }

    fn published(revision: u64, items: Vec<LinkedItem>) -> UpdateDescriptor {
        UpdateDescriptor {
            format: crate::invite::update::UPDATE_FORMAT,
            invite_id: "0123456789abcdef".to_owned(),
            revision,
            icon_url: None,
            game_version: Some("1.21.1".to_owned()),
            loader: None,
            loader_version: None,
            address: None,
            items,
            config_bundle: None,
            modpack: None,
            removed: Vec::new(),
        }
    }

    #[test]
    fn only_a_higher_revision_is_an_update() {
        let mut row = joined_with(None);
        row.revision = 5;
        assert!(is_newer(&published(6, Vec::new()), &row));
        assert!(!is_newer(&published(5, Vec::new()), &row));
        assert!(!is_newer(&published(4, Vec::new()), &row));
    }

    fn joined_with(service: Option<UpdateService>) -> InviteLink {
        InviteLink {
            invite_id: "0123456789abcdef".to_owned(),
            instance_id: "i1".to_owned(),
            server_name: "Server".to_owned(),
            address: "play.example.com".to_owned(),
            service_id: service.as_ref().map(|service| service.id.clone()),
            service_key: service.map(|service| service.public_key),
            revision: 1,
            auto_update: false,
            installed: "{}".to_owned(),
            config_state: "{}".to_owned(),
            config_pending: Vec::new(),
        }
    }

    #[test]
    fn an_invite_for_a_joined_server_must_come_from_the_same_owner() {
        let owner = PublishKey::generate().unwrap().0.service();
        let other = PublishKey::generate().unwrap().0.service();
        let joined = joined_with(Some(owner.clone()));

        assert!(is_same_owner(Some(&joined), Some(&owner)));
        assert!(!is_same_owner(Some(&joined), Some(&other)));
        assert!(refuse_other_owner(Some(&joined), Some(&other)).is_err());
    }

    #[test]
    fn an_invite_that_pins_nothing_yet_is_accepted() {
        let owner = PublishKey::generate().unwrap().0.service();
        assert!(is_same_owner(None, Some(&owner)));
        assert!(is_same_owner(Some(&joined_with(None)), Some(&owner)));
        assert!(is_same_owner(Some(&joined_with(Some(owner))), None));
    }

    /// A Modrinth file of its own project, named after the file, so two of
    /// them are never taken for versions of the same project.
    fn linked(path: &str, sha512: &str) -> LinkedItem {
        let name = path.rsplit('/').next().unwrap().to_owned();
        LinkedItem {
            source: "modrinth".to_owned(),
            path: path.to_owned(),
            name: name.clone(),
            project_id: None,
            version_id: None,
            url: Some(format!(
                "https://cdn.modrinth.com/data/{name}/versions/v/{name}"
            )),
            page_url: None,
            sha1: Some("a".repeat(40)),
            sha512: Some(sha512.repeat(128)),
            size: 1,
            side: "both".to_owned(),
            requires: Vec::new(),
            dependency: false,
        }
    }

    #[test]
    fn an_update_is_previewed_from_its_descriptor_and_keeps_the_carried_files()
    {
        let carried = InviteFile {
            path: "config/mine.toml".to_owned(),
            file_name: "mine.toml".to_owned(),
            embedded: true,
            sha512: "c".repeat(128),
            key: "config/mine.toml".to_owned(),
            ..InviteFile::default()
        };
        let installed = InstalledPack {
            game_version: Some("1.21.1".to_owned()),
            files: vec![
                carried,
                InviteFile::from_item(&linked("mods/old.jar", "a")),
            ],
            ..InstalledPack::default()
        };
        let mut row = joined_with(None);
        row.installed = serde_json::to_string(&installed).unwrap();
        let descriptor = published(2, vec![linked("mods/new.jar", "b")]);

        let changes = update_changes(&row, &descriptor).unwrap();
        let next = next_pack(None, &[], changes.pack);
        let preview = update_preview(&row, &descriptor, next);

        assert!(preview.staged_path.is_none());
        assert_eq!(preview.installed_revision, Some(1));
        assert!(preview.files.iter().any(|file| file.embedded));
        let kinds: Vec<_> =
            preview.diffs.iter().map(|diff| diff.kind).collect();
        assert_eq!(
            kinds,
            vec![
                crate::invite::diff::DiffKind::Added,
                crate::invite::diff::DiffKind::Removed
            ]
        );
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;

    fn file(path: &str, kind: Option<&str>) -> InviteFile {
        InviteFile {
            path: path.to_owned(),
            file_name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            kind: kind.map(str::to_owned),
            size: 1,
            sha512: String::new(),
            host: None,
            embedded: false,
            ..InviteFile::default()
        }
    }

    #[test]
    fn a_summary_counts_each_kind_and_what_the_invite_removes() {
        let files = vec![
            file("mods/a.jar", Some("mod")),
            file("mods/b.jar", Some("mod")),
            file("resourcepacks/p.zip", Some("resourcepack")),
            file("config/a.toml", None),
            file("defaultconfigs/b.toml", None),
            file("kubejs/x.js", None),
        ];
        let summary = InviteSummary::of(&files, 3);
        assert_eq!(
            (
                summary.mods,
                summary.resource_packs,
                summary.config_files,
                summary.other_files,
                summary.removed
            ),
            (2, 1, 2, 1, 3)
        );
    }
}
