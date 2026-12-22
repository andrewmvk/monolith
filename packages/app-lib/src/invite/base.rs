//! What an owner changed against the modpack a server is built on, which is
//! all an invite for such a server carries. The modpack's own content and
//! files are left to the player's app, which downloads the modpack itself.
use crate::modpack_history::model::{ContentItem, Mine, Snapshot};
use crate::ssh::content::model::{ContentKind, Side};
use crate::ssh::content::pack::is_player_file;
use std::collections::BTreeSet;

/// The changes of a server against its modpack, as paths of a pack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Modifications {
    /// Content the owner added or switched to another file, by the path it
    /// has on the server when active.
    pub content: BTreeSet<String>,
    /// Files of the shared folders that the owner added or edited.
    pub files: BTreeSet<String>,
    /// Content of the modpack that players no longer get.
    pub removed: BTreeSet<String>,
    /// Files of the modpack that are not in the walk of the server any
    /// more. A walk can miss a file as well, so these only count once the
    /// server confirms each of them is gone.
    pub files_gone: BTreeSet<String>,
}

/// Whether players get the content: it is on, and not only for the server.
fn for_players(item: &ContentItem) -> bool {
    item.enabled
        && item.side != Side::Server
        && item.kind != ContentKind::Plugin
}

/// Whether `live` is the very file the modpack has for `base`.
fn is_same_file(base: &ContentItem, live: &ContentItem) -> bool {
    if let (Some(base), Some(live)) = (&base.version_id, &live.version_id) {
        return base == live;
    }
    if let (Some(base), Some(live)) = (&base.sha1, &live.sha1) {
        return base == live;
    }
    if let (Some(base), Some(live)) = (&base.sha512, &live.sha512) {
        return base == live;
    }
    base.path == live.path
}

/// What the server holds that the modpack does not, and what the modpack
/// holds that players do not get from the server.
pub fn modifications(baseline: &Snapshot, mine: &Mine) -> Modifications {
    let mut changes = Modifications::default();

    for (id, live) in &mine.content {
        let Some(base) = baseline.content.get(id) else {
            if for_players(live) {
                changes.content.insert(live.path.clone());
            }
            continue;
        };
        let had = for_players(base);
        if !for_players(live) {
            if had {
                changes.removed.insert(base.path.clone());
            }
            continue;
        }
        if !had || !is_same_file(base, live) {
            changes.content.insert(live.path.clone());
            if had && base.path != live.path {
                changes.removed.insert(base.path.clone());
            }
        }
    }
    for (id, base) in &baseline.content {
        if !mine.content.contains_key(id) && for_players(base) {
            changes.removed.insert(base.path.clone());
        }
    }

    for (path, live) in &mine.files {
        if !is_player_file(path) {
            continue;
        }
        let unchanged = baseline
            .files
            .get(path)
            .is_some_and(|base| base.sha512 == live.sha512);
        if !unchanged {
            changes.files.insert(path.clone());
        }
    }
    for (path, base) in &baseline.files {
        if base.side != Side::Server
            && is_player_file(path)
            && !mine.files.contains_key(path)
        {
            changes.files_gone.insert(path.clone());
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::model::{
        ContentSource, FileItem, PackVersionInfo,
    };

    fn item(path: &str, project: Option<&str>, version: &str) -> ContentItem {
        let mut item = ContentItem::new(path, ContentKind::Mod);
        item.project_id = project.map(str::to_owned);
        item.version_id = project.map(|_| version.to_owned());
        item.source = project.map(|_| ContentSource::Curseforge);
        item.sha1 = Some(format!("sha1-{path}-{version}"));
        item
    }

    fn baseline() -> Snapshot {
        let mut snapshot = Snapshot::new(PackVersionInfo::new("v1"));
        snapshot.insert_content(item("mods/kept.jar", Some("cf:1"), "cf:10"));
        snapshot.insert_content(item("mods/old.jar", Some("cf:2"), "cf:20"));
        snapshot.insert_content(item("mods/gone.jar", Some("cf:3"), "cf:30"));
        snapshot.insert_content(item("mods/off.jar", Some("cf:4"), "cf:40"));
        let mut server_only = item("mods/server.jar", Some("cf:5"), "cf:50");
        server_only.side = Side::Server;
        snapshot.insert_content(server_only);
        snapshot
            .insert_file("config/same.toml", FileItem::from_text("a = 1\n"));
        snapshot
            .insert_file("config/edited.toml", FileItem::from_text("a = 1\n"));
        snapshot
            .insert_file("config/gone.toml", FileItem::from_text("a = 1\n"));
        snapshot.insert_file("kubejs/assets/big.png", FileItem::opaque("h", 9));
        snapshot
    }

    fn server() -> Mine {
        let mut mine = Mine::default();
        mine.insert_content(item("mods/kept.jar", Some("cf:1"), "cf:10"));
        mine.insert_content(item("mods/new-old.jar", Some("cf:2"), "cf:21"));
        let mut off = item("mods/off.jar", Some("cf:4"), "cf:40");
        off.enabled = false;
        mine.insert_content(off);
        mine.insert_content(item("mods/mine.jar", Some("cf:6"), "cf:60"));
        mine.insert_content(item("mods/custom.jar", None, "x"));
        let mut server_only = item("mods/server.jar", Some("cf:5"), "cf:50");
        server_only.side = Side::Server;
        mine.insert_content(server_only);
        mine.insert_file("config/same.toml", FileItem::from_text("a = 1\n"));
        mine.insert_file("config/edited.toml", FileItem::from_text("a = 2\n"));
        mine.insert_file("config/new.toml", FileItem::from_text("n = 1\n"));
        mine.insert_file("kubejs/assets/big.png", FileItem::opaque("h", 9));
        mine.insert_file("options.txt", FileItem::from_text("fov:70\n"));
        mine
    }

    fn paths(set: &BTreeSet<String>) -> Vec<&str> {
        set.iter().map(String::as_str).collect()
    }

    #[test]
    fn what_the_modpack_provides_is_not_a_modification() {
        let mut mine = server();
        mine.content.retain(|_, item| item.path == "mods/kept.jar");
        mine.files.retain(|path, _| path == "config/same.toml");
        let changes = modifications(&baseline(), &mine);
        assert!(changes.content.is_empty());
        assert!(changes.files.is_empty());
    }

    #[test]
    fn added_and_switched_content_is_carried_and_the_old_file_is_removed() {
        let changes = modifications(&baseline(), &server());
        assert_eq!(
            paths(&changes.content),
            ["mods/custom.jar", "mods/mine.jar", "mods/new-old.jar"]
        );
        assert_eq!(
            paths(&changes.removed),
            ["mods/gone.jar", "mods/off.jar", "mods/old.jar"]
        );
    }

    #[test]
    fn content_only_the_server_uses_never_changes_what_players_get() {
        let mut mine = server();
        mine.content
            .retain(|_, item| item.path != "mods/server.jar");
        let changes = modifications(&baseline(), &mine);
        assert!(!changes.removed.contains("mods/server.jar"));
    }

    #[test]
    fn edited_and_added_files_are_carried_and_missing_ones_need_confirming() {
        let changes = modifications(&baseline(), &server());
        assert_eq!(
            paths(&changes.files),
            ["config/edited.toml", "config/new.toml"]
        );
        assert_eq!(paths(&changes.files_gone), ["config/gone.toml"]);
    }
}
