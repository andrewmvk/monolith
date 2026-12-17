use super::{KeyIndex, Spans};
use crate::ssh::properties::PropertiesFile;
use std::collections::BTreeMap;

pub fn index(text: &str) -> Option<KeyIndex> {
    let file = PropertiesFile::parse(text);
    let mut values = BTreeMap::new();
    let mut spans = Spans::default();
    for entry in file.indexed_entries() {
        if values.insert(entry.key.clone(), entry.value).is_some() {
            return None;
        }
        spans.insert(entry.key, entry.lines);
    }
    Some(KeyIndex::from_values(values, &spans))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER_PROPERTIES: &str =
        include_str!("../../fixtures/server.properties");

    #[test]
    fn indexes_values_with_continuations() {
        let index = index(SERVER_PROPERTIES).unwrap();
        let values = index.values();
        assert_eq!(values["view-distance"], "10");
        assert_eq!(values["motd"], "A Minecraft Server, second part");
        assert_eq!(values["rcon.password"], "hunter2");
        assert_eq!(values["level-name"], "world");
    }

    #[test]
    fn continuation_lines_belong_to_one_entry() {
        let index = index(SERVER_PROPERTIES).unwrap();
        let motd = index.entries["motd"].lines.clone().unwrap();
        assert_eq!(motd.len(), 2);
        let next = index.entries["rcon.password"].lines.clone().unwrap();
        assert_eq!(next.start, motd.end);
    }

    #[test]
    fn a_repeated_key_is_not_indexed() {
        assert!(index("a=1\nb=2\na=3\n").is_none());
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let index = index("# c\n\n! d\nkey: value\n").unwrap();
        assert_eq!(index.values()["key"], "value");
    }
}
