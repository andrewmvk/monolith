//! Joining a self-hosted server from an invite and keeping the instance it
//! made up to date. Nothing here involves an account: the app reads the
//! file, installs what it lists, and later fetches the `update.json` the
//! owner published to the update service the invite names.
use crate::ErrorKind;
use crate::api::instance::write_mrpack_archive;
use crate::api::pack::install_from::{
    PackDependency, PackFile, PackFileHash, PackFormat,
};
use crate::invite::config_bundle::{self, ConfigBundleRef};
use crate::invite::config_sync::{self, ConfigState};
pub use crate::invite::config_sync::{ConfigChoices, ConfigPlan, ConfigReport};
use crate::invite::diff::{InviteDiff, diff_packs};
use crate::invite::manifest::{
    InviteManifest, ItemLinks, LinkedItem, MANIFEST_FORMAT, curseforge_items,
    is_allowed_icon,
};
use crate::invite::read::{
    InstalledPack, InviteFile, ReadInvite, is_invite, read_invite,
};
use crate::invite::service::{UpdateService, fetch_bundle, fetch_update};
use crate::invite::stage::{
    StagedPack, pack_file_name, remove_old, stage_file,
};
use crate::invite::update::UpdateDescriptor;
use crate::ssh::content::model::Side;
use crate::ssh::content::pack::{env_for_side, pack_dependency_for};
use crate::state::State;
use crate::state::content_store::ReadableContent;
use crate::state::server_invites;
pub use crate::state::server_invites::InviteLink;
use crate::util::content_hash::hash_file;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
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
    /// CurseForge content its author does not allow to be linked, to get
    /// by hand.
    pub manual: Vec<LinkedItem>,
    /// The instance this invite was installed as before, if it was.
    pub instance_id: Option<String>,
    pub installed_revision: Option<u64>,
    /// What installing it changes in that instance.
    pub diffs: Vec<InviteDiff>,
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
    staged: Option<&StagedPack>,
    read: ReadInvite,
    state: &State,
) -> crate::Result<InvitePreview> {
    let linked =
        server_invites::get_by_invite(&read.manifest.invite_id, &state.pool)
            .await?;
    refuse_other_owner(linked.as_ref(), read.manifest.update_service.as_ref())?;
    let diffs = linked
        .as_ref()
        .map(|row| diff_packs(&installed_of(row), &read.installed))
        .unwrap_or_default();
    let manifest = read.manifest;
    Ok(InvitePreview {
        staged_path: staged.map(|staged| staged.path.clone()),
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
    let hint = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staged = stage_file(&path, &hint, &invites_dir).await?;
    let Some(read) = read_invite(&staged.path).await? else {
        return Ok(None);
    };
    Ok(Some(preview_of(Some(&staged), read, &state).await?))
}

/// Records that the instance was made from, or updated to, the invite in
/// `staged_path`, which must be one [`read`] returned.
#[tracing::instrument]
pub async fn link(
    instance_id: String,
    staged_path: PathBuf,
) -> crate::Result<InviteLink> {
    let state = State::get().await?;
    let not_read = || input_error("this invite was not read by the app");
    let staged_path =
        dunce::canonicalize(&staged_path).map_err(|_| not_read())?;
    let invites_dir = dunce::canonicalize(state.directories.invites_dir())
        .map_err(|_| not_read())?;
    if !staged_path.starts_with(&invites_dir) {
        return Err(not_read());
    }
    let read = read_invite(&staged_path)
        .await?
        .ok_or_else(|| input_error("this file is not an invite"))?;
    let existing =
        server_invites::get_by_invite(&read.manifest.invite_id, &state.pool)
            .await?;
    refuse_other_owner(
        existing.as_ref(),
        read.manifest.update_service.as_ref(),
    )?;
    let config_state = if existing
        .as_ref()
        .is_none_or(|row| row.instance_id != instance_id)
    {
        ConfigState::seed(&read.installed.files).to_json()?
    } else {
        "{}".to_owned()
    };
    let row = InviteLink {
        invite_id: read.manifest.invite_id.clone(),
        instance_id,
        server_name: read.manifest.server_name.trim().to_owned(),
        address: read.manifest.address.trim().to_owned(),
        service_id: read
            .manifest
            .update_service
            .as_ref()
            .map(|service| service.id.clone()),
        service_key: read
            .manifest
            .update_service
            .as_ref()
            .map(|service| service.public_key.clone()),
        revision: read.manifest.revision,
        auto_update: existing.is_some_and(|row| row.auto_update),
        installed: serde_json::to_string(&read.installed)?,
        config_state: String::new(),
        config_pending: Vec::new(),
    }
    .with_config_state(config_state);
    server_invites::upsert(&row, &state.pool).await?;
    use_pack_icon(&row.instance_id, read.manifest.icon_url.as_deref(), &state)
        .await;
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

/// Puts the update pack staged by [`check_update`] on the instance. The
/// player's own changes to the content (mods removed, disabled or added) are
/// kept through the change history when the instance has one; an instance
/// without a baseline gets the plain install, which starts its history.
#[tracing::instrument]
pub async fn install_update(
    instance_id: &str,
    staged_path: PathBuf,
) -> crate::Result<crate::install::InstallJobSnapshot> {
    let state = State::get().await?;
    if !staged_path.starts_with(state.directories.invites_dir()) {
        return Err(input_error("this update was not made by the app"));
    }
    let location =
        crate::api::pack::install_from::CreatePackLocation::FromFile {
            path: staged_path,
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

/// Where a file the invite carried is in the instance now, with the path to
/// carry it under. A file the player disabled keeps its `.disabled` name, so
/// an update does not enable it again.
async fn carried_location(
    instance_dir: &Path,
    path: &str,
) -> Option<(PathBuf, String)> {
    let enabled = path.trim_end_matches(".disabled");
    for candidate in [
        path.to_owned(),
        enabled.to_owned(),
        format!("{enabled}.disabled"),
    ] {
        let local = instance_dir.join(&candidate);
        if tokio::fs::try_exists(&local).await.unwrap_or(false) {
            return Some((local, candidate));
        }
    }
    None
}

/// Makes the pack that brings an instance to the revision of an
/// `update.json`: the files it lists, linked, and the files the invite
/// carried, as they are in the instance now.
async fn build_update_pack(
    row: &InviteLink,
    descriptor: &crate::invite::update::UpdateDescriptor,
    instance_dir: &Path,
) -> crate::Result<PathBuf> {
    let installed = installed_of(row);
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
    let index = PackFormat {
        game: "minecraft".to_owned(),
        format_version: 1,
        version_id: format!("r{}", descriptor.revision),
        name: row.server_name.clone(),
        summary: None,
        files: descriptor.items.iter().filter_map(pack_file).collect(),
        dependencies,
    };

    let mut carried = Vec::new();
    let mut embedded = BTreeMap::new();
    for file in installed.files.iter().filter(|file| file.embedded) {
        let Some((local, path)) =
            carried_location(instance_dir, &file.path).await
        else {
            continue;
        };
        let Ok(metadata) = tokio::fs::metadata(&local).await else {
            continue;
        };
        let folder = if file.server_side {
            "overrides"
        } else {
            "client-overrides"
        };
        let entry = format!("{folder}/{path}");
        embedded.insert(entry.clone(), hash_file(&local).await?.sha512);
        carried.push((ReadableContent::Local(local), entry, metadata.len()));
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
        embedded,
        curseforge: curseforge_items(&descriptor.items),
        links: item_links(&descriptor.items),
    };
    manifest.validate()?;
    let extra = vec![(
        crate::invite::manifest::MANIFEST_ENTRY.to_owned(),
        manifest.to_bytes()?,
    )];
    let data = serde_json::to_vec_pretty(&index)?;
    tokio::task::spawn_blocking(move || -> crate::Result<PathBuf> {
        let file = tempfile::Builder::new().suffix(".mrpack").tempfile()?;
        write_mrpack_archive(file.as_file(), carried, &extra, &data, |_| {
            Ok(())
        })?;
        let (_, path) = file.keep().map_err(|error| error.error)?;
        Ok(path)
    })
    .await?
}

/// How long a check may wait for the update link, so a link that is down
/// never keeps the game from starting.
const CHECK_TIMEOUT: Duration = Duration::from_secs(6);
const DESCRIPTOR_TIMEOUT: Duration = Duration::from_secs(20);
const BUNDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What an update changes, worked out from its `update.json` and the files
/// the instance holds now, without building the pack that installs it.
fn update_preview(
    row: &InviteLink,
    descriptor: &UpdateDescriptor,
) -> InvitePreview {
    let installed = installed_of(row);
    let mut next = descriptor.installed_pack();
    next.files
        .extend(installed.files.iter().filter(|file| file.embedded).cloned());
    next.files.sort_by(|a, b| a.path.cmp(&b.path));
    let diffs = diff_packs(&installed, &next);
    let address = descriptor.address.as_deref().map_or_else(
        || row.address.clone(),
        |address| address.trim().to_owned(),
    );
    InvitePreview {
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

/// Looks at the `update.json` of an invite. When it is a newer revision,
/// says what it changes: the files it would put in the instance are only
/// built when the player confirms, see [`prepare_update`].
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
    Ok(InviteCheck {
        latest_revision: Some(descriptor.revision),
        update: Some(InviteUpdate {
            revision: descriptor.revision,
            preview: update_preview(&row, &descriptor),
            config,
        }),
    })
}

/// Builds the pack that brings the instance to `revision` of the update the
/// owner published, and keeps a copy of it that cannot change, ready to be
/// installed.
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
    let instance_dir = crate::api::instance::get_full_path(instance_id).await?;
    let built = build_update_pack(&row, &descriptor, &instance_dir).await?;
    let staged = stage_file(
        &built,
        &pack_file_name(&row.server_name),
        &state.directories.invites_dir(),
    )
    .await;
    let _ = tokio::fs::remove_file(&built).await;
    let staged = staged?;
    let read = read_invite(&staged.path)
        .await?
        .ok_or_else(|| input_error("the update could not be read"))?;
    preview_of(Some(&staged), read, &state).await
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
            invite_id: "a".to_owned(),
            revision,
            icon_url: None,
            game_version: Some("1.21.1".to_owned()),
            loader: None,
            loader_version: None,
            address: None,
            items,
            config_bundle: None,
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
            invite_id: "a".to_owned(),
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

        let preview = update_preview(&row, &descriptor);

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
