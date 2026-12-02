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
use crate::invite::diff::{DiffKind, InviteDiff, diff_packs};
use crate::invite::manifest::{
    InviteManifest, ItemLinks, LinkedItem, MANIFEST_FORMAT, curseforge_items,
    is_allowed_icon,
};
use crate::invite::read::{
    InstalledPack, InviteFile, ReadInvite, is_invite, read_invite,
};
use crate::invite::service::{fetch_bundle, fetch_update};
use crate::invite::stage::{
    StagedPack, pack_file_name, remove_old, stage_file,
};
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
    pub staged_path: PathBuf,
    pub invite_id: String,
    pub server_name: String,
    pub address: String,
    pub revision: u64,
    pub service_id: Option<String>,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub files: Vec<InviteFile>,
    /// CurseForge content its author does not allow to be linked, to get
    /// by hand.
    pub manual: Vec<LinkedItem>,
    /// Files the invite carries, which an update by link does not change.
    pub custom_files: usize,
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
    pub changelog: Option<String>,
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

fn is_newer_revision(published: u64, installed: u64) -> bool {
    published > installed
}

fn installed_of(row: &InviteLink) -> InstalledPack {
    serde_json::from_str(&row.installed).unwrap_or_default()
}

async fn preview_of(
    staged: &StagedPack,
    read: ReadInvite,
    state: &State,
) -> crate::Result<InvitePreview> {
    let linked =
        server_invites::get_by_invite(&read.manifest.invite_id, &state.pool)
            .await?;
    let diffs = linked
        .as_ref()
        .map(|row| diff_packs(&installed_of(row), &read.installed))
        .unwrap_or_default();
    let manifest = read.manifest;
    Ok(InvitePreview {
        staged_path: staged.path.clone(),
        invite_id: manifest.invite_id,
        server_name: manifest.server_name.trim().to_owned(),
        address: manifest.address.trim().to_owned(),
        revision: manifest.revision,
        service_id: manifest.update_service.map(|service| service.id),
        game_version: read.installed.game_version.clone(),
        loader: read.installed.loader.clone(),
        loader_version: read.installed.loader_version.clone(),
        custom_files: read
            .installed
            .files
            .iter()
            .filter(|f| f.embedded)
            .count(),
        files: read.installed.files,
        manual: manifest
            .curseforge
            .into_iter()
            .filter(|item| item.url.is_none())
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
    Ok(Some(preview_of(&staged, read, &state).await?))
}

/// Records that the instance was made from, or updated to, the invite in
/// `staged_path`, which must be one [`read`] returned.
#[tracing::instrument]
pub async fn link(
    instance_id: String,
    staged_path: PathBuf,
) -> crate::Result<InviteLink> {
    let state = State::get().await?;
    if !staged_path.starts_with(state.directories.invites_dir()) {
        return Err(input_error("this invite was not read by the app"));
    }
    let read = read_invite(&staged_path)
        .await?
        .ok_or_else(|| input_error("this file is not an invite"))?;
    let existing =
        server_invites::get_by_invite(&read.manifest.invite_id, &state.pool)
            .await?;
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
        auto_update: existing.as_ref().is_some_and(|row| row.auto_update),
        last_checked: existing.and_then(|row| row.last_checked),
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

pub async fn list() -> crate::Result<Vec<InviteLink>> {
    let state = State::get().await?;
    server_invites::list(&state.pool).await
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
        let local = instance_dir.join(&file.path);
        let Ok(metadata) = tokio::fs::metadata(&local).await else {
            continue;
        };
        let folder = if file.server_side {
            "overrides"
        } else {
            "client-overrides"
        };
        let entry = format!("{folder}/{}", file.path);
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

/// How long a background check leaves an invite alone after looking at it.
const BACKGROUND_CHECK_EVERY_SECS: i64 = 4 * 60 * 60;
/// How long a check made because the player pressed Play may wait for the
/// update link, so a link that is down never keeps the game from starting.
const PLAY_CHECK_TIMEOUT: Duration = Duration::from_secs(6);
const BACKGROUND_CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether an invite is to be looked at now. A check the player asked for
/// by pressing Play always is; a background one waits until the last look is
/// a few hours old.
fn is_check_due(last_checked: Option<i64>, now: i64, background: bool) -> bool {
    if !background {
        return true;
    }
    match last_checked {
        Some(last) => last > now || now - last >= BACKGROUND_CHECK_EVERY_SECS,
        None => true,
    }
}

/// Looks at the `update.json` of an invite. When it is a newer revision,
/// builds the update, reads it like any invite and says what it changes.
/// A `background` check skips invites looked at recently; one made for
/// Play never does and gives up on the service quickly.
#[tracing::instrument]
pub async fn check_update(
    instance_id: &str,
    background: bool,
) -> crate::Result<InviteCheck> {
    let state = State::get().await?;
    let Some(mut row) =
        server_invites::get_by_instance(instance_id, &state.pool).await?
    else {
        return Ok(InviteCheck::default());
    };
    let Some(service) = row.service() else {
        return Ok(InviteCheck::default());
    };
    let now = chrono::Utc::now().timestamp();
    if !is_check_due(row.last_checked, now, background) {
        return Ok(InviteCheck::default());
    }
    let timeout = if background {
        BACKGROUND_CHECK_TIMEOUT
    } else {
        PLAY_CHECK_TIMEOUT
    };
    let descriptor = fetch_update(&service, timeout).await;
    server_invites::set_last_checked(instance_id, now, &state.pool).await?;
    let Some(descriptor) = descriptor? else {
        return Ok(InviteCheck::default());
    };
    if descriptor.invite_id != row.invite_id {
        return Err(ErrorKind::InviteUpdateFailed(
            "the update is for another server".to_owned(),
        )
        .into());
    }
    if let Some(address) = descriptor
        .address
        .as_deref()
        .map(str::trim)
        .filter(|address| *address != row.address)
    {
        server_invites::set_address(instance_id, address, &state.pool).await?;
        row.address = address.to_owned();
    }
    let newer = is_newer_revision(descriptor.revision, row.revision);
    tracing::info!(
        instance = instance_id,
        background,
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
    let instance_dir = crate::api::instance::get_full_path(instance_id).await?;
    let config = match &descriptor.config_bundle {
        Some(bundle) => config_plan_of(&row, bundle, &instance_dir).await,
        None => None,
    };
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
    let mut preview = preview_of(&staged, read, &state).await?;
    drop_local_file_changes(&mut preview.diffs);
    Ok(InviteCheck {
        latest_revision: Some(descriptor.revision),
        update: Some(InviteUpdate {
            revision: descriptor.revision,
            changelog: descriptor.changelog,
            preview,
            config,
        }),
    })
}

fn drop_local_file_changes(diffs: &mut Vec<InviteDiff>) {
    diffs.retain(|diff| diff.kind != DiffKind::ConfigFilesUpdated);
}

async fn config_plan_of(
    row: &InviteLink,
    bundle: &ConfigBundleRef,
    instance_dir: &Path,
) -> Option<ConfigPlan> {
    let state = ConfigState::parse(&row.config_state);
    match config_sync::plan(instance_dir, &state, bundle).await {
        Ok(plan) if !plan.changes.is_empty() => Some(plan),
        Ok(_) => None,
        Err(error) => {
            tracing::warn!("could not compare the config files: {error}");
            None
        }
    }
}

const CONFIG_DESCRIPTOR_TIMEOUT: Duration = Duration::from_secs(20);
const CONFIG_BUNDLE_TIMEOUT: Duration = Duration::from_secs(60);

async fn published_bundle(
    row: &InviteLink,
) -> crate::Result<Option<ConfigBundleRef>> {
    let Some(service) = row.service() else {
        return Ok(None);
    };
    let Some(descriptor) =
        fetch_update(&service, CONFIG_DESCRIPTOR_TIMEOUT).await?
    else {
        return Ok(None);
    };
    if descriptor.invite_id != row.invite_id {
        return Err(ErrorKind::InviteUpdateFailed(
            "the update is for another server".to_owned(),
        )
        .into());
    }
    Ok(descriptor.config_bundle)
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
    let plan = config_sync::plan(
        &instance_dir,
        &ConfigState::parse(&row.config_state),
        &bundle,
    )
    .await?;
    Ok((!plan.changes.is_empty()).then_some(plan))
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
        let fetched = fetch_bundle(
            &service,
            &row.invite_id,
            &reference,
            CONFIG_BUNDLE_TIMEOUT,
        )
        .await?;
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

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn pressing_play_always_checks() {
        assert!(is_check_due(None, NOW, false));
        assert!(is_check_due(Some(NOW), NOW, false));
        assert!(is_check_due(Some(NOW - 60), NOW, false));
    }

    #[test]
    fn background_checks_wait_for_the_window() {
        assert!(is_check_due(None, NOW, true));
        assert!(!is_check_due(Some(NOW), NOW, true));
        assert!(!is_check_due(
            Some(NOW - BACKGROUND_CHECK_EVERY_SECS + 1),
            NOW,
            true
        ));
        assert!(is_check_due(
            Some(NOW - BACKGROUND_CHECK_EVERY_SECS),
            NOW,
            true
        ));
        assert!(is_check_due(Some(NOW + 100), NOW, true));
    }

    #[test]
    fn only_a_higher_published_revision_is_an_update() {
        assert!(is_newer_revision(6, 5));
        assert!(!is_newer_revision(5, 5));
        assert!(!is_newer_revision(4, 5));
    }

    #[test]
    fn a_check_that_read_nothing_says_nothing() {
        let check = InviteCheck::default();
        assert!(check.latest_revision.is_none());
        assert!(check.update.is_none());
    }

    fn diff(kind: DiffKind) -> InviteDiff {
        InviteDiff {
            kind,
            file_name: None,
            current_version_name: None,
            new_version_name: None,
            file_count: None,
            file_names: None,
            external: false,
            dependency: false,
        }
    }

    #[test]
    fn edits_of_the_player_are_not_changes_of_the_update() {
        let mut diffs = vec![
            diff(DiffKind::Added),
            diff(DiffKind::ConfigFilesUpdated),
            diff(DiffKind::Updated),
        ];

        drop_local_file_changes(&mut diffs);

        let kinds: Vec<DiffKind> = diffs.iter().map(|diff| diff.kind).collect();
        assert_eq!(kinds, vec![DiffKind::Added, DiffKind::Updated]);
    }
}
