//! From what CurseForge sends to what the app shows and resolves with.
use super::download::file_page_url;
use super::model::{
    Category, File, FileIndex, HASH_SHA1, Mod, RELATION_EMBEDDED_LIBRARY,
    RELATION_INCLUDE, RELATION_INCOMPATIBLE, RELATION_REQUIRED, RELEASE_BETA,
    RELEASE_RELEASE,
};
use super::{ProjectKind, prefixed_id};
use chrono::{DateTime, Utc};
use modrinth_content_management::{
    Dependency, DependencyType, Version, VersionType,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeCategory {
    pub id: u32,
    pub name: String,
    pub slug: String,
    pub icon_url: Option<String>,
    pub parent_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeAuthor {
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeScreenshot {
    pub title: String,
    pub url: String,
    pub thumbnail_url: Option<String>,
}

/// A project as the browse page and the project page show it. Its `id` is
/// the prefixed one, `cf:123`.
#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeProject {
    pub id: String,
    pub mod_id: u32,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub project_type: Option<String>,
    pub icon_url: Option<String>,
    pub author: String,
    pub authors: Vec<CurseForgeAuthor>,
    pub downloads: u64,
    pub likes: u64,
    pub categories: Vec<CurseForgeCategory>,
    pub loaders: Vec<String>,
    pub game_versions: Vec<String>,
    pub date_created: Option<String>,
    pub date_modified: Option<String>,
    pub website_url: String,
    pub source_url: Option<String>,
    pub issues_url: Option<String>,
    pub wiki_url: Option<String>,
    pub allow_distribution: bool,
    pub screenshots: Vec<CurseForgeScreenshot>,
    /// The sides the latest files of the project say it is for, when any
    /// of them lists `Client` or `Server`.
    pub environment: Option<ModEnvironment>,
}

/// The sides of the game a project is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModEnvironment {
    Client,
    Server,
    Both,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeDependency {
    pub project_id: String,
    pub dependency_type: String,
}

/// A file of a project, which the app calls a version.
#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeFile {
    pub id: String,
    pub file_id: u32,
    pub project_id: String,
    pub name: String,
    pub file_name: String,
    pub release_type: String,
    pub date_published: Option<String>,
    pub size: u64,
    pub downloads: u64,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub dependencies: Vec<CurseForgeDependency>,
    pub sha1: Option<String>,
    /// The address of the file's page on CurseForge.
    pub website_url: String,
    /// The listing gives no download address, so the file may have to be
    /// downloaded from CurseForge by hand.
    pub manual_download: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurseForgeSearchResult {
    pub hits: Vec<CurseForgeProject>,
    pub total_hits: u64,
    pub offset: u64,
    pub limit: u64,
}

/// The loader a file index or tag names, as the resolver names loaders.
pub(crate) fn loader_name(loader_type: u8) -> Option<&'static str> {
    match loader_type {
        1 => Some("forge"),
        2 => Some("cauldron"),
        3 => Some("liteloader"),
        4 => Some("fabric"),
        5 => Some("quilt"),
        6 => Some("neoforge"),
        _ => None,
    }
}

/// The id CurseForge gives a loader, for the loaders a server or instance
/// can have.
pub(crate) fn loader_type(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" | "neo" => Some(6),
        _ => None,
    }
}

const TAG_LOADERS: [&str; 10] = [
    "forge",
    "neoforge",
    "fabric",
    "quilt",
    "liteloader",
    "bukkit",
    "spigot",
    "paper",
    "purpur",
    "folia",
];

fn loader_from_tag(tag: &str) -> Option<&'static str> {
    TAG_LOADERS
        .into_iter()
        .find(|loader| loader.eq_ignore_ascii_case(tag))
}

fn is_game_version(tag: &str) -> bool {
    tag.starts_with(|first: char| first.is_ascii_digit())
}

/// The Minecraft versions and loaders a file lists in its game versions.
pub(crate) fn split_game_versions(
    tags: &[String],
) -> (Vec<String>, Vec<String>) {
    let game_versions = tags
        .iter()
        .filter(|tag| is_game_version(tag))
        .cloned()
        .collect();
    let loaders = tags
        .iter()
        .filter_map(|tag| loader_from_tag(tag))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    (game_versions, loaders)
}

pub(crate) fn project_kind(project: &Mod) -> Option<ProjectKind> {
    project.class_id.and_then(ProjectKind::from_class_id)
}

pub(crate) fn category(category: &Category) -> CurseForgeCategory {
    CurseForgeCategory {
        id: category.id,
        name: category.name.clone(),
        slug: category.slug.clone(),
        icon_url: category.icon_url.clone(),
        parent_id: category.parent_category_id.filter(|parent| {
            Some(*parent) != category.class_id
                && category.is_class != Some(true)
        }),
    }
}

fn index_loaders(indexes: &[FileIndex]) -> Vec<String> {
    indexes
        .iter()
        .filter_map(|index| index.mod_loader.and_then(loader_name))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn index_game_versions(indexes: &[FileIndex]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    indexes
        .iter()
        .filter(|index| is_game_version(&index.game_version))
        .filter(|index| seen.insert(index.game_version.clone()))
        .map(|index| index.game_version.clone())
        .collect()
}

pub(crate) fn project(project: &Mod) -> CurseForgeProject {
    let kind = project_kind(project);
    let link = |pick: fn(&super::model::Links) -> &Option<String>| {
        project
            .links
            .as_ref()
            .and_then(|links| pick(links).clone())
            .filter(|url| !url.is_empty())
    };
    CurseForgeProject {
        id: prefixed_id(project.id),
        mod_id: project.id,
        slug: project.slug.clone(),
        name: project.name.clone(),
        summary: project.summary.clone(),
        project_type: kind.map(|kind| kind.name().to_owned()),
        icon_url: project
            .logo
            .as_ref()
            .and_then(|logo| logo.thumbnail_url.clone().or(logo.url.clone())),
        author: project
            .authors
            .first()
            .map(|author| author.name.clone())
            .unwrap_or_default(),
        authors: project
            .authors
            .iter()
            .map(|author| CurseForgeAuthor {
                name: author.name.clone(),
                url: author.url.clone(),
            })
            .collect(),
        downloads: project.download_count.max(0.0) as u64,
        likes: project.thumbs_up_count,
        categories: project.categories.iter().map(category).collect(),
        loaders: index_loaders(&project.latest_files_indexes),
        game_versions: index_game_versions(&project.latest_files_indexes),
        date_created: project.date_created.map(|date| date.to_rfc3339()),
        date_modified: project.date_modified.map(|date| date.to_rfc3339()),
        website_url: project.page_url(),
        source_url: link(|links| &links.source_url),
        issues_url: link(|links| &links.issues_url),
        wiki_url: link(|links| &links.wiki_url),
        allow_distribution: project.allow_mod_distribution.unwrap_or(true),
        environment: mod_environment(project),
        screenshots: project
            .screenshots
            .iter()
            .filter_map(|shot| {
                Some(CurseForgeScreenshot {
                    title: shot.title.clone(),
                    url: shot.url.clone()?,
                    thumbnail_url: shot.thumbnail_url.clone(),
                })
            })
            .collect(),
    }
}

fn release_type_name(release_type: u8) -> &'static str {
    match release_type {
        RELEASE_RELEASE => "release",
        RELEASE_BETA => "beta",
        _ => "alpha",
    }
}

fn version_type(release_type: u8) -> VersionType {
    match release_type {
        RELEASE_RELEASE => VersionType::Release,
        RELEASE_BETA => VersionType::Beta,
        _ => VersionType::Alpha,
    }
}

fn dependency_type(relation_type: u8) -> DependencyType {
    match relation_type {
        RELATION_REQUIRED => DependencyType::Required,
        RELATION_INCOMPATIBLE => DependencyType::Incompatible,
        RELATION_EMBEDDED_LIBRARY | RELATION_INCLUDE => {
            DependencyType::Embedded
        }
        _ => DependencyType::Optional,
    }
}

fn dependency_type_name(relation_type: u8) -> &'static str {
    match dependency_type(relation_type) {
        DependencyType::Required => "required",
        DependencyType::Optional => "optional",
        DependencyType::Incompatible => "incompatible",
        DependencyType::Embedded => "embedded",
    }
}

/// The loaders of a file: the ones it lists, or the implicit one of its kind.
pub(crate) fn file_loaders(
    file: &File,
    kind: Option<ProjectKind>,
) -> (Vec<String>, Vec<String>) {
    let (game_versions, mut loaders) = split_game_versions(&file.game_versions);
    if loaders.is_empty()
        && let Some(kind) = kind
    {
        loaders = kind
            .implicit_loaders()
            .iter()
            .map(|loader| (*loader).to_owned())
            .collect();
    }
    (game_versions, loaders)
}

pub(crate) fn file(
    file: &File,
    project: &Mod,
    kind: Option<ProjectKind>,
) -> CurseForgeFile {
    let (game_versions, loaders) = file_loaders(file, kind);
    CurseForgeFile {
        id: prefixed_id(file.id),
        file_id: file.id,
        project_id: prefixed_id(file.mod_id),
        name: if file.display_name.is_empty() {
            file.file_name.clone()
        } else {
            file.display_name.clone()
        },
        file_name: file.file_name.clone(),
        release_type: release_type_name(file.release_type).to_owned(),
        date_published: file.file_date.map(|date| date.to_rfc3339()),
        size: file.file_length,
        downloads: file.download_count.max(0.0) as u64,
        game_versions,
        loaders,
        dependencies: file
            .dependencies
            .iter()
            .map(|dependency| CurseForgeDependency {
                project_id: prefixed_id(dependency.mod_id),
                dependency_type: dependency_type_name(dependency.relation_type)
                    .to_owned(),
            })
            .collect(),
        sha1: file.hash(HASH_SHA1).map(str::to_owned),
        website_url: file_page_url(project, file.id),
        manual_download: file.download_url.as_deref().is_none_or(str::is_empty),
    }
}

/// A file as the version resolver sees it.
pub(crate) fn resolver_version(
    file: &File,
    kind: Option<ProjectKind>,
) -> Version {
    let (game_versions, loaders) = file_loaders(file, kind);
    Version {
        id: prefixed_id(file.id),
        project_id: prefixed_id(file.mod_id),
        date_published: file.file_date.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
        version_type: version_type(file.release_type),
        dependencies: file
            .dependencies
            .iter()
            .map(|dependency| Dependency {
                version_id: None,
                project_id: Some(prefixed_id(dependency.mod_id)),
                file_name: None,
                dependency_type: dependency_type(dependency.relation_type),
            })
            .collect(),
        game_versions,
        loaders,
    }
}

fn lists_side(file: &File, side: &str) -> bool {
    file.game_versions
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case(side))
}

/// The sides the latest files of a project list in their game versions as
/// `Client` and `Server`. A project whose files list neither says nothing.
pub(crate) fn mod_environment(project: &Mod) -> Option<ModEnvironment> {
    let lists = |side: &str| {
        project
            .latest_files
            .iter()
            .any(|file| lists_side(file, side))
    };
    match (lists("client"), lists("server")) {
        (true, true) => Some(ModEnvironment::Both),
        (true, false) => Some(ModEnvironment::Client),
        (false, true) => Some(ModEnvironment::Server),
        (false, false) => None,
    }
}

/// Which sides a file says it is for, when its game versions list `Client`
/// or `Server`. A file that lists both, or neither, says nothing.
pub(crate) fn environment_hint(
    file: &File,
) -> Option<crate::state::VersionEnvironment> {
    match (lists_side(file, "client"), lists_side(file, "server")) {
        (true, false) => Some(crate::state::VersionEnvironment::ClientOnly),
        (false, true) => Some(crate::state::VersionEnvironment::ServerOnly),
        _ => None,
    }
}
