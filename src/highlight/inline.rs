//! Git --color-words interleaves old and new source without line markers.
use super::*;
use ansi_to_tui::IntoText;

pub(super) fn detect(input: &str, clean: &str) -> bool {
    // Git can emit a whole word hunk without ANSI escapes when only
    // line endings changed. Unified context always has a leading space.
    if !clean.starts_with([' ', '-', '+', '\\']) {
        return true;
    }
    // A unified patch colors its +/- marker along with the entire line.
    let red = input.contains("\x1b[31m");
    let green = input.contains("\x1b[32m");
    match clean.as_bytes().first() {
        // A Markdown list marker can also be unchanged text before an edit.
        Some(b'-' | b'+') if input.starts_with("- ") || input.starts_with("+ ") => red || green,
        Some(b'-') => green,
        Some(b'+') => red,
        Some(b' ') => red || green,
        _ => false,
    }
}

// Strip only complete marker pairs in the matching Git color.
fn segment<'a>(span: &'a Span<'_>) -> &'a str {
    let text = span.content.as_ref();
    let (open, close) = match span.style.fg {
        Some(Color::Red) => ("[-", "-]"),
        Some(Color::Green) => ("{+", "+}"),
        _ => return text,
    };
    text.strip_prefix(open)
        .and_then(|s| s.strip_suffix(close))
        .unwrap_or(text)
}

// Consume exactly one Git segment, splitting syntax spans at edit boundaries.
struct Tokens {
    spans: std::iter::Peekable<std::vec::IntoIter<Span<'static>>>,
    offset: usize,
}

impl Tokens {
    fn new(source: &mut Option<Source>, body: &str) -> Self {
        Self {
            spans: code(source, body).spans.into_iter().peekable(),
            offset: 0,
        }
    }

    fn take(&mut self, mut len: usize, mut emit: impl FnMut(&str, Style)) {
        while len > 0
            && let Some(span) = self.spans.peek()
        {
            let end = span.content.len().min(self.offset + len);
            emit(&span.content[self.offset..end], span.style);
            len -= end - self.offset;
            self.offset = end;
            if end == span.content.len() {
                self.spans.next();
                self.offset = 0;
            }
        }
    }
}

pub(super) fn render(
    input: &str,
    clean: &str,
    old: &mut Option<Source>,
    new: &mut Option<Source>,
) -> Line<'static> {
    let Some(line) = input
        .as_bytes()
        .into_text()
        .ok()
        .and_then(|mut text| text.lines.pop())
        .filter(|line| line.to_string() == clean)
    else {
        code(old, clean);
        return code(new, clean);
    };
    // Parse each version separately so adjacent deleted and inserted tokens
    // never become a single identifier or leak comment state across versions.
    let mut before = String::new();
    let mut after = String::new();
    for span in &line.spans {
        let body = segment(span);
        if span.style.fg != Some(Color::Green) {
            before.push_str(body);
        }
        if span.style.fg != Some(Color::Red) {
            after.push_str(body);
        }
    }
    let mut left = Tokens::new(old, &before);
    let mut right = Tokens::new(new, &after);
    let mut result = Line::default();
    for span in line.spans {
        let len = segment(&span).len();
        let (tokens, bg) = match span.style.fg {
            Some(Color::Red) => (&mut left, Some(words::REMOVED)),
            Some(Color::Green) => (&mut right, Some(words::ADDED)),
            _ => {
                left.take(len, |_, _| {});
                (&mut right, None)
            }
        };
        tokens.take(len, |text, mut style| {
            style.bg = bg;
            result.spans.push(Span::styled(text.to_owned(), style));
        });
    }
    result
}
