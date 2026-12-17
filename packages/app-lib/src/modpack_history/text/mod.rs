pub mod diff;
pub mod diff3;
pub mod keys;
pub mod lines;

use super::MAX_TEXT_BYTES;
use crate::invite::config_bundle::{has_text_extension, inspect_text};
use crate::ssh::content::pack::extension_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Toml,
    Json,
    Properties,
    Plain,
}

impl ConfigFormat {
    pub fn detect(path: &str) -> Option<Self> {
        if !has_text_extension(path) {
            return None;
        }
        let extension = extension_of(path)?;
        Some(match extension.as_str() {
            "toml" => Self::Toml,
            "json" | "json5" | "jsonc" => Self::Json,
            "properties" => Self::Properties,
            _ => Self::Plain,
        })
    }

    pub fn is_structured(self) -> bool {
        self != Self::Plain
    }
}

pub fn mergeable_text(bytes: &[u8]) -> Option<&str> {
    if bytes.len() > MAX_TEXT_BYTES {
        return None;
    }
    inspect_text(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_formats_by_extension() {
        assert_eq!(
            ConfigFormat::detect("config/a.toml"),
            Some(ConfigFormat::Toml)
        );
        assert_eq!(
            ConfigFormat::detect("config/a.jsonc"),
            Some(ConfigFormat::Json)
        );
        assert_eq!(
            ConfigFormat::detect("server.properties"),
            Some(ConfigFormat::Properties)
        );
        assert_eq!(
            ConfigFormat::detect("config/a.yml"),
            Some(ConfigFormat::Plain)
        );
        assert_eq!(
            ConfigFormat::detect("config/a.cfg"),
            Some(ConfigFormat::Plain)
        );
        assert_eq!(
            ConfigFormat::detect("config/a.txt"),
            Some(ConfigFormat::Plain)
        );
        assert_eq!(ConfigFormat::detect("scripts/a.zs"), None);
        assert_eq!(ConfigFormat::detect("mods/a.jar"), None);
    }

    #[test]
    fn mergeable_text_rejects_binary_and_large_files() {
        assert_eq!(mergeable_text(b"a = 1\n"), Some("a = 1\n"));
        assert_eq!(mergeable_text(&[0, 1, 2]), None);
        assert_eq!(mergeable_text(&vec![b'a'; MAX_TEXT_BYTES + 1]), None);
    }
}
