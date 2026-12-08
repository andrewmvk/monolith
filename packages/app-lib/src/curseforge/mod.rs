//! CurseForge as a source of content next to Modrinth.
//!
//! A release build reaches CurseForge through the proxy worker at
//! `MONOLITH_CURSEFORGE_URL` (`cloudflare/curseforge-proxy`), which holds the
//! API key. Only a debug build can take the key itself from
//! `CURSEFORGE_API_KEY`. A key never leaves this module: it is not sent to the
//! frontend, not logged and not part of any error. Without a proxy or a key
//! CurseForge is switched off and nothing calls the API.
//!
//! CurseForge projects and files are told apart from Modrinth ones by an id
//! prefix: project `123` is `cf:123` and file `456` is `cf:456`. That lets the
//! queues, plans and rows that only know opaque strings carry both.
pub(crate) mod client;
pub(crate) mod convert;
pub(crate) mod download;
pub(crate) mod fingerprint;
pub(crate) mod key;
pub(crate) mod manifest;
pub(crate) mod model;
pub(crate) mod modpack;
pub(crate) mod provider;
pub(crate) mod updates;

pub(crate) use key::available;

pub const MINECRAFT_GAME_ID: u32 = 432;

pub const ID_PREFIX: &str = "cf:";

/// The CurseForge content that can be installed, by the project type name the
/// app uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    Mod,
    Modpack,
    ResourcePack,
    Shader,
    DataPack,
    Plugin,
}

impl ProjectKind {
    pub const ALL: [Self; 6] = [
        Self::Mod,
        Self::Modpack,
        Self::ResourcePack,
        Self::Shader,
        Self::DataPack,
        Self::Plugin,
    ];

    pub fn class_id(self) -> u32 {
        match self {
            Self::Mod => 6,
            Self::Modpack => 4471,
            Self::ResourcePack => 12,
            Self::Shader => 6552,
            Self::DataPack => 6945,
            Self::Plugin => 5,
        }
    }

    pub fn from_class_id(class_id: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.class_id() == class_id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Modpack => "modpack",
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
            Self::DataPack => "datapack",
            Self::Plugin => "plugin",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The segment of the CurseForge website the class lives under.
    pub fn website_segment(self) -> &'static str {
        match self {
            Self::Mod => "mc-mods",
            Self::Modpack => "modpacks",
            Self::ResourcePack => "texture-packs",
            Self::Shader => "shaders",
            Self::DataPack => "data-packs",
            Self::Plugin => "bukkit-plugins",
        }
    }

    /// The loader names of files of this kind that have none of their own,
    /// as the version resolver names them.
    pub fn implicit_loaders(self) -> &'static [&'static str] {
        match self {
            Self::ResourcePack => &["minecraft"],
            Self::Shader => &["iris"],
            Self::DataPack => &["datapack"],
            _ => &[],
        }
    }
}

/// `cf:123` for the project (or file) with id 123.
pub fn prefixed_id(id: u32) -> String {
    format!("{ID_PREFIX}{id}")
}

/// Whether an id is one of a CurseForge project or file.
pub fn is_curseforge_id(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
}

/// The number in a `cf:123` id.
pub fn parse_id(id: &str) -> Option<u32> {
    id.strip_prefix(ID_PREFIX)?.parse().ok()
}

/// The number in a `cf:123` id, or an error that says what was wrong.
pub fn require_id(id: &str) -> crate::Result<u32> {
    parse_id(id).ok_or_else(|| {
        crate::error::input_error(format!(
            "{id} is not a CurseForge project or file"
        ))
    })
}

#[cfg(test)]
mod tests;
