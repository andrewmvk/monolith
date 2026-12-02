use super::{KeyIndex, Spans, text_lines};
use serde_json::Value as Json;
use std::collections::BTreeMap;

pub fn index(text: &str) -> Option<KeyIndex> {
    let table: ::toml::Table = ::toml::from_str(text).ok()?;
    let mut values = BTreeMap::new();
    flatten_table(&table, "", &mut values);
    let spans = scan_spans(&text_lines(text));
    Some(KeyIndex::from_values(values, &spans))
}

fn quote_key(segment: &str) -> String {
    let bare = !segment.is_empty()
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if bare {
        segment.to_owned()
    } else {
        Json::String(segment.to_owned()).to_string()
    }
}

fn join(prefix: &str, segment: &str) -> String {
    if prefix.is_empty() {
        quote_key(segment)
    } else {
        format!("{prefix}.{}", quote_key(segment))
    }
}

fn flatten_table(
    table: &::toml::Table,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
) {
    if table.is_empty() && !prefix.is_empty() {
        out.insert(prefix.to_owned(), "{}".to_owned());
        return;
    }
    for (key, value) in table {
        flatten_value(value, &join(prefix, key), out);
    }
}

fn flatten_value(
    value: &::toml::Value,
    path: &str,
    out: &mut BTreeMap<String, String>,
) {
    match value {
        ::toml::Value::Table(table) => flatten_table(table, path, out),
        ::toml::Value::Array(items)
            if !items.is_empty()
                && items.iter().all(::toml::Value::is_table) =>
        {
            for (index, item) in items.iter().enumerate() {
                if let Some(table) = item.as_table() {
                    flatten_table(table, &format!("{path}[{index}]"), out);
                }
            }
        }
        other => {
            out.insert(path.to_owned(), to_json(other).to_string());
        }
    }
}

fn to_json(value: &::toml::Value) -> Json {
    match value {
        ::toml::Value::String(text) => Json::String(text.clone()),
        ::toml::Value::Integer(number) => Json::from(*number),
        ::toml::Value::Float(number) => serde_json::Number::from_f64(*number)
            .map_or_else(|| Json::String(number.to_string()), Json::Number),
        ::toml::Value::Boolean(flag) => Json::Bool(*flag),
        ::toml::Value::Datetime(date) => Json::String(date.to_string()),
        ::toml::Value::Array(items) => {
            Json::Array(items.iter().map(to_json).collect())
        }
        ::toml::Value::Table(table) => Json::Object(
            table
                .iter()
                .map(|(key, item)| (key.clone(), to_json(item)))
                .collect(),
        ),
    }
}

fn join_segments(segments: &[String]) -> String {
    segments
        .iter()
        .map(|segment| quote_key(segment))
        .collect::<Vec<_>>()
        .join(".")
}

fn parse_key(input: &str) -> Option<(Vec<String>, &str)> {
    let mut segments = Vec::new();
    let mut rest = input;
    loop {
        rest = rest.trim_start();
        let (segment, after) = if let Some(quoted) = rest.strip_prefix('"') {
            read_basic(quoted)?
        } else if let Some(quoted) = rest.strip_prefix('\'') {
            let end = quoted.find('\'')?;
            (quoted[..end].to_owned(), &quoted[end + 1..])
        } else {
            let end = rest
                .find(|c: char| {
                    !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                })
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            (rest[..end].to_owned(), &rest[end..])
        };
        segments.push(segment);
        rest = after.trim_start();
        match rest.strip_prefix('.') {
            Some(next) => rest = next,
            None => return Some((segments, rest)),
        }
    }
}

fn read_basic(input: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = input.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((out, &input[index + 1..])),
            '\\' => {
                let (_, escaped) = chars.next()?;
                out.push(match escaped {
                    'n' => '\n',
                    't' => '\t',
                    other => other,
                });
            }
            other => out.push(other),
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    Basic,
    Literal,
    MultiBasic,
    MultiLiteral,
}

#[derive(Default)]
struct ValueState {
    quote: Option<Quote>,
    depth: i32,
}

impl ValueState {
    fn is_open(&self) -> bool {
        matches!(self.quote, Some(Quote::MultiBasic | Quote::MultiLiteral))
            || self.depth > 0
    }

    fn scan_line(&mut self, line: &str) {
        let chars: Vec<char> = line.chars().collect();
        let triple = |at: usize, quote: char| {
            chars
                .get(at..at + 3)
                .is_some_and(|slice| slice.iter().all(|c| *c == quote))
        };
        let mut index = 0;
        while index < chars.len() {
            let c = chars[index];
            match self.quote {
                None => match c {
                    '#' => break,
                    '"' if triple(index, '"') => {
                        self.quote = Some(Quote::MultiBasic);
                        index += 3;
                        continue;
                    }
                    '\'' if triple(index, '\'') => {
                        self.quote = Some(Quote::MultiLiteral);
                        index += 3;
                        continue;
                    }
                    '"' => self.quote = Some(Quote::Basic),
                    '\'' => self.quote = Some(Quote::Literal),
                    '[' | '{' => self.depth += 1,
                    ']' | '}' => self.depth -= 1,
                    _ => {}
                },
                Some(Quote::Basic) => match c {
                    '\\' => index += 1,
                    '"' => self.quote = None,
                    _ => {}
                },
                Some(Quote::Literal) => {
                    if c == '\'' {
                        self.quote = None;
                    }
                }
                Some(Quote::MultiBasic) => match c {
                    '\\' => index += 1,
                    '"' if triple(index, '"') => {
                        self.quote = None;
                        index += 3;
                        continue;
                    }
                    _ => {}
                },
                Some(Quote::MultiLiteral) => {
                    if c == '\'' && triple(index, '\'') {
                        self.quote = None;
                        index += 3;
                        continue;
                    }
                }
            }
            index += 1;
        }
        if matches!(self.quote, Some(Quote::Basic | Quote::Literal)) {
            self.quote = None;
        }
    }
}

fn value_end(lines: &[String], start: usize, first: &str) -> usize {
    let mut state = ValueState::default();
    let mut index = start;
    let mut text = first;
    loop {
        state.scan_line(text);
        index += 1;
        if !state.is_open() || index >= lines.len() {
            return index;
        }
        text = &lines[index];
    }
}

fn scan_spans(lines: &[String]) -> Spans {
    let mut spans = Spans::default();
    let mut table = String::new();
    let mut array_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut index = 0;
    while index < lines.len() {
        let trimmed = lines[index].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("[[") {
            if let Some((segments, _)) = parse_key(rest) {
                let path = join_segments(&segments);
                let count = array_counts.entry(path.clone()).or_insert(0);
                table = format!("{path}[{count}]");
                *count += 1;
                spans.insert(table.clone(), index..index + 1);
            }
            index += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some((segments, _)) = parse_key(rest) {
                table = join_segments(&segments);
                spans.insert(table.clone(), index..index + 1);
            }
            index += 1;
            continue;
        }
        if let Some((segments, rest)) = parse_key(trimmed)
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            let end = value_end(lines, index, value);
            let key = join_segments(&segments);
            let path = if table.is_empty() {
                key
            } else {
                format!("{table}.{key}")
            };
            spans.insert(path, index..end);
            index = end;
            continue;
        }
        index += 1;
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    const SODIUM_LIKE: &str =
        include_str!("../../fixtures/sodium-options.toml");

    #[test]
    fn indexes_a_real_looking_file() {
        let index = index(SODIUM_LIKE).unwrap();
        let values = index.values();
        assert_eq!(values["quality.weather_quality"], "\"default\"");
        assert_eq!(values["performance.chunk_builder_threads"], "0");
        assert_eq!(values["performance.always_defer_chunk_updates_v2"], "true");
        assert_eq!(values["advanced.excluded_mods"], "[\"a\",\"b\"]");
        assert_eq!(values["servers[0].name"], "\"Main\"");
        assert_eq!(values["servers[1].name"], "\"Backup\"");
        assert_eq!(values["extras.limits.max"], "10");
        assert_eq!(values["\"odd key.with dot\".value"], "1");
    }

    #[test]
    fn spans_cover_multi_line_values() {
        let index = index(SODIUM_LIKE).unwrap();
        let lines = text_lines(SODIUM_LIKE);
        let span = index.entries["advanced.excluded_mods"]
            .lines
            .clone()
            .unwrap();
        assert!(span.len() > 1);
        assert!(lines[span.start].contains("excluded_mods"));
        let notes = index.entries["extras.notes"].lines.clone().unwrap();
        assert!(notes.len() > 1);
        let max = index.entries["extras.limits.max"].lines.clone().unwrap();
        assert_eq!(max.len(), 1);
    }

    #[test]
    fn invalid_toml_is_not_indexed() {
        assert!(index("a = = 1").is_none());
        assert!(index("a = 1\na = 2").is_none());
    }

    #[test]
    fn empty_tables_are_leaves() {
        let index = index("[empty]\n").unwrap();
        assert_eq!(index.values()["empty"], "{}");
    }
}
