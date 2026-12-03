//! Telling what a content file is: hashing it, looking it up on Modrinth and
//! checking whether a newer version fits the server.
use super::SshContentItem;
use super::install::{curseforge_requires, modrinth_requires};
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::curseforge;
use crate::curseforge::model::{File as CurseForgeFile, Mod as CurseForgeMod};
use crate::ssh::content::inspect;
use crate::ssh::content::model::{
    ContentKind, EntryState, SOURCE_CURSEFORGE, SOURCE_MODRINTH, derive_side,
};
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::content::reconcile::Entry;
use crate::ssh::content::scan::ScannedFile;
use crate::ssh::manager::Retry;
use crate::ssh::sftp::ProgressCallback;
use crate::state::instances::commands::{
    ResolvedMetadata, content_item_project, resolve_environment,
    resolve_metadata, resolve_owner,
};
use crate::state::ssh_content;
use crate::state::ssh_servers::SshServer;
use crate::state::{
    CachedEntry, ContentItemProject, ContentItemVersion, License,
    ReleaseChannel, State,
};
use base64::Engine;
use futures::stream::{self, StreamExt};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const HASH_CONCURRENCY: usize = 4;

/// How long the CurseForge update check of a file is trusted before it is
/// asked again, unless the user refreshes.
const CURSEFORGE_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// When each file was last checked for an update on CurseForge in this run
/// of the app, by server, project, file, Minecraft version and loader.
static CURSEFORGE_CHECKS: LazyLock<Mutex<HashMap<String, Instant>>> =
    LazyLock::new(Mutex::default);

/// Loaders that can run the same plugins.
const PLUGIN_LOADERS: [&str; 4] = ["paper", "purpur", "spigot", "bukkit"];
const MOD_LOADERS: [&str; 4] = ["fabric", "forge", "neoforge", "quilt"];

/// The loaders Modrinth should match when looking for updates of content of
/// `kind` on a server that runs `loader`, joined with `+`.
pub(super) fn update_loaders(
    kind: ContentKind,
    loader: Option<&str>,
) -> Option<String> {
    match kind {
        ContentKind::Datapack => return Some("datapack".to_owned()),
        ContentKind::ResourcePack => return Some("minecraft".to_owned()),
        ContentKind::Shader => return Some("iris".to_owned()),
        _ => {}
    }
    let loader = loader?.to_ascii_lowercase();
    match kind {
        ContentKind::Mod => {
            MOD_LOADERS.contains(&loader.as_str()).then_some(loader)
        }
        _ => PLUGIN_LOADERS
            .contains(&loader.as_str())
            .then(|| PLUGIN_LOADERS.join("+")),
    }
}

/// Reads every file that has no valid hashes yet, a few at a time, and
/// stores what it learns. Returns whether anything was hashed. A file that
/// cannot be read is skipped; a lost connection or a cancel stops it all.
pub(super) async fn hash_missing(
    state: &State,
    id: &str,
    entries: &mut [Entry],
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<bool> {
    let pending: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            !entry.row.hashes_match(entry.file.size, entry.file.modified)
                || lacks_curseforge_fingerprint(entry)
                || lacks_declared_id(entry)
        })
        .map(|(index, _)| index)
        .collect();
    if pending.is_empty() {
        return Ok(false);
    }

    let bytes_total =
        pending.iter().map(|index| entries[*index].file.size).sum();
    let report =
        TransferReporter::new(progress, bytes_total, pending.len() as u64);
    let on_bytes = |bytes| report.add_bytes(bytes);

    let jobs: Vec<(usize, ScannedFile)> = pending
        .into_iter()
        .map(|index| (index, entries[index].file.clone()))
        .collect();
    let mut results = stream::iter(jobs)
        .map(|(index, file)| {
            let on_bytes = &on_bytes;
            let report = &report;
            async move {
                report.file_started(&file.path);
                let fingerprint = with_client(id, Retry::Safe, |client| {
                    let file = file.clone();
                    async move {
                        inspect::fingerprint(&client, &file, cancel, on_bytes)
                            .await
                    }
                })
                .await;
                report.file_done(0);
                (index, fingerprint)
            }
        })
        .buffer_unordered(HASH_CONCURRENCY);

    while let Some((index, fingerprint)) = results.next().await {
        let fingerprint = match fingerprint {
            Ok(fingerprint) => fingerprint,
            Err(error) => {
                if matches!(
                    error.downcast_ref::<ErrorKind>(),
                    Some(ErrorKind::SshCancelled | ErrorKind::SshDisconnected)
                ) {
                    return Err(error);
                }
                tracing::warn!(
                    "could not read {}: {error}",
                    entries[index].file.path
                );
                continue;
            }
        };
        let entry = &mut entries[index];
        entry.row.sha1 = Some(fingerprint.sha1);
        entry.row.sha512 = Some(fingerprint.sha512);
        entry.row.size = entry.file.size;
        entry.row.modified = entry.file.modified;
        let embedded = fingerprint.embedded.unwrap_or_default();
        entry.row.embedded_name = embedded.name;
        entry.row.embedded_version = embedded.version;
        entry.row.embedded_icon = embedded.icon;
        entry.row.curseforge_fingerprint = fingerprint.curseforge;
        if fingerprint.curseforge.is_some() {
            entry.row.mod_id = Some(embedded.mod_id.unwrap_or_default());
        }
        ssh_content::upsert(id, &entry.row, &state.pool).await?;
    }
    Ok(true)
}

/// Whether a file that Modrinth does not know was hashed before
/// CurseForge was asked about it, so its fingerprint is still to be read.
fn lacks_curseforge_fingerprint(entry: &Entry) -> bool {
    crate::curseforge::available()
        && entry.row.project_id.is_none()
        && entry.row.curseforge_fingerprint.is_none()
        && entry.file.size <= inspect::MAX_INSPECT_BYTES
}

/// Whether a mod or plugin that was hashed before the ids files declare for
/// themselves were read still has to be opened for it.
fn lacks_declared_id(entry: &Entry) -> bool {
    matches!(entry.file.kind, ContentKind::Mod | ContentKind::Plugin)
        && entry.row.mod_id.is_none()
        && entry.file.size <= inspect::MAX_INSPECT_BYTES
}

/// Looks the hashes up on Modrinth and stores which project and version
/// each file is. A lookup that fails leaves what was known. Returns the
/// indexes of the entries whose identity changed.
pub(super) async fn identify(
    state: &State,
    entries: &mut [Entry],
) -> Vec<usize> {
    let hashes: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry.row.sha1.as_deref())
        .collect();
    if hashes.is_empty() {
        return Vec::new();
    }
    let found = match CachedEntry::get_file_many(
        &hashes,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!("could not look content up on Modrinth: {error}");
            return Vec::new();
        }
    };
    let found: HashMap<String, (String, String)> = found
        .into_iter()
        .map(|file| (file.hash, (file.project_id, file.version_id)))
        .collect();

    let mut changed = Vec::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        let Some((project_id, version_id)) =
            entry.row.sha1.as_ref().and_then(|sha1| found.get(sha1))
        else {
            continue;
        };
        if entry.row.project_id.as_ref() != Some(project_id)
            || entry.row.version_id.as_ref() != Some(version_id)
        {
            entry.row.project_id = Some(project_id.clone());
            entry.row.version_id = Some(version_id.clone());
            entry.row.source = SOURCE_MODRINTH.to_owned();
            changed.push(index);
        }
    }
    changed
}

/// The projects the Modrinth versions of the pack need, by version. A
/// version that cannot be looked up is left out, so what it brings in is
/// not labelled instead of labelled wrongly.
async fn modrinth_requirements(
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

/// Records what the content identified on Modrinth or CurseForge needs, for
/// the rows that have no record of it yet because they were installed before
/// that was kept or came from a manifest that lacked it. It uses what the
/// sites already said about the versions, and asks Modrinth once, in one
/// batch from the cache, for the versions it has not seen. A lookup that
/// fails leaves the rows as they are, to be tried again. Returns the indexes
/// of the entries that changed.
pub(super) async fn backfill_requires(
    state: &State,
    entries: &mut [Entry],
    curseforge_meta: &CurseForgeMeta,
) -> Vec<usize> {
    let modrinth_versions: Vec<String> = entries
        .iter()
        .filter(|entry| entry.row.requires.is_none())
        .filter(|entry| entry.row.project_id.is_some())
        .filter(|entry| !is_curseforge_row(entry))
        .filter_map(|entry| entry.row.version_id.clone())
        .filter(|id| !curseforge::is_curseforge_id(id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let version_ids: Vec<&str> =
        modrinth_versions.iter().map(String::as_str).collect();
    let needs = if version_ids.is_empty() {
        HashMap::new()
    } else {
        modrinth_requirements(state, &version_ids).await
    };

    let mut changed = Vec::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        if entry.row.requires.is_some() || entry.row.project_id.is_none() {
            continue;
        }
        let Some(version_id) = entry.row.version_id.as_deref() else {
            continue;
        };
        let requires = if is_curseforge_row(entry) {
            curseforge_meta
                .files
                .get(version_id)
                .map(curseforge_requires)
        } else {
            needs.get(version_id).cloned()
        };
        if let Some(requires) = requires {
            entry.row.requires = Some(requires);
            changed.push(index);
        }
    }
    changed
}

/// What CurseForge says about the projects and files of the content that
/// was identified on it.
#[derive(Default)]
pub(super) struct CurseForgeMeta {
    projects: HashMap<String, CurseForgeMod>,
    files: HashMap<String, CurseForgeFile>,
}

fn is_curseforge_row(entry: &Entry) -> bool {
    entry.row.source == SOURCE_CURSEFORGE
        && entry
            .row
            .project_id
            .as_deref()
            .is_some_and(curseforge::is_curseforge_id)
}

/// Asks CurseForge about the files neither the row nor Modrinth knows,
/// by the fingerprints that were read with their hashes. A lookup that
/// fails leaves what was known. Returns the indexes of the entries that
/// were identified.
pub(super) async fn identify_curseforge(entries: &mut [Entry]) -> Vec<usize> {
    let Ok(client) = curseforge::client::shared() else {
        return Vec::new();
    };
    let candidates: Vec<(usize, u32)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.row.project_id.is_none())
        .filter_map(|(index, entry)| {
            entry.row.curseforge_fingerprint.map(|print| (index, print))
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let prints: Vec<u32> = candidates.iter().map(|(_, print)| *print).collect();
    let matches = match client.fingerprint_matches(&prints).await {
        Ok(matches) => matches,
        Err(error) => {
            tracing::warn!("could not look content up on CurseForge: {error}");
            return Vec::new();
        }
    };
    let found: HashMap<u64, (u32, u32)> = matches
        .exact_matches
        .iter()
        .map(|found| {
            (
                found.file.file_fingerprint,
                (found.file.mod_id, found.file.id),
            )
        })
        .collect();

    let mut changed = Vec::new();
    for (index, print) in candidates {
        let Some((mod_id, file_id)) = found.get(&u64::from(print)) else {
            continue;
        };
        let row = &mut entries[index].row;
        row.project_id = Some(curseforge::prefixed_id(*mod_id));
        row.version_id = Some(curseforge::prefixed_id(*file_id));
        row.source = SOURCE_CURSEFORGE.to_owned();
        changed.push(index);
    }
    changed
}

/// The projects and files CurseForge has for the content identified on it.
pub(super) async fn curseforge_metadata(entries: &[Entry]) -> CurseForgeMeta {
    let rows: Vec<&Entry> = entries
        .iter()
        .filter(|entry| is_curseforge_row(entry))
        .collect();
    if rows.is_empty() {
        return CurseForgeMeta::default();
    }
    let Ok(client) = curseforge::client::shared() else {
        return CurseForgeMeta::default();
    };
    let mod_ids: Vec<u32> = rows
        .iter()
        .filter_map(|entry| entry.row.project_id.as_deref())
        .filter_map(curseforge::parse_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let file_ids: Vec<u32> = rows
        .iter()
        .filter_map(|entry| entry.row.version_id.as_deref())
        .filter_map(curseforge::parse_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let (projects, files) = tokio::join!(
        client.get_mods(&mod_ids),
        client.get_files_by_ids(&file_ids)
    );
    CurseForgeMeta {
        projects: projects
            .inspect_err(|error| {
                tracing::warn!("could not load CurseForge projects: {error}");
            })
            .unwrap_or_default()
            .into_iter()
            .map(|project| (curseforge::prefixed_id(project.id), project))
            .collect(),
        files: files
            .inspect_err(|error| {
                tracing::warn!("could not load CurseForge files: {error}");
            })
            .unwrap_or_default()
            .into_iter()
            .map(|file| (curseforge::prefixed_id(file.id), file))
            .collect(),
    }
}

/// Finds a newer file of every project identified on CurseForge that fits
/// the server's loader and game version. Returns the indexes of the entries
/// whose update changed. A file that was checked within the last hour keeps
/// its stored answer unless `force` is set, and so does a file whose check
/// failed, so a rate limit never erases a known update.
pub(super) async fn find_curseforge_updates(
    server: &SshServer,
    entries: &mut [Entry],
    meta: &CurseForgeMeta,
    force: bool,
) -> Vec<usize> {
    let (Some(game_version), Ok(client)) =
        (server.game_version.as_deref(), curseforge::client::shared())
    else {
        return Vec::new();
    };
    let check_key = |mod_id: u32, version_id: &str, loaders: &[String]| {
        format!(
            "{}|{mod_id}|{version_id}|{game_version}|{}",
            server.id,
            loaders.join("+")
        )
    };
    let jobs: Vec<(usize, u32, String, ContentKind, Vec<String>, String)> =
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| is_curseforge_row(entry))
            .filter_map(|(index, entry)| {
                let mod_id =
                    curseforge::parse_id(entry.row.project_id.as_deref()?)?;
                let version_id = entry.row.version_id.clone()?;
                let loaders: Vec<String> =
                    update_loaders(entry.file.kind, server.loader.as_deref())?
                        .split('+')
                        .map(str::to_owned)
                        .collect();
                let key = check_key(mod_id, &version_id, &loaders);
                let recent =
                    CURSEFORGE_CHECKS.lock().get(&key).is_some_and(|checked| {
                        checked.elapsed() < CURSEFORGE_CHECK_INTERVAL
                    });
                (force || !recent).then_some((
                    index,
                    mod_id,
                    version_id,
                    entry.file.kind,
                    loaders,
                    key,
                ))
            })
            .collect();

    let results: Vec<(usize, Option<Option<String>>)> = stream::iter(jobs)
        .map(|(index, mod_id, version_id, kind, loaders, key)| {
            let client = client.clone();
            let installed = meta.files.get(&version_id);
            let installed_type = installed.map_or(
                modrinth_content_management::VersionType::Release,
                |file| {
                    curseforge::convert::resolver_version(file, None)
                        .version_type
                },
            );
            let installed_date = installed.and_then(|file| file.file_date);
            async move {
                let files = client.get_files(mod_id, Some(game_version)).await;
                let Ok(files) = files else {
                    return (index, None);
                };
                CURSEFORGE_CHECKS.lock().insert(key, Instant::now());
                let versions: Vec<_> = files
                    .iter()
                    .filter(|file| file.is_usable())
                    .map(|file| {
                        curseforge::convert::resolver_version(
                            file,
                            Some(kind.into()),
                        )
                    })
                    .collect();
                let newest = curseforge::updates::newest_compatible(
                    &versions,
                    game_version,
                    &loaders,
                    installed_type,
                )
                .filter(|newest| newest.id != version_id)
                .filter(|newest| {
                    installed_date
                        .is_none_or(|date| newest.date_published > date)
                })
                .map(|newest| newest.id.clone());
                (index, Some(newest))
            }
        })
        .buffer_unordered(HASH_CONCURRENCY)
        .collect()
        .await;

    let mut changed = Vec::new();
    for (index, answer) in results {
        let Some(newer) = answer else {
            continue;
        };
        if entries[index].row.update_version_id != newer {
            entries[index].row.update_version_id = newer;
            changed.push(index);
        }
    }
    changed
}

/// Gives content that was just identified the side its project suggests,
/// unless the user already chose one. The file name still decides whether
/// the server uses it.
pub(super) fn derive_sides(
    entries: &mut [Entry],
    identified: &[usize],
    meta: &ResolvedMetadata,
    curseforge_meta: &CurseForgeMeta,
) {
    for index in identified {
        let entry = &mut entries[*index];
        if entry.row.side_locked {
            continue;
        }
        let environment = if is_curseforge_row(entry) {
            entry
                .row
                .version_id
                .as_ref()
                .and_then(|id| curseforge_meta.files.get(id))
                .and_then(curseforge::convert::environment_hint)
        } else {
            resolve_environment(
                entry.row.version_id.as_deref(),
                &meta.versions_v3,
            )
        };
        let side = derive_side(entry.file.kind, environment);
        entry.row.set_state(
            EntryState {
                side,
                enabled: entry.row.enabled,
            }
            .with_file_of(entry.file.kind, !entry.file.disabled),
        );
    }
}

/// The metadata of every project and version the entries are identified as.
/// Whatever cannot be found is left out.
pub(super) async fn metadata(
    state: &State,
    entries: &[Entry],
) -> ResolvedMetadata {
    let project_ids: HashSet<String> = entries
        .iter()
        .filter_map(|entry| entry.row.project_id.clone())
        .filter(|id| !curseforge::is_curseforge_id(id))
        .collect();
    let version_ids: HashSet<String> = entries
        .iter()
        .filter_map(|entry| entry.row.version_id.clone())
        .filter(|id| !curseforge::is_curseforge_id(id))
        .collect();
    match resolve_metadata(
        &project_ids,
        &version_ids,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(metadata) => metadata,
        Err(error) => {
            tracing::warn!("could not load content details: {error}");
            ResolvedMetadata::default()
        }
    }
}

/// Finds a newer version of every identified file that fits the server's
/// loader and game version. Returns the indexes of the entries whose update
/// changed.
pub(super) async fn find_updates(
    state: &State,
    server: &SshServer,
    entries: &mut [Entry],
    meta: &ResolvedMetadata,
) -> Vec<usize> {
    let Some(game_version) = server.game_version.as_deref() else {
        return Vec::new();
    };
    let channels: HashMap<&str, ReleaseChannel> = meta
        .versions
        .iter()
        .map(|version| {
            (
                version.id.as_str(),
                ReleaseChannel::from_version_type(&version.version_type),
            )
        })
        .collect();

    let mut keys = Vec::new();
    let mut candidates = Vec::new();
    for (index, entry) in entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !is_curseforge_row(entry))
    {
        let (Some(sha1), Some(_), Some(version_id)) = (
            entry.row.sha1.as_deref(),
            entry.row.project_id.as_deref(),
            entry.row.version_id.as_deref(),
        ) else {
            continue;
        };
        let Some(loaders) =
            update_loaders(entry.file.kind, server.loader.as_deref())
        else {
            continue;
        };
        let channel = ReleaseChannel::Release.least_stable(
            channels
                .get(version_id)
                .copied()
                .unwrap_or(ReleaseChannel::Release),
        );
        keys.push(format!("{sha1}-{loaders}-{}-{game_version}", channel.key()));
        candidates.push(index);
    }
    if keys.is_empty() {
        return Vec::new();
    }

    let key_refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    let updates = match CachedEntry::get_file_update_many(
        &key_refs,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(updates) => updates,
        Err(error) => {
            tracing::warn!("could not check for content updates: {error}");
            return Vec::new();
        }
    };
    let version_ids: Vec<&str> = updates
        .iter()
        .map(|update| update.update_version_id.as_str())
        .collect();
    let versions = match CachedEntry::get_version_many(
        &version_ids,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(versions) => versions,
        Err(error) => {
            tracing::warn!("could not check for content updates: {error}");
            return Vec::new();
        }
    };
    let project_of: HashMap<&str, &str> = versions
        .iter()
        .map(|version| (version.id.as_str(), version.project_id.as_str()))
        .collect();
    let update_of: HashMap<&str, &str> = updates
        .iter()
        .map(|update| (update.hash.as_str(), update.update_version_id.as_str()))
        .collect();

    let mut changed = Vec::new();
    for index in candidates {
        let entry = &mut entries[index];
        let newer = entry
            .row
            .sha1
            .as_deref()
            .and_then(|sha1| update_of.get(sha1))
            .filter(|update_id| {
                Some(**update_id) != entry.row.version_id.as_deref()
                    && project_of.get(**update_id).copied()
                        == entry.row.project_id.as_deref()
            })
            .map(|update_id| (*update_id).to_owned());
        if entry.row.update_version_id != newer {
            entry.row.update_version_id = newer;
            changed.push(index);
        }
    }
    changed
}

fn icon_data_url(icon: &[u8]) -> Option<String> {
    let mime = if icon.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if icon.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else {
        return None;
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(icon)
    ))
}

/// The project and version of content identified on CurseForge, when
/// CurseForge answered.
fn curseforge_details(
    entry: &Entry,
    meta: &CurseForgeMeta,
) -> Option<(
    ContentItemProject,
    ContentItemVersion,
    Option<CurseForgeFile>,
)> {
    if !is_curseforge_row(entry) {
        return None;
    }
    let project = meta.projects.get(entry.row.project_id.as_ref()?)?;
    let file = entry
        .row
        .version_id
        .as_ref()
        .and_then(|id| meta.files.get(id));
    let categories: Vec<String> = project
        .categories
        .iter()
        .map(|category| category.slug.clone())
        .collect();
    Some((
        ContentItemProject {
            id: curseforge::prefixed_id(project.id),
            slug: Some(project.slug.clone()),
            title: project.name.clone(),
            icon_url: project.logo.as_ref().and_then(|logo| {
                logo.thumbnail_url.clone().or(logo.url.clone())
            }),
            license: License {
                id: String::new(),
                name: String::new(),
                url: None,
            },
            categories,
            additional_categories: Vec::new(),
        },
        ContentItemVersion {
            id: entry.row.version_id.clone().unwrap_or_default(),
            version_number: file
                .map(|file| {
                    if file.display_name.is_empty() {
                        file.file_name.clone()
                    } else {
                        file.display_name.clone()
                    }
                })
                .unwrap_or_default(),
            file_name: entry.file.active_name().to_owned(),
            date_published: file
                .and_then(|file| file.file_date)
                .map(|date| date.to_rfc3339()),
        },
        file.cloned(),
    ))
}

/// What the content tab shows for one file.
pub(super) fn build_item(
    entry: &Entry,
    meta: &ResolvedMetadata,
    curseforge_meta: &CurseForgeMeta,
) -> SshContentItem {
    let row = &entry.row;
    let state = row.state();
    let from_curseforge = curseforge_details(entry, curseforge_meta);
    let project = row
        .project_id
        .as_ref()
        .and_then(|id| meta.projects.iter().find(|project| &project.id == id));
    let version = row
        .version_id
        .as_ref()
        .and_then(|id| meta.versions.iter().find(|version| &version.id == id));
    let owner = project.and_then(|project| {
        resolve_owner(project, &meta.teams, &meta.organizations)
    });
    SshContentItem {
        path: entry.file.path.clone(),
        file_name: entry.file.active_name().to_owned(),
        kind: entry.file.kind,
        size: entry.file.size,
        modified: entry.file.modified,
        side: row.side,
        side_locked: row.side_locked,
        enabled: row.enabled,
        server_enabled: state.server_enabled(),
        player_enabled: state.player_enabled(),
        source: row.source.clone(),
        project_id: row.project_id.clone(),
        requires: row.requires.clone().unwrap_or_default(),
        project: project
            .map(content_item_project)
            .or_else(|| from_curseforge.as_ref().map(|found| found.0.clone())),
        version: version
            .map(|version| ContentItemVersion {
                id: version.id.clone(),
                version_number: version.version_number.clone(),
                file_name: entry.file.active_name().to_owned(),
                date_published: Some(version.date_published.to_rfc3339()),
            })
            .or_else(|| from_curseforge.as_ref().map(|found| found.1.clone())),
        owner,
        environment: from_curseforge
            .as_ref()
            .and_then(|found| found.2.as_ref())
            .and_then(curseforge::convert::environment_hint)
            .or_else(|| {
                resolve_environment(
                    row.version_id.as_deref(),
                    &meta.versions_v3,
                )
            }),
        has_update: row.update_version_id.is_some(),
        update_version_id: row.update_version_id.clone(),
        embedded_name: row.embedded_name.clone(),
        embedded_version: row.embedded_version.clone(),
        embedded_icon: if project.is_some() || from_curseforge.is_some() {
            None
        } else {
            row.embedded_icon.as_deref().and_then(icon_data_url)
        },
        from_modpack: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_loaders_follow_the_kind_and_the_server() {
        assert_eq!(
            update_loaders(ContentKind::Mod, Some("Fabric")).as_deref(),
            Some("fabric")
        );
        assert_eq!(update_loaders(ContentKind::Mod, Some("paper")), None);
        assert_eq!(update_loaders(ContentKind::Mod, None), None);
        assert_eq!(
            update_loaders(ContentKind::Plugin, Some("purpur")).as_deref(),
            Some("paper+purpur+spigot+bukkit")
        );
        assert_eq!(update_loaders(ContentKind::Plugin, Some("fabric")), None);
        assert_eq!(
            update_loaders(ContentKind::Datapack, Some("fabric")).as_deref(),
            Some("datapack")
        );
        assert_eq!(
            update_loaders(ContentKind::Datapack, None).as_deref(),
            Some("datapack")
        );
        assert_eq!(
            update_loaders(ContentKind::ResourcePack, Some("paper")).as_deref(),
            Some("minecraft")
        );
        assert_eq!(
            update_loaders(ContentKind::Shader, None).as_deref(),
            Some("iris")
        );
    }

    fn entry(path: &str, disabled: bool) -> Entry {
        let file = ScannedFile {
            kind: ContentKind::Mod,
            path: path.to_owned(),
            disabled,
            size: 12,
            modified: 34,
        };
        let row = crate::ssh::content::reconcile::new_row(&file);
        Entry { file, row }
    }

    fn no_metadata() -> ResolvedMetadata {
        ResolvedMetadata::default()
    }

    #[test]
    fn content_that_is_not_on_modrinth_shows_what_the_file_says() {
        let mut unknown = entry("mods/odd.jar", false);
        unknown.row.embedded_name = Some("Odd".to_owned());
        unknown.row.embedded_version = Some("2.0".to_owned());
        unknown.row.embedded_icon = Some(vec![0x89, b'P', b'N', b'G', 1, 2, 3]);

        let item =
            build_item(&unknown, &no_metadata(), &CurseForgeMeta::default());

        assert_eq!(item.path, "mods/odd.jar");
        assert_eq!(item.file_name, "odd.jar");
        assert!(item.project.is_none());
        assert_eq!(item.embedded_name.as_deref(), Some("Odd"));
        assert_eq!(item.embedded_version.as_deref(), Some("2.0"));
        assert!(
            item.embedded_icon
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert!(item.server_enabled && item.player_enabled);
    }

    #[test]
    fn a_disabled_file_is_shown_off_with_its_original_name() {
        let mut disabled = entry("mods/off.jar", true);
        disabled.row.update_version_id = Some("newer".to_owned());

        let item =
            build_item(&disabled, &no_metadata(), &CurseForgeMeta::default());

        assert_eq!(item.file_name, "off.jar");
        assert!(!item.enabled);
        assert!(!item.server_enabled && !item.player_enabled);
        assert!(item.has_update);
        assert_eq!(item.update_version_id.as_deref(), Some("newer"));
    }

    fn curseforge_meta() -> CurseForgeMeta {
        let project: CurseForgeMod =
            serde_json::from_value(serde_json::json!({
                "id": 100, "name": "Some Mod", "slug": "some-mod", "classId": 6,
                "logo": {"thumbnailUrl": "https://media.forgecdn.net/logo.png"},
                "categories": [{"id": 1, "name": "Tech", "slug": "technology"}]
            }))
            .unwrap();
        let file: CurseForgeFile = serde_json::from_value(serde_json::json!({
            "id": 1002, "modId": 100, "displayName": "Some Mod 2.0",
            "fileName": "some-mod-2.0.jar", "fileDate": "2024-03-02T00:00:00Z",
            "gameVersions": ["1.20.1", "Fabric", "Client"]
        }))
        .unwrap();
        CurseForgeMeta {
            projects: HashMap::from([("cf:100".to_owned(), project)]),
            files: HashMap::from([("cf:1002".to_owned(), file)]),
        }
    }

    fn curseforge_entry() -> Entry {
        let mut entry = entry("mods/some-mod.jar", false);
        entry.row.source = SOURCE_CURSEFORGE.to_owned();
        entry.row.project_id = Some("cf:100".to_owned());
        entry.row.version_id = Some("cf:1002".to_owned());
        entry.row.embedded_icon = Some(vec![0x89, b'P', b'N', b'G', 1]);
        entry
    }

    #[test]
    fn content_identified_on_curseforge_shows_its_project_and_file() {
        let item =
            build_item(&curseforge_entry(), &no_metadata(), &curseforge_meta());

        let project = item.project.expect("the project");
        assert_eq!(project.id, "cf:100");
        assert_eq!(project.title, "Some Mod");
        assert_eq!(project.slug.as_deref(), Some("some-mod"));
        assert_eq!(project.categories, vec!["technology"]);
        let version = item.version.expect("the version");
        assert_eq!(version.id, "cf:1002");
        assert_eq!(version.version_number, "Some Mod 2.0");
        assert!(item.embedded_icon.is_none());
        assert!(matches!(
            item.environment,
            Some(crate::state::VersionEnvironment::ClientOnly)
        ));
    }

    #[test]
    fn curseforge_content_without_an_answer_shows_the_file_itself() {
        let item = build_item(
            &curseforge_entry(),
            &no_metadata(),
            &CurseForgeMeta::default(),
        );
        assert!(item.project.is_none());
        assert!(item.embedded_icon.is_some());
        assert_eq!(item.source, SOURCE_CURSEFORGE);
    }

    #[test]
    fn curseforge_rows_are_not_looked_up_on_modrinth() {
        assert!(is_curseforge_row(&curseforge_entry()));
        assert!(!is_curseforge_row(&entry("mods/a.jar", false)));
    }

    #[test]
    fn only_png_and_jpeg_icons_become_data_urls() {
        let png = [0x89, b'P', b'N', b'G', 1, 2];
        assert!(
            icon_data_url(&png)
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert!(
            icon_data_url(&[0xFF, 0xD8, 0xFF, 0])
                .unwrap()
                .starts_with("data:image/jpeg;base64,")
        );
        assert!(icon_data_url(b"<svg/>").is_none());
    }
}
