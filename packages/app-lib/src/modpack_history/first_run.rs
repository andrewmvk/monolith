use super::model::{FileOrigin, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A first run that is going: when the game started, and the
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

impl Snapshot {
    pub fn carrying_generated_of(&self, previous: &Self) -> Self {
        let mut snapshot = self.clone();
        for (path, file) in &previous.files {
            if file.origin == FileOrigin::Generated {
                snapshot
                    .files
                    .entry(path.clone())
                    .or_insert_with(|| file.clone());
            }
        }
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::merge::plan_merge;
    use crate::modpack_history::model::{FileItem, Mine, PackVersionInfo};
    use crate::modpack_history::plan::FileResolution;
    use std::collections::BTreeMap;

    fn baseline() -> Snapshot {
        let mut snapshot = Snapshot::new(PackVersionInfo::new("v1"));
        snapshot
            .insert_file("config/pack.toml", FileItem::from_text("a = 1\n"));
        snapshot.insert_file("config/other.toml", FileItem::from_text("o\n"));
        snapshot
    }

    const LAUNCH: i64 = 10;
    const BEFORE: i64 = 5;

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
    fn a_noted_folder_covers_what_is_in_it() {
        let mut launch = Launch::at(LAUNCH);
        launch.note_written(["config/edited.toml", "/config/dir/", "./x.toml"]);
        assert!(launch.was_written("config/edited.toml"));
        assert!(launch.was_written("x.toml"));
        assert!(launch.was_written("config/dir/deeper/a.toml"));
        assert!(!launch.was_written("config/directory.toml"));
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
