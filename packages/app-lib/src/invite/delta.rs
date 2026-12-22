//! The files in which an update differs from the pack that is installed, so
//! that an update only touches those.
use super::compose::active;
use super::read::InstalledPack;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackDelta {
    /// The installed files that leave or are replaced, with the hash they
    /// were installed with.
    pub remove: BTreeMap<String, String>,
    /// The paths the new pack has a file for that is not installed.
    pub put: BTreeSet<String>,
    /// Whether the game or the loader is another one.
    pub platform: bool,
}

impl PackDelta {
    pub fn between(old: &InstalledPack, new: &InstalledPack) -> Self {
        let platform = |pack: &InstalledPack| {
            (
                pack.game_version.clone(),
                pack.loader.clone(),
                pack.loader_version.clone(),
            )
        };
        let hashes = |pack: &InstalledPack| -> BTreeMap<String, String> {
            pack.files
                .iter()
                .map(|file| (file.path.clone(), file.sha512.clone()))
                .collect()
        };
        let (before, after) = (hashes(old), hashes(new));
        Self {
            put: after
                .iter()
                .filter(|(path, hash)| before.get(*path) != Some(*hash))
                .map(|(path, _)| path.clone())
                .collect(),
            remove: before
                .into_iter()
                .filter(|(path, hash)| after.get(path) != Some(hash))
                .collect(),
            platform: platform(old) != platform(new),
        }
    }

    /// Leaves the file at `path` as it is in the instance.
    pub fn leave(&mut self, path: &str) {
        self.remove.remove(path);
        self.put.remove(path);
    }

    /// Every path that applying the change may write or remove. A file can be
    /// there under its switched off name as well.
    pub fn paths(&self) -> Vec<String> {
        let touched: BTreeSet<&str> = self
            .remove
            .keys()
            .chain(&self.put)
            .map(|path| active(path))
            .collect();
        touched
            .into_iter()
            .flat_map(|path| [path.to_owned(), format!("{path}.disabled")])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::read::InviteFile;

    fn pack(loader: &str, files: &[(&str, &str)]) -> InstalledPack {
        InstalledPack {
            game_version: Some("1.21.1".to_owned()),
            loader: Some("neoforge".to_owned()),
            loader_version: Some(loader.to_owned()),
            files: files
                .iter()
                .map(|(path, hash)| InviteFile {
                    path: (*path).to_owned(),
                    sha512: (*hash).to_owned(),
                    ..InviteFile::default()
                })
                .collect(),
        }
    }

    #[test]
    fn only_the_files_that_differ_are_touched() {
        let old = pack(
            "1",
            &[
                ("mods/same.jar", "a"),
                ("mods/old-1.jar", "b"),
                ("config/a.toml", "c"),
            ],
        );
        let new = pack(
            "1",
            &[
                ("mods/same.jar", "a"),
                ("mods/old-2.jar", "d"),
                ("config/a.toml", "e"),
            ],
        );
        let delta = PackDelta::between(&old, &new);
        assert_eq!(
            delta.remove.keys().collect::<Vec<_>>(),
            ["config/a.toml", "mods/old-1.jar"]
        );
        assert_eq!(
            delta.put.iter().collect::<Vec<_>>(),
            ["config/a.toml", "mods/old-2.jar"]
        );
        assert!(
            delta
                .paths()
                .contains(&"mods/old-1.jar.disabled".to_owned())
        );
    }

    #[test]
    fn a_new_loader_is_noticed() {
        let old = pack("1", &[("mods/a.jar", "a")]);
        let delta =
            PackDelta::between(&old, &pack("2", &[("mods/a.jar", "a")]));
        assert!(delta.platform);
        assert!(delta.put.is_empty() && delta.remove.is_empty());
    }
}
