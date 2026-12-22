//! The config files that go out with an update: the ones the owner changed.
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::invite::config_bundle::{
    self, BuiltBundle, BundleFile, CONFIG_ROOT, MAX_FILE_BYTES, MAX_FILES,
    MAX_TOTAL_BYTES, inspect_text, is_config_path,
};
use crate::invite::config_publication::ConfigPublication;
use crate::ssh::content::pack::{is_generated_file, is_player_file};
use crate::ssh::manager::Retry;
use crate::ssh::remote_path::join;
use crate::ssh::sftp::{EntryKind, SftpClient, is_disconnected};
use crate::state::State;
use crate::state::ssh_servers;
use futures::StreamExt;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};

const MAX_LISTED_FILES: usize = 3000;
const MAX_LISTED_FOLDERS: usize = 1000;
const MAX_DEPTH: usize = 12;
const READ_CONCURRENCY: usize = 8;

struct Listed {
    path: String,
    size: u64,
}

fn remote_path(path: &str) -> String {
    join(CONFIG_ROOT, path)
}

/// The paths among `files` that are in the config folder, from there.
pub(crate) fn config_paths(files: &BTreeSet<String>) -> BTreeSet<String> {
    files
        .iter()
        .filter_map(|path| path.strip_prefix(CONFIG_ROOT)?.strip_prefix('/'))
        .map(str::to_owned)
        .collect()
}

async fn list_config_files(client: &SftpClient) -> crate::Result<Vec<Listed>> {
    let mut files = Vec::new();
    let mut folders = vec![(String::new(), 0usize)];
    let mut visited = 0;
    while let Some((folder, depth)) = folders.pop() {
        visited += 1;
        if visited > MAX_LISTED_FOLDERS || files.len() >= MAX_LISTED_FILES {
            break;
        }
        let remote = if folder.is_empty() {
            CONFIG_ROOT.to_owned()
        } else {
            remote_path(&folder)
        };
        for entry in client.list_if_exists(&remote).await? {
            let path = join(&folder, &entry.name);
            match entry.kind {
                EntryKind::Directory if depth < MAX_DEPTH => {
                    folders.push((path, depth + 1));
                }
                EntryKind::File => files.push(Listed {
                    path,
                    size: entry.size.unwrap_or(0),
                }),
                EntryKind::Directory | EntryKind::Symlink => {}
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Whether players may get the file, from what its listing says. That it is
/// text is checked when it is read.
fn is_shareable(path: &str) -> bool {
    is_config_path(path) && is_sendable(&remote_path(path))
}

/// Splits the files to publish into those an update has room for and the paths
/// of the others.
fn within_limits(
    files: impl IntoIterator<Item = Listed>,
) -> (Vec<Listed>, Vec<String>) {
    let mut total = 0;
    let mut kept = Vec::new();
    let mut left_out = Vec::new();
    for file in files {
        let fits = file.size <= MAX_FILE_BYTES
            && kept.len() < MAX_FILES
            && total + file.size <= MAX_TOTAL_BYTES;
        if fits {
            total += file.size;
            kept.push(file);
        } else {
            left_out.push(remote_path(&file.path));
        }
    }
    (kept, left_out)
}

async fn read_text(
    client: &SftpClient,
    path: &str,
) -> crate::Result<Option<Vec<u8>>> {
    match client
        .read_limited(&remote_path(path), MAX_FILE_BYTES)
        .await
    {
        Ok(bytes) => Ok(inspect_text(&bytes).is_some().then_some(bytes)),
        Err(error) if is_disconnected(&error) => Err(error),
        Err(error) => {
            if !matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::SshFileTooLarge { .. })
            ) {
                tracing::warn!(
                    "could not read the config file {path}: {error}"
                );
            }
            Ok(None)
        }
    }
}

pub(crate) struct PublishedConfig {
    pub bundle: Option<BuiltBundle>,
    /// The files that should have gone out and could not.
    pub left_out: Vec<String>,
}

/// Whether a file of the server is one that players can be given.
fn is_sendable(path: &str) -> bool {
    is_player_file(path) && !is_generated_file(path)
}

/// Which of `paths` an invite or an update can give players, and whether the
/// owner lets them have it.
fn sharing_of(
    publication: &ConfigPublication,
    paths: Vec<String>,
) -> BTreeMap<String, bool> {
    paths
        .into_iter()
        .filter(|path| is_sendable(path))
        .map(|path| {
            let shared = !publication.private.contains(&path);
            (path, shared)
        })
        .collect()
}

pub async fn config_sharing(
    id: &str,
    paths: Vec<String>,
) -> crate::Result<BTreeMap<String, bool>> {
    let state = State::get().await?;
    let publication = load_publication(&state.pool, id).await?;
    Ok(sharing_of(&publication, paths))
}

/// Chooses whether the invites and updates that follow give players the file.
/// An invite or update that is already out stays as it is.
pub async fn set_config_sharing(
    id: &str,
    path: String,
    shared: bool,
) -> crate::Result<()> {
    let state = State::get().await?;
    let mut publication = load_publication(&state.pool, id).await?;
    if shared {
        publication.private.remove(&path);
    } else {
        publication.private.insert(path);
    }
    store_publication(&state.pool, id, &publication).await
}

/// Packs the config files players get with an update: the ones in `changed`,
/// and those that went out before. Without a modpack to compare with,
/// `changed` is `None` and every config file is the owner's. A file the owner
/// keeps to the server never goes out.
pub(super) async fn build_published_bundle(
    id: &str,
    changed: Option<&BTreeSet<String>>,
    publication: &ConfigPublication,
) -> crate::Result<PublishedConfig> {
    let changed = changed.map(config_paths);
    with_client(id, Retry::Safe, |client| {
        let changed = changed.as_ref();
        async move { read_bundle(&client, changed, publication).await }
    })
    .await
}

pub(crate) async fn read_bundle(
    client: &SftpClient,
    changed: Option<&BTreeSet<String>>,
    publication: &ConfigPublication,
) -> crate::Result<PublishedConfig> {
    let published = &publication.published;
    if changed.is_some_and(BTreeSet::is_empty) && published.is_empty() {
        return Ok(PublishedConfig {
            bundle: None,
            left_out: Vec::new(),
        });
    }
    let listed = list_config_files(client).await?;
    let (wanted, mut left_out) =
        within_limits(listed.into_iter().filter(|file| {
            is_shareable(&file.path)
                && !publication.private.contains(&remote_path(&file.path))
                && (published.contains(&file.path)
                    || changed
                        .is_none_or(|changed| changed.contains(&file.path)))
        }));
    let paths: Vec<String> = wanted.into_iter().map(|file| file.path).collect();
    let read: Vec<(String, crate::Result<Option<Vec<u8>>>)> =
        futures::stream::iter(paths)
            .map(|path| async move {
                let text = read_text(client, &path).await;
                (path, text)
            })
            .buffered(READ_CONCURRENCY)
            .collect()
            .await;
    let mut files = Vec::with_capacity(read.len());
    for (path, bytes) in read {
        match bytes? {
            Some(bytes) => files.push(BundleFile { path, bytes }),
            None => left_out.push(remote_path(&path)),
        }
    }
    let bundle = if files.is_empty() {
        None
    } else {
        Some(config_bundle::build(files)?)
    };
    Ok(PublishedConfig { bundle, left_out })
}

pub(super) async fn load_publication(
    pool: &SqlitePool,
    id: &str,
) -> crate::Result<ConfigPublication> {
    Ok(ConfigPublication::parse(
        ssh_servers::config_selection(id, pool).await?.as_deref(),
    ))
}

pub(super) async fn store_publication(
    pool: &SqlitePool,
    id: &str,
    publication: &ConfigPublication,
) -> crate::Result<()> {
    ssh_servers::set_config_selection(id, &publication.to_json()?, pool).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_players_can_get_have_a_choice() {
        let publication = ConfigPublication {
            private: ["config/bot.toml".to_owned()].into(),
            ..ConfigPublication::default()
        };
        let paths = [
            "config/bot.toml",
            "config/sodium.toml",
            "server.properties",
            "kubejs/server_scripts/a.js",
        ];
        assert_eq!(
            sharing_of(&publication, paths.map(str::to_owned).to_vec()),
            BTreeMap::from([
                ("config/bot.toml".to_owned(), false),
                ("config/sodium.toml".to_owned(), true),
            ])
        );
    }

    #[test]
    fn what_an_update_has_no_room_for_is_left_out() {
        let file = |path: &str, size| Listed {
            path: path.to_owned(),
            size,
        };
        let (kept, left_out) = within_limits([
            file("big.toml", MAX_FILE_BYTES + 1),
            file("small.toml", 1),
        ]);
        assert_eq!(kept.len(), 1);
        assert_eq!(left_out, ["config/big.toml"]);
    }
}
