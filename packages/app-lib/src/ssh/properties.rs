//! Reading and patching `server.properties`, which uses the Java properties
//! format, without disturbing what the user wrote.
//!
//! The file is kept as a list of lines. Only an entry whose value changes is
//! rewritten; comments, blank lines, key order, unknown keys, line endings
//! and every untouched entry stay exactly as they were.
use crate::ssh::validation::invalid;
use rand::distr::{Alphanumeric, SampleString};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;

/// The properties the hosting panel shows as fields of their own. Their
/// names use underscores where `server.properties` uses dashes.
const KNOWN_KEYS: [&str; 25] = [
    "allow_cheats",
    "allow_flight",
    "difficulty",
    "enforce_whitelist",
    "force_gamemode",
    "gamemode",
    "generate_structures",
    "generator_settings",
    "hardcore",
    "level_seed",
    "level_type",
    "max_players",
    "max_tick_time",
    "motd",
    "pause_when_empty_seconds",
    "player_idle_timeout",
    "require_resource_pack",
    "resource_pack",
    "resource_pack_id",
    "resource_pack_sha1",
    "simulation_distance",
    "spawn_protection",
    "sync_chunk_writes",
    "view_distance",
    "white_list",
];

const MAX_KEY_LEN: usize = 256;

const RCON_PASSWORD_LEN: usize = 24;

fn is_known(name: &str) -> bool {
    KNOWN_KEYS.contains(&name)
}

fn is_blank(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\x0c')
}

/// The properties of a server, in the shape the hosting panel uses: the
/// known ones by their underscore names, and every other key as written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ServerProperties {
    pub known: BTreeMap<String, String>,
    pub custom: BTreeMap<String, String>,
}

/// Changes to apply. A value of `None` removes the property.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PropertiesPatch {
    #[serde(default)]
    pub known: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub custom: BTreeMap<String, Option<String>>,
}

struct Entry {
    key: String,
    value: String,
    /// Where the value starts in the line, when the line is a single
    /// physical line that has a separator after its key.
    value_start: Option<usize>,
}

struct Line {
    /// The line without its terminator. A continued entry holds all of its
    /// physical lines, terminators included.
    text: String,
    terminator: String,
    entry: Option<Entry>,
}

pub struct PropertiesFile {
    lines: Vec<Line>,
    newline: String,
}

pub(crate) struct IndexedEntry {
    pub key: String,
    pub value: String,
    pub lines: std::ops::Range<usize>,
}

fn count_terminators(text: &str) -> usize {
    let bytes = text.as_bytes();
    bytes
        .iter()
        .enumerate()
        .filter(|(index, byte)| match byte {
            b'\n' => true,
            b'\r' => bytes.get(index + 1) != Some(&b'\n'),
            _ => false,
        })
        .count()
}

impl PropertiesFile {
    pub fn parse(text: &str) -> Self {
        let physical = split_physical_lines(text);
        let newline = physical
            .iter()
            .find(|(_, terminator)| !terminator.is_empty())
            .map_or("\n", |(_, terminator)| *terminator)
            .to_owned();

        let mut lines = Vec::new();
        let mut index = 0;
        while index < physical.len() {
            let (first, first_terminator) = physical[index];
            index += 1;
            let mut text = first.to_owned();
            let mut terminator = first_terminator.to_owned();
            let is_entry = !is_comment_or_blank(first);
            if is_entry {
                while ends_with_odd_backslashes(&text)
                    && !terminator.is_empty()
                    && index < physical.len()
                {
                    text.push_str(&terminator);
                    let (next, next_terminator) = physical[index];
                    index += 1;
                    text.push_str(next);
                    terminator = next_terminator.to_owned();
                }
            }
            let entry = is_entry.then(|| parse_entry(&text));
            lines.push(Line {
                text,
                terminator,
                entry,
            });
        }
        Self { lines, newline }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines
            .iter()
            .rev()
            .filter_map(|line| line.entry.as_ref())
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.as_str())
    }

    /// The patch that turns RCON on with a new random password, or `None`
    /// when the file already has a password, which is then left as the user
    /// or the pack set it.
    pub fn rcon_setup(&self) -> Option<PropertiesPatch> {
        if self
            .get("rcon.password")
            .is_some_and(|password| !password.is_empty())
        {
            return None;
        }
        Some(PropertiesPatch {
            known: BTreeMap::new(),
            custom: BTreeMap::from([
                ("enable-rcon".to_owned(), Some("true".to_owned())),
                ("rcon.password".to_owned(), Some(random_rcon_password())),
            ]),
        })
    }

    /// Splits the entries into the panel's known and custom properties. A
    /// key that appears twice has its last value, as Java reads it.
    pub fn to_server_properties(&self) -> ServerProperties {
        let mut properties = ServerProperties::default();
        for entry in self.lines.iter().filter_map(|line| line.entry.as_ref()) {
            let name = entry.key.replace('-', "_");
            if is_known(&name) {
                properties.known.insert(name, entry.value.clone());
            } else {
                properties
                    .custom
                    .insert(entry.key.clone(), entry.value.clone());
            }
        }
        properties
    }

    /// Applies `patch`, validating it first so that nothing changes when
    /// any part of it is invalid.
    pub fn apply(&mut self, patch: &PropertiesPatch) -> crate::Result<()> {
        let mut changes = Vec::new();
        for (name, value) in &patch.known {
            if !is_known(name) {
                return Err(invalid("property", "is not a known property"));
            }
            changes.push((self.file_key_for_known(name), value.as_deref()));
        }
        for (key, value) in &patch.custom {
            validate_key(key)?;
            changes.push((key.clone(), value.as_deref()));
        }
        for (key, value) in changes {
            match value {
                Some(value) => self.set(&key, value),
                None => self.remove(&key),
            }
        }
        Ok(())
    }

    /// The key a known property is stored under: the dashed name unless
    /// the file already uses the underscore spelling.
    fn file_key_for_known(&self, name: &str) -> String {
        let dashed = name.replace('_', "-");
        if self.get(&dashed).is_none() && self.get(name).is_some() {
            name.to_owned()
        } else {
            dashed
        }
    }

    /// Sets `key`, rewriting its last occurrence or adding it at the end.
    fn set(&mut self, key: &str, value: &str) {
        let existing = self.lines.iter().rposition(|line| {
            line.entry.as_ref().is_some_and(|entry| entry.key == key)
        });
        let Some(index) = existing else {
            self.append(key, value);
            return;
        };

        let line = &mut self.lines[index];
        let entry = line.entry.as_mut().expect("the line is an entry");
        if entry.value == value {
            return;
        }
        let prefix = match entry.value_start {
            Some(start) => line.text[..start].to_owned(),
            None => format!("{}=", escape(key, true)),
        };
        line.text = format!("{prefix}{}", escape(value, false));
        entry.value = value.to_owned();
        entry.value_start = Some(prefix.len());
    }

    /// Removes every occurrence of `key`.
    fn remove(&mut self, key: &str) {
        self.lines.retain(|line| {
            line.entry.as_ref().is_none_or(|entry| entry.key != key)
        });
    }

    fn append(&mut self, key: &str, value: &str) {
        if let Some(last) = self.lines.last_mut()
            && last.terminator.is_empty()
        {
            last.terminator.clone_from(&self.newline);
        }
        let prefix = format!("{}=", escape(key, true));
        let text = format!("{prefix}{}", escape(value, false));
        self.lines.push(Line {
            entry: Some(Entry {
                key: key.to_owned(),
                value: value.to_owned(),
                value_start: Some(prefix.len()),
            }),
            text,
            terminator: self.newline.clone(),
        });
    }

    pub(crate) fn indexed_entries(&self) -> Vec<IndexedEntry> {
        let mut first_line = 0;
        let mut entries = Vec::new();
        for line in &self.lines {
            let physical = 1 + count_terminators(&line.text);
            if let Some(entry) = &line.entry {
                entries.push(IndexedEntry {
                    key: entry.key.clone(),
                    value: entry.value.clone(),
                    lines: first_line..first_line + physical,
                });
            }
            first_line += physical;
        }
        entries
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            text.push_str(&line.text);
            text.push_str(&line.terminator);
        }
        text
    }
}

/// A password of letters and digits from the system's secure random source,
/// which is safe to write to a properties file without escaping.
fn random_rcon_password() -> String {
    Alphanumeric.sample_string(&mut rand::rng(), RCON_PASSWORD_LEN)
}

fn validate_key(key: &str) -> crate::Result<()> {
    if key.is_empty() {
        return Err(invalid("property name", "must not be empty"));
    }
    if key.len() > MAX_KEY_LEN || key.chars().any(char::is_control) {
        return Err(invalid("property name", "is not a valid name"));
    }
    Ok(())
}

fn split_physical_lines(text: &str) -> Vec<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        let terminator_len = match bytes[index] {
            b'\n' => 1,
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => {
                index += 1;
                continue;
            }
        };
        lines.push((&text[start..index], &text[index..index + terminator_len]));
        index += terminator_len;
        start = index;
    }
    if start < text.len() {
        lines.push((&text[start..], ""));
    }
    lines
}

fn is_comment_or_blank(line: &str) -> bool {
    match line.trim_start_matches(is_blank).chars().next() {
        None => true,
        Some(first) => first == '#' || first == '!',
    }
}

fn ends_with_odd_backslashes(text: &str) -> bool {
    text.bytes().rev().take_while(|byte| *byte == b'\\').count() % 2 == 1
}

fn parse_entry(text: &str) -> Entry {
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let at = |index: usize| characters.get(index).map(|(_, c)| *c);
    let mut index = 0;
    while at(index).is_some_and(is_blank) {
        index += 1;
    }

    let mut key = Vec::new();
    while let Some(character) = at(index) {
        if character == '\\' {
            index = read_escape(&characters, index + 1, &mut key);
        } else if character == '=' || character == ':' || is_blank(character) {
            break;
        } else {
            push_char(&mut key, character);
            index += 1;
        }
    }

    while at(index).is_some_and(is_blank) {
        index += 1;
    }
    let has_separator = matches!(at(index), Some('=' | ':'));
    if has_separator {
        index += 1;
        while at(index).is_some_and(is_blank) {
            index += 1;
        }
    }
    let value_start_byte =
        characters.get(index).map_or(text.len(), |(b, _)| *b);

    let mut value = Vec::new();
    while let Some(character) = at(index) {
        if character == '\\' {
            index = read_escape(&characters, index + 1, &mut value);
        } else {
            push_char(&mut value, character);
            index += 1;
        }
    }

    let single_line = !text.contains(['\n', '\r']);
    Entry {
        key: String::from_utf16_lossy(&key),
        value: String::from_utf16_lossy(&value),
        value_start: (single_line && has_separator).then_some(value_start_byte),
    }
}

fn push_char(out: &mut Vec<u16>, character: char) {
    let mut buffer = [0_u16; 2];
    out.extend_from_slice(character.encode_utf16(&mut buffer));
}

/// Decodes the escape that follows a backslash at `index - 1` and returns
/// the index after it.
fn read_escape(
    characters: &[(usize, char)],
    index: usize,
    out: &mut Vec<u16>,
) -> usize {
    let at = |index: usize| characters.get(index).map(|(_, c)| *c);
    let Some(character) = at(index) else {
        return index;
    };
    match character {
        't' => {
            out.push(u16::from(b'\t'));
            index + 1
        }
        'n' => {
            out.push(u16::from(b'\n'));
            index + 1
        }
        'r' => {
            out.push(u16::from(b'\r'));
            index + 1
        }
        'f' => {
            out.push(0x0c);
            index + 1
        }
        'u' => {
            let digits: String = (index + 1..index + 5)
                .filter_map(at)
                .take_while(char::is_ascii_hexdigit)
                .collect();
            match (digits.len() == 4)
                .then(|| u16::from_str_radix(&digits, 16).ok())
                .flatten()
            {
                Some(unit) => {
                    out.push(unit);
                    index + 5
                }
                None => {
                    out.push(u16::from(b'u'));
                    index + 1
                }
            }
        }
        '\n' | '\r' => {
            let mut next = index + 1;
            if character == '\r' && at(next) == Some('\n') {
                next += 1;
            }
            while at(next).is_some_and(is_blank) {
                next += 1;
            }
            next
        }
        other => {
            push_char(out, other);
            index + 1
        }
    }
}

/// Escapes a key or value the way `java.util.Properties` does, so that
/// Minecraft reads back exactly what the user typed. Non-ASCII characters
/// become `\uXXXX`, which is valid whatever encoding the server reads with.
fn escape(text: &str, is_key: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, character) in text.chars().enumerate() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\x0c' => out.push_str("\\f"),
            ' ' if index == 0 || is_key => out.push_str("\\ "),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(character);
            }
            character if (' '..='~').contains(&character) => {
                out.push(character);
            }
            character => {
                let mut buffer = [0_u16; 2];
                for unit in character.encode_utf16(&mut buffer) {
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "#Minecraft server properties\n#Sat Nov 07 12:00:00 UTC 2026\nallow-flight=false\nmax-players=20\nmotd=A Minecraft Server\nserver-port=25565\n\nwhite-list=false\n";

    fn parsed(text: &str) -> ServerProperties {
        PropertiesFile::parse(text).to_server_properties()
    }

    fn patch(
        known: &[(&str, Option<&str>)],
        custom: &[(&str, Option<&str>)],
    ) -> PropertiesPatch {
        let owned = |pairs: &[(&str, Option<&str>)]| {
            pairs
                .iter()
                .map(|(key, value)| {
                    ((*key).to_owned(), value.map(str::to_owned))
                })
                .collect()
        };
        PropertiesPatch {
            known: owned(known),
            custom: owned(custom),
        }
    }

    fn apply(text: &str, patch: &PropertiesPatch) -> String {
        let mut file = PropertiesFile::parse(text);
        file.apply(patch).unwrap();
        file.to_text()
    }

    #[test]
    fn splits_known_and_custom_properties() {
        let properties = parsed(SAMPLE);
        assert_eq!(properties.known["allow_flight"], "false");
        assert_eq!(properties.known["max_players"], "20");
        assert_eq!(properties.known["motd"], "A Minecraft Server");
        assert_eq!(properties.known["white_list"], "false");
        assert_eq!(properties.custom["server-port"], "25565");
        assert_eq!(properties.known.len(), 4);
        assert_eq!(properties.custom.len(), 1);
    }

    #[test]
    fn an_unchanged_file_round_trips_byte_for_byte() {
        for text in [
            SAMPLE,
            "a=1\r\nb=2\r\n",
            "a=1\rb=2\r",
            "a=1\nb=2",
            "  # indented comment\n\n  key  =  spaced value  \nkey2 : colon\nkey3 value\n",
            "multi=one \\\n    two \\\n  three\nafter=1\n",
            "",
            "\n\n",
        ] {
            assert_eq!(PropertiesFile::parse(text).to_text(), text);
        }
    }

    #[test]
    fn patches_only_the_changed_keys() {
        let result = apply(SAMPLE, &patch(&[("max_players", Some("50"))], &[]));
        assert_eq!(result, SAMPLE.replace("max-players=20", "max-players=50"));
    }

    #[test]
    fn keeps_the_original_key_spelling_and_separator() {
        let result = apply(
            "motd   =   old\nview-distance:10\n",
            &patch(
                &[("motd", Some("new")), ("view_distance", Some("12"))],
                &[],
            ),
        );
        assert_eq!(result, "motd   =   new\nview-distance:12\n");
    }

    #[test]
    fn writes_crlf_files_with_crlf() {
        let result = apply(
            "a=1\r\nb=2\r\n",
            &patch(&[("motd", Some("hi"))], &[("c", Some("3"))]),
        );
        assert_eq!(result, "a=1\r\nb=2\r\nmotd=hi\r\nc=3\r\n");
    }

    #[test]
    fn appends_after_a_missing_final_newline() {
        let result = apply("a=1", &patch(&[("motd", Some("hi"))], &[]));
        assert_eq!(result, "a=1\nmotd=hi\n");
    }

    #[test]
    fn removes_properties_set_to_null() {
        let result = apply(
            "a=1\nb=2\nc=3\n",
            &patch(&[], &[("b", None), ("missing", None)]),
        );
        assert_eq!(result, "a=1\nc=3\n");
    }

    #[test]
    fn unescapes_java_properties_syntax() {
        let properties = parsed(
            "resource-pack=https\\://example.com/a\\=b\nmotd=\\u00A7aHi\\u00e9 \\\\ \\u0041\nlevel-seed=\\ lead\n",
        );
        assert_eq!(
            properties.known["resource_pack"],
            "https://example.com/a=b"
        );
        assert_eq!(properties.known["motd"], "\u{a7}aHi\u{e9} \\ A");
        assert_eq!(properties.known["level_seed"], " lead");
    }

    #[test]
    fn reads_continued_values() {
        let properties =
            parsed("motd=one \\\n    two\\\n  three\nview-distance=10\n");
        assert_eq!(properties.known["motd"], "one twothree");
        assert_eq!(properties.known["view_distance"], "10");
    }

    #[test]
    fn rewrites_a_continued_entry_as_one_line() {
        let result = apply(
            "motd=one \\\n    two\nview-distance=10\n",
            &patch(&[("motd", Some("new"))], &[]),
        );
        assert_eq!(result, "motd=new\nview-distance=10\n");
    }

    #[test]
    fn escapes_what_java_escapes() {
        let result = apply(
            "",
            &patch(
                &[("motd", Some("\u{a7}aA:b=c #d\\e \u{e9}\u{1f600}"))],
                &[("key with space", Some(" x"))],
            ),
        );
        assert_eq!(
            result,
            "motd=\\u00A7aA\\:b\\=c \\#d\\\\e \\u00E9\\uD83D\\uDE00\nkey\\ with\\ space=\\ x\n"
        );
        let round_trip = parsed(&result);
        assert_eq!(
            round_trip.known["motd"],
            "\u{a7}aA:b=c #d\\e \u{e9}\u{1f600}"
        );
        assert_eq!(round_trip.custom["key with space"], " x");
    }

    #[test]
    fn the_last_duplicate_wins_and_is_the_one_patched() {
        let result = apply(
            "motd=first\nmotd=second\n",
            &patch(&[("motd", Some("third"))], &[]),
        );
        assert_eq!(result, "motd=first\nmotd=third\n");
        assert_eq!(parsed("motd=first\nmotd=second\n").known["motd"], "second");
    }

    #[test]
    fn uses_an_existing_underscore_spelling() {
        let result = apply(
            "max_players=5\n",
            &patch(&[("max_players", Some("6"))], &[]),
        );
        assert_eq!(result, "max_players=6\n");
    }

    #[test]
    fn handles_keys_without_a_value() {
        let properties = parsed("empty=\nbare\nlevel-seed\n");
        assert_eq!(properties.custom["empty"], "");
        assert_eq!(properties.custom["bare"], "");
        assert_eq!(properties.known["level_seed"], "");

        let result = apply("bare\n", &patch(&[], &[("bare", Some("x"))]));
        assert_eq!(result, "bare=x\n");
    }

    #[test]
    fn ignores_comments_that_look_like_entries() {
        let properties = parsed("#motd=hidden\n!view-distance=3\nmotd=real\n");
        assert_eq!(properties.known.len(), 1);
        assert_eq!(properties.known["motd"], "real");
    }

    #[test]
    fn rejects_unknown_known_keys_and_bad_names() {
        let mut file = PropertiesFile::parse("a=1\n");
        assert!(file.apply(&patch(&[("nope", Some("1"))], &[])).is_err());
        assert!(file.apply(&patch(&[], &[("", Some("1"))])).is_err());
        assert!(file.apply(&patch(&[], &[("a\nb", Some("1"))])).is_err());
        assert_eq!(file.to_text(), "a=1\n");
    }

    #[test]
    fn a_value_that_is_unchanged_keeps_its_original_text() {
        let text = "motd=\\u00A7aHi\n";
        let result = apply(text, &patch(&[("motd", Some("\u{a7}aHi"))], &[]));
        assert_eq!(result, text);
    }

    fn rcon_password_of(patch: &PropertiesPatch) -> String {
        patch.custom["rcon.password"].clone().unwrap()
    }

    #[test]
    fn rcon_is_set_up_when_the_file_has_no_password() {
        for text in [
            "",
            SAMPLE,
            "enable-rcon=false
rcon.password=
",
        ] {
            let file = PropertiesFile::parse(text);
            let setup = file.rcon_setup().expect(text);
            assert_eq!(setup.custom["enable-rcon"].as_deref(), Some("true"));
            let password = rcon_password_of(&setup);
            assert_eq!(password.len(), RCON_PASSWORD_LEN);
            assert!(password.chars().all(|c| c.is_ascii_alphanumeric()));

            let mut file = file;
            file.apply(&setup).unwrap();
            assert_eq!(file.get("enable-rcon"), Some("true"));
            assert_eq!(file.get("rcon.password"), Some(password.as_str()));
            assert!(file.rcon_setup().is_none());
        }
    }

    #[test]
    fn an_existing_rcon_password_is_left_alone() {
        let file = PropertiesFile::parse(
            "enable-rcon=false
rcon.password=mine
",
        );
        assert!(file.rcon_setup().is_none());
    }

    #[test]
    fn every_rcon_password_is_new() {
        let file = PropertiesFile::parse("");
        let first = rcon_password_of(&file.rcon_setup().unwrap());
        let second = rcon_password_of(&file.rcon_setup().unwrap());
        assert_ne!(first, second);
    }
}
