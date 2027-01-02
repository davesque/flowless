//! Git --color-words interleaves old and new source without line markers.
use super::*;
use ansi_to_tui::IntoText;

// Only join markers that touch the newline. Whitespace outside a marker
// is unchanged context and ends the edit.
#[derive(Default)]
pub(super) struct Boundaries {
    pub start: Option<Color>,
    pub end: Option<Color>,
}

fn marked(span: &Span<'_>) -> Option<Color> {
    let (open, _, _) = segment(span);
    span.style.fg.filter(|_| !open.is_empty())
}

impl Boundaries {
    fn from_line(line: &Line<'_>) -> Self {
        Self {
            start: line.spans.first().and_then(marked),
            end: line.spans.last().and_then(marked),
        }
    }

    pub fn inspect(input: &str) -> Self {
        input
            .as_bytes()
            .into_text()
            .ok()
            .and_then(|text| text.lines.first().map(Self::from_line))
            .unwrap_or_default()
    }
}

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

// Git's plain mode includes delimiters inside the colored segment. Keep
// them visible without feeding brackets and operators to the grammar.
fn segment<'a>(span: &'a Span<'_>) -> (&'static str, &'a str, &'static str) {
    let text = span.content.as_ref();
    let (open, close) = match span.style.fg {
        Some(Color::Red) => ("[-", "-]"),
        Some(Color::Green) => ("{+", "+}"),
        _ => return ("", text, ""),
    };
    match text.strip_prefix(open).and_then(|s| s.strip_suffix(close)) {
        Some(body) => (open, body, close),
        None => ("", text, ""),
    }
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
) -> (Line<'static>, Boundaries) {
    let Some(line) = input
        .as_bytes()
        .into_text()
        .ok()
        .and_then(|mut text| text.lines.pop())
        .filter(|line| line.to_string() == clean)
    else {
        code(old, clean);
        return (code(new, clean), Boundaries::default());
    };
    let boundaries = Boundaries::from_line(&line);
    // Parse each version separately so adjacent deleted and inserted tokens
    // never become a single identifier or leak comment state across versions.
    let mut before = String::new();
    let mut after = String::new();
    for span in &line.spans {
        let (_, body, _) = segment(span);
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
        let (open, body, close) = segment(&span);
        let len = body.len();
        let (tokens, bg) = match span.style.fg {
            Some(Color::Red) => (&mut left, Some(words::REMOVED)),
            Some(Color::Green) => (&mut right, Some(words::ADDED)),
            _ => {
                left.take(len, |_, _| {});
                (&mut right, None)
            }
        };
        let marker = Style { bg, ..span.style }.bold();
        if !open.is_empty() {
            result.spans.push(Span::styled(open, marker));
        }
        tokens.take(len, |text, mut style| {
            style.bg = bg;
            result.spans.push(Span::styled(text.to_owned(), style));
        });
        if !close.is_empty() {
            result.spans.push(Span::styled(close, marker));
        }
    }
    (result, boundaries)
}
