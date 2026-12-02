const BOM: char = '\u{feff}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLines {
    pub lines: Vec<String>,
    pub ending: LineEnding,
    pub bom: bool,
    pub trailing_newline: bool,
}

impl TextLines {
    pub fn parse(text: &str) -> Self {
        let (bom, body) = match text.strip_prefix(BOM) {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        if body.is_empty() {
            return Self {
                lines: Vec::new(),
                ending: LineEnding::Lf,
                bom,
                trailing_newline: false,
            };
        }
        let mut pieces: Vec<&str> = body.split('\n').collect();
        let trailing_newline =
            pieces.last().is_some_and(|last| last.is_empty());
        if trailing_newline {
            pieces.pop();
        }
        let terminated = if trailing_newline {
            pieces.len()
        } else {
            pieces.len().saturating_sub(1)
        };
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let lines = pieces
            .iter()
            .enumerate()
            .map(|(index, piece)| {
                if index < terminated {
                    match piece.strip_suffix('\r') {
                        Some(stripped) => {
                            crlf += 1;
                            stripped.to_owned()
                        }
                        None => {
                            lf += 1;
                            (*piece).to_owned()
                        }
                    }
                } else {
                    (*piece).to_owned()
                }
            })
            .collect();
        let ending = if crlf > lf {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        };
        Self {
            lines,
            ending,
            bom,
            trailing_newline,
        }
    }

    pub fn with_lines(&self, lines: Vec<String>) -> Self {
        Self {
            lines,
            ending: self.ending,
            bom: self.bom,
            trailing_newline: self.trailing_newline,
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        if self.bom {
            out.push(BOM);
        }
        if self.lines.is_empty() {
            return out;
        }
        out.push_str(&self.lines.join(self.ending.as_str()));
        if self.trailing_newline {
            out.push_str(self.ending.as_str());
        }
        out
    }
}

pub fn split_lines(text: &str) -> Vec<String> {
    TextLines::parse(text).lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(text: &str) {
        assert_eq!(TextLines::parse(text).render(), text, "{text:?}");
    }

    #[test]
    fn round_trips_every_shape() {
        for text in [
            "",
            "\n",
            "a",
            "a\n",
            "a\nb",
            "a\nb\n",
            "a\r\nb\r\n",
            "a\r\nb",
            "\u{feff}a\nb\n",
            "\n\n",
            "a\n\nb\n",
        ] {
            round_trip(text);
        }
    }

    #[test]
    fn keeps_the_style_when_lines_change() {
        let original = TextLines::parse("a\r\nb\r\n");
        let changed =
            original.with_lines(vec!["x".into(), "y".into(), "z".into()]);
        assert_eq!(changed.render(), "x\r\ny\r\nz\r\n");
    }
}
