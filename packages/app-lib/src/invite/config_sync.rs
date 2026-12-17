use super::config_bundle::{
    BundleFile, CONFIG_ROOT, ConfigBundleRef, is_config_path,
};
use super::read::InviteFile;
use crate::ErrorKind;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

fn failed(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteUpdateFailed(message.into()).into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigRecord {
    pub offered: String,
    pub written: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigState {
    #[serde(default)]
    pub files: BTreeMap<String, ConfigRecord>,
}

impl ConfigState {
    /// The state saved in `json`. A record that cannot be read counts as
    /// empty, which asks the player about every edited file again.
    pub fn parse(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_else(|error| {
            tracing::warn!(
                "the saved state of the config files is damaged: {error}"
            );
            Self::default()
        })
    }

    pub fn to_json(&self) -> crate::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn pending_paths(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|(_, record)| record.pending)
            .map(|(path, _)| path.clone())
            .collect()
    }

    pub fn seed(files: &[InviteFile]) -> Self {
        let files = files
            .iter()
            .filter(|file| file.embedded && file.kind.is_none())
            .filter_map(|file| {
                let path = file
                    .path
                    .strip_prefix(CONFIG_ROOT)?
                    .strip_prefix('/')?
                    .to_owned();
                is_config_path(&path).then(|| {
                    (
                        path,
                        ConfigRecord {
                            offered: String::new(),
                            written: Some(file.sha512.clone()),
                            pending: false,
                        },
                    )
                })
            })
            .collect();
        Self { files }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Local {
    Missing,
    File(String),
    Unsafe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Changed,
    Removed,
}

/// Why a file the update wants to change is a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictReason {
    /// The player changed it after the owner's version was installed.
    Edited,
    /// The player kept their version before, and the owner changed the
    /// file since.
    Kept,
    /// It was on the computer before the owner shared it, and differs.
    Existing,
    /// The player has not decided about it yet.
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigChange {
    pub path: String,
    pub kind: ChangeKind,
    pub size: u64,
    pub conflict: bool,
    pub reason: Option<ConflictReason>,
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigPlan {
    pub bundle: String,
    pub changes: Vec<ConfigChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Unchanged,
    Write { conflict: bool },
    Declined,
    Remove,
    Keep,
    Forget,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Decision {
    path: String,
    owner: Option<String>,
    size: u64,
    local: Local,
    step: Step,
    reason: Option<ConflictReason>,
}

fn local_of<'a>(locals: &'a BTreeMap<String, Local>, path: &str) -> &'a Local {
    locals.get(path).unwrap_or(&Local::Missing)
}

fn conflict_reason(record: Option<&ConfigRecord>) -> ConflictReason {
    match record {
        None => ConflictReason::Existing,
        Some(record) if record.pending => ConflictReason::Waiting,
        Some(record) if record.written.is_some() => ConflictReason::Edited,
        Some(_) => ConflictReason::Kept,
    }
}

fn decide(
    reference: &ConfigBundleRef,
    state: &ConfigState,
    locals: &BTreeMap<String, Local>,
) -> Vec<Decision> {
    let mut decisions = Vec::new();
    for file in &reference.files {
        let local = local_of(locals, &file.path).clone();
        let record = state.files.get(&file.path);
        let mut reason = None;
        let step = match &local {
            Local::Unsafe => Step::Skip,
            Local::Missing => Step::Write { conflict: false },
            Local::File(hash) if *hash == file.sha512 => Step::Unchanged,
            Local::File(hash) => {
                let declined = record.is_some_and(|record| {
                    record.offered == file.sha512
                        && record.written.is_none()
                        && !record.pending
                });
                let untouched = record.is_some_and(|record| {
                    record.written.as_ref() == Some(hash)
                });
                if declined {
                    Step::Declined
                } else {
                    if !untouched {
                        reason = Some(conflict_reason(record));
                    }
                    Step::Write {
                        conflict: !untouched,
                    }
                }
            }
        };
        decisions.push(Decision {
            path: file.path.clone(),
            owner: Some(file.sha512.clone()),
            size: file.size,
            local,
            step,
            reason,
        });
    }
    let listed: BTreeSet<&str> =
        reference.files.iter().map(|f| f.path.as_str()).collect();
    for (path, record) in &state.files {
        if listed.contains(path.as_str()) {
            continue;
        }
        let local = local_of(locals, path).clone();
        let step = match (&local, &record.written) {
            (Local::Unsafe, _) => Step::Skip,
            _ if record.offered.is_empty() => Step::Skip,
            (Local::File(hash), Some(written)) if hash == written => {
                Step::Remove
            }
            (Local::File(_), Some(_)) => Step::Keep,
            _ => Step::Forget,
        };
        decisions.push(Decision {
            path: path.clone(),
            owner: None,
            size: 0,
            local,
            step,
            reason: None,
        });
    }
    decisions
}

fn changes_of(decisions: &[Decision]) -> Vec<ConfigChange> {
    decisions
        .iter()
        .filter_map(|decision| {
            let change = |kind, conflict, kept| ConfigChange {
                path: decision.path.clone(),
                kind,
                size: decision.size,
                conflict,
                reason: decision.reason.filter(|_| conflict),
                kept,
            };
            match decision.step {
                Step::Write { conflict } => Some(change(
                    if decision.local == Local::Missing {
                        ChangeKind::Added
                    } else {
                        ChangeKind::Changed
                    },
                    conflict,
                    false,
                )),
                Step::Remove => Some(change(ChangeKind::Removed, false, false)),
                Step::Keep => Some(change(ChangeKind::Removed, false, true)),
                _ => None,
            }
        })
        .collect()
}

fn wanted(decisions: &[Decision], choices: &ConfigChoices) -> BTreeSet<String> {
    decisions
        .iter()
        .filter(|decision| match decision.step {
            Step::Write { conflict } => {
                !conflict || choices.use_owner.contains(&decision.path)
            }
            _ => false,
        })
        .map(|decision| decision.path.clone())
        .collect()
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConfigChoices {
    #[serde(default)]
    pub use_owner: BTreeSet<String>,
    #[serde(default)]
    pub keep_mine: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ConfigReport {
    pub written: usize,
    pub deleted: usize,
    pub kept: usize,
    pub pending: usize,
    pub failed: usize,
    /// Files left alone because they are links or not plain files.
    pub skipped: usize,
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_type().is_symlink())
}

fn target_of(instance_dir: &Path, path: &str) -> PathBuf {
    path.split('/')
        .fold(instance_dir.join(CONFIG_ROOT), |target, part| {
            target.join(part)
        })
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha512::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(crate::util::content_hash::encode_hex(
        hasher.finalize().as_slice(),
    ))
}

pub fn locate(instance_dir: &Path, path: &str) -> Local {
    let mut current = instance_dir.join(CONFIG_ROOT);
    let mut parts = path.split('/').peekable();
    if is_link(&current) {
        return Local::Unsafe;
    }
    while let Some(part) = parts.next() {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Local::Missing;
            }
            Err(_) => return Local::Unsafe,
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Local::Unsafe;
            }
            Ok(metadata) if parts.peek().is_some() => {
                if !metadata.is_dir() {
                    return Local::Unsafe;
                }
            }
            Ok(metadata) => {
                if !metadata.is_file() {
                    return Local::Unsafe;
                }
            }
        }
    }
    hash_file(&current).map_or(Local::Unsafe, Local::File)
}

pub async fn read_locals(
    instance_dir: PathBuf,
    paths: Vec<String>,
) -> crate::Result<BTreeMap<String, Local>> {
    Ok(tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                let local = locate(&instance_dir, &path);
                (path, local)
            })
            .collect()
    })
    .await?)
}

fn paths_to_look_at(
    reference: &ConfigBundleRef,
    state: &ConfigState,
) -> Vec<String> {
    let mut paths: BTreeSet<String> = reference
        .files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    paths.extend(state.files.keys().cloned());
    paths.into_iter().collect()
}

pub async fn plan(
    instance_dir: &Path,
    state: &ConfigState,
    reference: &ConfigBundleRef,
) -> crate::Result<ConfigPlan> {
    let locals = read_locals(
        instance_dir.to_path_buf(),
        paths_to_look_at(reference, state),
    )
    .await?;
    Ok(ConfigPlan {
        bundle: reference.sha512.clone(),
        changes: changes_of(&decide(reference, state, &locals)),
    })
}

pub struct Prepared {
    decisions: Vec<Decision>,
    choices: ConfigChoices,
}

impl Prepared {
    pub fn wanted(&self) -> BTreeSet<String> {
        wanted(&self.decisions, &self.choices)
    }
}

pub async fn prepare(
    instance_dir: &Path,
    state: &ConfigState,
    reference: &ConfigBundleRef,
    choices: ConfigChoices,
) -> crate::Result<Prepared> {
    let locals = read_locals(
        instance_dir.to_path_buf(),
        paths_to_look_at(reference, state),
    )
    .await?;
    Ok(Prepared {
        decisions: decide(reference, state, &locals),
        choices,
    })
}

fn write_checked(
    instance_dir: &Path,
    path: &str,
    bytes: &[u8],
    expected: &Local,
) -> crate::Result<bool> {
    if locate(instance_dir, path) != *expected || *expected == Local::Unsafe {
        return Ok(false);
    }
    let target = target_of(instance_dir, path);
    let parent = target
        .parent()
        .ok_or_else(|| failed("the config file has no folder"))?;
    std::fs::create_dir_all(parent)?;
    let root = dunce::canonicalize(instance_dir.join(CONFIG_ROOT))?;
    if !dunce::canonicalize(parent)?.starts_with(&root) {
        return Err(failed("a config file would leave the config folder"));
    }
    let mut temporary = tempfile::Builder::new()
        .prefix(".monolith-tmp-")
        .tempfile_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(&target)
        .map_err(|error| failed(error.error.to_string()))?;
    Ok(true)
}

fn remove_checked(
    instance_dir: &Path,
    path: &str,
    expected: &Local,
) -> crate::Result<bool> {
    if locate(instance_dir, path) != *expected || *expected == Local::Unsafe {
        return Ok(false);
    }
    std::fs::remove_file(target_of(instance_dir, path))?;
    Ok(true)
}

pub async fn commit(
    instance_dir: PathBuf,
    mut state: ConfigState,
    prepared: Prepared,
    files: Vec<BundleFile>,
) -> crate::Result<(ConfigState, ConfigReport)> {
    tokio::task::spawn_blocking(move || {
        let Prepared { decisions, choices } = prepared;
        let mut contents: BTreeMap<String, Vec<u8>> = files
            .into_iter()
            .map(|file| (file.path, file.bytes))
            .collect();
        let mut report = ConfigReport::default();
        for decision in decisions {
            let Decision {
                path,
                owner,
                local,
                step,
                ..
            } = decision;
            let offered = owner.unwrap_or_default();
            match step {
                Step::Unchanged => {
                    state.files.insert(
                        path,
                        ConfigRecord {
                            offered: offered.clone(),
                            written: Some(offered),
                            pending: false,
                        },
                    );
                }
                Step::Declined => {}
                Step::Skip => {
                    report.skipped += usize::from(local == Local::Unsafe);
                }
                Step::Write { conflict } => {
                    let use_owner =
                        !conflict || choices.use_owner.contains(&path);
                    if !use_owner {
                        let decided = choices.keep_mine.contains(&path);
                        report.kept += usize::from(decided);
                        report.pending += usize::from(!decided);
                        state.files.insert(
                            path,
                            ConfigRecord {
                                offered,
                                written: None,
                                pending: !decided,
                            },
                        );
                        continue;
                    }
                    let Some(bytes) = contents.remove(&path) else {
                        report.pending += 1;
                        state.files.insert(
                            path,
                            ConfigRecord {
                                offered,
                                written: None,
                                pending: true,
                            },
                        );
                        continue;
                    };
                    match write_checked(&instance_dir, &path, &bytes, &local) {
                        Ok(true) => {
                            report.written += 1;
                            state.files.insert(
                                path,
                                ConfigRecord {
                                    offered: offered.clone(),
                                    written: Some(offered),
                                    pending: false,
                                },
                            );
                        }
                        Ok(false) => {
                            report.pending += 1;
                            state.files.insert(
                                path,
                                ConfigRecord {
                                    offered,
                                    written: None,
                                    pending: true,
                                },
                            );
                        }
                        Err(error) => {
                            tracing::warn!(
                                "could not write the config file {path}: {error}"
                            );
                            report.failed += 1;
                        }
                    }
                }
                Step::Remove => {
                    match remove_checked(&instance_dir, &path, &local) {
                        Ok(true) => {
                            report.deleted += 1;
                            state.files.remove(&path);
                        }
                        Ok(false) => {}
                        Err(error) => {
                            tracing::warn!(
                                "could not remove the config file {path}: {error}"
                            );
                            report.failed += 1;
                        }
                    }
                }
                Step::Keep | Step::Forget => {
                    state.files.remove(&path);
                }
            }
        }
        (state, report)
    })
    .await
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::config_bundle::{ConfigFileRef, hash_bytes};

    fn reference(files: &[(&str, &str)]) -> ConfigBundleRef {
        ConfigBundleRef {
            format: 1,
            sha512: "a".repeat(128),
            zip_size: 1,
            file_count: files.len() as u64,
            total_size: 0,
            files: files
                .iter()
                .map(|(path, text)| ConfigFileRef {
                    path: (*path).to_owned(),
                    size: text.len() as u64,
                    sha512: hash_bytes(text.as_bytes()),
                })
                .collect(),
        }
    }

    fn file_of(text: &str) -> Local {
        Local::File(hash_bytes(text.as_bytes()))
    }

    fn record(offered: &str, written: Option<&str>) -> ConfigRecord {
        ConfigRecord {
            offered: hash_bytes(offered.as_bytes()),
            written: written.map(|text| hash_bytes(text.as_bytes())),
            pending: false,
        }
    }

    fn steps(
        reference: &ConfigBundleRef,
        state: &ConfigState,
        locals: &[(&str, Local)],
    ) -> Vec<(String, Step)> {
        let locals = locals
            .iter()
            .map(|(path, local)| ((*path).to_owned(), local.clone()))
            .collect();
        decide(reference, state, &locals)
            .into_iter()
            .map(|decision| (decision.path, decision.step))
            .collect()
    }

    #[test]
    fn missing_files_are_added_and_identical_ones_adopted() {
        let bundle = reference(&[("a.toml", "1"), ("b.toml", "2")]);
        let found = steps(
            &bundle,
            &ConfigState::default(),
            &[("b.toml", file_of("2"))],
        );
        assert_eq!(
            found,
            vec![
                ("a.toml".to_owned(), Step::Write { conflict: false }),
                ("b.toml".to_owned(), Step::Unchanged),
            ]
        );
    }

    #[test]
    fn a_file_the_app_wrote_and_the_player_did_not_touch_updates_silently() {
        let bundle = reference(&[("a.toml", "new")]);
        let mut state = ConfigState::default();
        state
            .files
            .insert("a.toml".to_owned(), record("old", Some("old")));
        let found = steps(&bundle, &state, &[("a.toml", file_of("old"))]);
        assert_eq!(
            found[0].1,
            Step::Write { conflict: false },
            "an untouched file is replaced without asking"
        );
    }

    #[test]
    fn an_edited_file_is_a_conflict_and_a_file_never_seen_too() {
        let bundle = reference(&[("a.toml", "new"), ("b.toml", "new")]);
        let mut state = ConfigState::default();
        state
            .files
            .insert("a.toml".to_owned(), record("old", Some("old")));
        let found = steps(
            &bundle,
            &state,
            &[
                ("a.toml", file_of("edited by the player")),
                ("b.toml", file_of("not tracked")),
            ],
        );
        assert_eq!(found[0].1, Step::Write { conflict: true });
        assert_eq!(found[1].1, Step::Write { conflict: true });
    }

    #[test]
    fn a_conflict_says_why_the_file_differs() {
        let bundle = reference(&[
            ("edited.toml", "new"),
            ("existing.toml", "new"),
            ("kept.toml", "new"),
            ("waiting.toml", "new"),
        ]);
        let mut state = ConfigState::default();
        state
            .files
            .insert("edited.toml".to_owned(), record("old", Some("old")));
        state
            .files
            .insert("kept.toml".to_owned(), record("older", None));
        let mut waiting = record("new", None);
        waiting.pending = true;
        state.files.insert("waiting.toml".to_owned(), waiting);
        let locals: BTreeMap<String, Local> =
            ["edited", "existing", "kept", "waiting"]
                .into_iter()
                .map(|name| (format!("{name}.toml"), file_of("mine")))
                .collect();

        let changes = changes_of(&decide(&bundle, &state, &locals));

        let reasons: Vec<(&str, Option<ConflictReason>)> = changes
            .iter()
            .map(|change| (change.path.as_str(), change.reason))
            .collect();
        assert_eq!(
            reasons,
            vec![
                ("edited.toml", Some(ConflictReason::Edited)),
                ("existing.toml", Some(ConflictReason::Existing)),
                ("kept.toml", Some(ConflictReason::Kept)),
                ("waiting.toml", Some(ConflictReason::Waiting)),
            ]
        );
    }

    #[test]
    fn keeping_mine_is_remembered_until_the_owner_changes_the_file() {
        let bundle = reference(&[("a.toml", "v2")]);
        let mut state = ConfigState::default();
        state.files.insert("a.toml".to_owned(), record("v2", None));
        let mine = file_of("mine");
        assert_eq!(
            steps(&bundle, &state, &[("a.toml", mine.clone())])[0].1,
            Step::Declined
        );

        let newer = reference(&[("a.toml", "v3")]);
        assert_eq!(
            steps(&newer, &state, &[("a.toml", mine.clone())])[0].1,
            Step::Write { conflict: true }
        );

        state.files.get_mut("a.toml").unwrap().pending = true;
        assert_eq!(
            steps(&bundle, &state, &[("a.toml", mine)])[0].1,
            Step::Write { conflict: true },
            "a file waiting for a choice is asked about again"
        );
    }

    #[test]
    fn files_dropped_from_the_bundle_are_deleted_only_if_never_edited() {
        let bundle = reference(&[]);
        let mut state = ConfigState::default();
        for name in ["clean.toml", "edited.toml", "gone.toml", "mine.toml"] {
            state.files.insert(name.to_owned(), record("x", Some("x")));
        }
        state
            .files
            .insert("mine.toml".to_owned(), record("x", None));
        let found = steps(
            &bundle,
            &state,
            &[
                ("clean.toml", file_of("x")),
                ("edited.toml", file_of("y")),
                ("mine.toml", file_of("y")),
            ],
        );
        let step = |name: &str| {
            found
                .iter()
                .find(|(path, _)| path == name)
                .map(|(_, step)| step.clone())
                .unwrap()
        };
        assert_eq!(step("clean.toml"), Step::Remove);
        assert_eq!(step("edited.toml"), Step::Keep);
        assert_eq!(step("gone.toml"), Step::Forget);
        assert_eq!(step("mine.toml"), Step::Forget);
    }

    #[test]
    fn a_file_only_the_invite_carried_is_left_alone_by_a_bundle_without_it() {
        let seeded = ConfigState::seed(&[InviteFile {
            path: "config/jei/a.toml".to_owned(),
            sha512: hash_bytes(b"x"),
            embedded: true,
            ..InviteFile::default()
        }]);
        let found = steps(
            &reference(&[("b.toml", "1")]),
            &seeded,
            &[("jei/a.toml", file_of("x"))],
        );
        assert!(found.contains(&("jei/a.toml".to_owned(), Step::Skip)));
    }

    #[test]
    fn unsafe_paths_are_never_touched() {
        let bundle = reference(&[("a.toml", "1")]);
        let found = steps(
            &bundle,
            &ConfigState::default(),
            &[("a.toml", Local::Unsafe)],
        );
        assert_eq!(found[0].1, Step::Skip);
    }

    #[test]
    fn the_plan_lists_added_changed_removed_and_kept_files() {
        let bundle = reference(&[
            ("add.toml", "1"),
            ("change.toml", "2"),
            ("conflict.toml", "3"),
        ]);
        let mut state = ConfigState::default();
        for (name, text) in [
            ("change.toml", "old"),
            ("drop.toml", "x"),
            ("edited-drop.toml", "x"),
        ] {
            state
                .files
                .insert(name.to_owned(), record(text, Some(text)));
        }
        let locals: BTreeMap<String, Local> = [
            ("change.toml", file_of("old")),
            ("conflict.toml", file_of("mine")),
            ("drop.toml", file_of("x")),
            ("edited-drop.toml", file_of("edited")),
        ]
        .into_iter()
        .map(|(path, local)| (path.to_owned(), local))
        .collect();
        let changes = changes_of(&decide(&bundle, &state, &locals));
        let summary: Vec<(&str, ChangeKind, bool, bool)> = changes
            .iter()
            .map(|c| (c.path.as_str(), c.kind, c.conflict, c.kept))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("add.toml", ChangeKind::Added, false, false),
                ("change.toml", ChangeKind::Changed, false, false),
                ("conflict.toml", ChangeKind::Changed, true, false),
                ("drop.toml", ChangeKind::Removed, false, false),
                ("edited-drop.toml", ChangeKind::Removed, false, true),
            ]
        );
    }

    #[test]
    fn the_seed_trusts_only_config_files_the_invite_carried() {
        let file =
            |path: &str, embedded: bool, kind: Option<&str>| InviteFile {
                path: path.to_owned(),
                sha512: "c".repeat(128),
                embedded,
                kind: kind.map(str::to_owned),
                ..InviteFile::default()
            };
        let seeded = ConfigState::seed(&[
            file("config/jei/a.toml", true, None),
            file("config/b.toml", false, None),
            file("mods/a.jar", true, Some("mod")),
            file("kubejs/a.json", true, None),
            file("config/../x.toml", true, None),
        ]);
        assert_eq!(seeded.files.keys().collect::<Vec<_>>(), vec!["jei/a.toml"]);
        let record = &seeded.files["jei/a.toml"];
        assert_eq!(record.written.as_deref(), Some("c".repeat(128).as_str()));
    }

    fn instance() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        dir
    }

    #[tokio::test]
    async fn an_update_writes_atomically_and_never_replaces_an_edited_file_unasked()
     {
        let dir = instance();
        let config = dir.path().join("config");
        std::fs::create_dir_all(config.join("jei")).unwrap();
        std::fs::write(config.join("jei/edited.toml"), "mine").unwrap();
        std::fs::write(config.join("untouched.toml"), "old").unwrap();
        std::fs::write(config.join("gone.toml"), "x").unwrap();
        std::fs::write(config.join("gone-edited.toml"), "changed").unwrap();

        let bundle = reference(&[
            ("jei/edited.toml", "owner"),
            ("untouched.toml", "new"),
            ("fresh/deep/new.toml", "fresh"),
        ]);
        let mut state = ConfigState::default();
        for (path, text) in [
            ("jei/edited.toml", "base"),
            ("untouched.toml", "old"),
            ("gone.toml", "x"),
            ("gone-edited.toml", "x"),
        ] {
            state
                .files
                .insert(path.to_owned(), record(text, Some(text)));
        }
        let files = |wanted: &BTreeSet<String>| -> Vec<BundleFile> {
            [
                ("jei/edited.toml", "owner"),
                ("untouched.toml", "new"),
                ("fresh/deep/new.toml", "fresh"),
            ]
            .into_iter()
            .filter(|(path, _)| wanted.contains(*path))
            .map(|(path, text)| BundleFile {
                path: path.to_owned(),
                bytes: text.as_bytes().to_vec(),
            })
            .collect()
        };

        let prepared =
            prepare(dir.path(), &state, &bundle, ConfigChoices::default())
                .await
                .unwrap();
        let wanted = prepared.wanted();
        assert!(!wanted.contains("jei/edited.toml"));
        let (state, report) =
            commit(dir.path().to_path_buf(), state, prepared, files(&wanted))
                .await
                .unwrap();

        assert_eq!(
            std::fs::read_to_string(config.join("jei/edited.toml")).unwrap(),
            "mine"
        );
        assert_eq!(
            std::fs::read_to_string(config.join("untouched.toml")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(config.join("fresh/deep/new.toml"))
                .unwrap(),
            "fresh"
        );
        assert!(!config.join("gone.toml").exists());
        assert!(config.join("gone-edited.toml").exists());
        assert_eq!(report.written, 2);
        assert_eq!(report.deleted, 1);
        assert_eq!(report.pending, 1);
        assert_eq!(state.pending_paths(), vec!["jei/edited.toml".to_owned()]);
        assert!(!state.files.contains_key("gone.toml"));
        assert!(!state.files.contains_key("gone-edited.toml"));
        assert!(std::fs::read_dir(&config).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".monolith-tmp-")
        }));

        let choices = ConfigChoices {
            use_owner: BTreeSet::from(["jei/edited.toml".to_owned()]),
            keep_mine: BTreeSet::new(),
        };
        let prepared =
            prepare(dir.path(), &state, &bundle, choices).await.unwrap();
        let wanted = prepared.wanted();
        assert_eq!(wanted, BTreeSet::from(["jei/edited.toml".to_owned()]));
        let (state, report) =
            commit(dir.path().to_path_buf(), state, prepared, files(&wanted))
                .await
                .unwrap();
        assert_eq!(
            std::fs::read_to_string(config.join("jei/edited.toml")).unwrap(),
            "owner"
        );
        assert_eq!(report.written, 1);
        assert!(state.pending_paths().is_empty());
    }

    #[tokio::test]
    async fn keeping_mine_is_recorded_and_not_asked_again() {
        let dir = instance();
        std::fs::write(dir.path().join("config/a.toml"), "mine").unwrap();
        let bundle = reference(&[("a.toml", "owner")]);
        let choices = ConfigChoices {
            use_owner: BTreeSet::new(),
            keep_mine: BTreeSet::from(["a.toml".to_owned()]),
        };
        let state = ConfigState::default();
        let prepared =
            prepare(dir.path(), &state, &bundle, choices).await.unwrap();
        let (state, report) =
            commit(dir.path().to_path_buf(), state, prepared, Vec::new())
                .await
                .unwrap();
        assert_eq!(report.kept, 1);
        assert_eq!(report.pending, 0);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config/a.toml")).unwrap(),
            "mine"
        );
        let plan = plan(dir.path(), &state, &bundle).await.unwrap();
        assert!(plan.changes.is_empty());
    }

    #[test]
    fn a_file_edited_while_the_bundle_downloaded_is_not_overwritten() {
        let dir = instance();
        let config = dir.path().join("config");
        std::fs::write(config.join("a.toml"), "old").unwrap();
        let planned = locate(dir.path(), "a.toml");
        std::fs::write(config.join("a.toml"), "edited meanwhile").unwrap();
        assert!(
            !write_checked(dir.path(), "a.toml", b"owner", &planned).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(config.join("a.toml")).unwrap(),
            "edited meanwhile"
        );
    }

    #[test]
    fn locating_never_follows_links_or_folders() {
        let dir = instance();
        let config = dir.path().join("config");
        std::fs::create_dir_all(config.join("folder.toml")).unwrap();
        assert_eq!(locate(dir.path(), "missing/deep.toml"), Local::Missing);
        assert_eq!(locate(dir.path(), "folder.toml"), Local::Unsafe);
        std::fs::write(config.join("file.toml"), "x").unwrap();
        assert_eq!(locate(dir.path(), "file.toml/inside.toml"), Local::Unsafe);
        assert_eq!(locate(dir.path(), "file.toml"), file_of("x"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_config_folder_is_never_written_through() {
        let dir = instance();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(
            outside.path(),
            dir.path().join("config/linked"),
        )
        .unwrap();
        assert_eq!(locate(dir.path(), "linked/a.toml"), Local::Unsafe);
        assert!(
            !write_checked(dir.path(), "linked/a.toml", b"x", &Local::Unsafe)
                .unwrap()
        );
        assert!(!outside.path().join("a.toml").exists());
    }
}
