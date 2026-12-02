use super::{KeyEntry, KeyIndex, text_lines};
use std::collections::BTreeMap;
use std::ops::Range;

enum FrameKind {
    Map { prefix: String },
    Seq { prefix: String, next: usize },
}

struct Frame {
    indent: usize,
    kind: FrameKind,
}

struct Pending {
    path: String,
    indent: usize,
    line: usize,
}

struct Scanner<'a> {
    lines: &'a [String],
    frames: Vec<Frame>,
    pending: Option<Pending>,
    entries: BTreeMap<String, KeyEntry>,
}

pub fn index(text: &str) -> Option<KeyIndex> {
    let lines = text_lines(text);
    let mut scanner = Scanner {
        lines: &lines,
        frames: Vec::new(),
        pending: None,
        entries: BTreeMap::new(),
    };
    scanner.run()?;
    Some(KeyIndex {
        entries: scanner.entries,
    })
}

fn leading_spaces(line: &str) -> Option<usize> {
    let leading: &str = &line[..line.len() - line.trim_start().len()];
    if leading.contains('\t') {
        return None;
    }
    Some(leading.len())
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

fn split_key_value(content: &str) -> Option<(String, &str)> {
    if let Some(quote) =
        content.chars().next().filter(|c| matches!(c, '"' | '\''))
    {
        let mut escaped = false;
        for (index, c) in content.char_indices().skip(1) {
            if quote == '"' && c == '\\' && !escaped {
                escaped = true;
                continue;
            }
            if c == quote && !escaped {
                let after = content[index + 1..].strip_prefix(':')?;
                if after.is_empty() || after.starts_with(' ') {
                    return Some((
                        content[1..index].to_owned(),
                        after.trim_start(),
                    ));
                }
                return None;
            }
            escaped = false;
        }
        return None;
    }
    if content.starts_with(['[', '{', '?', '&', '*', '!', '|', '>', '#']) {
        return None;
    }
    let bytes = content.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b':'
            && bytes.get(index + 1).is_none_or(|next| *next == b' ')
        {
            let key = content[..index].trim_end();
            if key.is_empty() {
                return None;
            }
            return Some((key.to_owned(), content[index + 1..].trim_start()));
        }
    }
    None
}

fn strip_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut previous_blank = true;
    for (index, c) in value.char_indices() {
        match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
            }
            None => {
                if matches!(c, '"' | '\'') && previous_blank {
                    quote = Some(c);
                } else if c == '#' && previous_blank {
                    return value[..index].trim_end();
                }
            }
        }
        previous_blank = c.is_whitespace();
    }
    value.trim_end()
}

fn flow_is_balanced(value: &str) -> bool {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for c in value.chars() {
        match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                _ => {}
            },
        }
    }
    depth == 0 && quote.is_none()
}

fn quoted_scalar_is_closed(value: &str) -> bool {
    let quote = value.chars().next().unwrap_or('"');
    let mut escaped = false;
    let mut chars = value.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        if quote == '"' && c == '\\' && !escaped {
            escaped = true;
            continue;
        }
        if c == quote && !escaped {
            if quote == '\''
                && chars.peek().is_some_and(|(_, next)| *next == '\'')
            {
                chars.next();
                continue;
            }
            let rest = value[index + 1..].trim();
            return rest.is_empty() || rest.starts_with('#');
        }
        escaped = false;
    }
    false
}

impl Scanner<'_> {
    fn insert(
        &mut self,
        path: String,
        value: String,
        lines: Range<usize>,
    ) -> Option<()> {
        let entry = KeyEntry {
            value,
            lines: Some(lines),
        };
        self.entries.insert(path, entry).is_none().then_some(())
    }

    fn run(&mut self) -> Option<()> {
        let mut seen_content = false;
        let mut position = 0;
        while position < self.lines.len() {
            let line = self.lines[position].clone();
            let content = line.trim();
            if content.is_empty() || content.starts_with('#') {
                position += 1;
                continue;
            }
            if content.starts_with("---") || content == "..." {
                if content == "---" && !seen_content {
                    seen_content = true;
                    position += 1;
                    continue;
                }
                return None;
            }
            seen_content = true;
            let indent = leading_spaces(&line)?;
            position = self.line(position, indent, content)?;
        }
        if let Some(pending) = self.pending.take() {
            self.insert(
                pending.path,
                String::new(),
                pending.line..pending.line + 1,
            )?;
        }
        Some(())
    }

    fn line(
        &mut self,
        position: usize,
        indent: usize,
        content: &str,
    ) -> Option<usize> {
        let is_item = content == "-" || content.starts_with("- ");
        match self.pending.take() {
            Some(pending) => {
                let is_child = indent > pending.indent
                    || (is_item && indent == pending.indent);
                if is_child {
                    let kind = if is_item {
                        FrameKind::Seq {
                            prefix: pending.path,
                            next: 0,
                        }
                    } else {
                        FrameKind::Map {
                            prefix: pending.path,
                        }
                    };
                    self.frames.push(Frame { indent, kind });
                } else {
                    self.insert(
                        pending.path,
                        String::new(),
                        pending.line..pending.line + 1,
                    )?;
                    self.pop_frames(indent, is_item);
                }
            }
            None => self.pop_frames(indent, is_item),
        }
        if self.frames.is_empty() {
            let kind = if is_item {
                FrameKind::Seq {
                    prefix: String::new(),
                    next: 0,
                }
            } else {
                FrameKind::Map {
                    prefix: String::new(),
                }
            };
            self.frames.push(Frame { indent, kind });
        }
        let top = self.frames.last_mut()?;
        if top.indent != indent {
            return None;
        }
        match &mut top.kind {
            FrameKind::Map { prefix } => {
                if is_item {
                    return None;
                }
                let (key, rest) = split_key_value(content)?;
                let path = join(prefix, &key);
                self.value(path, rest, indent, position)
            }
            FrameKind::Seq { prefix, next } => {
                if !is_item {
                    return None;
                }
                let item_path = format!("{prefix}[{next}]");
                *next += 1;
                let rest = content.strip_prefix('-')?.trim_start();
                let column = indent + (content.len() - rest.len());
                if rest.is_empty() {
                    self.pending = Some(Pending {
                        path: item_path,
                        indent,
                        line: position,
                    });
                    return Some(position + 1);
                }
                if rest.starts_with("- ") {
                    return None;
                }
                if let Some((key, value)) = split_key_value(rest) {
                    self.frames.push(Frame {
                        indent: column,
                        kind: FrameKind::Map {
                            prefix: item_path.clone(),
                        },
                    });
                    let path = join(&item_path, &key);
                    return self.value(path, value, column, position);
                }
                self.value(item_path, rest, indent, position)
            }
        }
    }

    fn pop_frames(&mut self, indent: usize, is_item: bool) {
        while let Some(top) = self.frames.last() {
            let pop = top.indent > indent
                || (top.indent == indent
                    && matches!(top.kind, FrameKind::Seq { .. })
                    && !is_item);
            if pop {
                self.frames.pop();
            } else {
                break;
            }
        }
    }

    fn value(
        &mut self,
        path: String,
        rest: &str,
        indent: usize,
        position: usize,
    ) -> Option<usize> {
        let value = strip_comment(rest.trim());
        if value.is_empty() {
            self.pending = Some(Pending {
                path,
                indent,
                line: position,
            });
            return Some(position + 1);
        }
        if value.starts_with(['|', '>']) {
            let mut end = position + 1;
            let mut block: Vec<&str> = Vec::new();
            while let Some(line) = self.lines.get(end) {
                if line.trim().is_empty() {
                    block.push("");
                } else if leading_spaces(line)? > indent {
                    block.push(line);
                } else {
                    break;
                }
                end += 1;
            }
            let common = block
                .iter()
                .filter(|line| !line.is_empty())
                .map(|line| line.len() - line.trim_start().len())
                .min()
                .unwrap_or(0);
            let body: Vec<&str> = block
                .iter()
                .map(|line| line.get(common..).unwrap_or(""))
                .collect();
            let text = format!("{value}\n{}", body.join("\n").trim_end());
            self.insert(path, text, position..end)?;
            return Some(end);
        }
        if value.starts_with(['&', '*', '!', '%', '@', '`']) {
            return None;
        }
        if value.starts_with(['[', '{']) {
            if !flow_is_balanced(value) {
                return None;
            }
        } else if value.starts_with(['"', '\'']) {
            if !quoted_scalar_is_closed(rest.trim()) {
                return None;
            }
        } else if value.contains(": ") {
            return None;
        }
        self.insert(path, value.to_owned(), position..position + 1)?;
        Some(position + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: &str = include_str!("../../fixtures/paper-global.yml");
    const ANCHORS: &str = include_str!("../../fixtures/anchors.yml");

    #[test]
    fn indexes_maps_sequences_and_block_scalars() {
        let index = index(PAPER).unwrap();
        let values = index.values();
        assert_eq!(values["_version"], "29");
        assert_eq!(values["chunk-loading.autoconfig-send-distance"], "true");
        assert_eq!(
            values["messages.kick.flying-player"],
            "\"Flying is not enabled\""
        );
        assert_eq!(values["messages.kick.authentication-servers-down"], "\"\"");
        assert_eq!(values["worlds[0].name"], "overworld");
        assert_eq!(values["worlds[1].enabled"], "false");
        assert_eq!(values["motd"], "|\nline one\nline two");
        assert_eq!(values["tags"], "[a, b, c]");
        assert_eq!(values["after"], "1");
    }

    #[test]
    fn block_scalars_are_one_leaf_with_their_lines() {
        let index = index(PAPER).unwrap();
        let motd = index.entries["motd"].lines.clone().unwrap();
        assert_eq!(motd.len(), 3);
    }

    #[test]
    fn anchors_and_aliases_are_not_indexed() {
        assert!(index(ANCHORS).is_none());
    }

    #[test]
    fn unsupported_shapes_are_not_indexed() {
        assert!(index("a:\n\tb: 1\n").is_none());
        assert!(index("a: 1\n---\nb: 2\n").is_none());
        assert!(index("a: [1,\n  2]\n").is_none());
        assert!(index("a: 1\na: 2\n").is_none());
    }

    #[test]
    fn a_sequence_may_sit_at_the_indent_of_its_key() {
        let index = index("list:\n- a\n- b\nnext: 1\n").unwrap();
        let values = index.values();
        assert_eq!(values["list[0]"], "a");
        assert_eq!(values["list[1]"], "b");
        assert_eq!(values["next"], "1");
    }

    #[test]
    fn empty_values_are_null_leaves() {
        let index = index("a:\nb: 1\n").unwrap();
        assert_eq!(index.values()["a"], "");
    }
}
