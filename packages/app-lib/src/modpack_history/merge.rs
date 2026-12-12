use super::model::{
    Area, ContentId, ContentItem, FileItem, Mine, NotApplicableReason,
    RecordKind, Snapshot, sha1_hex, short_hash,
};
use super::plan::{
    Choice, Choices, Conflict, ConflictId, DisplayValue, FileResolution,
    MergePlan, NotApplicable, Outcome, PackChange, PlanItem, PlanItemKind,
    PlatformChange, PreviewWarning, YourChange, YourChangeField,
};
use super::text::ConfigFormat;
use super::text::diff3::{Pick, merge3};
use super::text::keys::{self, KeyIndex, is_secret_text};
use super::text::lines::TextLines;
use super::{MAX_CONFLICT_HUNKS, MAX_MERGE_LINES};
use crate::ssh::content::model::file_name;
use std::collections::{BTreeMap, BTreeSet};

enum Scalar<T> {
    Value(T),
    Conflict,
}

fn scalar<T: PartialEq + Copy>(base: T, theirs: T, mine: T) -> Scalar<T> {
    if theirs == base {
        Scalar::Value(mine)
    } else if mine == base || mine == theirs {
        Scalar::Value(theirs)
    } else {
        Scalar::Conflict
    }
}

pub fn conflict_id(target_key: &str, index: usize) -> ConflictId {
    ConflictId(sha1_hex(&format!("{target_key}:{index}")))
}

/// The id of the choice between the user's change and the modpack's value for
/// an item that the update would otherwise leave as the user changed it. It
/// cannot collide with the id of a conflict, whose index is a small number.
pub fn keep_choice_id(target_key: &str) -> ConflictId {
    conflict_id(target_key, usize::MAX)
}

const MAX_SHOWN_SETTINGS: usize = 100;

pub fn plan_merge(
    base: &Snapshot,
    theirs: &Snapshot,
    mine: &Mine,
    choices: &Choices,
) -> MergePlan {
    let theirs = &theirs.carrying_generated_of(base);
    let mut builder = Builder {
        choices,
        plan: MergePlan {
            platform_change: PlatformChange::between(
                &base.version,
                &theirs.version,
            ),
            ..MergePlan::default()
        },
        unchecked_added: 0,
    };
    builder.merge_content(base, theirs, mine);
    builder.merge_files(base, theirs, mine);
    builder.finish()
}

struct Builder<'a> {
    choices: &'a Choices,
    plan: MergePlan,
    unchecked_added: usize,
}

struct ItemSpec {
    area: Area,
    kind: PlanItemKind,
    outcome: Outcome,
    target_key: String,
    path: String,
    key_path: Option<String>,
    label: String,
    base: Option<DisplayValue>,
    theirs: Option<DisplayValue>,
    mine: Option<DisplayValue>,
    dependency: bool,
}

impl ItemSpec {
    fn build(self) -> PlanItem {
        PlanItem {
            id: sha1_hex(&format!("{}:{}", self.target_key, self.kind.code())),
            area: self.area,
            kind: self.kind,
            target_key: self.target_key,
            path: self.path,
            key_path: self.key_path,
            label: self.label,
            base: self.base,
            theirs: self.theirs,
            mine: self.mine,
            outcome: self.outcome,
            record_id: None,
            dependency: self.dependency,
            choice_id: None,
            your_changes: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
enum ConflictField {
    Side,
    Version,
}

impl ConflictField {
    fn index(self) -> usize {
        match self {
            Self::Side => 0,
            Self::Version => 1,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Side => "side",
            Self::Version => "version",
        }
    }
}

fn version_display(item: Option<&ContentItem>) -> Option<DisplayValue> {
    item.map(|item| DisplayValue::optional(item.version_text().as_deref()))
}

fn enabled_name(enabled: bool) -> &'static str {
    if enabled { "enabled" } else { "disabled" }
}

fn flag_change(field: YourChangeField, values: [&str; 3]) -> YourChange {
    let [base, theirs, mine] = values.map(DisplayValue::text);
    YourChange {
        field,
        name: None,
        base,
        theirs,
        mine,
    }
}

fn state_matches(a: &ContentItem, b: &ContentItem) -> bool {
    a.version_token() == b.version_token()
        && a.enabled == b.enabled
        && a.side == b.side
}

fn take_version(result: &mut ContentItem, theirs: &ContentItem) {
    result.path.clone_from(&theirs.path);
    result.version_id.clone_from(&theirs.version_id);
    result.version_label.clone_from(&theirs.version_label);
    result.sha1.clone_from(&theirs.sha1);
    result.sha512.clone_from(&theirs.sha512);
    result.size = theirs.size;
    result.source = theirs.source;
}

fn file_hash(file: Option<&FileItem>) -> Option<&str> {
    file.map(|file| file.sha512.as_str())
}

fn key_value<'a>(index: &'a KeyIndex, key: &str) -> Option<&'a str> {
    index.entries.get(key).map(|entry| entry.value.as_str())
}

fn pick_of(choice: Choice) -> Pick {
    match choice {
        Choice::Mine => Pick::Mine,
        Choice::Theirs => Pick::Theirs,
    }
}

impl Builder<'_> {
    fn choice(&self, id: &ConflictId) -> Choice {
        self.choices.get(id).copied().unwrap_or_default()
    }

    fn merge_content(
        &mut self,
        base: &Snapshot,
        theirs: &Snapshot,
        mine: &Mine,
    ) {
        let available = |map: &BTreeMap<ContentId, ContentItem>,
                         id: &ContentId| {
            map.get(id).filter(|item| !item.unavailable).cloned()
        };
        let ids: BTreeSet<&ContentId> = base
            .content
            .keys()
            .chain(theirs.content.keys())
            .chain(mine.content.keys())
            .collect();
        for id in ids {
            let b = available(&base.content, id);
            let t = available(&theirs.content, id);
            let m = mine.content.get(id).cloned();
            if let (None, None, Some(m)) = (&b, &t, &m)
                && base.content.contains_key(id)
            {
                let still_listed = theirs.content.contains_key(id);
                if !still_listed {
                    self.removed_by_pack(id, m, m);
                }
                continue;
            }
            self.content_item(id, b.as_ref(), t.as_ref(), m.as_ref());
        }
    }

    fn content_spec(
        &self,
        id: &ContentId,
        reference: &ContentItem,
        kind: PlanItemKind,
        outcome: Outcome,
        values: [Option<&ContentItem>; 3],
    ) -> PlanItem {
        ItemSpec {
            area: Area::Content,
            kind,
            outcome,
            target_key: id.target_key(),
            path: reference.path.clone(),
            key_path: None,
            label: reference.label(),
            base: version_display(values[0]),
            theirs: version_display(values[1]),
            mine: version_display(values[2]),
            dependency: reference.dependency,
        }
        .build()
    }

    fn content_item(
        &mut self,
        id: &ContentId,
        base: Option<&ContentItem>,
        theirs: Option<&ContentItem>,
        mine: Option<&ContentItem>,
    ) {
        match (base, theirs, mine) {
            (None, None, None) => {}
            (None, None, Some(m)) => {
                self.plan.content.insert(id.clone(), Some(m.clone()));
                self.unchecked_added += 1;
                let item = self.content_spec(
                    id,
                    m,
                    PlanItemKind::Record(RecordKind::ContentAdded),
                    Outcome::YourChangeKept,
                    [None, None, Some(m)],
                );
                self.plan.kept.push(item);
            }
            (None, Some(t), None) => {
                self.plan.content.insert(id.clone(), Some(t.clone()));
                let item = self.content_spec(
                    id,
                    t,
                    PlanItemKind::Pack(PackChange::Added),
                    Outcome::PackAdded,
                    [None, Some(t), None],
                );
                self.plan.applied.push(item);
            }
            (None, Some(t), Some(m)) => self.both_added(id, t, m),
            (Some(b), None, None) => {
                self.plan.content.insert(id.clone(), None);
                let item = self.content_spec(
                    id,
                    b,
                    PlanItemKind::Record(RecordKind::ContentRemoved),
                    Outcome::Superseded,
                    [Some(b), None, None],
                );
                self.plan.applied.push(item);
            }
            (Some(b), None, Some(m)) => self.removed_by_pack(id, b, m),
            (Some(b), Some(t), None) => self.removed_by_user(id, b, t),
            (Some(b), Some(t), Some(m)) => self.existing_item(id, b, t, m),
        }
    }

    /// The user removed an item that the modpack still has. It stays removed
    /// unless they choose the modpack's item, which brings it back.
    fn removed_by_user(
        &mut self,
        id: &ContentId,
        b: &ContentItem,
        t: &ContentItem,
    ) {
        let choice_id = keep_choice_id(&id.target_key());
        if self.choice(&choice_id) == Choice::Theirs {
            self.plan.content.insert(id.clone(), Some(t.clone()));
            let item = self
                .content_spec(
                    id,
                    t,
                    PlanItemKind::Pack(PackChange::Added),
                    Outcome::PackAdded,
                    [Some(b), Some(t), None],
                )
                .with_choice(choice_id);
            self.plan.applied.push(item);
            return;
        }
        self.plan.content.insert(id.clone(), None);
        let item = self
            .content_spec(
                id,
                b,
                PlanItemKind::Record(RecordKind::ContentRemoved),
                Outcome::YourRemovalKept,
                [Some(b), Some(t), None],
            )
            .with_choice(choice_id);
        self.plan.kept.push(item);
    }

    fn both_added(&mut self, id: &ContentId, t: &ContentItem, m: &ContentItem) {
        let mut result = m.clone();
        take_version(&mut result, t);
        self.plan.content.insert(id.clone(), Some(result));
        let item = self.content_spec(
            id,
            m,
            PlanItemKind::Record(RecordKind::ContentAdded),
            Outcome::Superseded,
            [None, Some(t), Some(m)],
        );
        self.plan.applied.push(item);
    }

    /// Records that the pack and the user both changed one field of an item
    /// and returns the user's pick, which is their own value until they
    /// choose the pack's. The index keeps the conflict id of each field
    /// stable.
    fn field_conflict(
        &mut self,
        id: &ContentId,
        reference: &ContentItem,
        field: ConflictField,
        values: [DisplayValue; 3],
    ) -> Choice {
        let target_key = id.target_key();
        let conflict_id = conflict_id(&target_key, field.index());
        let choice = self.choice(&conflict_id);
        let [base, theirs, mine] = values;
        self.plan.conflicts.push(Conflict {
            id: conflict_id,
            area: Area::Content,
            target_key,
            path: reference.path.clone(),
            key_path: Some(field.name().to_owned()),
            label: reference.label(),
            base,
            theirs,
            mine,
        });
        choice
    }

    fn removed_by_pack(
        &mut self,
        id: &ContentId,
        b: &ContentItem,
        m: &ContentItem,
    ) {
        self.plan.content.insert(id.clone(), None);
        let changes = b.state_changes(m);
        if changes.is_empty() {
            let item = self.content_spec(
                id,
                b,
                PlanItemKind::Pack(PackChange::Removed),
                Outcome::PackRemoved,
                [Some(b), None, Some(m)],
            );
            self.plan.applied.push(item);
            return;
        }
        for change in changes {
            self.plan.not_applicable.push(NotApplicable {
                record_id: None,
                target_key: id.target_key(),
                kind: change.kind,
                label: b.label(),
                path: m.path.clone(),
                key_path: None,
                reason: NotApplicableReason::TargetRemovedByPack,
                before: Some(DisplayValue::text(change.before)),
                after: Some(DisplayValue::text(change.after)),
            });
        }
    }

    fn existing_item(
        &mut self,
        id: &ContentId,
        b: &ContentItem,
        t: &ContentItem,
        m: &ContentItem,
    ) {
        let mut result = m.clone();
        let mut has_conflict = false;
        let mut yours = Vec::new();
        let own_version = match scalar(
            b.version_token(),
            t.version_token(),
            m.version_token(),
        ) {
            Scalar::Value(token) => {
                let own = token != t.version_token();
                if own {
                    yours.push(YourChange {
                        field: YourChangeField::Version,
                        name: None,
                        base: DisplayValue::optional(
                            b.version_text().as_deref(),
                        ),
                        theirs: DisplayValue::optional(
                            t.version_text().as_deref(),
                        ),
                        mine: DisplayValue::optional(
                            m.version_text().as_deref(),
                        ),
                    });
                }
                own
            }
            Scalar::Conflict => {
                has_conflict = true;
                self.field_conflict(
                    id,
                    m,
                    ConflictField::Version,
                    [b, t, m].map(|item| {
                        DisplayValue::optional(item.version_text().as_deref())
                    }),
                ) == Choice::Mine
            }
        };
        if !own_version {
            take_version(&mut result, t);
        }
        if let Scalar::Value(enabled) = scalar(b.enabled, t.enabled, m.enabled)
        {
            result.enabled = enabled;
            if enabled != t.enabled {
                yours.push(flag_change(
                    YourChangeField::Enabled,
                    [b, t, m].map(|item| enabled_name(item.enabled)),
                ));
            }
        }
        match scalar(b.side, t.side, m.side) {
            Scalar::Value(side) => {
                result.side = side;
                if side != t.side {
                    yours.push(flag_change(
                        YourChangeField::Side,
                        [b, t, m].map(|item| item.side.as_str()),
                    ));
                }
            }
            Scalar::Conflict => {
                has_conflict = true;
                if self.field_conflict(
                    id,
                    m,
                    ConflictField::Side,
                    [b, t, m].map(|item| {
                        DisplayValue::optional(Some(item.side.as_str()))
                    }),
                ) == Choice::Theirs
                {
                    result.side = t.side;
                }
            }
        }

        let choice_id = keep_choice_id(&id.target_key());
        if !yours.is_empty() && self.choice(&choice_id) == Choice::Theirs {
            for change in &yours {
                match change.field {
                    YourChangeField::Version => take_version(&mut result, t),
                    YourChangeField::Enabled => result.enabled = t.enabled,
                    YourChangeField::Side => result.side = t.side,
                    YourChangeField::Setting => {}
                }
            }
        }

        let changes_mine = !state_matches(&result, m);
        let outcome_is_pure = state_matches(&result, t);
        self.plan.content.insert(id.clone(), Some(result));
        if changes_mine {
            let outcome = if outcome_is_pure {
                Outcome::PackUpdated
            } else {
                Outcome::YourChangeReapplied
            };
            let mut item = self
                .content_spec(
                    id,
                    t,
                    PlanItemKind::Pack(PackChange::Updated),
                    outcome,
                    [Some(b), Some(t), Some(m)],
                )
                .with_your_changes(yours.clone());
            if !yours.is_empty() {
                item = item.with_choice(choice_id);
            }
            self.plan.applied.push(item);
            return;
        }
        if has_conflict || !state_matches(m, t) {
            return;
        }
        let Some(change) = b.state_changes(t).first().copied() else {
            return;
        };
        let item = self.content_spec(
            id,
            m,
            PlanItemKind::Record(change.kind),
            Outcome::Superseded,
            [Some(b), Some(t), Some(m)],
        );
        self.plan.applied.push(item);
    }

    fn merge_files(&mut self, base: &Snapshot, theirs: &Snapshot, mine: &Mine) {
        let paths: BTreeSet<&String> = base
            .files
            .keys()
            .chain(theirs.files.keys())
            .chain(mine.files.keys())
            .collect();
        for path in paths {
            self.file(
                path,
                base.files.get(path),
                theirs.files.get(path),
                mine.files.get(path),
            );
        }
    }

    fn file_spec(
        &self,
        path: &str,
        area: Area,
        kind: PlanItemKind,
        outcome: Outcome,
    ) -> PlanItem {
        ItemSpec {
            area,
            kind,
            outcome,
            target_key: format!("file:{path}"),
            path: path.to_owned(),
            key_path: None,
            label: file_name(path).to_owned(),
            base: None,
            theirs: None,
            mine: None,
            dependency: false,
        }
        .build()
    }

    fn file_record_kind(
        base: Option<&FileItem>,
        mine: Option<&FileItem>,
    ) -> RecordKind {
        if mine.is_none() {
            RecordKind::FileRemoved
        } else if base.is_none() {
            RecordKind::FileAdded
        } else {
            RecordKind::FileEdited
        }
    }

    fn file(
        &mut self,
        path: &str,
        base: Option<&FileItem>,
        theirs: Option<&FileItem>,
        mine: Option<&FileItem>,
    ) {
        let (bh, th, mh) =
            (file_hash(base), file_hash(theirs), file_hash(mine));
        if bh == th && th == mh {
            return;
        }
        if th == bh {
            self.user_changed_file(path, base, theirs, mine);
            return;
        }
        if mh == bh {
            let (resolution, change, outcome) = match (base, theirs) {
                (_, None) => (
                    FileResolution::Remove,
                    PackChange::Removed,
                    Outcome::PackRemoved,
                ),
                (None, Some(_)) => (
                    FileResolution::Pack,
                    PackChange::Added,
                    Outcome::PackAdded,
                ),
                (Some(_), Some(_)) => (
                    FileResolution::Pack,
                    PackChange::Updated,
                    Outcome::PackUpdated,
                ),
            };
            self.plan.files.insert(path.to_owned(), resolution);
            let item = self.file_spec(
                path,
                Area::File,
                PlanItemKind::Pack(change),
                outcome,
            );
            self.plan.applied.push(item);
            return;
        }
        if mh == th {
            self.plan
                .files
                .insert(path.to_owned(), FileResolution::Keep);
            let kind = Self::file_record_kind(base, mine);
            let item = self.file_spec(
                path,
                Area::File,
                PlanItemKind::Record(kind),
                Outcome::Superseded,
            );
            self.plan.applied.push(item);
            return;
        }
        match (base, theirs, mine) {
            (Some(_), None, Some(_)) => {
                self.plan
                    .files
                    .insert(path.to_owned(), FileResolution::Keep);
                let item = self.file_spec(
                    path,
                    Area::File,
                    PlanItemKind::Record(RecordKind::FileAdded),
                    Outcome::YourChangeKept,
                );
                self.plan.kept.push(item);
            }
            (_, Some(t), Some(m)) => self.both_changed_file(path, base, t, m),
            (_, Some(t), None) => {
                let choice =
                    self.whole_file_conflict(path, base, Some(t), None);
                let resolution = match choice {
                    Choice::Mine => FileResolution::Keep,
                    Choice::Theirs => FileResolution::Pack,
                };
                self.plan.files.insert(path.to_owned(), resolution);
            }
            _ => {}
        }
    }

    /// The user changed a file that the modpack leaves as it was. The file
    /// stays as they changed it unless they choose the modpack's file, which
    /// the pack still has when it is one of its own files.
    fn user_changed_file(
        &mut self,
        path: &str,
        base: Option<&FileItem>,
        theirs: Option<&FileItem>,
        mine: Option<&FileItem>,
    ) {
        let kind = Self::file_record_kind(base, mine);
        let from_pack = |file: Option<&FileItem>| {
            file.is_some_and(|file| file.origin.is_pack())
        };
        let alternative = from_pack(base) && from_pack(theirs);
        let choice_id =
            alternative.then(|| keep_choice_id(&format!("file:{path}")));
        let theirs_chosen = choice_id
            .as_ref()
            .is_some_and(|id| self.choice(id) == Choice::Theirs);
        if theirs_chosen {
            self.plan
                .files
                .insert(path.to_owned(), FileResolution::Pack);
            let (change, outcome) = if mine.is_none() {
                (PackChange::Added, Outcome::PackAdded)
            } else {
                (PackChange::Updated, Outcome::PackUpdated)
            };
            let mut item = self.file_spec(
                path,
                Area::File,
                PlanItemKind::Pack(change),
                outcome,
            );
            item.choice_id = choice_id;
            self.plan.applied.push(item);
            return;
        }
        self.plan
            .files
            .insert(path.to_owned(), FileResolution::Keep);
        let outcome = if mine.is_none() {
            Outcome::YourRemovalKept
        } else {
            Outcome::YourChangeKept
        };
        let mut item = self.file_spec(
            path,
            Area::File,
            PlanItemKind::Record(kind),
            outcome,
        );
        item.choice_id = choice_id;
        if let (Some(base), Some(mine)) = (base, mine) {
            item.your_changes = setting_changes(path, base, mine);
        }
        self.plan.kept.push(item);
    }

    fn both_changed_file(
        &mut self,
        path: &str,
        base: Option<&FileItem>,
        theirs: &FileItem,
        mine: &FileItem,
    ) {
        let texts = (
            base.map_or(Some(""), |file| file.text.as_deref()),
            theirs.text.as_deref(),
            mine.text.as_deref(),
        );
        if let (Some(base_text), Some(theirs_text), Some(mine_text)) = texts {
            let base_text = base.map(|_| base_text);
            if let TextMerge::Done {
                resolution,
                conflicts,
                items,
            } = self.text_merge(path, base_text, theirs_text, mine_text)
            {
                self.plan.files.insert(path.to_owned(), resolution);
                self.plan.conflicts.extend(conflicts);
                self.plan.applied.extend(items);
                return;
            }
        }
        let choice =
            self.whole_file_conflict(path, base, Some(theirs), Some(mine));
        let resolution = match choice {
            Choice::Mine => FileResolution::Keep,
            Choice::Theirs => FileResolution::Pack,
        };
        self.plan.files.insert(path.to_owned(), resolution);
    }

    fn whole_file_conflict(
        &mut self,
        path: &str,
        base: Option<&FileItem>,
        theirs: Option<&FileItem>,
        mine: Option<&FileItem>,
    ) -> Choice {
        let target_key = format!("file:{path}");
        let id = conflict_id(&target_key, 0);
        let secret = is_secret_text(path)
            || [base, theirs, mine]
                .into_iter()
                .flatten()
                .filter_map(|file| file.text.as_deref())
                .any(|text| text.lines().any(is_secret_text));
        let show = |file: Option<&FileItem>| -> DisplayValue {
            match file {
                None => DisplayValue::absent(),
                Some(_) if secret => DisplayValue::masked(),
                Some(file) => match &file.text {
                    Some(text) => DisplayValue::text(text),
                    None => DisplayValue::text(&format!(
                        "{} bytes, {}",
                        file.size,
                        short_hash(&file.sha512)
                    )),
                },
            }
        };
        let choice = self.choice(&id);
        self.plan.conflicts.push(Conflict {
            id,
            area: Area::File,
            target_key,
            path: path.to_owned(),
            key_path: None,
            label: file_name(path).to_owned(),
            base: show(base),
            theirs: show(theirs),
            mine: show(mine),
        });
        choice
    }

    fn text_merge(
        &self,
        path: &str,
        base: Option<&str>,
        theirs: &str,
        mine: &str,
    ) -> TextMerge {
        let Some(format) = ConfigFormat::detect(path) else {
            return TextMerge::Whole;
        };
        let base_lines = TextLines::parse(base.unwrap_or(""));
        let theirs_lines = TextLines::parse(theirs);
        let mine_lines = TextLines::parse(mine);
        if [&base_lines, &theirs_lines, &mine_lines]
            .iter()
            .any(|lines| lines.lines.len() > MAX_MERGE_LINES)
        {
            return TextMerge::Whole;
        }
        let Ok(merged) =
            merge3(&base_lines.lines, &theirs_lines.lines, &mine_lines.lines)
        else {
            return TextMerge::Whole;
        };
        let hunks = merged.hunks();
        if hunks.len() > MAX_CONFLICT_HUNKS {
            return TextMerge::Whole;
        }
        let target_key = format!("file:{path}");
        let lines = merged.resolve(|index| {
            pick_of(self.choice(&conflict_id(&target_key, index)))
        });
        let rendered = mine_lines.with_lines(lines.clone()).render();

        let indexes = KeyIndexes::build(format, base, theirs, mine);
        let mut key_items = Vec::new();
        if let Some(indexes) = &indexes {
            let states = key_states(indexes);
            let Some(actual) = keys::index(format, &rendered) else {
                return TextMerge::Whole;
            };
            if !states_match(&states, &actual.values()) {
                return TextMerge::Whole;
            }
            key_items =
                states.iter().filter_map(|state| state.item(path)).collect();
        }

        let conflicts = hunks
            .iter()
            .map(|hunk| {
                let id = conflict_id(&target_key, hunk.index);
                hunk_conflict(path, &target_key, id, hunk, indexes.as_ref())
            })
            .collect::<Vec<_>>();

        let same_style = theirs_lines.ending == mine_lines.ending
            && theirs_lines.bom == mine_lines.bom
            && theirs_lines.trailing_newline == mine_lines.trailing_newline;
        let resolution = if lines == mine_lines.lines {
            FileResolution::Keep
        } else if lines == theirs_lines.lines && same_style {
            FileResolution::Pack
        } else {
            FileResolution::Write { text: rendered }
        };

        let area = if indexes.is_some() {
            Area::Config
        } else {
            Area::File
        };
        let mut items = Vec::new();
        if resolution == FileResolution::Keep {
            if conflicts.is_empty()
                && base.is_some()
                && theirs_lines.lines != base_lines.lines
            {
                items.push(self.file_spec(
                    path,
                    area,
                    PlanItemKind::Record(RecordKind::FileEdited),
                    Outcome::Superseded,
                ));
            }
        } else if key_items.is_empty() {
            items.push(self.file_spec(
                path,
                area,
                PlanItemKind::Pack(PackChange::Updated),
                Outcome::PackUpdated,
            ));
        } else {
            items = key_items;
        }
        TextMerge::Done {
            resolution,
            conflicts,
            items,
        }
    }

    fn finish(mut self) -> MergePlan {
        if self.unchecked_added > 0
            && self.plan.platform_change.changes_game_or_loader()
        {
            self.plan.warnings.push(PreviewWarning::UncheckedAdded {
                count: self.unchecked_added,
            });
        }
        self.plan
    }
}

enum TextMerge {
    Whole,
    Done {
        resolution: FileResolution,
        conflicts: Vec<Conflict>,
        items: Vec<PlanItem>,
    },
}

struct KeyIndexes {
    base: KeyIndex,
    theirs: KeyIndex,
    mine: KeyIndex,
}

impl KeyIndexes {
    fn build(
        format: ConfigFormat,
        base: Option<&str>,
        theirs: &str,
        mine: &str,
    ) -> Option<Self> {
        if !format.is_structured() {
            return None;
        }
        let base_index = match base {
            Some(text) => keys::index(format, text)?,
            None => KeyIndex::default(),
        };
        Some(Self {
            base: base_index,
            theirs: keys::index(format, theirs)?,
            mine: keys::index(format, mine)?,
        })
    }
}

/// The settings of a structured config file that the user changed, when they
/// are few enough to list.
fn setting_changes(
    path: &str,
    base: &FileItem,
    mine: &FileItem,
) -> Vec<YourChange> {
    let (Some(base_text), Some(mine_text), Some(format)) = (
        base.text.as_deref(),
        mine.text.as_deref(),
        ConfigFormat::detect(path),
    ) else {
        return Vec::new();
    };
    let Some(indexes) =
        KeyIndexes::build(format, Some(base_text), base_text, mine_text)
    else {
        return Vec::new();
    };
    let before = indexes.base.values();
    let after = indexes.mine.values();
    let keys: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let changes: Vec<YourChange> = keys
        .into_iter()
        .filter(|key| before.get(*key) != after.get(*key))
        .map(|key| {
            let base =
                DisplayValue::for_key(key, before.get(key).map(String::as_str));
            YourChange {
                field: YourChangeField::Setting,
                name: Some(key.clone()),
                theirs: base.clone(),
                base,
                mine: DisplayValue::for_key(
                    key,
                    after.get(key).map(String::as_str),
                ),
            }
        })
        .collect();
    if changes.len() > MAX_SHOWN_SETTINGS {
        return Vec::new();
    }
    changes
}

struct KeyState {
    key: String,
    base: Option<String>,
    theirs: Option<String>,
    mine: Option<String>,
    resolved: Option<Option<String>>,
}

impl KeyState {
    fn item(&self, path: &str) -> Option<PlanItem> {
        let resolved = self.resolved.as_ref()?;
        let (kind, outcome) = if *resolved != self.mine {
            match (&self.mine, resolved) {
                (None, _) => {
                    (PlanItemKind::Pack(PackChange::Added), Outcome::PackAdded)
                }
                (_, None) => (
                    PlanItemKind::Pack(PackChange::Removed),
                    Outcome::PackRemoved,
                ),
                _ => (
                    PlanItemKind::Pack(PackChange::Updated),
                    Outcome::PackUpdated,
                ),
            }
        } else if self.theirs != self.base && self.mine == self.theirs {
            (
                PlanItemKind::Record(RecordKind::ConfigKeyChanged),
                Outcome::Superseded,
            )
        } else {
            return None;
        };
        let show = |value: &Option<String>| {
            Some(DisplayValue::for_key(&self.key, value.as_deref()))
        };
        Some(
            ItemSpec {
                area: Area::Config,
                kind,
                outcome,
                target_key: format!("config:{path}#{}", self.key),
                path: path.to_owned(),
                key_path: Some(self.key.clone()),
                label: self.key.clone(),
                base: show(&self.base),
                theirs: show(&self.theirs),
                mine: show(&self.mine),
                dependency: false,
            }
            .build(),
        )
    }
}

fn key_states(indexes: &KeyIndexes) -> Vec<KeyState> {
    let base = indexes.base.values();
    let theirs = indexes.theirs.values();
    let mine = indexes.mine.values();
    let keys: BTreeSet<&String> = base
        .keys()
        .chain(theirs.keys())
        .chain(mine.keys())
        .collect();
    keys.into_iter()
        .map(|key| {
            let b = base.get(key).map(String::as_str);
            let t = theirs.get(key).map(String::as_str);
            let m = mine.get(key).map(String::as_str);
            let resolved = match scalar(b, t, m) {
                Scalar::Value(value) => Some(value.map(str::to_owned)),
                Scalar::Conflict => None,
            };
            KeyState {
                key: key.clone(),
                base: b.map(str::to_owned),
                theirs: t.map(str::to_owned),
                mine: m.map(str::to_owned),
                resolved,
            }
        })
        .collect()
}

fn states_match(
    states: &[KeyState],
    actual: &BTreeMap<String, String>,
) -> bool {
    let known: BTreeSet<&str> =
        states.iter().map(|state| state.key.as_str()).collect();
    if actual.keys().any(|key| !known.contains(key.as_str())) {
        return false;
    }
    states.iter().all(|state| {
        let found = actual.get(&state.key);
        match &state.resolved {
            Some(expected) => found == expected.as_ref(),
            None => {
                found == state.mine.as_ref() || found == state.theirs.as_ref()
            }
        }
    })
}

fn hunk_conflict(
    path: &str,
    target_key: &str,
    id: ConflictId,
    hunk: &super::text::diff3::Hunk,
    indexes: Option<&KeyIndexes>,
) -> Conflict {
    let mut labelled: BTreeSet<String> = BTreeSet::new();
    if let Some(indexes) = indexes {
        labelled.extend(
            indexes
                .base
                .keys_touching(&hunk.base)
                .into_iter()
                .chain(indexes.theirs.keys_touching(&hunk.theirs))
                .chain(indexes.mine.keys_touching(&hunk.mine))
                .map(str::to_owned),
        );
    }
    let label = if labelled.is_empty() {
        let end = hunk.base.end.max(hunk.base.start + 1);
        format!("{} lines {}-{}", file_name(path), hunk.base.start + 1, end)
    } else {
        labelled.iter().cloned().collect::<Vec<_>>().join(", ")
    };
    let key_path = if labelled.len() == 1 {
        labelled.iter().next().cloned()
    } else {
        None
    };
    let secret = labelled.iter().any(|key| is_secret_text(key))
        || [&hunk.base_lines, &hunk.theirs_lines, &hunk.mine_lines]
            .iter()
            .any(|lines| lines.iter().any(|line| is_secret_text(line)));
    let single_key_values = key_path.as_ref().and_then(|key| {
        let indexes = indexes?;
        Some((
            DisplayValue::optional(key_value(&indexes.base, key)),
            DisplayValue::optional(key_value(&indexes.theirs, key)),
            DisplayValue::optional(key_value(&indexes.mine, key)),
        ))
    });
    let joined = |lines: &[String]| DisplayValue::text(&lines.join("\n"));
    let (base, theirs, mine) = if secret {
        (
            DisplayValue::masked(),
            DisplayValue::masked(),
            DisplayValue::masked(),
        )
    } else if let Some(values) = single_key_values {
        values
    } else {
        (
            joined(&hunk.base_lines),
            joined(&hunk.theirs_lines),
            joined(&hunk.mine_lines),
        )
    };
    Conflict {
        id,
        area: if indexes.is_some() {
            Area::Config
        } else {
            Area::File
        },
        target_key: target_key.to_owned(),
        path: path.to_owned(),
        key_path,
        label,
        base,
        theirs,
        mine,
    }
}

#[cfg(test)]
mod tests;
