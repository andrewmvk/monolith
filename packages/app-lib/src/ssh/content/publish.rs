//! Writing changes to the manifest on the server.
//!
//! The manifest on the server is the only place the flags of the content are
//! kept. A change reads it again right before it writes, puts its own entries
//! on top and writes the result back, so that changes to different files made
//! from different computers do not overwrite each other. The last write wins
//! for the same file.
use super::manifest::{
    self, MANIFEST_FORMAT, Manifest, ManifestModpack, RemoteManifest,
};
use super::reconcile::{Entry, manifest_entry};
use crate::ssh::sftp::SftpClient;
use crate::state::ssh_servers::SshServerModpack;
use chrono::{DateTime, Utc};
use std::collections::HashSet;

/// What the manifest says about the server itself.
#[derive(Debug, Clone, Copy)]
pub struct ManifestServer<'a> {
    pub loader: Option<&'a str>,
    pub loader_version: Option<&'a str>,
    pub game_version: Option<&'a str>,
    pub modpack: Option<&'a SshServerModpack>,
}

/// The manifest that results from putting the entries at the `touched` paths
/// on top of `current`: an entry whose file is gone is removed. Every other
/// entry of `current` stays as it is. Without a `current` manifest, every
/// entry is recorded, unless there are none. Returns `None` when the result
/// is what `current` already is, so that nothing is written.
pub fn updated_manifest(
    current: Option<&Manifest>,
    server: ManifestServer<'_>,
    entries: &[Entry],
    touched: &[String],
    now: DateTime<Utc>,
) -> Option<Manifest> {
    let mut manifest = match current {
        Some(current) => {
            let touched: HashSet<&str> =
                touched.iter().map(String::as_str).collect();
            let mut manifest = current.clone();
            manifest
                .entries
                .retain(|entry| !touched.contains(entry.path.as_str()));
            manifest.entries.extend(
                entries
                    .iter()
                    .filter(|entry| touched.contains(entry.file.path.as_str()))
                    .map(|entry| manifest_entry(&entry.row)),
            );
            manifest
        }
        None if entries.is_empty() => return None,
        None => Manifest {
            format: MANIFEST_FORMAT,
            revision: 0,
            updated_at: now,
            loader: None,
            loader_version: None,
            game_version: None,
            modpack: None,
            entries: entries
                .iter()
                .map(|entry| manifest_entry(&entry.row))
                .collect(),
        },
    };
    manifest.loader = server.loader.map(str::to_owned);
    manifest.loader_version = server.loader_version.map(str::to_owned);
    manifest.game_version = server.game_version.map(str::to_owned);
    manifest.modpack = server.modpack.map(ManifestModpack::from);
    manifest.entries.sort_by(|a, b| a.path.cmp(&b.path));
    if current == Some(&manifest) {
        return None;
    }
    manifest.revision = current.map_or(0, |current| current.revision) + 1;
    manifest.updated_at = now;
    Some(manifest)
}

/// Reads the manifest of the server, puts the entries at the `touched` paths
/// on top of it and writes it back. A manifest written by a newer Monolith is
/// never touched. A missing or damaged one is written again from `entries`,
/// whose flags then come from the file names. Returns the manifest that was
/// written, if one was.
pub async fn publish(
    client: &SftpClient,
    server: ManifestServer<'_>,
    entries: &[Entry],
    touched: &[String],
) -> crate::Result<Option<Manifest>> {
    let current = match manifest::read(client).await? {
        RemoteManifest::Unsupported => return Ok(None),
        RemoteManifest::Present(current) => Some(current),
        RemoteManifest::Missing | RemoteManifest::Corrupt => None,
    };
    let Some(next) = updated_manifest(
        current.as_ref(),
        server,
        entries,
        touched,
        Utc::now(),
    ) else {
        return Ok(None);
    };
    manifest::write(client, &next).await?;
    Ok(Some(next))
}

#[cfg(test)]
mod tests {
    use super::super::manifest::ManifestEntry;
    use super::super::model::{ContentKind, Side};
    use super::super::reconcile::merge_scan;
    use super::super::scan::ScannedFile;
    use super::*;

    fn entries(paths: &[&str]) -> Vec<Entry> {
        let files = paths
            .iter()
            .map(|path| ScannedFile {
                kind: ContentKind::Mod,
                path: (*path).to_owned(),
                disabled: false,
                size: 1,
                modified: 1,
            })
            .collect();
        merge_scan(files, Vec::new(), None).entries
    }

    fn server() -> ManifestServer<'static> {
        ManifestServer {
            loader: Some("fabric"),
            loader_version: Some("0.16.0"),
            game_version: Some("1.21.1"),
            modpack: None,
        }
    }

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    #[test]
    fn a_missing_manifest_is_written_in_path_order_unless_there_is_no_content()
    {
        assert!(updated_manifest(None, server(), &[], &[], at(5)).is_none());

        let mut listed = entries(&["mods/b.jar", "mods/a.jar"]);
        listed[0].row.side_locked = true;
        listed[0].row.from_modpack = true;
        let written =
            updated_manifest(None, server(), &listed, &[], at(5)).unwrap();

        assert_eq!(written.revision, 1);
        assert_eq!(written.format, MANIFEST_FORMAT);
        assert_eq!(written.loader.as_deref(), Some("fabric"));
        assert_eq!(written.game_version.as_deref(), Some("1.21.1"));
        let paths: Vec<&str> =
            written.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["mods/a.jar", "mods/b.jar"]);
        assert!(written.entries[1].locked && written.entries[1].from_modpack);
    }

    #[test]
    fn only_the_touched_entries_replace_what_the_manifest_has() {
        let current = Manifest {
            updated_at: at(1),
            ..Manifest::at(
                4,
                vec![
                    ManifestEntry::flagged("mods/a.jar", Side::Server, true),
                    ManifestEntry::flagged("mods/b.jar", Side::Client, true),
                    ManifestEntry::flagged("mods/gone.jar", Side::Both, true),
                ],
            )
        };
        let mut local = entries(&["mods/a.jar", "mods/b.jar"]);
        local[0].row.side = Side::Both;
        local[1].row.side = Side::Both;

        let written = updated_manifest(
            Some(&current),
            server(),
            &local,
            &["mods/a.jar".to_owned(), "mods/gone.jar".to_owned()],
            at(9),
        )
        .unwrap();

        assert_eq!(written.revision, 5);
        assert_eq!(written.updated_at, at(9));
        let flags: Vec<(&str, Side)> = written
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.side))
            .collect();
        assert_eq!(
            flags,
            [("mods/a.jar", Side::Both), ("mods/b.jar", Side::Client)]
        );
    }

    #[test]
    fn nothing_is_written_when_nothing_differs() {
        let listed = entries(&["mods/a.jar"]);
        let current =
            updated_manifest(None, server(), &listed, &[], at(1)).unwrap();
        assert!(
            updated_manifest(
                Some(&current),
                server(),
                &listed,
                &["mods/a.jar".to_owned()],
                at(2)
            )
            .is_none()
        );
    }
}
