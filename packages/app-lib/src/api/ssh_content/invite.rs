//! Invites to a self-hosted server and the publication of their updates,
//! made on top of the modpack export: an invite is a player-only pack with
//! the CurseForge content linked, and an update is what such a pack holds,
//! as a self-contained `update.json`.
use super::ProgressCallback;
use super::install::{curseforge_requires, modrinth_requires};
use super::invite_config::{
    build_published_bundle, load_selection, pinned_paths, remember_published,
};
use super::refresh::load_server;
use super::share::{ExportRequest, ExportedPack, export_pack};
use crate::api::pack::install_from::EnvType;
use crate::api::pack::install_from::PackFile;
use crate::api::pack::install_from::PackFileHash;
use crate::api::server_invite::{self, InvitePreview};
use crate::api::ssh_files::with_client;
use crate::api::ssh_servers::secret_key;
use crate::curseforge::{self, client, download::file_page_url, model};
use crate::error::input_error;
use crate::invite::manifest::{
    InviteManifest, LinkedItem, MANIFEST_FORMAT, curseforge_items,
};
use crate::invite::service::{self, PublishKey};
use crate::invite::update::{
    UPDATE_FORMAT, UpdateDescriptor, is_allowed_download,
};
use crate::ssh::content::manifest::{self, RemoteManifest};
use crate::ssh::content::model::{SOURCE_CURSEFORGE, Side, file_name};
use crate::ssh::content::pack::{
    ExportItem, ExportPlan, HostedFile, pack_path, side_from_env,
};
use crate::ssh::content::reconcile::Entry;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::local_error;
use crate::state::ssh_servers::{self, SshServer};
use crate::state::{CachedEntry, SideType, State};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// What an invite shares of a server: the content folders and the folders
const INVITE_PATHS: [&str; 7] = [
    "mods",
    "datapacks",
    "resourcepacks",
    "shaderpacks",
    "config",
    "defaultconfigs",
    "kubejs",
];
const REFRESH_AFTER_SECS: i64 = 7 * 24 * 60 * 60;
const BETWEEN_WRITES: Duration = Duration::from_millis(1500);

/// A CurseForge file of the server, with what CurseForge says about it.
pub(super) struct CurseForgeEntry {
    project_id: String,
    version_id: String,
    name: String,
    sha1: Option<String>,
    sha512: Option<String>,
    side: Side,
    pack_path: String,
    file: Option<model::File>,
}

/// What the records of the server say about a file of the pack, kept when
/// it was installed or looked up, so that sharing does not have to ask a
/// site again.
pub(super) struct StoredLinks {
    project_id: Option<String>,
    requires: Option<Vec<String>>,
    dependency: bool,
}

/// The stored records of every file, by the path it has in the pack. A file
/// counts as a dependency while a project it was installed for is still on
/// the server.
pub(super) fn stored_links(entries: &[Entry]) -> HashMap<String, StoredLinks> {
    let present: HashSet<&str> = entries
        .iter()
        .filter_map(|entry| entry.row.project_id.as_deref())
        .collect();
    entries
        .iter()
        .map(|entry| {
            let row = &entry.row;
            (
                pack_path(row.kind, &row.path),
                StoredLinks {
                    project_id: row.project_id.clone(),
                    requires: row.requires.clone(),
                    dependency: row
                        .dependency_of
                        .iter()
                        .any(|parent| present.contains(parent.as_str())),
                },
            )
        })
        .collect()
}

/// The CurseForge files among the content of the server, by the path they
/// have on it.
pub(super) async fn curseforge_entries(
    entries: &[Entry],
) -> HashMap<String, CurseForgeEntry> {
    let found: Vec<(&Entry, u32)> = entries
        .iter()
        .filter(|entry| {
            entry.row.source == SOURCE_CURSEFORGE
                && entry.row.project_id.is_some()
        })
        .filter_map(|entry| {
            let id = curseforge::parse_id(entry.row.version_id.as_deref()?)?;
            Some((entry, id))
        })
        .collect();
    if found.is_empty() {
        return HashMap::new();
    }
    let ids: Vec<u32> = found.iter().map(|(_, id)| *id).collect();
    let files: HashMap<u32, model::File> = match client::shared() {
        Ok(client) => client
            .get_files_by_ids(&ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|file| (file.id, file))
            .collect(),
        Err(_) => HashMap::new(),
    };
    found
        .into_iter()
        .map(|(entry, id)| {
            let row = &entry.row;
            (
                row.path.clone(),
                CurseForgeEntry {
                    project_id: row.project_id.clone().unwrap_or_default(),
                    version_id: row.version_id.clone().unwrap_or_default(),
                    name: entry.file.active_name().to_owned(),
                    sha1: row.sha1.clone(),
                    sha512: row.sha512.clone(),
                    side: row.side,
                    pack_path: pack_path(row.kind, &row.path),
                    file: files.get(&id).cloned(),
                },
            )
        })
        .collect()
}

/// The file CurseForge serves for the content, when it allows downloads
/// from its hosts and it is the very file the server has.
pub(super) fn hosted(entry: &CurseForgeEntry) -> Option<HostedFile> {
    let file = entry.file.as_ref()?;
    let url = file.download_url.as_deref().filter(|url| !url.is_empty())?;
    if !is_allowed_download(url) {
        return None;
    }
    let sha1 = entry.sha1.clone()?;
    let sha512 = entry.sha512.clone()?;
    if file
        .hash(model::HASH_SHA1)
        .is_some_and(|expected| !expected.eq_ignore_ascii_case(&sha1))
    {
        return None;
    }
    Some(HostedFile {
        url: url.to_owned(),
        size: u32::try_from(file.file_length).ok()?,
        sha1,
        sha512,
    })
}

/// Takes the CurseForge content that cannot be linked out of the items:
/// it is never carried in an invite, the players get it by hand.
pub(super) fn split_manual(
    items: Vec<ExportItem>,
    linked: &HashMap<String, CurseForgeEntry>,
) -> (Vec<ExportItem>, Vec<ExportItem>) {
    items.into_iter().partition(|item| {
        item.hosted.is_some() || !linked.contains_key(&item.path)
    })
}

/// The content revision an invite or an update is made from: the revision of
/// the manifest on the server, as it is after the last change was written.
/// Asking for a new one raises the manifest past the revision published
/// last, so that something can be published when nothing it tracks changed.
pub(super) async fn settle_revision(
    server: &SshServer,
    new_revision: bool,
) -> crate::Result<u64> {
    let published = server.published_revision;
    with_client(&server.id, Retry::Safe, |client| async move {
        let mut manifest = match manifest::read(&client).await? {
            RemoteManifest::Present(manifest) => manifest,
            RemoteManifest::Missing | RemoteManifest::Corrupt => return Ok(0),
            RemoteManifest::Unsupported => {
                return Err(input_error(
                    "the content of this server was recorded by a newer Monolith, update Monolith to share it",
                ));
            }
        };
        match published {
            Some(published) if new_revision && manifest.revision <= published => {
                manifest.revision = published + 1;
                manifest.updated_at = chrono::Utc::now();
                manifest::write(&client, &manifest).await?;
                Ok(manifest.revision)
            }
            _ => Ok(manifest.revision),
        }
    })
    .await
}

fn client_side(side: Side) -> String {
    match side {
        Side::Client => "client",
        _ => "both",
    }
    .to_owned()
}

fn modrinth_ids(url: &str) -> (Option<String>, Option<String>) {
    let mut parts = url
        .strip_prefix("https://cdn.modrinth.com/data/")
        .unwrap_or_default()
        .split('/');
    let project = parts.next().filter(|part| !part.is_empty());
    let version = (parts.next() == Some("versions"))
        .then(|| parts.next())
        .flatten()
        .filter(|part| !part.is_empty());
    (project.map(str::to_owned), version.map(str::to_owned))
}

fn curseforge_requirements(entry: &CurseForgeEntry) -> Vec<String> {
    entry
        .file
        .as_ref()
        .map(curseforge_requires)
        .unwrap_or_default()
}

/// The projects the Modrinth versions of the pack need, by version. A
/// version that cannot be looked up is left out, so what it brings in is
/// not labelled instead of labelled wrongly.
pub(super) async fn modrinth_requirements(
    state: &State,
    version_ids: &[&str],
) -> HashMap<String, Vec<String>> {
    if version_ids.is_empty() {
        return HashMap::new();
    }
    match CachedEntry::get_version_many(
        version_ids,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(versions) => versions
            .into_iter()
            .map(|version| {
                let needed = modrinth_requires(&version);
                (version.id, needed)
            })
            .collect(),
        Err(error) => {
            tracing::warn!("could not read what the content needs: {error}");
            HashMap::new()
        }
    }
}

async fn manual_item(
    entry: &CurseForgeEntry,
    item: &ExportItem,
    stored: &HashMap<String, StoredLinks>,
) -> LinkedItem {
    let page_url = match (&entry.file, client::shared()) {
        (Some(file), Ok(client)) => client
            .get_mod(file.mod_id)
            .await
            .ok()
            .map(|project| file_page_url(&project, file.id)),
        _ => None,
    };
    LinkedItem {
        source: "curseforge".to_owned(),
        path: entry.pack_path.clone(),
        name: entry.name.clone(),
        project_id: Some(entry.project_id.clone()),
        version_id: Some(entry.version_id.clone()),
        url: None,
        page_url,
        sha1: entry.sha1.clone(),
        sha512: entry.sha512.clone(),
        size: item.size,
        side: client_side(entry.side),
        requires: stored
            .get(&entry.pack_path)
            .and_then(|links| links.requires.clone())
            .unwrap_or_else(|| curseforge_requirements(entry)),
        dependency: stored
            .get(&entry.pack_path)
            .is_some_and(|links| links.dependency),
    }
}

/// The items of an update for the files of a pack. What a file needs and
/// whether it came in as a dependency is what the records of the server say;
/// only a file with no record falls back to what its site says.
fn link_items(
    files: &[PackFile],
    by_pack_path: &HashMap<&str, &CurseForgeEntry>,
    stored: &HashMap<String, StoredLinks>,
    modrinth_needs: &HashMap<String, Vec<String>>,
) -> Vec<LinkedItem> {
    let mut items = Vec::new();
    for file in files {
        let env = file.env.as_ref();
        if env.is_some_and(|env| {
            env.get(&EnvType::Client) == Some(&SideType::Unsupported)
        }) {
            continue;
        }
        let url = file.downloads.first().cloned();
        let path = file.path.as_str().to_owned();
        let name = file_name(&path).to_owned();
        let curseforge = by_pack_path.get(path.as_str());
        let kept = stored.get(path.as_str());
        let (source, project_id, version_id) = match curseforge {
            Some(entry) => (
                "curseforge",
                Some(entry.project_id.clone()),
                Some(entry.version_id.clone()),
            ),
            None => {
                let (project, version) =
                    modrinth_ids(url.as_deref().unwrap_or_default());
                (
                    "modrinth",
                    project.or_else(|| {
                        kept.and_then(|links| links.project_id.clone())
                    }),
                    version,
                )
            }
        };
        let requires =
            match (kept.and_then(|links| links.requires.clone()), curseforge) {
                (Some(requires), _) => requires,
                (None, Some(entry)) => curseforge_requirements(entry),
                (None, None) => version_id
                    .as_ref()
                    .and_then(|id| modrinth_needs.get(id))
                    .cloned()
                    .unwrap_or_default(),
            };
        items.push(LinkedItem {
            source: source.to_owned(),
            path,
            name,
            project_id,
            version_id,
            url,
            page_url: None,
            sha1: file.hashes.get(&PackFileHash::Sha1).cloned(),
            sha512: file.hashes.get(&PackFileHash::Sha512).cloned(),
            size: u64::from(file.file_size),
            side: client_side(side_from_env(env)),
            requires,
            dependency: kept.is_some_and(|links| links.dependency),
        });
    }
    items
}

/// The manifest an invite carries and the `update.json` of the same
/// revision, from what the plan holds.
pub(super) async fn describe(
    state: &State,
    server: &SshServer,
    plan: &ExportPlan,
    linked: &HashMap<String, CurseForgeEntry>,
    stored: &HashMap<String, StoredLinks>,
    manual: Vec<ExportItem>,
    revision: u64,
) -> crate::Result<(InviteManifest, UpdateDescriptor)> {
    let icon_url = match &server.modpack {
        Some(link) => super::modpack::modpack_icon_url(state, link)
            .await
            .filter(|url| crate::invite::manifest::is_allowed_icon(url)),
        None => None,
    };
    let address = server
        .join_address
        .clone()
        .filter(|address| !address.trim().is_empty())
        .ok_or_else(|| {
            input_error("set the address players join with in the settings of this server")
        })?;
    let invite_id =
        ssh_servers::ensure_invite_id(&server.id, &state.pool).await?;
    let by_pack_path: HashMap<&str, &CurseForgeEntry> = linked
        .values()
        .map(|entry| (entry.pack_path.as_str(), entry))
        .collect();

    let modrinth_versions: Vec<String> = plan
        .index
        .files
        .iter()
        .filter(|file| !by_pack_path.contains_key(file.path.as_str()))
        .filter(|file| {
            stored
                .get(file.path.as_str())
                .is_none_or(|links| links.requires.is_none())
        })
        .filter_map(|file| modrinth_ids(file.downloads.first()?).1)
        .collect();
    let modrinth_versions: Vec<&str> =
        modrinth_versions.iter().map(String::as_str).collect();
    let modrinth_needs = modrinth_requirements(state, &modrinth_versions).await;

    let mut items =
        link_items(&plan.index.files, &by_pack_path, stored, &modrinth_needs);
    for item in &manual {
        if let Some(entry) = linked.get(&item.path) {
            items.push(manual_item(entry, item, stored).await);
        }
    }

    let loader = crate::ssh::content::pack::loader_of(&plan.index.dependencies);
    let manifest = InviteManifest {
        format: MANIFEST_FORMAT,
        server_name: server.name.clone(),
        address,
        game_version: server.game_version.clone(),
        loader: loader.as_ref().map(|(name, _)| (*name).to_owned()),
        loader_version: loader.as_ref().map(|(_, version)| version.clone()),
        invite_id: invite_id.clone(),
        revision,
        icon_url: icon_url.clone(),
        update_service: Some(publish_key(state, &server.id).await?.service()),
        embedded: BTreeMap::new(),
        curseforge: curseforge_items(&items),
        links: server_invite::item_links(&items),
    };
    manifest.validate()?;
    let descriptor = UpdateDescriptor {
        format: UPDATE_FORMAT,
        invite_id,
        revision,
        icon_url,
        game_version: manifest.game_version.clone(),
        loader: manifest.loader.clone(),
        loader_version: manifest.loader_version.clone(),
        changelog: None,
        address: Some(manifest.address.trim().to_owned()),
        items,
        config_bundle: None,
    };
    Ok((manifest, descriptor))
}

fn invite_request(
    destination: Option<PathBuf>,
    new_revision: bool,
    pinned_files: Vec<String>,
) -> ExportRequest {
    ExportRequest {
        destination,
        included: INVITE_PATHS.map(str::to_owned).to_vec(),
        excluded: Vec::new(),
        name: None,
        version_id: None,
        summary: None,
        player_only: true,
        invite: true,
        new_revision,
        pinned_files,
    }
}

/// Where the Play tab stands: what is published against what the server
/// has now.
#[derive(Debug, Clone, Serialize)]
pub struct InviteState {
    /// The revision of the content now.
    pub content_revision: u64,
    /// The revision of the update published last, if one was.
    pub published_revision: Option<u64>,
    pub service_configured: bool,
    pub config_selected: usize,
    pub config_reviewed: bool,
}

pub async fn invite_state(id: &str) -> crate::Result<InviteState> {
    let state = State::get().await?;
    let server = load_server(&state, id).await?;
    let content_revision = settle_revision(&server, false).await?;
    let selection = load_selection(&state.pool, id).await?;
    Ok(InviteState {
        config_selected: selection.selected.len(),
        config_reviewed: !selection.reviewed.is_empty(),
        content_revision,
        published_revision: server.published_revision,
        service_configured: service::is_configured(),
    })
}

/// Writes an invite for the server to `destination`.
#[tracing::instrument(skip(progress, cancel))]
pub async fn create_invite(
    id: &str,
    destination: PathBuf,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<()> {
    let state = State::get().await?;
    let pinned = pinned_paths(&state, id).await?;
    export_pack(
        id,
        invite_request(Some(destination), false, pinned),
        progress,
        cancel,
    )
    .await
    .map(|_| ())
}

/// Makes the owner's own copy of the server's pack and reads it as an
/// invite, so the owner plays through the same path the players do.
#[tracing::instrument(skip(progress, cancel))]
pub async fn stage_own_invite(
    id: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<InvitePreview> {
    let work = tempfile::tempdir().map_err(local_error)?;
    let path = work.path().join("server.mrpack");
    let state = State::get().await?;
    let pinned = pinned_paths(&state, id).await?;
    export_pack(
        id,
        invite_request(Some(path.clone()), false, pinned),
        progress,
        cancel,
    )
    .await?;
    server_invite::read(path).await?.ok_or_else(|| {
        input_error("the pack of this server could not be read as an invite")
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct PublishReport {
    pub revision: u64,
    pub config_files: usize,
}

async fn publish_key(state: &State, id: &str) -> crate::Result<PublishKey> {
    let context = format!("{id}:publish");
    if let Some(blob) = ssh_servers::publish_key(id, &state.pool).await? {
        let encoded = secret_key().await?.decrypt(&context, &blob)?;
        return PublishKey::from_encoded(&encoded);
    }
    let (key, encoded) = PublishKey::generate()?;
    let blob = secret_key().await?.encrypt(&context, &encoded)?;
    ssh_servers::set_publish_key(id, &blob, &state.pool).await?;
    Ok(key)
}

/// Publishes the content of the server now as the update of its invite.
#[tracing::instrument(skip(progress, cancel))]
pub async fn publish_update(
    id: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<PublishReport> {
    let state = State::get().await?;
    load_server(&state, id).await?;
    if !service::is_configured() {
        return Err(input_error(
            "this build of Monolith has no update service set up",
        ));
    }
    let key = publish_key(&state, id).await?;
    let selection = load_selection(&state.pool, id).await?;
    let bundle = build_published_bundle(id, &selection).await?;
    let ExportedPack {
        revision,
        descriptor,
    } = export_pack(
        id,
        invite_request(None, true, Vec::new()),
        progress,
        cancel,
    )
    .await?;
    let mut descriptor = descriptor
        .ok_or_else(|| input_error("nothing is selected to share"))?;
    descriptor.config_bundle =
        bundle.as_ref().map(|bundle| bundle.reference.clone());
    let wrote_bundle = match &bundle {
        Some(bundle) => {
            service::put_bundle(&key, bundle.archive.clone()).await?;
            true
        }
        None if selection.bundle_published => {
            service::delete_bundle(&key).await?;
            true
        }
        None => false,
    };
    remember_published(&state.pool, id, bundle.is_some()).await?;
    if wrote_bundle {
        tokio::time::sleep(BETWEEN_WRITES).await;
    }
    service::publish_update(&key, serde_json::to_vec_pretty(&descriptor)?)
        .await?;
    ssh_servers::set_published_revision(id, revision, &state.pool).await?;
    ssh_servers::set_service_synced_at(
        id,
        chrono::Utc::now().timestamp(),
        &state.pool,
    )
    .await?;
    Ok(PublishReport {
        revision,
        config_files: descriptor
            .config_bundle
            .as_ref()
            .map_or(0, |bundle| bundle.files.len()),
    })
}

/// Asks the update service to keep what the server published, when the last
/// publish or refresh is older than [`REFRESH_AFTER_SECS`]. The service
/// forgets files that nobody refreshes.
pub async fn refresh_published_update(id: &str) -> crate::Result<()> {
    if !service::is_configured() {
        return Ok(());
    }
    let state = State::get().await?;
    let server = load_server(&state, id).await?;
    if server.published_revision.is_none() {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp();
    let synced = ssh_servers::service_synced_at(id, &state.pool).await?;
    if synced
        .is_some_and(|synced| (0..REFRESH_AFTER_SECS).contains(&(now - synced)))
    {
        return Ok(());
    }
    let key = publish_key(&state, id).await?;
    service::touch(&key).await?;
    ssh_servers::set_service_synced_at(id, now, &state.pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::manifest::ItemLinks;

    fn modrinth_file(path: &str, project: &str, version: &str) -> PackFile {
        PackFile {
            path: path.to_owned().try_into().unwrap(),
            hashes: HashMap::from([
                (PackFileHash::Sha1, "a".repeat(40)),
                (PackFileHash::Sha512, "b".repeat(128)),
            ]),
            env: None,
            downloads: vec![format!(
                "https://cdn.modrinth.com/data/{project}/versions/{version}/{path}"
            )],
            file_size: 10,
        }
    }

    fn kept(
        project: &str,
        requires: Option<&[&str]>,
        dependency: bool,
    ) -> StoredLinks {
        StoredLinks {
            project_id: Some(project.to_owned()),
            requires: requires
                .map(|ids| ids.iter().map(|id| (*id).to_owned()).collect()),
            dependency,
        }
    }

    #[test]
    fn what_the_server_recorded_is_published_without_asking_a_site() {
        let files = vec![
            modrinth_file("mods/litematica.jar", "litematica-id", "v1"),
            modrinth_file("mods/malilib.jar", "malilib-id", "v2"),
        ];
        let stored = HashMap::from([
            (
                "mods/litematica.jar".to_owned(),
                kept("litematica-id", Some(&["malilib-id"]), false),
            ),
            (
                "mods/malilib.jar".to_owned(),
                kept("malilib-id", Some(&[]), true),
            ),
        ]);

        let items =
            link_items(&files, &HashMap::new(), &stored, &HashMap::new());

        assert_eq!(items[0].requires, vec!["malilib-id".to_owned()]);
        assert!(!items[0].dependency);
        assert!(items[1].requires.is_empty());
        assert!(items[1].dependency);
        assert_eq!(items[1].project_id.as_deref(), Some("malilib-id"));
    }

    #[test]
    fn a_file_without_a_record_falls_back_to_what_the_site_said() {
        let files =
            vec![modrinth_file("mods/litematica.jar", "litematica-id", "v1")];
        let needs =
            HashMap::from([("v1".to_owned(), vec!["malilib-id".to_owned()])]);

        let items =
            link_items(&files, &HashMap::new(), &HashMap::new(), &needs);

        assert_eq!(items[0].requires, vec!["malilib-id".to_owned()]);
        assert!(!items[0].dependency);
    }

    #[test]
    fn the_published_items_label_the_library_and_not_the_mod() {
        let files = vec![
            modrinth_file("mods/litematica.jar", "litematica-id", "v1"),
            modrinth_file("mods/malilib.jar", "malilib-id", "v2"),
        ];
        let stored = HashMap::from([
            (
                "mods/litematica.jar".to_owned(),
                kept("litematica-id", Some(&["malilib-id"]), false),
            ),
            (
                "mods/malilib.jar".to_owned(),
                kept("malilib-id", Some(&[]), true),
            ),
        ]);
        let items =
            link_items(&files, &HashMap::new(), &stored, &HashMap::new());
        let descriptor = UpdateDescriptor {
            format: UPDATE_FORMAT,
            invite_id: "0123456789abcdef".to_owned(),
            revision: 2,
            icon_url: None,
            game_version: Some("1.21.1".to_owned()),
            loader: None,
            loader_version: None,
            changelog: None,
            address: None,
            items,
            config_bundle: None,
        };
        let links: BTreeMap<String, ItemLinks> = descriptor
            .items
            .iter()
            .map(|item| (item.path.clone(), ItemLinks::from(item)))
            .collect();
        let mut new = descriptor.installed_pack();
        for file in &mut new.files {
            let known = &links[&file.path];
            file.project_id.clone_from(&known.project_id);
            file.requires.clone_from(&known.requires);
            file.dependency = known.dependency;
        }

        let diffs = crate::invite::diff::diff_packs(
            &crate::invite::read::InstalledPack {
                game_version: Some("1.21.1".to_owned()),
                ..Default::default()
            },
            &new,
        );

        let labelled: Vec<(&str, bool)> = diffs
            .iter()
            .map(|diff| (diff.file_name.as_deref().unwrap(), diff.dependency))
            .collect();
        assert_eq!(
            labelled,
            vec![("litematica.jar", false), ("malilib.jar", true)]
        );
    }

    #[test]
    fn modrinth_ids_come_from_the_download_address() {
        assert_eq!(
            modrinth_ids(
                "https://cdn.modrinth.com/data/AABB/versions/CCDD/a.jar"
            ),
            (Some("AABB".to_owned()), Some("CCDD".to_owned()))
        );
        assert_eq!(
            modrinth_ids("https://edge.forgecdn.net/files/1/2/a.jar"),
            (None, None)
        );
    }
}
