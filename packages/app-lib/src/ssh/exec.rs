use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecLimits {
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl ExecLimits {
    pub const PROBE: Self = Self {
        timeout: Duration::from_secs(20),
        max_output_bytes: 16 * 1024,
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    pub exit_code: Option<u32>,
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

impl ExecOutput {
    pub fn text(&self) -> String {
        clean_output(&self.bytes)
    }
}

pub struct TailBuffer {
    bytes: Vec<u8>,
    capacity: usize,
    truncated: bool,
}

impl TailBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            bytes: Vec::new(),
            capacity,
            truncated: false,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
        if self.bytes.len() > self.capacity {
            let excess = self.bytes.len() - self.capacity;
            self.bytes.drain(..excess);
            self.truncated = true;
        }
    }

    pub fn finish(self, exit_code: Option<u32>) -> ExecOutput {
        ExecOutput {
            exit_code,
            bytes: self.bytes,
            truncated: self.truncated,
        }
    }
}

pub fn clean_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut cleaned = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\u{1b}' => skip_escape_sequence(&mut characters),
            '\r' => {
                if characters.peek() != Some(&'\n') {
                    cleaned.push('\n');
                }
            }
            '\n' | '\t' => cleaned.push(character),
            other if other.is_control() => {}
            other => cleaned.push(other),
        }
    }
    cleaned
}

fn skip_escape_sequence(
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) {
    match characters.next() {
        Some('[') => {
            for character in characters.by_ref() {
                if ('@'..='~').contains(&character) {
                    break;
                }
            }
        }
        Some(']') => {
            for character in characters.by_ref() {
                if character == '\u{7}' {
                    break;
                }
            }
        }
        _ => {}
    }
}

pub fn tail_lines(text: &str, max_lines: usize, max_chars: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    let joined = lines[start..].join("\n");
    let total = joined.chars().count();
    if total <= max_chars {
        return joined;
    }
    joined.chars().skip(total - max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buffer_keeps_the_end_of_the_output() {
        let mut buffer = TailBuffer::new(5);
        buffer.push(b"abc");
        buffer.push(b"defg");
        let output = buffer.finish(Some(0));
        assert_eq!(output.bytes, b"cdefg");
        assert!(output.truncated);
        assert_eq!(output.exit_code, Some(0));
    }

    #[test]
    fn short_output_is_not_marked_truncated() {
        let mut buffer = TailBuffer::new(10);
        buffer.push(b"abc");
        let output = buffer.finish(None);
        assert!(!output.truncated);
        assert_eq!(output.exit_code, None);
    }

    #[test]
    fn terminal_codes_and_control_characters_are_removed() {
        let raw = b"\x1b[32mDone\x1b[0m\r\nprogress 1\rprogress 2\x07\x00\ttab\n\x1b]0;title\x07end";
        assert_eq!(clean_output(raw), "Done\nprogress 1\nprogress 2\ttab\nend");
    }

    #[test]
    fn invalid_utf8_does_not_fail() {
        assert_eq!(
            clean_output(b"ok \xff\xfe done"),
            "ok \u{fffd}\u{fffd} done"
        );
    }

    #[test]
    fn the_tail_keeps_the_last_lines_within_the_limit() {
        let text = "one\n\ntwo  \nthree\nfour\n";
        assert_eq!(tail_lines(text, 2, 100), "three\nfour");
        assert_eq!(tail_lines(text, 10, 100), "one\ntwo\nthree\nfour");
        assert_eq!(tail_lines(text, 10, 6), "e\nfour");
        assert_eq!(tail_lines("", 3, 10), "");
    }

    #[test]
    fn the_tail_counts_characters_not_bytes() {
        assert_eq!(tail_lines("ééééé", 1, 2), "éé");
    }
}
