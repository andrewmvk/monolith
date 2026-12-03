//! Brings the remembered rows in line with the files on the server and with
//! the manifest. These are pure functions: the caller reads and writes.
use super::manifest::{
    MANIFEST_FORMAT, Manifest, ManifestEntry, ManifestModpack, ManifestSource,
    RemoteManifest,
};
use super::model::{EntryState, SOURCE_MODRINTH, derive_side};
use super::scan::ScannedFile;
use super::sync::{LocalRevisions, SyncAction, plan_sync};
use crate::state::ssh_content::ContentRow;
use crate::state::ssh_servers::SshServerModpack;
use chrono::{DateTime, Utc};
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
    /// Rows that are new or differ from what was stored.
    pub changed: Vec<ContentRow>,
    /// Paths of stored rows whose files are gone.
    pub removed: Vec<String>,
    /// Paths of the rows made for files nothing was stored for. A file that
    /// was renamed keeps the row of its old name and is not listed.
    pub created: HashSet<String>,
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
        sha1: None,
        sha512: None,
        project_id: None,
        version_id: None,
        source: SOURCE_MODRINTH.to_owned(),
        side: state.side,
        enabled: state.enabled,
        side_locked: false,
        embedded_name: None,
        embedded_version: None,
        embedded_icon: None,
        update_version_id: None,
        curseforge_fingerprint: None,
        mod_id: None,
        requires: None,
        dependency_of: Vec::new(),
    }
}

/// Finds the files that are the stored rows under a new name: a file that
/// is new and a row whose file is gone, of the same kind, size and
/// modification time, which a rename keeps. Only one-to-one matches count,
/// so that two identical files never swap their flags. Returns the stored
/// rows by the path they now have.
fn find_renames(
    files: &[ScannedFile],
    stored: &HashMap<String, ContentRow>,
) -> HashMap<String, ContentRow> {
    let present: HashSet<&str> =
        files.iter().map(|file| file.path.as_str()).collect();
    let orphans: Vec<&ContentRow> = stored
        .values()
        .filter(|row| !present.contains(row.path.as_str()))
        .collect();
    let new_files: Vec<&ScannedFile> = files
        .iter()
        .filter(|file| !stored.contains_key(&file.path) && file.size > 0)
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

/// Matches the stored rows with the files found. A file whose size or
/// modification time changed is a different file, so what was learned from
/// its bytes is dropped, but the flags the user set are kept. The file name
/// decides whether the server uses the content. A file that was renamed
/// keeps the row of its old name, so renaming in the files tab does not
/// lose the side it was given.
pub fn merge_scan(
    files: Vec<ScannedFile>,
    rows: Vec<ContentRow>,
) -> MergeOutcome {
    let mut stored: HashMap<String, ContentRow> = rows
        .into_iter()
        .map(|row| (row.path.clone(), row))
        .collect();
    let mut renamed = find_renames(&files, &stored);
    let mut outcome = MergeOutcome::default();
    let mut gone: HashSet<String> = HashSet::new();

    for file in files {
        let moved = renamed.remove(&file.path).map(|mut row| {
            row.path = file.path.clone();
            row
        });
        let was_moved = moved.is_some();
        let before = stored.remove(&file.path).or(moved);
        if before.is_none() {
            outcome.created.insert(file.path.clone());
        }
        let mut row = before.clone().unwrap_or_else(|| new_row(&file));
        if before.is_some()
            && (row.size != file.size || row.modified != file.modified)
        {
            row.forget_contents();
        }
        row.kind = file.kind;
        row.size = file.size;
        row.modified = file.modified;
        row.set_state(row.state().with_file_of(file.kind, !file.disabled));
        if was_moved || before.as_ref() != Some(&row) {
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

/// Takes the flags of `remote` for one file. The file name still decides
/// whether the server uses the content, but it never turns content that is
/// only for players into content that is switched off: a stopped file whose
/// entry says `client` and `enabled` is exactly what such content looks like.
/// What the manifest knows about the file, such as the project it is, only
/// fills what the row lacks and only when the hashes match. Returns whether
/// the row changed.
fn adopt_entry(entry: &mut Entry, remote: &ManifestEntry) -> bool {
    let state = EntryState {
        side: remote.side,
        enabled: remote.enabled,
    }
    .with_file_of(entry.file.kind, !entry.file.disabled);
    let flags_changed =
        entry.row.state() != state || entry.row.side_locked != remote.locked;
    if flags_changed {
        entry.row.set_state(state);
        entry.row.side_locked = remote.locked;
    }
    let filled = fill_from_manifest(&mut entry.row, &entry.file, remote);
    flags_changed || filled
}

/// Takes the manifest's entry for each file that `include` accepts. Returns
/// the rows that changed.
fn adopt_where(
    entries: &mut [Entry],
    manifest: &Manifest,
    include: impl Fn(&str) -> bool,
) -> Vec<ContentRow> {
    let by_path: HashMap<&str, &ManifestEntry> = manifest
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let mut changed = Vec::new();
    for entry in entries {
        if !include(&entry.file.path) {
            continue;
        }
        let Some(remote) = by_path.get(entry.file.path.as_str()) else {
            continue;
        };
        if adopt_entry(entry, remote) {
            changed.push(entry.row.clone());
        }
    }
    changed
}

/// Takes the manifest's entry for every file it knows. Returns the rows
/// that changed.
fn adopt_manifest(
    entries: &mut [Entry],
    manifest: &Manifest,
) -> Vec<ContentRow> {
    adopt_where(entries, manifest, |_| true)
}

/// Fills what the rows lack from the manifest, for the files that were
/// hashed since it was adopted. Returns the indexes of the entries that
/// changed.
pub fn inherit_from_manifest(
    entries: &mut [Entry],
    manifest: &Manifest,
) -> Vec<usize> {
    let by_path: HashMap<&str, &ManifestEntry> = manifest
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let mut changed = Vec::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        if let Some(remote) = by_path.get(entry.file.path.as_str())
            && fill_from_manifest(&mut entry.row, &entry.file, remote)
        {
            changed.push(index);
        }
    }
    changed
}

/// The paths of the files that came with the linked modpack, according to
/// the manifest, for the files that are the ones it recorded.
pub fn modpack_paths_from_manifest(
    entries: &[Entry],
    manifest: &Manifest,
) -> Vec<String> {
    let by_path: HashMap<&str, &ManifestEntry> = manifest
        .entries
        .iter()
        .filter(|entry| entry.from_modpack)
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    entries
        .iter()
        .filter(|entry| {
            by_path.get(entry.file.path.as_str()).is_some_and(|remote| {
                is_recorded_file(&entry.row, &entry.file, remote)
            })
        })
        .map(|entry| entry.file.path.clone())
        .collect()
}

/// What reading the manifest of the server did to the rows.
#[derive(Debug)]
pub struct SyncOutcome {
    /// Rows that differ from what was stored, including those from the scan.
    pub changed: Vec<ContentRow>,
    /// The revisions after the manifest was adopted, if it was.
    pub revisions: LocalRevisions,
    /// The revision to write the manifest with, when it has to be rewritten
    /// even if nothing changes.
    pub rewrite: Option<u64>,
    pub action: SyncAction,
}

/// Decides what the manifest of the server means for the rows: adopted when
/// another computer changed it, replaced from the database in every other
/// case. A manifest that is older than what this computer last synced, such
/// as one that a restored backup brought back, never changes the rows.
///
/// A row the scan just made (`created`) holds nothing but what its file name
/// says, which is less than the manifest knows. When the manifest is not
/// adopted as a whole, its flags still fill those rows. Without that, a first
/// connection with a change pending (the loader and versions that were read
/// from this very manifest) would replace the manifest with rows in which
/// every stopped file is switched off, including the content that is only
/// for players.
pub fn sync_with_remote(
    entries: &mut [Entry],
    mut changed: Vec<ContentRow>,
    mut revisions: LocalRevisions,
    remote: &RemoteManifest,
    created: &HashSet<String>,
) -> SyncOutcome {
    let action = plan_sync(revisions, remote, !entries.is_empty());
    let mut rewrite = None;
    match action {
        SyncAction::Adopt => {
            if let RemoteManifest::Present(remote) = remote {
                changed.extend(adopt_manifest(entries, remote));
                revisions = LocalRevisions {
                    revision: remote.revision,
                    synced: remote.revision,
                };
            }
        }
        SyncAction::Rewrite { revision } => rewrite = Some(revision),
        SyncAction::Restart => rewrite = Some(1),
        SyncAction::Nothing => {}
    }
    if action != SyncAction::Adopt
        && let RemoteManifest::Present(remote) = remote
    {
        changed.extend(adopt_where(entries, remote, |path| {
            created.contains(path)
        }));
    }
    SyncOutcome {
        changed,
        revisions,
        rewrite,
        action,
    }
}

/// What the manifest says about the server itself.
#[derive(Debug, Clone, Copy)]
pub struct ManifestServer<'a> {
    pub loader: Option<&'a str>,
    pub loader_version: Option<&'a str>,
    pub game_version: Option<&'a str>,
    pub modpack: Option<&'a SshServerModpack>,
    /// The paths of the content that came with the modpack.
    pub modpack_paths: &'a HashSet<String>,
}

/// The manifest that records `rows`.
pub fn build_manifest<'a>(
    rows: impl IntoIterator<Item = &'a ContentRow>,
    revision: u64,
    server: ManifestServer<'_>,
    updated_at: DateTime<Utc>,
) -> Manifest {
    let mut entries: Vec<ManifestEntry> = rows
        .into_iter()
        .map(|row| ManifestEntry {
            path: row.path.clone(),
            kind: row.kind,
            sha1: row.sha1.clone(),
            sha512: row.sha512.clone(),
            project_id: row.project_id.clone(),
            version_id: row.version_id.clone(),
            source: ManifestSource::from_db(&row.source),
            requires: row.requires.clone(),
            dependency_of: row.dependency_of.clone(),
            from_modpack: server.modpack_paths.contains(&row.path),
            side: row.side,
            enabled: row.enabled,
            locked: row.side_locked,
        })
        .collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Manifest {
        format: MANIFEST_FORMAT,
        revision,
        generation: None,
        updated_at,
        loader: server.loader.map(str::to_owned),
        loader_version: server.loader_version.map(str::to_owned),
        game_version: server.game_version.map(str::to_owned),
        modpack: server.modpack.map(ManifestModpack::from),
        entries,
    }
}

#[cfg(test)]
mod tests {
    use super::super::manifest::parse;
    use super::super::model::{ContentKind, SOURCE_CURSEFORGE, Side};
    use super::*;

    fn file(
        path: &str,
        disabled: bool,
        size: u64,
        modified: u64,
    ) -> ScannedFile {
        ScannedFile {
            kind: ContentKind::Mod,
            path: path.to_owned(),
            disabled,
            size,
            modified,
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
        Manifest {
            format: MANIFEST_FORMAT,
            revision: 9,
            generation: None,
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            loader: None,
            loader_version: None,
            game_version: None,
            modpack: None,
            entries,
        }
    }

    fn manifest_entry(path: &str, side: Side, enabled: bool) -> ManifestEntry {
        ManifestEntry {
            path: path.to_owned(),
            kind: ContentKind::Mod,
            sha1: None,
            sha512: None,
            project_id: None,
            version_id: None,
            source: ManifestSource::Modrinth,
            requires: None,
            dependency_of: Vec::new(),
            from_modpack: false,
            side,
            enabled,
            locked: true,
        }
    }

    #[test]
    fn new_files_get_a_row_that_follows_their_name() {
        let outcome = merge_scan(
            vec![
                file("mods/a.jar", false, 1, 1),
                file("mods/b.jar", true, 1, 1),
            ],
            Vec::new(),
        );
        assert_eq!(outcome.changed.len(), 2);
        let a = &outcome.entries[0].row;
        assert!(a.enabled && a.side == Side::Both);
        let b = &outcome.entries[1].row;
        assert!(!b.enabled);
        assert!(!b.state().server_enabled());
    }

    #[test]
    fn an_unchanged_file_changes_nothing() {
        let row = stored("mods/a.jar");
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![row.clone()],
        );
        assert!(outcome.changed.is_empty());
        assert!(outcome.removed.is_empty());
        assert_eq!(outcome.entries[0].row, row);
    }

    #[test]
    fn a_changed_file_forgets_its_contents_but_keeps_its_flags() {
        let mut row = stored("mods/a.jar");
        row.side = Side::Server;
        row.side_locked = true;
        let outcome =
            merge_scan(vec![file("mods/a.jar", false, 11, 100)], vec![row]);
        let merged = &outcome.entries[0].row;
        assert!(merged.sha1.is_none());
        assert!(merged.project_id.is_none());
        assert_eq!(merged.size, 11);
        assert_eq!(merged.side, Side::Server);
        assert!(merged.side_locked);
        assert_eq!(outcome.changed.len(), 1);
    }

    #[test]
    fn a_file_renamed_by_hand_overrides_the_stored_flags() {
        let mut row = stored("mods/a.jar");
        row.side = Side::Client;
        let outcome =
            merge_scan(vec![file("mods/a.jar", false, 10, 100)], vec![row]);
        let merged = &outcome.entries[0].row;
        assert_eq!(merged.side, Side::Both);
        assert!(merged.enabled);
        assert_eq!(outcome.changed.len(), 1);
    }

    #[test]
    fn a_renamed_file_keeps_the_flags_of_its_old_name() {
        let mut row = stored("mods/old.jar");
        row.side = Side::Client;
        row.side_locked = true;
        let outcome =
            merge_scan(vec![file("mods/new.jar", true, 10, 100)], vec![row]);
        let merged = &outcome.entries[0].row;
        assert_eq!(merged.path, "mods/new.jar");
        assert_eq!(merged.side, Side::Client);
        assert!(merged.side_locked);
        assert!(merged.sha1.is_some());
        assert_eq!(outcome.changed.len(), 1);
        assert_eq!(outcome.changed[0].path, "mods/new.jar");
        assert_eq!(outcome.removed, vec!["mods/old.jar".to_owned()]);
    }

    #[test]
    fn identical_files_never_swap_flags_on_a_rename() {
        let mut first = stored("mods/a.jar");
        first.side = Side::Server;
        let mut second = stored("mods/b.jar");
        second.side = Side::Client;
        let outcome = merge_scan(
            vec![
                file("mods/x.jar", false, 10, 100),
                file("mods/y.jar", false, 10, 100),
            ],
            vec![first, second],
        );
        for entry in &outcome.entries {
            assert_eq!(entry.row.side, Side::Both);
            assert!(entry.row.sha1.is_none());
        }
        assert_eq!(outcome.removed.len(), 2);
    }

    #[test]
    fn a_file_with_another_size_or_time_is_not_a_rename() {
        let outcome = merge_scan(
            vec![
                file("mods/changed.jar", false, 11, 100),
                file("mods/touched.jar", false, 10, 101),
            ],
            vec![stored("mods/old.jar")],
        );
        assert!(outcome.entries.iter().all(|entry| entry.row.sha1.is_none()));
    }

    #[test]
    fn rows_of_deleted_files_are_removed() {
        let outcome = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![stored("mods/a.jar"), stored("mods/gone.jar")],
        );
        assert_eq!(outcome.removed, vec!["mods/gone.jar".to_owned()]);
    }

    #[test]
    fn adopting_the_manifest_sets_sides_and_keeps_the_file_authoritative() {
        let mut entries = merge_scan(
            vec![
                file("mods/a.jar", false, 10, 100),
                file("mods/b.jar", true, 10, 100),
                file("mods/c.jar", false, 10, 100),
            ],
            vec![stored("mods/a.jar"), stored("mods/b.jar")],
        )
        .entries;
        let remote = manifest(vec![
            manifest_entry("mods/a.jar", Side::Server, true),
            manifest_entry("mods/b.jar", Side::Both, true),
            manifest_entry("mods/other.jar", Side::Client, true),
        ]);

        let changed = adopt_manifest(&mut entries, &remote);

        let a = &entries[0].row;
        assert_eq!(a.side, Side::Server);
        assert!(a.side_locked);
        let b = &entries[1].row;
        assert!(!b.state().server_enabled());
        assert!(b.state().player_enabled());
        assert_eq!(b.side, Side::Client);
        let c = &entries[2].row;
        assert_eq!(c.side, Side::Both);
        assert!(!c.side_locked);
        assert_eq!(changed.len(), 2);
    }

    fn flagged(path: &str, side: Side) -> ContentRow {
        let mut row = stored(path);
        row.side = side;
        row.side_locked = true;
        row
    }

    fn entries_with(side: Side) -> Vec<Entry> {
        merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![flagged("mods/a.jar", side)],
        )
        .entries
    }

    fn at_revision(manifest: Manifest, revision: u64) -> RemoteManifest {
        RemoteManifest::Present(Manifest {
            revision,
            ..manifest
        })
    }

    #[test]
    fn a_restored_older_manifest_never_overwrites_newer_local_flags() {
        let mut entries = entries_with(Side::Server);
        let restored = at_revision(
            manifest(vec![manifest_entry("mods/a.jar", Side::Client, true)]),
            5,
        );
        let outcome = sync_with_remote(
            &mut entries,
            Vec::new(),
            LocalRevisions {
                revision: 8,
                synced: 8,
            },
            &restored,
            &HashSet::new(),
        );

        assert_eq!(outcome.action, SyncAction::Rewrite { revision: 9 });
        assert_eq!(outcome.rewrite, Some(9));
        assert!(outcome.changed.is_empty());
        assert_eq!(entries[0].row.side, Side::Server);
    }

    #[test]
    fn a_restored_manifest_does_not_win_over_changes_not_yet_written() {
        let mut entries = entries_with(Side::Server);
        let restored = at_revision(
            manifest(vec![manifest_entry("mods/a.jar", Side::Client, true)]),
            12,
        );
        let outcome = sync_with_remote(
            &mut entries,
            Vec::new(),
            LocalRevisions {
                revision: 9,
                synced: 8,
            },
            &restored,
            &HashSet::new(),
        );

        assert_eq!(outcome.action, SyncAction::Rewrite { revision: 13 });
        assert_eq!(entries[0].row.side, Side::Server);
    }

    #[test]
    fn a_newer_manifest_from_another_computer_is_adopted() {
        let mut entries = merge_scan(
            vec![file("mods/a.jar", true, 10, 100)],
            vec![flagged("mods/a.jar", Side::Server)],
        )
        .entries;
        let remote = at_revision(
            manifest(vec![manifest_entry("mods/a.jar", Side::Client, true)]),
            12,
        );
        let outcome = sync_with_remote(
            &mut entries,
            Vec::new(),
            LocalRevisions {
                revision: 8,
                synced: 8,
            },
            &remote,
            &HashSet::new(),
        );

        assert_eq!(outcome.action, SyncAction::Adopt);
        assert_eq!(outcome.rewrite, None);
        assert_eq!(outcome.revisions.synced, 12);
        assert_eq!(outcome.changed.len(), 1);
        assert_eq!(entries[0].row.side, Side::Client);
    }

    #[test]
    fn resource_packs_and_shaders_stay_for_players_and_follow_their_file() {
        let pack = |path: &str, kind, disabled| ScannedFile {
            kind,
            path: path.to_owned(),
            disabled,
            size: 5,
            modified: 7,
        };
        let outcome = merge_scan(
            vec![
                pack("resourcepacks/a.zip", ContentKind::ResourcePack, false),
                pack("shaderpacks/b.zip", ContentKind::Shader, true),
            ],
            Vec::new(),
        );
        let a = &outcome.entries[0].row;
        assert_eq!(a.side, Side::Client);
        assert!(a.enabled);
        assert!(!a.state().server_enabled());
        assert!(a.state().player_enabled());
        let b = &outcome.entries[1].row;
        assert_eq!(b.side, Side::Client);
        assert!(!b.enabled);

        let mut entries = outcome.entries;
        let remote = manifest(vec![
            ManifestEntry {
                kind: ContentKind::ResourcePack,
                ..manifest_entry("resourcepacks/a.zip", Side::Both, true)
            },
            ManifestEntry {
                kind: ContentKind::Shader,
                ..manifest_entry("shaderpacks/b.zip", Side::Both, true)
            },
        ]);
        adopt_manifest(&mut entries, &remote);
        for entry in &entries {
            assert_eq!(entry.row.side, Side::Client);
            assert!(!entry.row.state().server_enabled());
        }
        assert!(entries[0].row.enabled);
        assert!(
            !entries[1].row.enabled,
            "the name of the file says it is switched off"
        );
    }

    #[test]
    fn adopting_what_is_already_known_changes_nothing() {
        let mut entries = merge_scan(
            vec![file("mods/a.jar", false, 10, 100)],
            vec![stored("mods/a.jar")],
        )
        .entries;
        let mut remote_entry = manifest_entry("mods/a.jar", Side::Both, true);
        remote_entry.locked = false;
        let changed =
            adopt_manifest(&mut entries, &manifest(vec![remote_entry]));
        assert!(changed.is_empty());
    }

    fn subject(paths: &HashSet<String>) -> ManifestServer<'_> {
        ManifestServer {
            loader: Some("fabric"),
            loader_version: Some("0.16.0"),
            game_version: Some("1.21.1"),
            modpack: None,
            modpack_paths: paths,
        }
    }

    #[test]
    fn the_manifest_records_every_row_in_path_order() {
        let rows = [stored("mods/b.jar"), stored("mods/a.jar")];
        let paths = HashSet::new();
        let built = build_manifest(
            rows.iter(),
            4,
            subject(&paths),
            DateTime::from_timestamp(5, 0).unwrap(),
        );
        assert_eq!(built.revision, 4);
        assert_eq!(built.format, MANIFEST_FORMAT);
        assert_eq!(built.loader.as_deref(), Some("fabric"));
        assert_eq!(built.loader_version.as_deref(), Some("0.16.0"));
        assert_eq!(built.game_version.as_deref(), Some("1.21.1"));
        assert_eq!(built.entries[0].path, "mods/a.jar");
        assert_eq!(built.entries[0].project_id.as_deref(), Some("project"));
        assert_eq!(built.entries[1].path, "mods/b.jar");
    }

    fn recorded(path: &str) -> ContentRow {
        let mut row = stored(path);
        row.requires = Some(vec!["libraryid".to_owned()]);
        row.dependency_of = vec!["parentid".to_owned()];
        row
    }

    fn hashed_entries(paths: &[&str]) -> Vec<Entry> {
        merge_scan(
            paths
                .iter()
                .map(|path| file(path, false, 10, 100))
                .collect(),
            paths
                .iter()
                .map(|path| {
                    let mut row = new_row(&file(path, false, 10, 100));
                    row.sha1 = Some("a".repeat(40));
                    row.sha512 = Some("b".repeat(128));
                    row
                })
                .collect(),
        )
        .entries
    }

    fn built_from(rows: &[ContentRow], modpack: &[&str]) -> Manifest {
        let paths: HashSet<String> =
            modpack.iter().map(|path| (*path).to_owned()).collect();
        build_manifest(
            rows.iter(),
            9,
            subject(&paths),
            DateTime::from_timestamp(5, 0).unwrap(),
        )
    }

    #[test]
    fn the_richer_manifest_restores_a_fresh_database() {
        let mut rows = [recorded("mods/a.jar"), recorded("mods/b.jar")];
        rows[1].source = SOURCE_CURSEFORGE.to_owned();
        rows[1].project_id = Some("cf:5".to_owned());
        rows[1].version_id = Some("cf:6".to_owned());
        let written = built_from(&rows, &["mods/b.jar"]);
        let bytes = serde_json::to_vec(&written).unwrap();
        let RemoteManifest::Present(remote) = parse(&bytes) else {
            panic!("expected a manifest");
        };
        assert_eq!(remote, written);

        let mut entries = hashed_entries(&["mods/a.jar", "mods/b.jar"]);
        let changed = adopt_manifest(&mut entries, &remote);
        assert_eq!(changed.len(), 2);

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

        assert_eq!(
            modpack_paths_from_manifest(&entries, &remote),
            vec!["mods/b.jar".to_owned()]
        );
    }

    #[test]
    fn what_the_database_has_is_never_overwritten() {
        let remote = built_from(&[recorded("mods/a.jar")], &[]);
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
        let remote = built_from(&[recorded("mods/a.jar")], &[]);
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
    fn a_file_with_other_hashes_does_not_inherit_the_ids() {
        let remote = built_from(&[recorded("mods/a.jar")], &["mods/a.jar"]);
        let mut entries = hashed_entries(&["mods/a.jar"]);
        entries[0].row.sha1 = Some("c".repeat(40));

        assert!(inherit_from_manifest(&mut entries, &remote).is_empty());
        assert!(adopt_manifest(&mut entries, &remote).is_empty());
        assert!(entries[0].row.project_id.is_none());
        assert!(entries[0].row.requires.is_none());
        assert!(modpack_paths_from_manifest(&entries, &remote).is_empty());
    }

    #[test]
    fn a_file_that_was_not_hashed_yet_inherits_nothing() {
        let remote = built_from(&[recorded("mods/a.jar")], &[]);
        let mut entries =
            merge_scan(vec![file("mods/a.jar", false, 10, 100)], Vec::new())
                .entries;

        assert!(inherit_from_manifest(&mut entries, &remote).is_empty());
        assert!(entries[0].row.project_id.is_none());
    }

    #[test]
    fn an_entry_without_recorded_hashes_cannot_be_checked() {
        let mut remote = built_from(&[recorded("mods/a.jar")], &[]);
        remote.entries[0].sha1 = None;
        remote.entries[0].sha512 = None;
        let mut entries = hashed_entries(&["mods/a.jar"]);

        assert!(inherit_from_manifest(&mut entries, &remote).is_empty());
    }

    #[test]
    fn an_old_manifest_without_the_new_fields_adopts_the_flags_as_before() {
        let bytes = br#"{"format":1,"revision":2,"updated_at":"2026-11-07T12:00:00Z","entries":[{"path":"mods/a.jar","kind":"mod","side":"server","locked":true,"project_id":"project","version_id":"version","sha1":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#;
        let RemoteManifest::Present(remote) = parse(bytes) else {
            panic!("expected a manifest");
        };
        let mut entries = hashed_entries(&["mods/a.jar"]);
        let changed = adopt_manifest(&mut entries, &remote);
        assert_eq!(changed.len(), 1);
        let row = &entries[0].row;
        assert_eq!(row.side, Side::Server);
        assert!(row.side_locked);
        assert!(row.requires.is_none());
        assert!(row.dependency_of.is_empty());
    }

    const SIDES: [Side; 3] = [Side::Server, Side::Client, Side::Both];

    fn state_of(entries: &[Entry], path: &str) -> EntryState {
        entries
            .iter()
            .find(|entry| entry.file.path == path)
            .unwrap()
            .row
            .state()
    }

    fn path_of(side: Side, enabled: bool) -> String {
        format!("mods/{}-{}.jar", side.as_str(), enabled)
    }

    /// The files such rows have on the server: the server only uses the ones
    /// whose state says so, the others carry the `.disabled` name.
    fn files_of_every_state() -> Vec<ScannedFile> {
        let mut files = Vec::new();
        for side in SIDES {
            for enabled in [true, false] {
                let state = EntryState { side, enabled };
                files.push(file(
                    &path_of(side, enabled),
                    !state.file_active(ContentKind::Mod),
                    10,
                    100,
                ));
            }
        }
        files
    }

    fn rows_of_every_state() -> Vec<ContentRow> {
        let mut rows = Vec::new();
        for side in SIDES {
            for enabled in [true, false] {
                let mut row = stored(&path_of(side, enabled));
                row.set_state(EntryState { side, enabled });
                row.side_locked = true;
                rows.push(row);
            }
        }
        rows
    }

    fn assert_every_state_was_restored(
        restored: &[Entry],
        action: SyncAction,
        outcome: &SyncOutcome,
    ) {
        assert_eq!(outcome.action, action);
        for side in SIDES {
            for enabled in [true, false] {
                let path = path_of(side, enabled);
                assert_eq!(
                    state_of(restored, &path),
                    EntryState { side, enabled },
                    "{path}"
                );
            }
        }
        assert!(restored.iter().all(|entry| entry.row.side_locked));
    }

    #[test]
    fn every_state_survives_writing_the_manifest_and_a_fresh_database() {
        let written = built_from(&rows_of_every_state(), &[]);
        let bytes = serde_json::to_vec(&written).unwrap();
        let RemoteManifest::Present(remote) = parse(&bytes) else {
            panic!("expected a manifest");
        };
        assert_eq!(remote, written);

        let pristine = LocalRevisions {
            revision: 0,
            synced: 0,
        };
        let outcome_for = |revisions| {
            let mut merged = merge_scan(files_of_every_state(), Vec::new());
            let outcome = sync_with_remote(
                &mut merged.entries,
                Vec::new(),
                revisions,
                &RemoteManifest::Present(remote.clone()),
                &merged.created,
            );
            (merged.entries, outcome)
        };

        let (entries, outcome) = outcome_for(pristine);
        assert_every_state_was_restored(&entries, SyncAction::Adopt, &outcome);

        let pending = LocalRevisions {
            revision: 1,
            synced: 0,
        };
        let (entries, outcome) = outcome_for(pending);
        assert_every_state_was_restored(
            &entries,
            SyncAction::Rewrite { revision: 10 },
            &outcome,
        );

        let rebuilt = built_from(
            &entries
                .iter()
                .map(|entry| entry.row.clone())
                .collect::<Vec<_>>(),
            &[],
        );
        let flags = |manifest: &Manifest| -> Vec<(String, Side, bool, bool)> {
            manifest
                .entries
                .iter()
                .map(|entry| {
                    (
                        entry.path.clone(),
                        entry.side,
                        entry.enabled,
                        entry.locked,
                    )
                })
                .collect()
        };
        assert_eq!(flags(&rebuilt), flags(&written));
    }

    #[test]
    fn a_first_connection_with_a_pending_change_does_not_switch_player_content_off()
     {
        let remote = RemoteManifest::Present(manifest(vec![
            manifest_entry("mods/player.jar", Side::Client, true),
            manifest_entry("mods/off.jar", Side::Client, false),
        ]));
        let mut merged = merge_scan(
            vec![
                file("mods/player.jar", true, 10, 100),
                file("mods/off.jar", true, 10, 100),
                file("mods/bare.jar", true, 10, 100),
            ],
            Vec::new(),
        );
        assert!(
            !state_of(&merged.entries, "mods/player.jar").enabled,
            "the scan alone cannot tell them apart"
        );

        let outcome = sync_with_remote(
            &mut merged.entries,
            merged.changed.clone(),
            LocalRevisions {
                revision: 1,
                synced: 0,
            },
            &remote,
            &merged.created,
        );

        assert_eq!(outcome.action, SyncAction::Rewrite { revision: 10 });
        assert_eq!(
            state_of(&merged.entries, "mods/player.jar"),
            EntryState {
                side: Side::Client,
                enabled: true
            }
        );
        assert!(!state_of(&merged.entries, "mods/off.jar").enabled);
        assert!(
            !state_of(&merged.entries, "mods/bare.jar").enabled,
            "a file the manifest does not know is taken as switched off"
        );
        let stored_rows: HashMap<&str, &ContentRow> = outcome
            .changed
            .iter()
            .map(|row| (row.path.as_str(), row))
            .collect();
        assert!(stored_rows["mods/player.jar"].enabled);
        assert_eq!(stored_rows["mods/player.jar"].side, Side::Client);
    }

    #[test]
    fn the_manifest_only_fills_rows_the_database_does_not_know() {
        let remote = RemoteManifest::Present(manifest(vec![
            manifest_entry("mods/known.jar", Side::Client, true),
            manifest_entry("mods/new.jar", Side::Client, true),
        ]));
        let mut known = stored("mods/known.jar");
        known.side = Side::Server;
        known.side_locked = true;
        let mut merged = merge_scan(
            vec![
                file("mods/known.jar", false, 10, 100),
                file("mods/new.jar", true, 10, 100),
            ],
            vec![known],
        );
        let outcome = sync_with_remote(
            &mut merged.entries,
            merged.changed.clone(),
            LocalRevisions {
                revision: 3,
                synced: 2,
            },
            &remote,
            &merged.created,
        );

        assert_eq!(outcome.action, SyncAction::Rewrite { revision: 10 });
        assert_eq!(
            state_of(&merged.entries, "mods/known.jar"),
            EntryState {
                side: Side::Server,
                enabled: true
            }
        );
        assert_eq!(
            state_of(&merged.entries, "mods/new.jar"),
            EntryState {
                side: Side::Client,
                enabled: true
            }
        );
    }

    #[test]
    fn a_bare_stopped_file_is_switched_off_and_keeps_its_side() {
        let merged = merge_scan(
            vec![
                file("mods/a.jar", true, 10, 100),
                file("mods/b.jar", false, 10, 100),
            ],
            Vec::new(),
        );
        assert_eq!(
            state_of(&merged.entries, "mods/a.jar"),
            EntryState {
                side: Side::Both,
                enabled: false
            }
        );
        assert_eq!(
            state_of(&merged.entries, "mods/b.jar"),
            EntryState {
                side: Side::Both,
                enabled: true
            }
        );
    }

    #[test]
    fn the_file_name_wins_a_conflict_without_losing_player_content() {
        let state = |side, enabled, disabled| {
            let mut entries = merge_scan(
                vec![file("mods/a.jar", disabled, 10, 100)],
                Vec::new(),
            )
            .entries;
            adopt_manifest(
                &mut entries,
                &manifest(vec![manifest_entry("mods/a.jar", side, enabled)]),
            );
            entries[0].row.state()
        };
        let on = |side| EntryState {
            side,
            enabled: true,
        };
        assert_eq!(state(Side::Client, true, true), on(Side::Client));
        assert_eq!(
            state(Side::Client, false, true),
            EntryState {
                side: Side::Client,
                enabled: false
            }
        );
        assert_eq!(state(Side::Client, true, false), on(Side::Both));
        assert_eq!(state(Side::Both, true, true), on(Side::Client));
        assert_eq!(
            state(Side::Server, true, true),
            EntryState {
                side: Side::Server,
                enabled: false
            }
        );
    }
}
