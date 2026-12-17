use super::{KeyIndex, Spans};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

pub fn index(text: &str) -> Option<KeyIndex> {
    let value: Json = ::json5::from_str(text).ok()?;
    let spans = scan(text)?;
    let mut values = BTreeMap::new();
    flatten(&value, "", &mut values);
    Some(KeyIndex::from_values(values, &spans))
}

fn escape_segment(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn flatten(value: &Json, path: &str, out: &mut BTreeMap<String, String>) {
    match value {
        Json::Object(map) if !map.is_empty() => {
            for (key, child) in map {
                flatten(child, &format!("{path}/{}", escape_segment(key)), out);
            }
        }
        Json::Object(_) if path.is_empty() => {}
        Json::Array(items)
            if items.iter().any(|item| item.is_object() || item.is_array()) =>
        {
            for (index, item) in items.iter().enumerate() {
                flatten(item, &format!("{path}/{index}"), out);
            }
        }
        Json::Object(_) => {
            out.insert(path.to_owned(), "{}".to_owned());
        }
        other => {
            out.insert(path.to_owned(), other.to_string());
        }
    }
}

struct Scanner {
    chars: Vec<char>,
    position: usize,
    line: usize,
    spans: Spans,
    duplicate: bool,
}

fn scan(text: &str) -> Option<Spans> {
    let mut scanner = Scanner {
        chars: text.chars().collect(),
        position: 0,
        line: 0,
        spans: Spans::default(),
        duplicate: false,
    };
    scanner.parse_value("")?;
    (!scanner.duplicate).then_some(scanner.spans)
}

impl Scanner {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.position += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('/') => match self.chars.get(self.position + 1) {
                    Some('/') => {
                        while self.peek().is_some_and(|c| c != '\n') {
                            self.bump();
                        }
                    }
                    Some('*') => {
                        self.bump();
                        self.bump();
                        while let Some(c) = self.bump() {
                            if c == '*' && self.peek() == Some('/') {
                                self.bump();
                                break;
                            }
                        }
                    }
                    _ => return,
                },
                _ => return,
            }
        }
    }

    fn parse_value(&mut self, path: &str) -> Option<()> {
        self.skip_trivia();
        match self.peek()? {
            '{' => self.parse_object(path),
            '[' => self.parse_array(path),
            '"' | '\'' => self.parse_string().map(|_| ()),
            _ => self.parse_bare(),
        }
    }

    fn parse_object(&mut self, path: &str) -> Option<()> {
        self.bump();
        let mut seen = BTreeSet::new();
        loop {
            self.skip_trivia();
            match self.peek()? {
                '}' => {
                    self.bump();
                    return Some(());
                }
                ',' => {
                    self.bump();
                    continue;
                }
                _ => {}
            }
            let start = self.line;
            let key = match self.peek()? {
                '"' | '\'' => self.parse_string()?,
                _ => self.parse_identifier()?,
            };
            if !seen.insert(key.clone()) {
                self.duplicate = true;
            }
            self.skip_trivia();
            if self.bump()? != ':' {
                return None;
            }
            let child = format!("{path}/{}", escape_segment(&key));
            self.parse_value(&child)?;
            self.spans.insert(child, start..self.line + 1);
        }
    }

    fn parse_array(&mut self, path: &str) -> Option<()> {
        self.bump();
        let mut index = 0usize;
        loop {
            self.skip_trivia();
            match self.peek()? {
                ']' => {
                    self.bump();
                    return Some(());
                }
                ',' => {
                    self.bump();
                    continue;
                }
                _ => {}
            }
            let start = self.line;
            let child = format!("{path}/{index}");
            self.parse_value(&child)?;
            self.spans.insert(child, start..self.line + 1);
            index += 1;
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        let quote = self.bump()?;
        let mut out = String::new();
        loop {
            let c = self.bump()?;
            if c == quote {
                return Some(out);
            }
            if c == '\\' {
                out.push(self.bump()?);
            } else {
                out.push(c);
            }
        }
    }

    fn parse_identifier(&mut self) -> Option<String> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || matches!(c, '_' | '$') {
                out.push(c);
                self.bump();
            } else {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn parse_bare(&mut self) -> Option<()> {
        let start = self.position;
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, ',' | '}' | ']' | '/') {
                break;
            }
            self.bump();
        }
        (self.position > start).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITH_COMMENTS: &str =
        include_str!("../../fixtures/comments-and-trailing-commas.json5");

    #[test]
    fn indexes_comments_and_trailing_commas() {
        let index = index(WITH_COMMENTS).unwrap();
        let values = index.values();
        assert_eq!(values["/general/render_distance"], "12");
        assert_eq!(values["/general/name"], "\"main\"");
        assert_eq!(values["/general/tags"], "[\"a\",\"b\"]");
        assert_eq!(values["/mods/0/id"], "\"alpha\"");
        assert_eq!(values["/mods/1/enabled"], "false");
        assert_eq!(values["/odd~1key"], "1");
        assert_eq!(values["/empty"], "{}");
    }

    #[test]
    fn spans_follow_the_lines_of_each_member() {
        let index = index(WITH_COMMENTS).unwrap();
        let tags = index.entries["/general/tags"].lines.clone().unwrap();
        assert!(tags.len() >= 3);
        let distance = index.entries["/general/render_distance"]
            .lines
            .clone()
            .unwrap();
        assert_eq!(distance.len(), 1);
        let second = index.entries["/mods/1/enabled"].lines.clone().unwrap();
        assert_eq!(second.len(), 1);
    }

    #[test]
    fn duplicate_keys_are_not_indexed() {
        assert!(index("{ \"a\": 1, \"a\": 2 }").is_none());
    }

    #[test]
    fn broken_json_is_not_indexed() {
        assert!(index("{ \"a\": 1, \"b\": }").is_none());
        assert!(index("{ \"a\": 1").is_none());
    }

    #[test]
    fn two_appended_entries_without_a_comma_do_not_parse() {
        assert!(index("{ \"a\": 1 \"b\": 2 }").is_none());
    }
}
