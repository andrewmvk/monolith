//! What an update changes in the instance of a player: the installed pack
//! against the new one.
use super::read::{InstalledPack, InviteFile};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Added,
    Removed,
    Updated,
    ConfigFilesUpdated,
    GameVersionUpdated,
    LoaderUpdated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InviteDiff {
    pub kind: DiffKind,
    pub file_name: Option<String>,
    pub current_version_name: Option<String>,
    pub new_version_name: Option<String>,
    pub file_count: Option<usize>,
    pub file_names: Option<Vec<String>>,
    /// The file comes with the invite and is not published on a site that
    /// reviews it.
    pub external: bool,
    /// The file is added because another file needs it: the owner put it on
    /// the server as a dependency, or another file of the same change says
    /// it needs it. Only set when the update says so.
    pub dependency: bool,
}

impl InviteDiff {
    fn file(kind: DiffKind, file: &InviteFile) -> Self {
        Self {
            kind,
            file_name: Some(file.file_name.clone()),
            current_version_name: None,
            new_version_name: None,
            file_count: None,
            file_names: None,
            external: kind == DiffKind::Added && file.embedded,
            dependency: false,
        }
    }

    fn version(kind: DiffKind, current: String, new: String) -> Self {
        Self {
            kind,
            file_name: None,
            current_version_name: Some(current),
            new_version_name: Some(new),
            file_count: None,
            file_names: None,
            external: false,
            dependency: false,
        }
    }
}

fn is_changed(
    before: &BTreeMap<&str, &InviteFile>,
    key: &str,
    file: &InviteFile,
) -> bool {
    before.get(key).is_none_or(|current| {
        current.sha512 != file.sha512 || current.path != file.path
    })
}

/// The projects that the files added or updated by the change need.
fn required_projects<'a>(
    before: &BTreeMap<&str, &InviteFile>,
    after: &'a BTreeMap<&str, &InviteFile>,
) -> BTreeSet<(&'a str, &'a str)> {
    after
        .iter()
        .filter(|(key, file)| is_changed(before, key, file))
        .flat_map(|(key, file)| {
            file.requires
                .iter()
                .map(move |project| (*key, project.as_str()))
        })
        .collect()
}

fn loader_label(pack: &InstalledPack) -> Option<String> {
    let loader = pack.loader.as_deref()?;
    Some(match pack.loader_version.as_deref() {
        Some(version) => format!("{loader} {version}"),
        None => loader.to_owned(),
    })
}

fn by_key(files: &[InviteFile], content: bool) -> BTreeMap<&str, &InviteFile> {
    files
        .iter()
        .filter(|file| file.kind.is_some() == content)
        .map(|file| (file.key.as_str(), file))
        .collect()
}

pub fn diff_packs(old: &InstalledPack, new: &InstalledPack) -> Vec<InviteDiff> {
    let mut diffs = Vec::new();
    if let (Some(current), Some(next)) = (&old.game_version, &new.game_version)
        && current != next
    {
        diffs.push(InviteDiff::version(
            DiffKind::GameVersionUpdated,
            current.clone(),
            next.clone(),
        ));
    }
    if loader_label(old) != loader_label(new) {
        diffs.push(InviteDiff::version(
            DiffKind::LoaderUpdated,
            loader_label(old).unwrap_or_default(),
            loader_label(new).unwrap_or_default(),
        ));
    }

    let (before, after) = (by_key(&old.files, true), by_key(&new.files, true));
    let required = required_projects(&before, &after);
    for (key, file) in &after {
        match before.get(key) {
            None => {
                let mut diff = InviteDiff::file(DiffKind::Added, file);
                diff.dependency = file.dependency
                    || file.project_id.as_deref().is_some_and(|project| {
                        required.iter().any(|(requirer, needed)| {
                            requirer != key && *needed == project
                        })
                    });
                diffs.push(diff);
            }
            Some(current)
                if current.sha512 != file.sha512
                    || current.path != file.path =>
            {
                let mut diff = InviteDiff::file(DiffKind::Updated, file);
                diff.current_version_name = Some(current.file_name.clone());
                diff.new_version_name = Some(file.file_name.clone());
                diffs.push(diff);
            }
            Some(_) => {}
        }
    }
    for (key, file) in &before {
        if !after.contains_key(key) {
            diffs.push(InviteDiff::file(DiffKind::Removed, file));
        }
    }

    let (before, after) =
        (by_key(&old.files, false), by_key(&new.files, false));
    let mut changed: Vec<String> = after
        .iter()
        .filter(|(key, file)| {
            before
                .get(*key)
                .is_none_or(|current| current.sha512 != file.sha512)
        })
        .map(|(_, file)| file.path.clone())
        .collect();
    if !changed.is_empty() {
        changed.sort();
        diffs.push(InviteDiff {
            kind: DiffKind::ConfigFilesUpdated,
            file_name: None,
            current_version_name: None,
            new_version_name: None,
            file_count: Some(changed.len()),
            file_names: Some(changed),
            external: false,
            dependency: false,
        });
    }
    diffs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, sha: &str, embedded: bool) -> InviteFile {
        let content = path.starts_with("mods/");
        InviteFile {
            path: path.to_owned(),
            file_name: path.rsplit('/').next().unwrap().to_owned(),
            kind: content.then(|| "mod".to_owned()),
            size: 1,
            sha512: sha.to_owned(),
            host: None,
            embedded,
            key: path.to_owned(),
            project_id: None,
            requires: Vec::new(),
            dependency: false,
            server_side: false,
        }
    }

    fn linked(path: &str, project: &str, requires: &[&str]) -> InviteFile {
        InviteFile {
            project_id: Some(project.to_owned()),
            requires: requires.iter().map(|id| (*id).to_owned()).collect(),
            ..file(path, project, false)
        }
    }

    fn pack(files: Vec<InviteFile>) -> InstalledPack {
        InstalledPack {
            game_version: Some("1.21.1".to_owned()),
            loader: Some("fabric".to_owned()),
            loader_version: Some("0.16.0".to_owned()),
            files,
        }
    }

    #[test]
    fn an_identical_pack_changes_nothing() {
        let installed = pack(vec![file("mods/a.jar", "1", false)]);
        assert!(diff_packs(&installed, &installed.clone()).is_empty());
    }

    #[test]
    fn mods_are_added_removed_and_updated() {
        let old = pack(vec![
            file("mods/a.jar", "1", false),
            file("mods/b.jar", "2", false),
        ]);
        let mut renamed = file("mods/a-2.jar", "3", false);
        renamed.key = "mods/a.jar".to_owned();
        let new = pack(vec![renamed, file("mods/c.jar", "4", true)]);

        let diffs = diff_packs(&old, &new);

        let summary: Vec<(DiffKind, Option<&str>, bool)> = diffs
            .iter()
            .map(|diff| (diff.kind, diff.file_name.as_deref(), diff.external))
            .collect();
        assert_eq!(
            summary,
            vec![
                (DiffKind::Updated, Some("a-2.jar"), false),
                (DiffKind::Added, Some("c.jar"), true),
                (DiffKind::Removed, Some("b.jar"), false),
            ]
        );
        assert_eq!(diffs[0].current_version_name.as_deref(), Some("a.jar"));
    }

    fn dependencies(
        old: &InstalledPack,
        new: &InstalledPack,
    ) -> Vec<(String, bool)> {
        diff_packs(old, new)
            .into_iter()
            .filter(|diff| diff.kind == DiffKind::Added)
            .map(|diff| (diff.file_name.unwrap(), diff.dependency))
            .collect()
    }

    #[test]
    fn only_what_another_added_file_needs_is_a_dependency() {
        let old = pack(Vec::new());
        let new = pack(vec![
            linked("mods/lib.jar", "lib", &[]),
            linked("mods/main.jar", "main", &["lib"]),
        ]);

        assert_eq!(
            dependencies(&old, &new),
            vec![("lib.jar".to_owned(), true), ("main.jar".to_owned(), false)]
        );
    }

    #[test]
    fn a_file_needed_by_an_unchanged_file_is_not_a_dependency() {
        let main = linked("mods/main.jar", "main", &["lib"]);
        let old = pack(vec![main.clone()]);
        let new = pack(vec![main, linked("mods/lib.jar", "lib", &[])]);

        assert_eq!(
            dependencies(&old, &new),
            vec![("lib.jar".to_owned(), false)]
        );
    }

    #[test]
    fn a_file_needed_by_an_updated_file_is_a_dependency() {
        let old = pack(vec![linked("mods/main.jar", "main", &[])]);
        let mut updated = linked("mods/main.jar", "main", &["lib"]);
        updated.sha512 = "2".to_owned();
        let new = pack(vec![updated, linked("mods/lib.jar", "lib", &[])]);

        assert_eq!(
            dependencies(&old, &new),
            vec![("lib.jar".to_owned(), true)]
        );
    }

    #[test]
    fn a_file_the_owner_installed_as_a_dependency_is_labelled_alone() {
        let old = pack(Vec::new());
        let mut malilib = linked("mods/malilib.jar", "malilib", &[]);
        malilib.dependency = true;
        let new = pack(vec![
            malilib,
            linked("mods/litematica.jar", "litematica", &["malilib"]),
        ]);

        assert_eq!(
            dependencies(&old, &new),
            vec![
                ("litematica.jar".to_owned(), false),
                ("malilib.jar".to_owned(), true)
            ]
        );
    }

    #[test]
    fn nothing_is_a_dependency_when_the_update_does_not_say() {
        let old = pack(Vec::new());
        let new = pack(vec![
            file("mods/lib.jar", "1", false),
            file("mods/main.jar", "2", false),
        ]);

        assert_eq!(
            dependencies(&old, &new),
            vec![
                ("lib.jar".to_owned(), false),
                ("main.jar".to_owned(), false)
            ]
        );
    }

    #[test]
    fn changed_configuration_is_one_item() {
        let old = pack(vec![
            file("config/a.toml", "1", true),
            file("config/b.toml", "2", true),
        ]);
        let new = pack(vec![
            file("config/a.toml", "1", true),
            file("config/b.toml", "9", true),
            file("config/c.toml", "3", true),
        ]);

        let diffs = diff_packs(&old, &new);

        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].kind, DiffKind::ConfigFilesUpdated);
        assert_eq!(
            diffs[0].file_names.as_deref(),
            Some(&["config/b.toml".to_owned(), "config/c.toml".to_owned()][..])
        );
    }

    #[test]
    fn a_new_game_version_or_loader_is_reported() {
        let old = pack(Vec::new());
        let mut new = pack(Vec::new());
        new.game_version = Some("1.21.4".to_owned());
        new.loader_version = Some("0.16.9".to_owned());

        let kinds: Vec<DiffKind> = diff_packs(&old, &new)
            .iter()
            .map(|diff| diff.kind)
            .collect();

        assert_eq!(
            kinds,
            vec![DiffKind::GameVersionUpdated, DiffKind::LoaderUpdated]
        );
    }
}
