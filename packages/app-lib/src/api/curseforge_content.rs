//! CurseForge as a source of content: what the browse page and the project
//! page read. Installing goes through the install commands of instances and
//! servers, which accept CurseForge ids (`cf:123`) next to Modrinth ones.
use crate::curseforge::client::{
    CurseForgeClient, MAX_RESULT_WINDOW, SearchParams, shared as client,
};
use crate::curseforge::convert::{self, ModEnvironment, loader_type};
use crate::curseforge::{self, ProjectKind, require_id};
use crate::error::input_error;
use parking_lot::Mutex;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

pub use crate::curseforge::convert::{
    CurseForgeCategory, CurseForgeFile, CurseForgeProject,
    CurseForgeSearchResult,
};

const PAGE_SIZE: u64 = 50;
/// The search takes no environment, so a page that asks for one is filled
/// by reading more of the results than the page holds, in at most this many
/// requests beyond the first.
const MAX_EXTRA_REQUESTS: u32 = 3;
const MAX_CHECKPOINT_SEARCHES: usize = 32;

/// The environment a search is narrowed to. A project has none when none of
/// its latest files lists `Client` or `Server`, and then it is never shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentFilter {
    /// Projects for the client, including those for both sides.
    Client,
    /// Projects for the server, including those for both sides.
    Server,
    /// Only projects for both sides.
    Both,
    /// Only projects for the client alone.
    ClientOnly,
    /// Only projects for the server alone.
    ServerOnly,
}

impl EnvironmentFilter {
    fn admits(self, environment: Option<ModEnvironment>) -> bool {
        use ModEnvironment::{Both, Client, Server};
        matches!(
            (self, environment),
            (Self::Client, Some(Client | Both))
                | (Self::Server, Some(Server | Both))
                | (Self::Both, Some(Both))
                | (Self::ClientOnly, Some(Client))
                | (Self::ServerOnly, Some(Server))
        )
    }
}

#[derive(Debug, Deserialize)]
pub struct CurseForgeSearchRequest {
    /// The project type name: `mod`, `modpack`, `resourcepack`, `shader`,
    /// `datapack` or `plugin`.
    pub project_type: String,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub category_ids: Vec<u32>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    /// Narrows the results to an environment, which the API cannot do: the
    /// results are filtered after they are read.
    #[serde(default)]
    pub environment: Option<EnvironmentFilter>,
    /// One of the sort names of the browse page: `relevance`, `downloads`,
    /// `follows`, `newest`, `updated` or `name`.
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "default_limit")]
    pub limit: u64,
}

fn default_limit() -> u64 {
    20
}

/// The sort field of CurseForge and whether it sorts upwards.
fn sort_field(sort: &str) -> (u8, bool) {
    match sort {
        "downloads" => (6, false),
        "follows" => (12, false),
        "newest" => (11, false),
        "updated" => (3, false),
        "name" => (4, true),
        _ => (2, false),
    }
}

fn kind_of(name: &str) -> crate::Result<ProjectKind> {
    ProjectKind::from_name(name).ok_or_else(|| {
        input_error(format!(
            "{name} is not something CurseForge has for Minecraft"
        ))
    })
}

/// Whether this build can use CurseForge. When it cannot, nothing in the app
/// calls the API.
pub fn available() -> bool {
    curseforge::available()
}

/// Where each page of a filtered search starts in the results of the API.
/// The filter keeps a varying share of them, so a page cannot be located
/// from its number alone: the page read last leaves the place the next one
/// starts at. Only positions are kept, no data of the API.
#[derive(Debug, Default)]
pub(crate) struct Checkpoints {
    searches: HashMap<String, HashMap<u64, u64>>,
}

impl Checkpoints {
    /// The position in the results where the page at `offset` starts. A
    /// page that no page before it led to is estimated from the nearest
    /// one that is known.
    fn start(&self, key: &str, offset: u64) -> u64 {
        let start = if offset == 0 {
            0
        } else if let Some(known) = self.searches.get(key) {
            known.get(&offset).copied().unwrap_or_else(|| {
                known
                    .iter()
                    .filter(|(known_offset, _)| **known_offset < offset)
                    .max_by_key(|(known_offset, _)| **known_offset)
                    .map_or(offset, |(known_offset, position)| {
                        position
                            + (offset - known_offset) * position / known_offset
                    })
            })
        } else {
            offset
        };
        start.min(MAX_RESULT_WINDOW - 1)
    }

    fn remember(&mut self, key: &str, offset: u64, position: u64) {
        if !self.searches.contains_key(key)
            && self.searches.len() >= MAX_CHECKPOINT_SEARCHES
        {
            self.searches.clear();
        }
        self.searches
            .entry(key.to_owned())
            .or_default()
            .insert(offset, position);
    }
}

static CHECKPOINTS: LazyLock<Mutex<Checkpoints>> =
    LazyLock::new(|| Mutex::new(Checkpoints::default()));

/// Searches CurseForge. A page larger than the API serves is read in
/// several requests.
#[tracing::instrument(skip(request))]
pub async fn search(
    request: CurseForgeSearchRequest,
) -> crate::Result<CurseForgeSearchResult> {
    search_with(&*client()?, &CHECKPOINTS, request).await
}

pub(crate) async fn search_with(
    client: &CurseForgeClient,
    checkpoints: &Mutex<Checkpoints>,
    request: CurseForgeSearchRequest,
) -> crate::Result<CurseForgeSearchResult> {
    let kind = kind_of(&request.project_type)?;
    let (sort_field, ascending) = sort_field(&request.sort);
    let wanted = request.limit.clamp(1, 100);
    let base = SearchParams {
        class_id: kind.class_id(),
        query: request.query.clone(),
        category_ids: request.category_ids.clone(),
        game_versions: request.game_versions.clone(),
        loader_types: request
            .loaders
            .iter()
            .filter_map(|loader| loader_type(loader))
            .collect(),
        sort_field,
        ascending,
        index: 0,
        page_size: 0,
    };
    if let Some(filter) = request.environment {
        return search_environment(
            client,
            checkpoints,
            &base,
            (request.offset, wanted),
            filter,
        )
        .await;
    }
    let mut hits = Vec::new();
    let mut total = 0;
    let mut index = request.offset;
    while (hits.len() as u64) < wanted && index < MAX_RESULT_WINDOW {
        let page_size = PAGE_SIZE.min(wanted - hits.len() as u64);
        let (mods, page) = client
            .search(&SearchParams {
                index,
                page_size,
                ..base.clone()
            })
            .await?;
        total = page.total_count;
        let received = mods.len() as u64;
        hits.extend(mods.iter().map(convert::project));
        index += received;
        if received < page_size || index >= total {
            break;
        }
    }
    Ok(CurseForgeSearchResult {
        hits,
        total_hits: total.min(MAX_RESULT_WINDOW),
        offset: request.offset,
        limit: wanted,
    })
}

/// A page of a search narrowed to an environment: the results are read from
/// where the page before left off until the page is full, in at most
/// `MAX_EXTRA_REQUESTS` more requests than one. The total is exact once the
/// results end, and until then an estimate from the share the filter kept
/// that always leaves one more page, so the pager keeps working.
async fn search_environment(
    client: &CurseForgeClient,
    checkpoints: &Mutex<Checkpoints>,
    base: &SearchParams,
    (offset, wanted): (u64, u64),
    filter: EnvironmentFilter,
) -> crate::Result<CurseForgeSearchResult> {
    let key = format!(
        "{:?}",
        (
            base.class_id,
            &base.query,
            &base.category_ids,
            &base.game_versions,
            &base.loader_types,
            base.sort_field,
            base.ascending,
            filter as u8,
            wanted,
        )
    );
    let mut position = checkpoints.lock().start(&key, offset);
    let mut hits = Vec::new();
    let mut scanned = 0_u64;
    let mut available = MAX_RESULT_WINDOW;
    let mut exhausted = false;
    for _ in 0..=MAX_EXTRA_REQUESTS {
        if position >= MAX_RESULT_WINDOW {
            exhausted = true;
            break;
        }
        let page_size = PAGE_SIZE.min(MAX_RESULT_WINDOW - position);
        let (mods, page) = client
            .search(&SearchParams {
                index: position,
                page_size,
                ..base.clone()
            })
            .await?;
        available = page.total_count.min(MAX_RESULT_WINDOW);
        for found in &mods {
            position += 1;
            scanned += 1;
            if filter.admits(convert::mod_environment(found)) {
                hits.push(convert::project(found));
                if hits.len() as u64 == wanted {
                    break;
                }
            }
        }
        if hits.len() as u64 == wanted {
            break;
        }
        if (mods.len() as u64) < page_size || position >= available {
            exhausted = true;
            break;
        }
    }
    let next_offset = offset + wanted;
    let total = if exhausted {
        offset + hits.len() as u64
    } else {
        checkpoints.lock().remember(&key, next_offset, position);
        let share = if scanned == 0 {
            0.0
        } else {
            (hits.len() as f64) / (scanned as f64)
        };
        let remaining = available.saturating_sub(position) as f64;
        next_offset + ((remaining * share).ceil() as u64).max(1)
    };
    Ok(CurseForgeSearchResult {
        hits,
        total_hits: total,
        offset,
        limit: wanted,
    })
}

/// A project, by its prefixed id.
#[tracing::instrument]
pub async fn get_project(project_id: &str) -> crate::Result<CurseForgeProject> {
    let client = client()?;
    let project = client.get_mod(require_id(project_id)?).await?;
    Ok(convert::project(&project))
}

/// The description of a project, as HTML that has not been cleaned.
#[tracing::instrument]
pub async fn get_description(project_id: &str) -> crate::Result<String> {
    client()?.description(require_id(project_id)?).await
}

/// The files of a project, newest first, for one game version when given.
#[tracing::instrument]
pub async fn get_files(
    project_id: &str,
    game_version: Option<String>,
) -> crate::Result<Vec<CurseForgeFile>> {
    let client = client()?;
    let mod_id = require_id(project_id)?;
    let project = client.get_mod(mod_id).await?;
    let kind = convert::project_kind(&project);
    let files = client.get_files(mod_id, game_version.as_deref()).await?;
    Ok(files
        .iter()
        .filter(|file| file.is_usable())
        .map(|file| convert::file(file, &project, kind))
        .collect())
}

/// The categories of a project type, without the type itself.
#[tracing::instrument]
pub async fn get_categories(
    project_type: &str,
) -> crate::Result<Vec<CurseForgeCategory>> {
    let kind = kind_of(project_type)?;
    let categories = client()?.categories(kind.class_id()).await?;
    Ok(categories
        .iter()
        .filter(|category| {
            category.is_class != Some(true) && category.id != kind.class_id()
        })
        .map(convert::category)
        .collect())
}

/// A CurseForge modpack made ready to be installed as an instance: the
/// pack in the form the instance installer reads, with every file it lists
/// already downloaded and checked.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PreparedModpackFile {
    /// The pack, to install with the install-from-file command.
    pub path: std::path::PathBuf,
    pub name: String,
    pub version: Option<String>,
    pub game_version: String,
    /// `fabric`, `forge`, `quilt`, `neoforge`, or none for vanilla.
    pub loader: Option<String>,
    /// Files whose authors only allow downloading them from CurseForge.
    pub manual_downloads: Vec<crate::curseforge::modpack::ManualDownload>,
}

/// Downloads a modpack of CurseForge and the files it lists, and writes the
/// pack that the instance installer reads.
#[tracing::instrument]
pub async fn prepare_modpack(
    project_id: &str,
    version_id: &str,
) -> crate::Result<PreparedModpackFile> {
    let client = client()?;
    let state = crate::State::get().await?;
    let mod_id = require_id(project_id)?;
    let file_id = require_id(version_id)?;
    let project = client.get_mod(mod_id).await?;
    if convert::project_kind(&project) != Some(ProjectKind::Modpack) {
        return Err(input_error(format!("{} is not a modpack", project.name)));
    }
    let file = client
        .get_files_by_ids(&[file_id])
        .await?
        .into_iter()
        .next()
        .filter(|file| file.mod_id == mod_id)
        .ok_or_else(|| input_error("this modpack version was not found"))?;
    let downloaded =
        curseforge::download::download(&client, &file, &project, None).await?;
    let prepared = curseforge::modpack::prepare(
        &state,
        &downloaded.path,
        &tokio_util::sync::CancellationToken::new(),
    )
    .await?;
    let path = prepared
        .mrpack
        .keep()
        .map_err(|error| input_error(error.to_string()))?;
    Ok(PreparedModpackFile {
        path,
        name: if prepared.manifest.name.is_empty() {
            project.name
        } else {
            prepared.manifest.name.clone()
        },
        version: Some(prepared.manifest.version.clone())
            .filter(|version| !version.is_empty()),
        game_version: prepared.manifest.game_version.clone(),
        loader: prepared.manifest.loader.map(|loader| loader.name),
        manual_downloads: prepared.manual,
    })
}

/// Files by their prefixed ids, whatever project they belong to.
#[tracing::instrument]
pub async fn get_files_by_ids(
    file_ids: &[String],
) -> crate::Result<Vec<CurseForgeFile>> {
    let client = client()?;
    let ids = file_ids
        .iter()
        .map(|id| require_id(id))
        .collect::<crate::Result<Vec<_>>>()?;
    let files = client.get_files_by_ids(&ids).await?;
    let mut mod_ids: Vec<u32> = files.iter().map(|file| file.mod_id).collect();
    mod_ids.sort_unstable();
    mod_ids.dedup();
    let projects = client.get_mods(&mod_ids).await?;
    Ok(files
        .iter()
        .filter_map(|file| {
            let project =
                projects.iter().find(|project| project.id == file.mod_id)?;
            Some(convert::file(file, project, convert::project_kind(project)))
        })
        .collect())
}
