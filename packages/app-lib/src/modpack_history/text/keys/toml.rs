use super::{KeyIndex, Spans};
use ::toml::Spanned;
use ::toml::de::{DeTable, DeValue};
use serde_json::Value as Json;
use std::collections::BTreeMap;

pub fn index(text: &str) -> Option<KeyIndex> {
    let table: ::toml::Table = ::toml::from_str(text).ok()?;
    let mut values = BTreeMap::new();
    flatten_table(&table, "", &mut values);
    let spans = scan_spans(text);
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

fn scan_spans(text: &str) -> Spans {
    let mut spans = Spans::default();
    if let Ok(document) = DeTable::parse(text) {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        let line_of = |offset: usize| {
            line_starts.partition_point(|start| *start <= offset) - 1
        };
        span_table(document.get_ref(), "", &line_of, &mut spans);
    }
    spans
}

fn span_table(
    table: &DeTable<'_>,
    prefix: &str,
    line_of: &impl Fn(usize) -> usize,
    spans: &mut Spans,
) {
    for (key, value) in table {
        let path = join(prefix, key.get_ref());
        let first = line_of(key.span().start);
        span_value(value, &path, first, line_of, spans);
    }
}

fn span_value(
    value: &Spanned<DeValue<'_>>,
    path: &str,
    first: usize,
    line_of: &impl Fn(usize) -> usize,
    spans: &mut Spans,
) {
    match value.get_ref() {
        DeValue::Table(table) if !table.is_empty() => {
            span_table(table, path, line_of, spans);
        }
        DeValue::Array(items)
            if !items.is_empty()
                && items.iter().all(|item| {
                    matches!(item.get_ref(), DeValue::Table(_))
                }) =>
        {
            for (index, item) in items.iter().enumerate() {
                if let DeValue::Table(table) = item.get_ref() {
                    span_table(
                        table,
                        &format!("{path}[{index}]"),
                        line_of,
                        spans,
                    );
                }
            }
        }
        _ => {
            let last = line_of(value.span().end.saturating_sub(1)).max(first);
            spans.insert(path.to_owned(), first..last + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::text::lines::TextLines;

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
        let lines = TextLines::parse(SODIUM_LIKE).lines;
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
