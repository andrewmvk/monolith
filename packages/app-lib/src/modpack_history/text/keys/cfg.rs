use super::{KeyIndex, Spans, text_lines};
use std::collections::BTreeMap;

pub fn looks_like_forge(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .is_some_and(|line| is_category_open(line) || is_typed_entry(line))
}

fn is_category_open(line: &str) -> bool {
    line.strip_suffix('{')
        .is_some_and(|name| !name.trim().is_empty() && !name.contains('='))
}

fn is_typed_entry(line: &str) -> bool {
    let mut chars = line.chars();
    matches!(chars.next(), Some('S' | 'I' | 'B' | 'D' | 'F' | 'L'))
        && chars.next() == Some(':')
}

fn unquote(name: &str) -> &str {
    name.trim()
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or_else(|| name.trim())
}

pub fn index(text: &str) -> Option<KeyIndex> {
    let lines = text_lines(text);
    let mut categories: Vec<String> = Vec::new();
    let mut values = BTreeMap::new();
    let mut spans = Spans::default();
    let mut position = 0;
    while position < lines.len() {
        let line = lines[position].trim();
        if line.is_empty() || line.starts_with('#') {
            position += 1;
            continue;
        }
        if line == "}" {
            categories.pop()?;
            position += 1;
            continue;
        }
        if is_typed_entry(line) {
            let kind = &line[..1];
            let rest = &line[2..];
            let (name, value, end) = if let Some(head) = rest
                .trim_end()
                .strip_suffix('<')
                .filter(|head| !head.contains('='))
            {
                let mut items = Vec::new();
                let mut end = position + 1;
                loop {
                    let item = lines.get(end)?.trim();
                    end += 1;
                    if item == ">" {
                        break;
                    }
                    if !item.is_empty() {
                        items.push(item.to_owned());
                    }
                }
                (head.to_owned(), items.join("\n"), end)
            } else {
                let (name, value) = rest.split_once('=')?;
                (name.to_owned(), value.trim().to_owned(), position + 1)
            };
            let leaf = format!("{kind}:{}", unquote(&name));
            let path = if categories.is_empty() {
                leaf
            } else {
                format!("{}.{leaf}", categories.join("."))
            };
            if values.insert(path.clone(), value).is_some() {
                return None;
            }
            spans.insert(path, position..end);
            position = end;
            continue;
        }
        if is_category_open(line) {
            let name = line.strip_suffix('{')?;
            categories.push(unquote(name).to_owned());
            position += 1;
            continue;
        }
        return None;
    }
    categories
        .is_empty()
        .then(|| KeyIndex::from_values(values, &spans))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORGE: &str = include_str!("../../fixtures/forge.cfg");

    #[test]
    fn indexes_categories_entries_and_lists() {
        let index = index(FORGE).unwrap();
        let values = index.values();
        assert_eq!(values["general.B:enableFoo"], "true");
        assert_eq!(values["general.I:count"], "5");
        assert_eq!(values["general.S:name"], "Main world");
        assert_eq!(
            values["general.S:blocks"],
            "minecraft:stone\nminecraft:dirt"
        );
        assert_eq!(values["general.mobs.D:spawnRate"], "0.5");
        assert_eq!(values["world gen.B:caves"], "false");
    }

    #[test]
    fn list_spans_cover_every_line() {
        let index = index(FORGE).unwrap();
        let blocks = index.entries["general.S:blocks"].lines.clone().unwrap();
        assert_eq!(blocks.len(), 4);
    }

    #[test]
    fn unbalanced_or_unknown_lines_are_not_indexed() {
        assert!(index("general {\n  B:a=true\n").is_none());
        assert!(index("general {\n  nonsense\n}\n").is_none());
        assert!(index("general {\n  S:l <\n    a\n}\n").is_none());
        assert!(index("g {\n B:a=true\n B:a=false\n}\n").is_none());
    }
}
