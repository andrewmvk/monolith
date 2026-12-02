//! What the CurseForge API sends. Only the fields the app uses are read, and
//! everything that may be missing has a default.
use super::ProjectKind;
use chrono::{DateTime, Utc};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub(crate) struct Envelope<T> {
    pub data: T,
    #[serde(default)]
    pub pagination: Option<Pagination>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pagination {
    #[serde(default)]
    pub total_count: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Mod {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub links: Option<Links>,
    #[serde(default)]
    pub download_count: f64,
    #[serde(default)]
    pub thumbs_up_count: u64,
    #[serde(default)]
    pub categories: Vec<Category>,
    #[serde(default)]
    pub class_id: Option<u32>,
    #[serde(default)]
    pub authors: Vec<Author>,
    #[serde(default)]
    pub logo: Option<Asset>,
    #[serde(default)]
    pub screenshots: Vec<Asset>,
    #[serde(default)]
    pub latest_files_indexes: Vec<FileIndex>,
    #[serde(default)]
    pub latest_files: Vec<File>,
    #[serde(default)]
    pub date_created: Option<DateTime<Utc>>,
    #[serde(default)]
    pub date_modified: Option<DateTime<Utc>>,
    #[serde(default)]
    pub allow_mod_distribution: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Links {
    #[serde(default)]
    pub website_url: Option<String>,
    #[serde(default)]
    pub wiki_url: Option<String>,
    #[serde(default)]
    pub issues_url: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Category {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub is_class: Option<bool>,
    #[serde(default)]
    pub class_id: Option<u32>,
    #[serde(default)]
    pub parent_category_id: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Author {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asset {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileIndex {
    #[serde(default)]
    pub game_version: String,
    #[serde(default)]
    pub mod_loader: Option<u8>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct File {
    pub id: u32,
    pub mod_id: u32,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub release_type: u8,
    #[serde(default)]
    pub file_date: Option<DateTime<Utc>>,
    #[serde(default)]
    pub file_length: u64,
    #[serde(default)]
    pub download_count: f64,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub hashes: Vec<FileHash>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<FileDependency>,
    #[serde(default)]
    pub is_available: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct FileHash {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub algo: u8,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileDependency {
    pub mod_id: u32,
    #[serde(default)]
    pub relation_type: u8,
}

pub(crate) const HASH_SHA1: u8 = 1;
pub(crate) const HASH_MD5: u8 = 2;

pub(crate) const RELEASE_RELEASE: u8 = 1;
pub(crate) const RELEASE_BETA: u8 = 2;

pub(crate) const RELATION_EMBEDDED_LIBRARY: u8 = 1;
pub(crate) const RELATION_REQUIRED: u8 = 3;
pub(crate) const RELATION_INCOMPATIBLE: u8 = 5;
pub(crate) const RELATION_INCLUDE: u8 = 6;

impl Mod {
    /// The project's page on the CurseForge website.
    pub(crate) fn page_url(&self) -> String {
        self.links
            .as_ref()
            .and_then(|links| links.website_url.clone())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| {
                let segment = self
                    .class_id
                    .and_then(ProjectKind::from_class_id)
                    .map_or("mc-mods", ProjectKind::website_segment);
                format!(
                    "https://www.curseforge.com/minecraft/{segment}/{}",
                    self.slug
                )
            })
    }
}

impl File {
    /// Whether CurseForge still offers the file.
    pub(crate) fn is_usable(&self) -> bool {
        self.is_available != Some(false)
    }

    pub(crate) fn hash(&self, algorithm: u8) -> Option<&str> {
        self.hashes
            .iter()
            .find(|hash| hash.algo == algorithm)
            .map(|hash| hash.value.as_str())
            .filter(|value| !value.is_empty())
    }
}
