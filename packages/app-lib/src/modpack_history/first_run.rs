use super::model::{FileItem, FileOrigin, Mine, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSnapshot {
    #[serde(default)]
    pub hashes: BTreeMap<String, String>,
    #[serde(default)]
    pub written: BTreeSet<String>,
}

fn clean_path(path: &str) -> String {
    let trimmed = path.trim_start_matches("./").trim_start_matches('/');
    trimmed.to_owned()
}

impl LaunchSnapshot {
    pub fn of(mine: &Mine) -> Self {
        Self {
            hashes: mine
                .files
                .iter()
                .map(|(path, file)| (path.clone(), file.sha512.clone()))
                .collect(),
            written: BTreeSet::new(),
        }
    }

    pub fn note_written<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a str>,
    ) {
        for path in paths {
            let path = clean_path(path);
            if !path.is_empty() {
                self.written.insert(path);
            }
        }
    }

    pub fn was_written(&self, path: &str) -> bool {
        self.written.iter().any(|written| {
            written == path
                || (written.ends_with('/') && path.starts_with(written))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstRun {
    Pending,
    Running(LaunchSnapshot),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settle {
    Nothing,
    Absorb(LaunchSnapshot),
}

impl FirstRun {
    pub fn launched(
        state: Option<Self>,
        snapshot: LaunchSnapshot,
    ) -> Option<Self> {
        match state {
            Some(Self::Pending) => Some(Self::Running(snapshot)),
            other => other,
        }
    }

    pub fn exited(state: Option<Self>) -> (Option<Self>, Settle) {
        match state {
            Some(Self::Running(snapshot)) => (None, Settle::Absorb(snapshot)),
            other => (other, Settle::Nothing),
        }
    }

    pub fn written<'a>(
        state: Option<Self>,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Option<Self> {
        match state {
            Some(Self::Running(mut snapshot)) => {
                snapshot.note_written(paths);
                Some(Self::Running(snapshot))
            }
            other => other,
        }
    }
}

pub fn generated_files(
    baseline: &Snapshot,
    launch: &LaunchSnapshot,
    after: &Mine,
) -> BTreeMap<String, FileItem> {
    let mut generated = BTreeMap::new();
    for (path, item) in &after.files {
        if launch.was_written(path) {
            continue;
        }
        let at_launch = launch.hashes.get(path);
        let qualifies = match baseline.files.get(path) {
            None => at_launch.is_none(),
            Some(base) => {
                at_launch == Some(&base.sha512) && item.sha512 != base.sha512
            }
        };
        if qualifies {
            generated.insert(
                path.clone(),
                FileItem {
                    origin: FileOrigin::Generated,
                    ..item.clone()
                },
            );
        }
    }
    generated
}

impl Snapshot {
    pub fn with_files(&self, files: BTreeMap<String, FileItem>) -> Self {
        let mut snapshot = self.clone();
        snapshot.files.extend(files);
        snapshot
    }

    pub fn carrying_generated_of(&self, previous: &Self) -> Self {
        let carried = previous
            .files
            .iter()
            .filter(|(path, file)| {
                file.origin == FileOrigin::Generated
                    && !self.files.contains_key(*path)
            })
            .map(|(path, file)| (path.clone(), file.clone()))
            .collect();
        self.with_files(carried)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::merge::plan_merge;
    use crate::modpack_history::model::PackVersionInfo;
    use crate::modpack_history::plan::FileResolution;

    fn baseline() -> Snapshot {
        let mut snapshot = Snapshot::new(PackVersionInfo::new("v1"));
        snapshot
            .insert_file("config/pack.toml", FileItem::from_text("a = 1\n"));
        snapshot.insert_file("config/other.toml", FileItem::from_text("o\n"));
        snapshot
    }

    fn mine(files: &[(&str, &str)]) -> Mine {
        let mut mine = Mine::default();
        for (path, text) in files {
            mine.insert_file(*path, FileItem::from_text(text));
        }
        mine
    }

    fn launch_of(files: &[(&str, &str)]) -> LaunchSnapshot {
        LaunchSnapshot::of(&mine(files))
    }

    #[test]
    fn a_file_that_appears_during_the_run_is_generated() {
        let launch = launch_of(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
        ]);
        let after = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
            ("config/mod.toml", "m = 1\n"),
        ]);
        let found = generated_files(&baseline(), &launch, &after);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["config/mod.toml"]);
        assert_eq!(found["config/mod.toml"].origin, FileOrigin::Generated);
        assert_eq!(found["config/mod.toml"].text.as_deref(), Some("m = 1\n"));
    }

    #[test]
    fn a_pack_file_that_a_mod_rewrites_is_generated() {
        let launch = launch_of(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
        ]);
        let after = mine(&[
            ("config/pack.toml", "a = 1\nextra = 2\n"),
            ("config/other.toml", "o\n"),
        ]);
        let found = generated_files(&baseline(), &launch, &after);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["config/pack.toml"]);
        assert_eq!(
            found["config/pack.toml"].text.as_deref(),
            Some("a = 1\nextra = 2\n")
        );
    }

    #[test]
    fn what_the_user_changed_before_the_launch_stays_an_edit() {
        let launch = launch_of(&[
            ("config/pack.toml", "a = 5\n"),
            ("config/other.toml", "o\n"),
            ("config/mine.toml", "u = 1\n"),
        ]);
        let after = mine(&[
            ("config/pack.toml", "a = 5\nextra = 2\n"),
            ("config/other.toml", "o\n"),
            ("config/mine.toml", "u = 1\n"),
        ]);
        assert!(generated_files(&baseline(), &launch, &after).is_empty());
    }

    #[test]
    fn what_the_user_changes_after_the_exit_is_not_in_the_snapshot() {
        let launch = launch_of(&[("config/pack.toml", "a = 1\n")]);
        let after = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/mod.toml", "m = 1\n"),
        ]);
        let found = generated_files(&baseline(), &launch, &after);
        let settled = baseline().with_files(found);
        let later = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/mod.toml", "m = 2\n"),
            ("config/new.toml", "n\n"),
        ]);
        assert_eq!(
            settled.files["config/mod.toml"].text.as_deref(),
            Some("m = 1\n")
        );
        assert_ne!(
            later.files["config/mod.toml"].sha512,
            settled.files["config/mod.toml"].sha512
        );
        assert!(!settled.files.contains_key("config/new.toml"));
    }

    #[test]
    fn a_path_the_app_wrote_during_the_run_stays_an_edit() {
        let mut launch = launch_of(&[("config/pack.toml", "a = 1\n")]);
        launch.note_written(["config/edited.toml", "/config/dir/", "./x.toml"]);
        let after = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/edited.toml", "e = 1\n"),
            ("config/dir/new.toml", "n = 1\n"),
            ("x.toml", "x\n"),
            ("config/gen.toml", "g = 1\n"),
        ]);
        let found = generated_files(&baseline(), &launch, &after);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["config/gen.toml"]);
        assert!(launch.was_written("config/dir/deeper/a.toml"));
        assert!(!launch.was_written("config/directory.toml"));
    }

    #[test]
    fn a_file_that_the_run_left_alone_is_not_absorbed() {
        let launch = launch_of(&[("config/pack.toml", "a = 1\n")]);
        let after = mine(&[("config/pack.toml", "a = 1\n")]);
        assert!(generated_files(&baseline(), &launch, &after).is_empty());
    }

    #[test]
    fn the_state_moves_from_pending_to_running_to_settled() {
        let snapshot = launch_of(&[("config/a.toml", "a\n")]);
        assert_eq!(FirstRun::launched(None, snapshot.clone()), None);
        assert_eq!(
            FirstRun::launched(Some(FirstRun::Pending), snapshot.clone()),
            Some(FirstRun::Running(snapshot.clone()))
        );
        let other = launch_of(&[("config/b.toml", "b\n")]);
        assert_eq!(
            FirstRun::launched(
                Some(FirstRun::Running(snapshot.clone())),
                other
            ),
            Some(FirstRun::Running(snapshot.clone()))
        );
        assert_eq!(
            FirstRun::exited(Some(FirstRun::Pending)),
            (Some(FirstRun::Pending), Settle::Nothing)
        );
        assert_eq!(FirstRun::exited(None), (None, Settle::Nothing));
        assert_eq!(
            FirstRun::exited(Some(FirstRun::Running(snapshot.clone()))),
            (None, Settle::Absorb(snapshot))
        );
    }

    #[test]
    fn writes_are_noted_only_while_the_run_is_going() {
        let snapshot = launch_of(&[]);
        assert_eq!(FirstRun::written(None, ["a"]), None);
        assert_eq!(
            FirstRun::written(Some(FirstRun::Pending), ["a"]),
            Some(FirstRun::Pending)
        );
        let Some(FirstRun::Running(noted)) =
            FirstRun::written(Some(FirstRun::Running(snapshot)), ["a", "b/"])
        else {
            panic!("the run should still be going");
        };
        assert!(noted.was_written("a"));
        assert!(noted.was_written("b/c"));
    }

    #[test]
    fn a_missed_exit_settles_with_the_same_rules() {
        let launch = launch_of(&[("config/pack.toml", "a = 1\n")]);
        let (state, settle) = FirstRun::exited(Some(FirstRun::Running(launch)));
        assert_eq!(state, None);
        let Settle::Absorb(snapshot) = settle else {
            panic!("a run that was going settles");
        };
        let after = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/mod.toml", "m\n"),
        ]);
        assert_eq!(generated_files(&baseline(), &snapshot, &after).len(), 1);
    }

    #[test]
    fn generated_files_carry_over_to_a_new_pack_version() {
        let mut generated = FileItem::from_text("m = 1\n");
        generated.origin = FileOrigin::Generated;
        let mut old = baseline();
        old.insert_file("config/mod.toml", generated.clone());
        old.insert_file("config/gone.toml", FileItem::from_text("g\n"));

        let mut new = Snapshot::new(PackVersionInfo::new("v2"));
        new.insert_file("config/pack.toml", FileItem::from_text("a = 2\n"));
        let carried = new.carrying_generated_of(&old);

        assert_eq!(carried.files["config/mod.toml"], generated);
        assert!(!carried.files.contains_key("config/gone.toml"));
        assert_eq!(carried.version.version_key, "v2");

        let mut supplied = new.clone();
        supplied.insert_file("config/mod.toml", FileItem::from_text("p\n"));
        let carried = supplied.carrying_generated_of(&old);
        assert_eq!(carried.files["config/mod.toml"].origin, FileOrigin::Pack);
        assert_eq!(
            carried.files["config/mod.toml"].text.as_deref(),
            Some("p\n")
        );
    }

    #[test]
    fn a_pack_update_does_not_remove_a_generated_file() {
        let mut generated = FileItem::from_text("m = 1\n");
        generated.origin = FileOrigin::Generated;
        let mut base = baseline();
        base.insert_file("config/mod.toml", generated);

        let mut theirs = Snapshot::new(PackVersionInfo::new("v2"));
        theirs.insert_file("config/pack.toml", FileItem::from_text("a = 1\n"));
        theirs.insert_file("config/other.toml", FileItem::from_text("o\n"));

        let live = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
            ("config/mod.toml", "m = 1\n"),
        ]);
        let plan = plan_merge(&base, &theirs, &live, &BTreeMap::new());
        assert!(!plan.files.contains_key("config/mod.toml"));
        assert!(!plan.touched_paths.contains("config/mod.toml"));

        let edited = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
            ("config/mod.toml", "m = 9\n"),
        ]);
        let plan = plan_merge(&base, &theirs, &edited, &BTreeMap::new());
        assert_eq!(plan.files["config/mod.toml"], FileResolution::Keep);
    }

    #[test]
    fn the_generated_hash_is_the_base_when_a_new_pack_supplies_the_file() {
        let mut generated = FileItem::from_text("m = 1\n");
        generated.origin = FileOrigin::Generated;
        let mut base = baseline();
        base.insert_file("config/mod.toml", generated);

        let mut theirs = Snapshot::new(PackVersionInfo::new("v2"));
        theirs.insert_file("config/pack.toml", FileItem::from_text("a = 1\n"));
        theirs.insert_file("config/other.toml", FileItem::from_text("o\n"));
        theirs.insert_file("config/mod.toml", FileItem::from_text("m = 2\n"));

        let untouched = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
            ("config/mod.toml", "m = 1\n"),
        ]);
        let plan = plan_merge(&base, &theirs, &untouched, &BTreeMap::new());
        assert_eq!(plan.files["config/mod.toml"], FileResolution::Pack);

        let edited = mine(&[
            ("config/pack.toml", "a = 1\n"),
            ("config/other.toml", "o\n"),
            ("config/mod.toml", "m = 1\nuser = 1\n"),
        ]);
        let plan = plan_merge(&base, &theirs, &edited, &BTreeMap::new());
        assert!(matches!(
            plan.files["config/mod.toml"],
            FileResolution::Write { .. } | FileResolution::Keep
        ));
    }

    #[test]
    fn rows_stored_before_the_origin_existed_are_pack_files() {
        let stored = r#"{"side":"both","sha512":"h","size":1,"text":null,"modified":null}"#;
        let file: FileItem = serde_json::from_str(stored).unwrap();
        assert_eq!(file.origin, FileOrigin::Pack);
        let json = serde_json::to_string(&file).unwrap();
        assert!(!json.contains("origin"));
        let mut generated = file;
        generated.origin = FileOrigin::Generated;
        let json = serde_json::to_string(&generated).unwrap();
        assert!(json.contains("\"origin\":\"generated\""));
        let back: FileItem = serde_json::from_str(&json).unwrap();
        assert_eq!(back.origin, FileOrigin::Generated);
    }
}
