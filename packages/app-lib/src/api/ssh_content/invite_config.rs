use super::refresh::load_server;
use crate::ErrorKind;
use crate::api::ssh_files::with_client;
use crate::error::input_error;
use crate::invite::config_bundle::{
    self, BuiltBundle, BundleFile, CONFIG_ROOT, Eligibility, MAX_FILE_BYTES,
    MAX_FILES, has_text_extension, inspect_text, is_config_path,
};
use crate::invite::config_selection::ConfigSelection;
use crate::ssh::manager::Retry;
use crate::ssh::remote_path::join;
use crate::ssh::sftp::{EntryKind, SftpClient, is_disconnected};
use crate::state::State;
use crate::state::ssh_servers;
use futures::StreamExt;
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};

const MAX_LISTED_FILES: usize = 3000;
const MAX_LISTED_FOLDERS: usize = 1000;
const MAX_DEPTH: usize = 12;
const READ_CONCURRENCY: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct ConfigCandidate {
    pub path: String,
    pub size: u64,
    pub eligibility: Eligibility,
    pub selected: bool,
    pub is_new: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConfigReview {
    pub files: Vec<ConfigCandidate>,
    pub reviewed_before: bool,
    pub truncated: bool,
}

struct Listed {
    path: String,
    size: u64,
}

struct Inspected {
    path: String,
    size: u64,
    eligibility: Eligibility,
}

fn remote_path(path: &str) -> String {
    join(CONFIG_ROOT, path)
}

async fn list_config_files(
    client: &SftpClient,
) -> crate::Result<(Vec<Listed>, bool)> {
    let mut files = Vec::new();
    let mut folders = vec![(String::new(), 0usize)];
    let mut visited = 0;
    let mut truncated = false;
    while let Some((folder, depth)) = folders.pop() {
        visited += 1;
        if visited > MAX_LISTED_FOLDERS {
            truncated = true;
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
                EntryKind::Directory => truncated = true,
                EntryKind::File => {
                    if files.len() >= MAX_LISTED_FILES {
                        return Ok((files, true));
                    }
                    files.push(Listed {
                        path,
                        size: entry.size.unwrap_or(0),
                    });
                }
                EntryKind::Symlink => {}
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((files, truncated))
}

fn is_candidate(file: &Listed) -> bool {
    is_config_path(&file.path)
        && has_text_extension(&file.path)
        && file.size <= MAX_FILE_BYTES
}

async fn read_text(
    client: &SftpClient,
    path: &str,
) -> crate::Result<Result<String, Eligibility>> {
    match client
        .read_limited(&remote_path(path), MAX_FILE_BYTES)
        .await
    {
        Ok(bytes) => Ok(match inspect_text(&bytes) {
            Some(text) => Ok(text.to_owned()),
            None => Err(Eligibility::NotText),
        }),
        Err(error) if is_disconnected(&error) => Err(error),
        Err(error) => {
            if matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::SshFileTooLarge { .. })
            ) {
                return Ok(Err(Eligibility::TooLarge));
            }
            tracing::warn!("could not read the config file {path}: {error}");
            Ok(Err(Eligibility::Unreadable))
        }
    }
}

async fn inspect(
    client: &SftpClient,
    file: Listed,
) -> crate::Result<Inspected> {
    let Listed { path, size } = file;
    let eligibility = if !is_config_path(&path) || !has_text_extension(&path) {
        Eligibility::NotText
    } else if size > MAX_FILE_BYTES {
        Eligibility::TooLarge
    } else {
        match read_text(client, &path).await? {
            Ok(_) => Eligibility::Ok,
            Err(eligibility) => eligibility,
        }
    };
    Ok(Inspected {
        path,
        size,
        eligibility,
    })
}

pub(super) async fn load_selection(
    pool: &SqlitePool,
    id: &str,
) -> crate::Result<ConfigSelection> {
    Ok(ConfigSelection::parse(
        ssh_servers::config_bundle(id, pool).await?.as_deref(),
    ))
}

async fn store_selection(
    pool: &SqlitePool,
    id: &str,
    selection: &ConfigSelection,
) -> crate::Result<()> {
    ssh_servers::set_config_bundle(id, &selection.to_json()?, pool).await
}

#[tracing::instrument]
pub async fn config_review(id: &str) -> crate::Result<ConfigReview> {
    let state = State::get().await?;
    load_server(&state, id).await?;
    let selection = load_selection(&state.pool, id).await?;
    let (inspected, truncated) =
        with_client(id, Retry::Safe, |client| async move {
            let (listed, truncated) = list_config_files(&client).await?;
            let client = &client;
            let inspected: Vec<crate::Result<Inspected>> =
                futures::stream::iter(listed)
                    .map(|file| inspect(client, file))
                    .buffered(READ_CONCURRENCY)
                    .collect()
                    .await;
            Ok((
                inspected.into_iter().collect::<crate::Result<Vec<_>>>()?,
                truncated,
            ))
        })
        .await?;
    let files = inspected
        .into_iter()
        .map(|file| ConfigCandidate {
            is_new: selection.is_new(&file.path),
            selected: selection.selected.contains(&file.path),
            path: file.path,
            size: file.size,
            eligibility: file.eligibility,
        })
        .collect();
    Ok(ConfigReview {
        files,
        reviewed_before: !selection.reviewed.is_empty(),
        truncated,
    })
}

#[tracing::instrument]
pub async fn save_config_selection(
    id: &str,
    selected: Vec<String>,
) -> crate::Result<()> {
    let state = State::get().await?;
    load_server(&state, id).await?;
    let selected: BTreeSet<String> = selected.into_iter().collect();
    if selected.len() > MAX_FILES {
        return Err(input_error(format!(
            "at most {MAX_FILES} config files can be published"
        )));
    }
    if let Some(path) = selected.iter().find(|path| !is_config_path(path)) {
        return Err(input_error(format!(
            "{path} cannot be published as a config file"
        )));
    }
    let listed = with_client(id, Retry::Safe, |client| {
        let selected = &selected;
        async move {
            let (listed, _) = list_config_files(&client).await?;
            let present: BTreeMap<&str, &Listed> = listed
                .iter()
                .map(|file| (file.path.as_str(), file))
                .collect();
            for path in selected {
                match present.get(path.as_str()) {
                    Some(file) if is_candidate(file) => {}
                    _ => {
                        return Err(input_error(format!(
                            "{path} is not a config file of this server that can be published"
                        )));
                    }
                }
            }
            Ok(listed.into_iter().map(|file| file.path).collect())
        }
    })
    .await?;
    let mut selection = load_selection(&state.pool, id).await?;
    selection.reviewed = listed;
    selection.selected = selected;
    store_selection(&state.pool, id, &selection).await
}

pub(super) async fn pinned_paths(
    state: &State,
    id: &str,
) -> crate::Result<Vec<String>> {
    Ok(load_selection(&state.pool, id)
        .await?
        .selected
        .iter()
        .filter(|path| is_config_path(path))
        .map(|path| remote_path(path))
        .collect())
}

pub(super) async fn remember_published(
    pool: &SqlitePool,
    id: &str,
    published: bool,
) -> crate::Result<()> {
    let mut selection = load_selection(pool, id).await?;
    selection.bundle_published = published;
    store_selection(pool, id, &selection).await
}

fn review_required(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteConfigReviewRequired(message.into()).into()
}

pub(super) async fn build_published_bundle(
    id: &str,
    selection: &ConfigSelection,
) -> crate::Result<Option<BuiltBundle>> {
    with_client(id, Retry::Safe, |client| async move {
        let (listed, _) = list_config_files(&client).await?;
        if selection.reviewed.is_empty() {
            return if listed.iter().any(is_candidate) {
                Err(review_required(
                    "review the config files of this server before publishing",
                ))
            } else {
                Ok(None)
            };
        }
        let present: BTreeSet<&str> =
            listed.iter().map(|file| file.path.as_str()).collect();
        let wanted: Vec<String> = selection
            .selected
            .iter()
            .filter(|path| present.contains(path.as_str()))
            .cloned()
            .collect();
        let client = &client;
        let read: Vec<(String, crate::Result<Result<String, Eligibility>>)> =
            futures::stream::iter(wanted)
                .map(|path| async move {
                    let text = read_text(client, &path).await;
                    (path, text)
                })
                .buffered(READ_CONCURRENCY)
                .collect()
                .await;
        let mut files = Vec::with_capacity(read.len());
        for (path, text) in read {
            let text = text?.map_err(|_| {
                input_error(format!(
                    "{path} is no longer a text file that can be published"
                ))
            })?;
            files.push(BundleFile {
                path,
                bytes: text.into_bytes(),
            });
        }
        if files.is_empty() {
            return Ok(None);
        }
        config_bundle::build(files).map(Some)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool_with_server() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO ssh_servers (id, name, host, username, auth_method, created, modified)
			VALUES ('s1', 'One', 'host', 'user', 'password', 0, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    fn paths(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[tokio::test]
    async fn remembering_a_publication_keeps_a_selection_saved_meanwhile() {
        let pool = pool_with_server().await;
        store_selection(
            &pool,
            "s1",
            &ConfigSelection {
                selected: paths(&["a.toml"]),
                reviewed: paths(&["a.toml"]),
                bundle_published: false,
            },
        )
        .await
        .unwrap();

        store_selection(
            &pool,
            "s1",
            &ConfigSelection {
                selected: paths(&["b.toml"]),
                reviewed: paths(&["a.toml", "b.toml"]),
                bundle_published: false,
            },
        )
        .await
        .unwrap();
        remember_published(&pool, "s1", true).await.unwrap();

        let stored = load_selection(&pool, "s1").await.unwrap();
        assert_eq!(stored.selected, paths(&["b.toml"]));
        assert_eq!(stored.reviewed, paths(&["a.toml", "b.toml"]));
        assert!(stored.bundle_published);
    }
}
