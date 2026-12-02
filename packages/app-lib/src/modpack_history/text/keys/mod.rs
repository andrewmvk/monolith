pub mod cfg;
pub mod json;
pub mod properties;
pub mod toml;
pub mod yaml;

use super::ConfigFormat;
use super::lines::split_lines;
use crate::ssh::content::pack::SECRET_WORDS;
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEntry {
    pub value: String,
    pub lines: Option<Range<usize>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyIndex {
    pub entries: BTreeMap<String, KeyEntry>,
}

impl KeyIndex {
    pub fn values(&self) -> BTreeMap<String, String> {
        self.entries
            .iter()
            .map(|(key, entry)| (key.clone(), entry.value.clone()))
            .collect()
    }

    pub fn keys_touching(&self, range: &Range<usize>) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|(_, entry)| {
                entry
                    .lines
                    .as_ref()
                    .is_some_and(|span| touches(span, range))
            })
            .map(|(key, _)| key.as_str())
            .collect()
    }

    pub(super) fn from_values(
        values: BTreeMap<String, String>,
        spans: &Spans,
    ) -> Self {
        let entries = values
            .into_iter()
            .map(|(key, value)| {
                let lines = spans.lookup(&key);
                (key, KeyEntry { value, lines })
            })
            .collect();
        Self { entries }
    }
}

pub fn touches(span: &Range<usize>, range: &Range<usize>) -> bool {
    !range.is_empty() && span.start < range.end && range.start < span.end
}

#[derive(Debug, Default)]
pub(super) struct Spans(BTreeMap<String, Range<usize>>);

impl Spans {
    pub(super) fn insert(&mut self, path: String, lines: Range<usize>) {
        self.0.insert(path, lines);
    }

    fn lookup(&self, path: &str) -> Option<Range<usize>> {
        let mut candidate = path;
        loop {
            if let Some(lines) = self.0.get(candidate) {
                return Some(lines.clone());
            }
            let cut = candidate.rfind(['.', '[', '/'])?;
            candidate = &candidate[..cut];
        }
    }
}

pub fn index(format: ConfigFormat, text: &str) -> Option<KeyIndex> {
    let text = text.trim_start_matches('\u{feff}');
    match format {
        ConfigFormat::Toml => toml::index(text),
        ConfigFormat::Json => json::index(text),
        ConfigFormat::Properties => properties::index(text),
        ConfigFormat::ForgeCfg => cfg::index(text),
        ConfigFormat::Yaml => yaml::index(text),
        ConfigFormat::Plain => None,
    }
}

pub fn is_secret_text(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|word| lowered.contains(word))
}

pub(super) fn text_lines(text: &str) -> Vec<String> {
    split_lines(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_needs_a_shared_line() {
        assert!(!touches(&(2..4), &(3..3)));
        assert!(touches(&(2..4), &(3..6)));
        assert!(!touches(&(2..4), &(4..6)));
        assert!(touches(&(2..4), &(0..3)));
    }

    #[test]
    fn index_dispatches_by_format_and_ignores_a_bom() {
        let toml = index(ConfigFormat::Toml, "\u{feff}a = 1\n").unwrap();
        assert_eq!(toml.values()["a"], "1");
        let properties = index(ConfigFormat::Properties, "a=1\n").unwrap();
        assert_eq!(properties.values()["a"], "1");
    }

    #[test]
    fn secret_words_are_found_in_any_case() {
        assert!(is_secret_text("rcon.Password"));
        assert!(is_secret_text("api-key"));
        assert!(is_secret_text("general.S:apiToken"));
        assert!(!is_secret_text("general.render_distance"));
    }

    #[test]
    fn span_lookup_falls_back_to_the_parent() {
        let mut spans = Spans::default();
        spans.insert("a.b".to_owned(), 3..5);
        assert_eq!(spans.lookup("a.b.c"), Some(3..5));
        assert_eq!(spans.lookup("a.b[0].c"), Some(3..5));
        assert_eq!(spans.lookup("a.x"), None);
    }
}
