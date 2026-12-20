//! Tells what a server generated from what its owner changed.
//!
//! A change is the owner's when Monolith wrote it for them, or when it was
//! made while the server was not running. Everything else was generated and
//! joins the baseline.
use super::model::{FileItem, FileOrigin, Mine, Snapshot};
use super::run_times::RunTimes;
use super::text::ConfigFormat;
use super::text::diff3::{Pick, merge3};
use super::text::keys;
use super::text::lines::TextLines;
use super::undo::revert_key;
use std::collections::{BTreeMap, BTreeSet};

/// The files that hold changes of the owner, as they were when those changes
/// were last seen.
pub type OwnerFiles = BTreeMap<String, FileItem>;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Attribution {
    /// The generated version of each file that joins the baseline.
    pub generated: BTreeMap<String, FileItem>,
    /// Baseline files that a run moved to another path, which leave it.
    pub moved_from: Vec<String>,
    pub owner: OwnerFiles,
}

fn is_same_file(known: &FileItem, item: &FileItem) -> bool {
    known.sha512 == item.sha512
        || (known.modified.is_some()
            && known.modified == item.modified
            && known.size == item.size)
}

fn differs(baseline: &Snapshot, path: &str, item: &FileItem) -> bool {
    baseline
        .files
        .get(path)
        .is_none_or(|base| base.sha512 != item.sha512)
}

/// The time of the oldest change that is not known to be the owner's, or
/// `None` when there is nothing to tell apart.
pub fn undecided_since(
    baseline: &Snapshot,
    mine: &Mine,
    known: &OwnerFiles,
    created: i64,
) -> Option<i64> {
    mine.files
        .iter()
        .filter(|(path, item)| {
            differs(baseline, path, item)
                && !known
                    .get(*path)
                    .is_some_and(|known| is_same_file(known, item))
        })
        .map(|(_, item)| item.modified.unwrap_or(created))
        .min()
}

/// Judges every difference between `baseline`, which exists since `created`,
/// and `mine`.
pub fn attribute(
    baseline: &Snapshot,
    mine: &Mine,
    known: &OwnerFiles,
    times: &RunTimes,
    created: i64,
) -> Attribution {
    let mut vanished: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    if times.any_after(created) {
        for (path, item) in &baseline.files {
            if !mine.files.contains_key(path) {
                vanished.entry(&item.sha512).or_default().push(path);
            }
        }
    }

    let mut result = Attribution::default();
    for (path, item) in &mine.files {
        if !differs(baseline, path, item) {
            continue;
        }
        let base = baseline.files.get(path);
        let prior = known.get(path);
        if prior.is_some_and(|prior| is_same_file(prior, item)) {
            result.owner.insert(path.clone(), item.clone());
            continue;
        }
        let generated = FileItem {
            side: base.map_or(item.side, |base| base.side),
            origin: FileOrigin::Generated,
            ..item.clone()
        };
        if base.is_none()
            && prior.is_none()
            && let Some(from) =
                vanished.get_mut(item.sha512.as_str()).and_then(Vec::pop)
        {
            result.moved_from.push(from.clone());
            result.generated.insert(path.clone(), generated);
            continue;
        }
        if !times.may_include(item.modified) {
            result.owner.insert(path.clone(), item.clone());
            continue;
        }
        let Some(prior) = prior else {
            result.generated.insert(path.clone(), generated);
            continue;
        };
        result.owner.insert(path.clone(), item.clone());
        if let Some(text) =
            base.and_then(|base| without_owner_changes(path, base, prior, item))
        {
            if Some(&text) == item.text.as_ref() {
                result.owner.remove(path);
            }
            result.generated.insert(
                path.clone(),
                FileItem {
                    side: generated.side,
                    origin: FileOrigin::Generated,
                    ..FileItem::from_text(&text)
                },
            );
        }
    }
    result
}

/// What `now` would say had the owner not turned `base` into `prior` before
/// the server rewrote it. `None` when the two cannot be separated, in which
/// case all of the file stays the owner's.
fn without_owner_changes(
    path: &str,
    base: &FileItem,
    prior: &FileItem,
    now: &FileItem,
) -> Option<String> {
    let (base, prior, now) = (
        base.text.as_deref()?,
        prior.text.as_deref()?,
        now.text.as_deref()?,
    );
    if let Some(format) = ConfigFormat::detect(path)
        && let (Some(base_index), Some(prior_index), Some(_)) = (
            keys::index(format, base),
            keys::index(format, prior),
            keys::index(format, now),
        )
    {
        let (before, after) = (base_index.values(), prior_index.values());
        let touched: BTreeSet<&String> = before
            .keys()
            .chain(after.keys())
            .filter(|key| before.get(*key) != after.get(*key))
            .collect();
        let mut text = now.to_owned();
        for key in touched {
            if keys::index(format, &text)?.values().get(key) != before.get(key)
            {
                text = revert_key(path, base, &text, key)
                    .map(|(text, _)| text)
                    .ok()
                    .or_else(|| swap_key(format, base, &text, key))?;
            }
        }
        return Some(text);
    }
    let lines = |text: &str| TextLines::parse(text).lines;
    let merged = merge3(&lines(prior), &lines(now), &lines(base)).ok()?;
    let now = TextLines::parse(now);
    Some(now.with_lines(merged.resolve(|_| Pick::Mine)).render())
}

/// Puts the lines `base` has for `key` where `text` has its own, for a file
/// that was laid out anew around them.
fn swap_key(
    format: ConfigFormat,
    base: &str,
    text: &str,
    key: &str,
) -> Option<String> {
    let base_index = keys::index(format, base)?;
    let index = keys::index(format, text)?;
    let span = index.entries.get(key)?.lines.clone()?;
    let replacement = match base_index.entries.get(key) {
        Some(entry) => {
            TextLines::parse(base).lines[entry.lines.clone()?].to_vec()
        }
        None => Vec::new(),
    };
    let parsed = TextLines::parse(text);
    let mut lines = parsed.lines.clone();
    lines.splice(span, replacement);
    let swapped = parsed.with_lines(lines).render();

    let mut expected = index.values();
    match base_index.entries.get(key) {
        Some(entry) => expected.insert(key.to_owned(), entry.value.clone()),
        None => expected.remove(key),
    };
    (keys::index(format, &swapped)?.values() == expected).then_some(swapped)
}

impl Snapshot {
    pub fn absorb(&mut self, attribution: &Attribution) {
        for path in &attribution.moved_from {
            self.files.remove(path);
        }
        self.files.extend(attribution.generated.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::journal::derive;
    use crate::modpack_history::model::PackVersionInfo;

    const CREATED: i64 = 100;
    const STOPPED: i64 = 150;
    const RUNNING: i64 = 250;

    fn times() -> RunTimes {
        RunTimes::between(200, 300)
    }

    fn item(text: &str, modified: i64) -> FileItem {
        FileItem {
            modified: Some(modified),
            ..FileItem::from_text(text)
        }
    }

    fn baseline(files: &[(&str, &str)]) -> Snapshot {
        let mut snapshot = Snapshot::new(PackVersionInfo::new("v1"));
        for (path, text) in files {
            snapshot.insert_file(*path, FileItem::from_text(text));
        }
        snapshot
    }

    fn mine(files: &[(&str, &str, i64)]) -> Mine {
        let mut mine = Mine::default();
        for (path, text, modified) in files {
            mine.insert_file(*path, item(text, *modified));
        }
        mine
    }

    /// The records left after judging, and what is known of the owner.
    fn judge(
        base: &Snapshot,
        mine: &Mine,
        known: &OwnerFiles,
    ) -> (Vec<String>, OwnerFiles) {
        let result = attribute(base, mine, known, &times(), CREATED);
        let mut base = base.clone();
        base.absorb(&result);
        assert_eq!(undecided_since(&base, mine, &result.owner, CREATED), None);
        let records = derive(&base, mine)
            .into_iter()
            .map(|record| record.target_key)
            .collect();
        (records, result.owner)
    }

    #[test]
    fn what_was_written_during_a_run_is_generated_and_the_rest_is_not() {
        let base = baseline(&[
            ("config/a.toml", "a = 1\n"),
            ("config/b.toml", "b = 1\n"),
            ("config/q.snbt", "q\n"),
        ]);
        let live = mine(&[
            ("config/a.toml", "a = 2\n", RUNNING),
            ("config/b.toml", "b = 2\n", STOPPED),
            ("config/new.toml", "n = 1\n", RUNNING),
            ("config/q.snbt_merged", "q\n", 1),
            ("kubejs/mine.js", "//\n", STOPPED),
        ]);
        let (records, owner) = judge(&base, &live, &OwnerFiles::new());
        assert_eq!(records, ["config:config/b.toml#b", "file:kubejs/mine.js"]);
        assert_eq!(owner.len(), 2);
    }

    #[test]
    fn a_run_that_rewrites_an_edited_file_leaves_only_the_edit() {
        for (path, base, edited, rewritten, record) in [
            (
                "config/a.toml",
                "[s]\nx = 1\ny = 1\nold = 1\n",
                "[s]\nx = 5\ny = 1\nold = 1\n",
                "#Made by a mod\n[s]\n\t#About y\n\ty = 2\n\t#About x\n\tx = 5\n",
                "config:config/a.toml#s.x",
            ),
            (
                "config/a.json",
                "{\n  \"x\": 1,\n  \"y\": 1\n}\n",
                "{\n  \"x\": 5,\n  \"y\": 1\n}\n",
                "{\n    \"x\": 5,\n    \"y\": 1,\n    \"z\": 3\n}\n",
                "config:config/a.json#/x",
            ),
        ] {
            let base = baseline(&[(path, base)]);
            let known =
                OwnerFiles::from([(path.to_owned(), item(edited, STOPPED))]);
            let live = mine(&[(path, rewritten, RUNNING)]);
            let (records, owner) = judge(&base, &live, &known);
            assert_eq!(records, [record]);
            assert!(owner.contains_key(path));
        }

        let base = baseline(&[("config/a.cfg", "one\ntwo\nthree\nfour\n")]);
        let known = OwnerFiles::from([(
            "config/a.cfg".to_owned(),
            item("ONE\ntwo\nthree\nfour\n", STOPPED),
        )]);
        let live =
            mine(&[("config/a.cfg", "ONE\ntwo\nthree\n4\nfive\n", RUNNING)]);
        let result = attribute(&base, &live, &known, &times(), CREATED);
        assert_eq!(
            result.generated["config/a.cfg"].text.as_deref(),
            Some("one\ntwo\nthree\n4\nfive\n")
        );
    }

    #[test]
    fn a_write_of_monolith_during_a_run_is_the_owners() {
        let base = baseline(&[("config/a.toml", "a = 1\n")]);
        let live = mine(&[
            ("config/a.toml", "a = 2\n", RUNNING),
            ("config/unseen.bin", "x\n", RUNNING),
        ]);
        let known = OwnerFiles::from([
            ("config/a.toml".to_owned(), item("a = 2\n", RUNNING)),
            ("config/unseen.bin".to_owned(), FileItem::opaque("", 0)),
        ]);
        let (records, _) = judge(&base, &live, &known);
        assert_eq!(
            records,
            ["config:config/a.toml#a", "file:config/unseen.bin"]
        );
    }
}
