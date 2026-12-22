//! Brings the files found on the server, what is remembered about them and
//! the manifest together. These are pure functions: the caller reads and
//! writes.
use super::manifest::{Manifest, ManifestEntry, ManifestSource};
use super::model::{EntryState, SOURCE_MODRINTH, derive_side};
use super::pack_io::ImportedContent;
use super::scan::ScannedFile;
use crate::state::ssh_content::ContentRow;
use std::collections::{HashMap, HashSet};

/// A file on the server together with what is remembered about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub file: ScannedFile,
    pub row: ContentRow,
}

#[derive(Debug, Default)]
pub struct MergeOutcome {
    pub entries: Vec<Entry>,
    /// Rows whose remembered facts are new or differ from what was stored.
    pub changed: Vec<ContentRow>,
    /// Paths of stored rows whose files are gone.
    pub removed: Vec<String>,
    /// Positions in `entries` of the files the manifest has no entry for.
    pub unrecorded: Vec<usize>,
}

/// A row for a file seen for the first time. Its side is what the kind
/// suggests; the project it turns out to belong to may refine that later.
///
/// Nothing is known about the file but its name, and `.disabled` cannot tell
/// content that is only for players (which the server must not load) from
/// content that is switched off. A bare file with that name is taken as
/// switched off: the side is kept, so switching it on restores it and
/// nothing is lost. The manifest overrules this wherever it has an entry.
pub fn new_row(file: &ScannedFile) -> ContentRow {
    let state = EntryState::unrecorded(
        file.kind,
        derive_side(file.kind, None),
        !file.disabled,
    );
    ContentRow {
        path: file.path.clone(),
        kind: file.kind,
        size: file.size,
        modified: file.modified,
        source: SOURCE_MODRINTH.to_owned(),
        side: state.side,
        enabled: state.enabled,
        ..ContentRow::default()
    }
}

/// The entry of content that an import put on the server. A row that was
/// already there keeps what is remembered of it, unless the file is another
/// one. What the import read from the file is recorded, so that nothing has
/// to be read from the server to tell what the file is.
pub fn imported_entry(
    existing: Option<ContentRow>,
    item: &ImportedContent,
) -> Entry {
    let file = ScannedFile {
        kind: item.item.kind,
        path: item.path.clone(),
        disabled: item.disabled,
        size: item.size,
        modified: item.modified,
    };
    let mut row = match existing {
        Some(mut row) => {
            if row.sha1 != item.item.sha1 {
                row.forget_contents();
            }
            row
        }
        None => new_row(&file),
    };
    row.kind = file.kind;
    row.size = file.size;
    row.modified = file.modified;
    if let (Some(sha1), Some(sha512)) =
        (item.item.sha1.clone(), item.item.sha512.clone())
    {
        row.sha1 = Some(sha1);
        row.sha512 = Some(sha512);
    }
    if let Some(fingerprint) = item.fingerprint.clone() {
        fingerprint.record(&mut row);
    }
    row.source = SOURCE_MODRINTH.to_owned();
    row.set_state(item.item.state);
    row.side_locked = true;
    Entry { file, row }
}

fn by_path(manifest: &Manifest) -> HashMap<&str, &ManifestEntry> {
    manifest
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect()
}

/// Finds the files that are the stored rows under a new name: a file that
/// is new and a row whose file is gone, of the same kind, size and
/// modification time, which a rename keeps. Only one-to-one matches count,
/// so that two identical files never swap their flags. Files the manifest
/// has an entry for are not new. Returns the stored rows by the path they
/// now have.
fn find_renames(
    files: &[ScannedFile],
    stored: &HashMap<String, ContentRow>,
    remote: &HashMap<&str, &ManifestEntry>,
) -> HashMap<String, ContentRow> {
    let present: HashSet<&str> =
        files.iter().map(|file| file.path.as_str()).collect();
    let orphans: Vec<&ContentRow> = stored
        .values()
        .filter(|row| !present.contains(row.path.as_str()))
        .collect();
    let new_files: Vec<&ScannedFile> = files
        .iter()
        .filter(|file| {
            !stored.contains_key(&file.path)
                && !remote.contains_key(file.path.as_str())
                && file.size > 0
        })
        .collect();
    let matches = |file: &ScannedFile, row: &ContentRow| {
        row.kind == file.kind
            && row.size == file.size
            && row.modified == file.modified
    };

    let mut renamed = HashMap::new();
    for file in &new_files {
        let mut candidates = orphans.iter().filter(|row| matches(file, row));
        let (Some(row), None) = (candidates.next(), candidates.next()) else {
            continue;
        };
        let claimed =
            new_files.iter().filter(|other| matches(other, row)).count();
        if claimed == 1 {
            renamed.insert(file.path.clone(), (*row).clone());
        }
    }
    renamed
}

/// Clears the projects in `gone` from the dependency links of every entry,
/// for content that was removed or replaced and so no longer brings anything
/// in. Returns the rows that changed.
pub fn clear_parent_links(
    entries: &mut [Entry],
    gone: &HashSet<String>,
) -> Vec<ContentRow> {
    if gone.is_empty() {
        return Vec::new();
    }
    let mut changed = Vec::new();
    for entry in entries {
        let links = &mut entry.row.dependency_of;
        let before = links.len();
        links.retain(|parent| !gone.contains(parent));
        if links.len() != before {
            changed.push(entry.row.clone());
        }
    }
    changed
}

/// Gives `row` the flags the manifest records for its file. The file name
/// still decides whether the server uses the content, but it never turns
/// content that is only for players into content that is switched off: a
/// stopped file whose entry says `client` and `enabled` is exactly what such
/// content looks like. A file without an entry is told by its name alone.
fn apply_flags(
    row: &mut ContentRow,
    file: &ScannedFile,
    remote: Option<&ManifestEntry>,
) {
    let file_active = !file.disabled;
    let Some(remote) = remote else {
        row.set_state(EntryState::unrecorded(
            file.kind,
            derive_side(file.kind, None),
            file_active,
        ));
        row.side_locked = false;
        row.from_modpack = false;
        return;
    };
    row.set_state(
        EntryState {
            side: remote.side,
            enabled: remote.enabled,
        }
        .with_file_of(file.kind, file_active),
    );
    row.side_locked = remote.locked;
    row.from_modpack = remote.from_modpack;
}

/// Matches the stored rows with the files found, and gives each the flags
/// the manifest records. A file whose size or modification time changed is a
/// different file, so what was learned from its bytes is dropped, but its
/// flags stay. A file that was renamed keeps the row and the flags of its old
/// name, so renaming in the files tab does not lose the side it was given.
pub fn merge_scan(
    files: Vec<ScannedFile>,
    rows: Vec<ContentRow>,
    manifest: Option<&Manifest>,
) -> MergeOutcome {
    let remote = manifest.map(by_path).unwrap_or_default();
    let mut stored: HashMap<String, ContentRow> = rows
        .into_iter()
        .map(|row| (row.path.clone(), row))
        .collect();
    let mut renamed = find_renames(&files, &stored, &remote);
    let mut outcome = MergeOutcome::default();
    let mut gone: HashSet<String> = HashSet::new();

    for file in files {
        let moved = renamed.remove(&file.path).map(|mut row| {
            let old_path = std::mem::replace(&mut row.path, file.path.clone());
            (old_path, row)
        });
        let flags_from = moved
            .as_ref()
            .map_or(file.path.as_str(), |(old_path, _)| old_path.as_str())
            .to_owned();
        let was_moved = moved.is_some();
        let before = stored
            .remove(&file.path)
            .or_else(|| moved.map(|(_, row)| row));
        let mut row = before.clone().unwrap_or_else(|| new_row(&file));
        let mut learned_again = before.is_none() || was_moved;
        if before.is_some()
            && (row.size != file.size || row.modified != file.modified)
        {
            row.forget_contents();
            learned_again = true;
        }
        learned_again |= row.kind != file.kind;
        row.kind = file.kind;
        row.size = file.size;
        row.modified = file.modified;
        let entry = remote.get(flags_from.as_str()).copied();
        apply_flags(&mut row, &file, entry);
        if entry.is_none() {
            outcome.unrecorded.push(outcome.entries.len());
        }
        if learned_again {
            outcome.changed.push(row.clone());
        }
        outcome.entries.push(Entry { file, row });
    }
    gone.extend(stored.values().filter_map(|row| row.project_id.clone()));
    for entry in &outcome.entries {
        if let Some(project) = &entry.row.project_id {
            gone.remove(project);
        }
    }
    for row in clear_parent_links(&mut outcome.entries, &gone) {
        outcome.changed.retain(|changed| changed.path != row.path);
        outcome.changed.push(row);
    }
    outcome.removed = stored.into_keys().collect();
    outcome.removed.sort();
    outcome
}

/// Whether the file of `row` is the one `remote` recorded: both hashes were
/// computed for the file as it is now, and are the recorded ones. Nothing
/// the manifest says about what a file is can be trusted without this.
fn is_recorded_file(
    row: &ContentRow,
    file: &ScannedFile,
    remote: &ManifestEntry,
) -> bool {
    row.hashes_match(file.size, file.modified)
        && row.sha1.is_some()
        && row.sha1 == remote.sha1
        && row.sha512.is_some()
        && row.sha512 == remote.sha512
}

/// Gives `row` what the manifest knows about its file and the row lacks:
/// the project and version, what it needs and what brought it in. Nothing
/// the row has is replaced, and nothing is taken for a file that is not the
/// one the manifest recorded. Returns whether the row changed.
fn fill_from_manifest(
    row: &mut ContentRow,
    file: &ScannedFile,
    remote: &ManifestEntry,
) -> bool {
    let Some(source) = remote.source.as_db() else {
        return false;
    };
    if !is_recorded_file(row, file, remote) {
        return false;
    }
    let before = row.clone();
    if row.project_id.is_none()
        && row.version_id.is_none()
        && remote.project_id.is_some()
    {
        row.project_id.clone_from(&remote.project_id);
        row.version_id.clone_from(&remote.version_id);
        row.source = source.to_owned();
    }
    if row.project_id == remote.project_id && row.project_id.is_some() {
        if row.requires.is_none() {
            row.requires.clone_from(&remote.requires);
        }
        if row.dependency_of.is_empty() {
            row.dependency_of.clone_from(&remote.dependency_of);
        }
    }
    *row != before
}

/// Fills what the rows lack from the manifest, for the files that were
/// hashed. Returns the indexes of the entries that changed.
pub fn inherit_from_manifest(
    entries: &mut [Entry],
    manifest: &Manifest,
) -> Vec<usize> {
    let remote_entries = by_path(manifest);
    let mut changed = Vec::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        if let Some(remote) = remote_entries.get(entry.file.path.as_str())
            && fill_from_manifest(&mut entry.row, &entry.file, remote)
        {
            changed.push(index);
        }
    }
    changed
}

/// The manifest entry that records `row`.
pub fn manifest_entry(row: &ContentRow) -> ManifestEntry {
    ManifestEntry {
        path: row.path.clone(),
        kind: row.kind,
        sha1: row.sha1.clone(),
        sha512: row.sha512.clone(),
        project_id: row.project_id.clone(),
        version_id: row.version_id.clone(),
        source: ManifestSource::from_db(&row.source),
        requires: row.requires.clone(),
        dependency_of: row.dependency_of.clone(),
        from_modpack: row.from_modpack,
        side: row.side,
        enabled: row.enabled,
        locked: row.side_locked,
    }
}

#[cfg(test)]
mod tests {
    use super::super::manifest::parse;
    use super::super::manifest::{MANIFEST_FORMAT, RemoteManifest};
    use super::super::model::{ContentKind, SOURCE_CURSEFORGE, Side};
    use super::super::publish::{ManifestServer, updated_manifest};
    use super::*;
    use chrono::DateTime;

    fn file_of(kind: ContentKind, path: &str, disabled: bool) -> ScannedFile {
        ScannedFile {
            kind,
            path: path.to_owned(),
            disabled,
            size: 5,
            modified: 7,
        }
    }

    fn file(
        path: &str,
        disabled: bool,
        size: u64,
        modified: u64,
    ) -> ScannedFile {
        ScannedFile {
            size,
            modified,
            ..file_of(ContentKind::Mod, path, disabled)
        }
    }

    fn stored(path: &str) -> ContentRow {
        let mut row = new_row(&file(path, false, 10, 100));
        row.sha1 = Some("a".repeat(40));
        row.sha512 = Some("b".repeat(128));
        row.project_id = Some("project".to_owned());
        row.version_id = Some("version".to_owned());
        row
    }

    fn manifest(entries: Vec<ManifestEntry>) -> Manifest {
        Manifest::at(9, entries)
    }

    fn flagged(path: &str, side: Side, enabled: bool) -> ManifestEntry {
        ManifestEntry::flagged(path, side, enabled)
    }

    fn state(side: Side, enabled: bool) -> EntryState {
        EntryState { side, enabled }
    }

    fn state_of(entries: &[Entry], path: &str) -> EntryState {
        entries
            .iter()
            .find(|entry| entry.file.path == path)
            .unwrap()
            .row
            .state()
    }

    #[test]
    fn new_files_follow_their_name_and_start_on_the_side_their_kind_suggests() {
        let outcome = merge_scan(
            vec![
                file("mods/a.jar", false, 1, 1),
                file("mods/b.jar", true, 1, 1),
                file_of(
                    ContentKind::ResourcePack,
                    "resourcepacks/c.zip",
                    false,
                ),
                file_of(ContentKind::Shader, "shaderpacks/d.zip", true),
            ],
            Vec::new(),
            None,
        );
        assert_eq!(outcome.changed.len(), 4);
        assert_eq!(outcome.unrecorded, [0, 1, 2, 3]);
        let states: Vec<EntryState> = outcome
            .entries
            .iter()
            .map(|entry| entry.row.state())
            .collect();
        assert_eq!(
            states,
            vec![
                state(Side::Both, true),
                state(Side::Both, false),
                state(Side::Client, true),
                state(Side::Client, false),
            ]
        );
    }

    #[test]
    fn an_unchanged_file_changes_nothing() {
        let row = stored("mods/a.jar");
        let remote = manifest(vec![flagged("mods/a.jar", Side::Both, true)]);
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![row.clone()],
            Some(&remote),
        );
        assert!(outcome.changed.is_empty());
        assert!(outcome.removed.is_empty());
        assert!(outcome.unrecorded.is_empty());
        assert_eq!(outcome.entries[0].row.sha1, row.sha1);
    }

    #[test]
    fn a_changed_file_forgets_its_contents_but_keeps_its_flags() {
        let remote = manifest(vec![flagged("mods/a.jar", Side::Server, true)]);
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 11, 100)],
            vec![stored("mods/a.jar")],
            Some(&remote),
        );
        let merged = &outcome.entries[0].row;
        assert!(merged.sha1.is_none());
        assert!(merged.project_id.is_none());
        assert_eq!(merged.size, 11);
        assert_eq!(merged.side, Side::Server);
        assert!(merged.side_locked);
        assert_eq!(outcome.changed.len(), 1);
    }

    #[test]
    fn the_file_name_overrides_the_flags_of_the_manifest() {
        let remote = manifest(vec![flagged("mods/a.jar", Side::Client, true)]);
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![stored("mods/a.jar")],
            Some(&remote),
        );
        assert_eq!(outcome.entries[0].row.state(), state(Side::Both, true));
        assert!(outcome.changed.is_empty());
    }

    #[test]
    fn a_renamed_file_keeps_the_flags_of_its_old_name() {
        let remote =
            manifest(vec![flagged("mods/old.jar", Side::Client, true)]);
        let outcome = merge_scan(
            vec![file("mods/new.jar", true, 10, 100)],
            vec![stored("mods/old.jar")],
            Some(&remote),
        );
        let merged = &outcome.entries[0].row;
        assert_eq!(merged.path, "mods/new.jar");
        assert_eq!(merged.state(), state(Side::Client, true));
        assert!(merged.side_locked);
        assert!(merged.sha1.is_some());
        assert_eq!(outcome.changed.len(), 1);
        assert_eq!(outcome.changed[0].path, "mods/new.jar");
        assert_eq!(outcome.removed, vec!["mods/old.jar".to_owned()]);
        assert!(outcome.unrecorded.is_empty());
    }

    #[test]
    fn only_a_one_to_one_match_of_size_and_time_is_a_rename() {
        let remote = manifest(vec![
            flagged("mods/a.jar", Side::Server, true),
            flagged("mods/b.jar", Side::Client, true),
            flagged("mods/kept.jar", Side::Client, true),
        ]);
        let outcome = merge_scan(
            vec![
                file("mods/x.jar", false, 10, 100),
                file("mods/y.jar", false, 10, 100),
                file("mods/changed.jar", false, 11, 100),
                file("mods/touched.jar", false, 10, 101),
                file("mods/kept.jar", false, 10, 100),
            ],
            vec![
                stored("mods/a.jar"),
                stored("mods/b.jar"),
                stored("mods/old.jar"),
            ],
            Some(&remote),
        );
        for entry in &outcome.entries[..4] {
            assert_eq!(entry.row.side, Side::Both);
            assert!(entry.row.sha1.is_none());
        }
        assert_eq!(outcome.entries[4].row.side, Side::Both);
        assert_eq!(outcome.removed.len(), 3);
    }

    #[test]
    fn rows_of_deleted_files_are_removed() {
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![stored("mods/a.jar"), stored("mods/gone.jar")],
            None,
        );
        assert_eq!(outcome.removed, vec!["mods/gone.jar".to_owned()]);
    }

    #[test]
    fn the_manifest_sets_the_flags_and_the_file_stays_authoritative() {
        let mut modpack_entry = flagged("mods/a.jar", Side::Server, true);
        modpack_entry.from_modpack = true;
        let remote = manifest(vec![
            modpack_entry,
            flagged("mods/b.jar", Side::Both, true),
            flagged("mods/other.jar", Side::Client, true),
        ]);

        let outcome = merge_scan(
            vec![
                file("mods/a.jar", false, 10, 100),
                file("mods/b.jar", true, 10, 100),
                file("mods/c.jar", false, 10, 100),
            ],
            Vec::new(),
            Some(&remote),
        );

        let entries = &outcome.entries;
        let a = &entries[0].row;
        assert_eq!(a.side, Side::Server);
        assert!(a.side_locked && a.from_modpack);
        let b = &entries[1].row;
        assert!(!b.state().server_enabled());
        assert!(b.state().player_enabled());
        assert_eq!(b.side, Side::Client);
        let c = &entries[2].row;
        assert_eq!(c.side, Side::Both);
        assert!(!c.side_locked && !c.from_modpack);
        assert_eq!(outcome.unrecorded, [2]);
    }

    #[test]
    fn resource_packs_and_shaders_stay_for_players_and_follow_their_file() {
        let remote = manifest(vec![
            ManifestEntry {
                kind: ContentKind::ResourcePack,
                ..flagged("resourcepacks/a.zip", Side::Both, true)
            },
            ManifestEntry {
                kind: ContentKind::Shader,
                ..flagged("shaderpacks/b.zip", Side::Both, true)
            },
        ]);

        let entries = merge_scan(
            vec![
                file_of(
                    ContentKind::ResourcePack,
                    "resourcepacks/a.zip",
                    false,
                ),
                file_of(ContentKind::Shader, "shaderpacks/b.zip", true),
            ],
            Vec::new(),
            Some(&remote),
        )
        .entries;

        assert_eq!(
            state_of(&entries, "resourcepacks/a.zip"),
            state(Side::Client, true)
        );
        assert_eq!(
            state_of(&entries, "shaderpacks/b.zip"),
            state(Side::Client, false),
            "the name of the file says it is switched off"
        );
    }

    #[test]
    fn the_file_name_wins_a_conflict_without_losing_player_content() {
        let resolved = |side, enabled, disabled| {
            let remote = manifest(vec![flagged("mods/a.jar", side, enabled)]);
            merge_scan(
                vec![file("mods/a.jar", disabled, 10, 100)],
                Vec::new(),
                Some(&remote),
            )
            .entries[0]
                .row
                .state()
        };
        assert_eq!(
            resolved(Side::Client, true, true),
            state(Side::Client, true)
        );
        assert_eq!(
            resolved(Side::Client, false, true),
            state(Side::Client, false)
        );
        assert_eq!(
            resolved(Side::Client, true, false),
            state(Side::Both, true)
        );
        assert_eq!(resolved(Side::Both, true, true), state(Side::Client, true));
        assert_eq!(
            resolved(Side::Server, true, true),
            state(Side::Server, false)
        );
    }

    fn server() -> ManifestServer<'static> {
        ManifestServer {
            loader: Some("fabric"),
            loader_version: Some("0.16.0"),
            game_version: Some("1.21.1"),
            modpack: None,
        }
    }

    fn written_from(rows: &[ContentRow]) -> Manifest {
        let entries: Vec<Entry> = rows
            .iter()
            .map(|row| Entry {
                file: file(&row.path, false, 10, 100),
                row: row.clone(),
            })
            .collect();
        updated_manifest(
            None,
            server(),
            &entries,
            &[],
            DateTime::from_timestamp(5, 0).unwrap(),
        )
        .unwrap()
    }

    fn recorded(path: &str) -> ContentRow {
        let mut row = stored(path);
        row.requires = Some(vec!["libraryid".to_owned()]);
        row.dependency_of = vec!["parentid".to_owned()];
        row
    }

    fn hashed_entries(paths: &[&str]) -> Vec<Entry> {
        let hashed = |path: &&str| {
            let mut row = new_row(&file(path, false, 10, 100));
            row.sha1 = Some("a".repeat(40));
            row.sha512 = Some("b".repeat(128));
            row
        };
        merge_scan(
            paths
                .iter()
                .map(|path| file(path, false, 10, 100))
                .collect(),
            paths.iter().map(hashed).collect(),
            None,
        )
        .entries
    }

    #[test]
    fn the_richer_manifest_restores_a_fresh_database() {
        let mut rows = [recorded("mods/a.jar"), recorded("mods/b.jar")];
        rows[1].source = SOURCE_CURSEFORGE.to_owned();
        rows[1].project_id = Some("cf:5".to_owned());
        rows[1].version_id = Some("cf:6".to_owned());
        let written = written_from(&rows);
        let bytes = serde_json::to_vec(&written).unwrap();
        let RemoteManifest::Present(remote) = parse(&bytes) else {
            panic!("expected a manifest");
        };
        assert_eq!(remote, written);
        assert_eq!(remote.revision, 1);
        assert_eq!(remote.format, MANIFEST_FORMAT);

        let mut entries = hashed_entries(&["mods/a.jar", "mods/b.jar"]);
        assert_eq!(inherit_from_manifest(&mut entries, &remote), [0, 1]);

        let a = &entries[0].row;
        assert_eq!(a.project_id.as_deref(), Some("project"));
        assert_eq!(a.version_id.as_deref(), Some("version"));
        assert_eq!(a.source, SOURCE_MODRINTH);
        assert_eq!(a.requires, Some(vec!["libraryid".to_owned()]));
        assert_eq!(a.dependency_of, vec!["parentid".to_owned()]);
        let b = &entries[1].row;
        assert_eq!(b.source, SOURCE_CURSEFORGE);
        assert_eq!(b.project_id.as_deref(), Some("cf:5"));
        assert_eq!(b.version_id.as_deref(), Some("cf:6"));
    }

    #[test]
    fn what_the_database_has_is_never_overwritten() {
        let remote = written_from(&[recorded("mods/a.jar")]);
        let mut entries = hashed_entries(&["mods/a.jar"]);
        let row = &mut entries[0].row;
        row.project_id = Some("localproject".to_owned());
        row.version_id = Some("localversion".to_owned());
        row.requires = Some(Vec::new());
        row.dependency_of = vec!["mine".to_owned()];
        let before = row.clone();

        let changed = inherit_from_manifest(&mut entries, &remote);

        assert!(changed.is_empty());
        assert_eq!(entries[0].row, before);
    }

    #[test]
    fn missing_pieces_are_filled_one_by_one() {
        let remote = written_from(&[recorded("mods/a.jar")]);
        let mut entries = hashed_entries(&["mods/a.jar"]);
        let row = &mut entries[0].row;
        row.project_id = Some("project".to_owned());
        row.version_id = Some("version".to_owned());
        row.requires = None;
        row.dependency_of = Vec::new();

        let changed = inherit_from_manifest(&mut entries, &remote);

        assert_eq!(changed, vec![0]);
        let row = &entries[0].row;
        assert_eq!(row.requires, Some(vec!["libraryid".to_owned()]));
        assert_eq!(row.dependency_of, vec!["parentid".to_owned()]);
    }

    #[test]
    fn nothing_is_inherited_unless_the_hashes_are_the_recorded_ones() {
        let remote = written_from(&[recorded("mods/a.jar")]);

        let mut other_hashes = hashed_entries(&["mods/a.jar"]);
        other_hashes[0].row.sha1 = Some("c".repeat(40));
        assert!(inherit_from_manifest(&mut other_hashes, &remote).is_empty());
        assert!(other_hashes[0].row.project_id.is_none());
        assert!(other_hashes[0].row.requires.is_none());

        let mut not_hashed = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            Vec::new(),
            None,
        )
        .entries;
        assert!(inherit_from_manifest(&mut not_hashed, &remote).is_empty());
        assert!(not_hashed[0].row.project_id.is_none());

        let mut unrecorded = remote;
        unrecorded.entries[0].sha1 = None;
        unrecorded.entries[0].sha512 = None;
        let mut hashed = hashed_entries(&["mods/a.jar"]);
        assert!(inherit_from_manifest(&mut hashed, &unrecorded).is_empty());
    }

    #[test]
    fn an_old_manifest_without_the_new_fields_still_gives_its_flags() {
        let bytes = br#"{"format":1,"revision":2,"updated_at":"2026-11-07T12:00:00Z","entries":[{"path":"mods/a.jar","kind":"mod","side":"server","locked":true,"project_id":"project","version_id":"version","sha1":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#;
        let RemoteManifest::Present(remote) = parse(bytes) else {
            panic!("expected a manifest");
        };
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            Vec::new(),
            Some(&remote),
        );
        let row = &outcome.entries[0].row;
        assert_eq!(row.side, Side::Server);
        assert!(row.side_locked);
        assert!(row.requires.is_none());
        assert!(row.dependency_of.is_empty());
    }

    const SIDES: [Side; 3] = [Side::Server, Side::Client, Side::Both];

    #[test]
    fn every_state_survives_writing_the_manifest_and_a_fresh_database() {
        let mut rows = Vec::new();
        let mut files = Vec::new();
        for side in SIDES {
            for enabled in [true, false] {
                let path = format!("mods/{}-{enabled}.jar", side.as_str());
                let mut row = stored(&path);
                row.set_state(state(side, enabled));
                row.side_locked = true;
                files.push(file(
                    &path,
                    !row.state().file_active(ContentKind::Mod),
                    10,
                    100,
                ));
                rows.push(row);
            }
        }
        let written = written_from(&rows);
        let bytes = serde_json::to_vec(&written).unwrap();
        let RemoteManifest::Present(remote) = parse(&bytes) else {
            panic!("expected a manifest");
        };
        assert_eq!(remote, written);

        let restored = merge_scan(files, Vec::new(), Some(&remote));

        assert!(restored.unrecorded.is_empty());
        for row in &rows {
            assert_eq!(
                state_of(&restored.entries, &row.path),
                row.state(),
                "{}",
                row.path
            );
        }
        assert!(restored.entries.iter().all(|entry| entry.row.side_locked));
    }
}
