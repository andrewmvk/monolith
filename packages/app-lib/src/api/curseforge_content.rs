//! CurseForge as a source of content: what the browse page and the project
//! page read. Installing goes through the install commands of instances and
//! servers, which accept CurseForge ids (`cf:123`) next to Modrinth ones.
use crate::curseforge::client::{
    CurseForgeClient, MAX_RESULT_WINDOW, SearchParams, shared as client,
};
use crate::curseforge::convert::{self, ModEnvironment, loader_type};
use crate::curseforge::modpack::PreparedPack;
use crate::curseforge::{self, ProjectKind, require_id};
use crate::error::input_error;
use crate::util::fetch::FetchProgressFn;
use serde::Deserialize;

pub use crate::curseforge::convert::{
    CurseForgeCategory, CurseForgeFile, CurseForgeProject,
    CurseForgeSearchResult,
};

const PAGE_SIZE: u64 = 50;

/// The environment the results of a page are narrowed to. A project has none
/// when none of its latest files lists `Client` or `Server`, and then it is
/// never shown.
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
    /// Narrows the results of the page to an environment, which the API
    /// cannot do: the results are filtered after the page is read, so a page
    /// can hold fewer results than `limit` and `total_hits` counts all of
    /// them.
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

/// Searches CurseForge. A page larger than the API serves is read in
/// several requests.
#[tracing::instrument(skip(request))]
pub async fn search(
    request: CurseForgeSearchRequest,
) -> crate::Result<CurseForgeSearchResult> {
    search_with(&*client()?, request).await
}

pub(crate) async fn search_with(
    client: &CurseForgeClient,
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
    let admitted = |found: &crate::curseforge::model::Mod| {
        request
            .environment
            .is_none_or(|filter| filter.admits(convert::mod_environment(found)))
    };
    let mut hits = Vec::new();
    let mut read = 0;
    let mut total = 0;
    let mut index = request.offset;
    while read < wanted && index < MAX_RESULT_WINDOW {
        let page_size = PAGE_SIZE.min(wanted - read);
        let (mods, page) = client
            .search(&SearchParams {
                index,
                page_size,
                ..base.clone()
            })
            .await?;
        total = page.total_count;
        let received = mods.len() as u64;
        hits.extend(
            mods.iter()
                .filter(|found| admitted(found))
                .map(convert::project),
        );
        read += received;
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

/// The files of a project, newest first.
#[tracing::instrument]
pub async fn get_files(project_id: &str) -> crate::Result<Vec<CurseForgeFile>> {
    let client = client()?;
    let mod_id = require_id(project_id)?;
    let project = client.get_mod(mod_id).await?;
    let kind = convert::project_kind(&project);
    let files = client.get_files(mod_id, None).await?;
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

/// Downloads a modpack of CurseForge and the files it lists, and writes the
/// pack that the instance installer reads. The pack goes away with the
/// returned value. Files that CurseForge only lets people download from its
/// site are left out of the pack and reported as a warning.
#[tracing::instrument(skip(progress))]
pub(crate) async fn prepare_modpack(
    project_id: &str,
    version_id: &str,
    progress: Option<&mut FetchProgressFn<'_>>,
) -> crate::Result<PreparedPack> {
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
        Some((
            curseforge::prefixed_id(mod_id),
            curseforge::prefixed_id(file_id),
        )),
        std::sync::Arc::new(|_| {}),
        &tokio_util::sync::CancellationToken::new(),
        progress,
    )
    .await?;
    if !prepared.manual.is_empty() {
        let files = prepared
            .manual
            .iter()
            .map(|file| format!("{} ({})", file.name, file.url))
            .collect::<Vec<_>>()
            .join(", ");
        crate::event::emit::emit_warning(&format!(
            "The authors of these files only allow downloading them from CurseForge, so they were left out of the modpack: {files}"
        ))
        .await?;
    }
    Ok(prepared)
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
