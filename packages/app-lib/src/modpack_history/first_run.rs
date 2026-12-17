use super::model::{FileItem, FileOrigin, Mine, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A first run that is going: when the game or server started, and the
/// paths the app itself wrote since.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub at: i64,
    #[serde(default)]
    pub written: BTreeSet<String>,
}

fn clean_path(path: &str) -> String {
    let trimmed = path.trim_start_matches("./").trim_start_matches('/');
    trimmed.to_owned()
}

impl Launch {
    pub fn at(at: i64) -> Self {
        Self {
            at,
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
    Running(Launch),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settle {
    Nothing,
    Absorb(Launch),
}

impl FirstRun {
    pub fn launched(state: Option<Self>, at: i64) -> Option<Self> {
        match state {
            Some(Self::Pending) => Some(Self::Running(Launch::at(at))),
            other => other,
        }
    }

    pub fn exited(state: Option<Self>) -> (Option<Self>, Settle) {
        match state {
            Some(Self::Running(launch)) => (None, Settle::Absorb(launch)),
            other => (other, Settle::Nothing),
        }
    }

    pub fn written<'a>(
        state: Option<Self>,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Option<Self> {
        match state {
            Some(Self::Running(mut launch)) => {
                launch.note_written(paths);
                Some(Self::Running(launch))
            }
            other => other,
        }
    }
}

/// The files that first appeared while the first run was going and that the
/// app did not write itself. A file that was already there before the launch
/// is never one of them, so the user's own files stay the user's.
pub fn generated_files(
    baseline: &Snapshot,
    launch: &Launch,
    after: &Mine,
) -> BTreeMap<String, FileItem> {
    after
        .files
        .iter()
        .filter(|(path, item)| {
            !baseline.files.contains_key(*path)
                && !launch.was_written(path)
                && item.modified.is_some_and(|modified| modified >= launch.at)
        })
        .map(|(path, item)| {
            (
                path.clone(),
                FileItem {
                    origin: FileOrigin::Generated,
                    ..item.clone()
                },
            )
        })
        .collect()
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

    const LAUNCH: i64 = 10;
    const BEFORE: i64 = 5;
    const DURING: i64 = 12;

    fn mine(files: &[(&str, &str, i64)]) -> Mine {
        let mut mine = Mine::default();
        for (path, text, modified) in files {
            let mut item = FileItem::from_text(text);
            item.modified = Some(*modified);
            mine.insert_file(*path, item);
        }
        mine
    }

    #[test]
    fn a_file_that_appears_during_the_run_is_generated() {
        let after = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/other.toml", "o\n", BEFORE),
            ("config/mod.toml", "m = 1\n", DURING),
        ]);
        let found = generated_files(&baseline(), &Launch::at(LAUNCH), &after);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["config/mod.toml"]);
        assert_eq!(found["config/mod.toml"].origin, FileOrigin::Generated);
        assert_eq!(found["config/mod.toml"].text.as_deref(), Some("m = 1\n"));
    }

    #[test]
    fn a_pack_file_that_a_mod_rewrites_stays_an_edit() {
        let after = mine(&[
            ("config/pack.toml", "a = 1\nextra = 2\n", DURING),
            ("config/other.toml", "o\n", BEFORE),
        ]);
        let found = generated_files(&baseline(), &Launch::at(LAUNCH), &after);
        assert!(found.is_empty());
    }

    #[test]
    fn a_file_the_user_added_before_the_launch_stays_an_edit() {
        let after = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/mine.toml", "u = 1\n", BEFORE),
            ("config/unknown.toml", "t\n", DURING),
        ]);
        let mut missing_time = after.clone();
        missing_time
            .files
            .get_mut("config/unknown.toml")
            .unwrap()
            .modified = None;
        let launch = Launch::at(LAUNCH);
        assert_eq!(
            generated_files(&baseline(), &launch, &after)
                .keys()
                .collect::<Vec<_>>(),
            ["config/unknown.toml"]
        );
        assert!(
            generated_files(&baseline(), &launch, &missing_time).is_empty()
        );
    }

    #[test]
    fn what_the_user_changes_after_the_exit_is_not_in_the_snapshot() {
        let after = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/mod.toml", "m = 1\n", DURING),
        ]);
        let found = generated_files(&baseline(), &Launch::at(LAUNCH), &after);
        let settled = baseline().with_files(found);
        let later = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/mod.toml", "m = 2\n", 20),
            ("config/new.toml", "n\n", 20),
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
        let mut launch = Launch::at(LAUNCH);
        launch.note_written(["config/edited.toml", "/config/dir/", "./x.toml"]);
        let after = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/edited.toml", "e = 1\n", DURING),
            ("config/dir/new.toml", "n = 1\n", DURING),
            ("x.toml", "x\n", DURING),
            ("config/gen.toml", "g = 1\n", DURING),
        ]);
        let found = generated_files(&baseline(), &launch, &after);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["config/gen.toml"]);
        assert!(launch.was_written("config/dir/deeper/a.toml"));
        assert!(!launch.was_written("config/directory.toml"));
    }

    #[test]
    fn a_run_that_left_the_files_alone_absorbs_nothing() {
        let after = mine(&[("config/pack.toml", "a = 1\n", BEFORE)]);
        assert!(
            generated_files(&baseline(), &Launch::at(LAUNCH), &after)
                .is_empty()
        );
    }

    #[test]
    fn the_state_moves_from_pending_to_running_to_settled() {
        let launch = Launch::at(LAUNCH);
        assert_eq!(FirstRun::launched(None, LAUNCH), None);
        assert_eq!(
            FirstRun::launched(Some(FirstRun::Pending), LAUNCH),
            Some(FirstRun::Running(launch.clone()))
        );
        assert_eq!(
            FirstRun::launched(Some(FirstRun::Running(launch.clone())), 99),
            Some(FirstRun::Running(launch.clone()))
        );
        assert_eq!(
            FirstRun::exited(Some(FirstRun::Pending)),
            (Some(FirstRun::Pending), Settle::Nothing)
        );
        assert_eq!(FirstRun::exited(None), (None, Settle::Nothing));
        assert_eq!(
            FirstRun::exited(Some(FirstRun::Running(launch.clone()))),
            (None, Settle::Absorb(launch))
        );
    }

    #[test]
    fn writes_are_noted_only_while_the_run_is_going() {
        assert_eq!(FirstRun::written(None, ["a"]), None);
        assert_eq!(
            FirstRun::written(Some(FirstRun::Pending), ["a"]),
            Some(FirstRun::Pending)
        );
        let Some(FirstRun::Running(noted)) = FirstRun::written(
            Some(FirstRun::Running(Launch::at(LAUNCH))),
            ["a", "b/"],
        ) else {
            panic!("the run should still be going");
        };
        assert!(noted.was_written("a"));
        assert!(noted.was_written("b/c"));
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
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/other.toml", "o\n", BEFORE),
            ("config/mod.toml", "m = 1\n", BEFORE),
        ]);
        let plan = plan_merge(&base, &theirs, &live, &BTreeMap::new());
        assert!(!plan.files.contains_key("config/mod.toml"));

        let edited = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/other.toml", "o\n", BEFORE),
            ("config/mod.toml", "m = 9\n", BEFORE),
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
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/other.toml", "o\n", BEFORE),
            ("config/mod.toml", "m = 1\n", BEFORE),
        ]);
        let plan = plan_merge(&base, &theirs, &untouched, &BTreeMap::new());
        assert_eq!(plan.files["config/mod.toml"], FileResolution::Pack);

        let edited = mine(&[
            ("config/pack.toml", "a = 1\n", BEFORE),
            ("config/other.toml", "o\n", BEFORE),
            ("config/mod.toml", "m = 1\nuser = 1\n", BEFORE),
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
