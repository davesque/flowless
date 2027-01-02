//! Native unified diff rendering. The two grammar states follow independent files.
mod inline;
mod parser;
mod words;

use crate::syntax::{
    self,
    Source,
};
use parser::{
    Parser,
    Record,
};
use ratatui::{
    style::{
        Color,
        Style,
    },
    text::{
        Line,
        Span,
        Text,
    },
};

const GIT_HEADER: &str = "diff --git ";

pub fn has_git_header(bytes: impl Iterator<Item = u8>) -> bool {
    bytes.take(GIT_HEADER.len()).eq(GIT_HEADER.bytes())
}

// Inspect only the prefix of each logical line. Keep the byte offset of any
// leading Git colors so a jump never lands in the middle of an escape.
pub fn git_header_offsets(input: &[u8]) -> impl DoubleEndedIterator<Item = usize> + '_ {
    // Skip entire blocks without a header before checking individual lines.
    let starts = memchr::memmem::find(input, GIT_HEADER.as_bytes()).map(|_| {
        std::iter::once(0).chain(memchr::memchr2_iter(b'\r', b'\n', input).map(|i| i + 1))
    });
    starts.into_iter().flatten().filter(move |&i| {
        let bytes = &input[i..];
        if bytes.starts_with(b"\x1b") {
            let end = memchr::memchr2(b'\r', b'\n', bytes).unwrap_or(bytes.len());
            has_git_header(
                anstream::adapter::strip_bytes(&bytes[..end])
                    .flatten()
                    .copied(),
            )
        } else {
            bytes.starts_with(GIT_HEADER.as_bytes())
        }
    })
}

pub fn is_patch(input: &[u8]) -> bool {
    git_header_offsets(input).next().is_some()
}

#[derive(Clone, Default)]
pub struct Patch {
    parser: Parser,
    stripper: anstream::adapter::StripStr,
    inline: bool,
    trailing: Option<Line<'static>>,
    continuation: Option<Color>,
    old: Option<Source>,
    new: Option<Source>,
    changes: Changes,
}

// Keep a bounded run of replacements so an addition arriving in the next
// read can still emphasize words on the corresponding removed line.
#[derive(Clone, Default)]
struct Changes {
    lines: Vec<Line<'static>>,
    removed: usize,
    oversized: bool,
}

impl Changes {
    fn flush(&mut self, text: &mut Text<'static>) {
        text.lines.append(&mut self.lines);
        self.removed = 0;
        self.oversized = false;
    }

    fn push(&mut self, mut line: Line<'static>, removed: bool, text: &mut Text<'static>) {
        let added = self.lines.len() - self.removed;
        if removed && added > 0 {
            self.flush(text);
        }
        if removed && self.removed == 64 {
            // Pairing only the tail of a large deletion with the beginning
            // of its replacement would emphasize unrelated words.
            self.flush(text);
            self.oversized = true;
        }
        if self.oversized || (!removed && self.removed == 0) {
            text.lines.push(line);
            return;
        }

        if removed {
            self.removed += 1;
        } else {
            words::emphasize(&mut self.lines[added], &mut line);
        }
        self.lines.push(line);
        if self.lines.len() == 2 * self.removed {
            self.flush(text);
        }
    }
}

fn code(source: &mut Option<Source>, body: &str) -> Line<'static> {
    match source {
        Some(source) => source.line(body),
        None => Line::from(body.to_owned()),
    }
}

impl Patch {
    pub fn resume(prefix: &str, truncated: bool) -> Self {
        let parser = if truncated {
            Parser::fragment()
        } else {
            Parser::default()
        };
        // The first row of a bounded lookbehind may start mid-token.
        let mut lines = syntax::lines(prefix);
        if truncated {
            lines.next();
        }
        let mut patch = Self {
            parser,
            ..Self::default()
        };
        let mut last = None;
        for line in lines {
            last = (patch.classify(line).0 == Record::Inline).then_some(line);
        }
        if let Some(input) = last {
            patch.continuation = inline::Boundaries::inspect(input).end;
        }
        patch.old = patch.parser.old.map(Source::new);
        patch.new = patch.parser.new.map(Source::new);
        patch
    }

    pub fn page(&mut self, input: &str) -> Text<'static> {
        let text = self.render(input, "");
        self.trailing = None;
        self.changes = Changes::default();
        text
    }

    pub fn ends_in_edit(&self) -> bool {
        self.continuation.is_some()
    }

    pub fn finish_page(&mut self, text: &mut Text<'static>, next: &str) {
        if self.ends_in_edit() && self.continuation == inline::Boundaries::inspect(next).start {
            if let Some(line) = text.lines.last_mut() {
                line.spans.pop();
            }
        } else {
            self.continuation = None;
        }
    }

    pub fn pending(&self) -> usize {
        self.changes.lines.len() + usize::from(self.trailing.is_some())
    }

    pub fn render(&mut self, complete: &str, partial: &str) -> Text<'static> {
        let mut text = Text::default();
        for line in syntax::lines(complete) {
            self.push(line, &mut text);
        }
        if partial.is_empty() {
            text.lines.extend_from_slice(&self.changes.lines);
            text.lines.extend(self.trailing.clone());
        } else {
            // Preview unfinished input without advancing grammar or hunk state.
            let mut preview = self.clone();
            preview.push(partial.trim_end_matches('\r'), &mut text);
            preview.changes.flush(&mut text);
            text.lines.extend(preview.trailing);
        }
        text
    }

    fn classify<'a>(&mut self, input: &'a str) -> (Record, std::borrow::Cow<'a, str>) {
        let raw: std::borrow::Cow<'_, str> = if input.contains('\x1b') {
            self.stripper.strip_next(input).collect::<String>().into()
        } else {
            input.into()
        };
        if self.parser.in_hunk()
            && !raw.starts_with(GIT_HEADER)
            && !raw.starts_with("@@ ")
            && (self.inline || inline::detect(input, &raw))
        {
            self.inline = true;
            return (Record::Inline, raw);
        }
        let kind = self.parser.record(&raw);
        if matches!(kind, Record::GitHeader | Record::File) {
            self.inline = false;
        }
        (kind, raw)
    }

    fn push(&mut self, input: &str, text: &mut Text<'static>) {
        let (kind, clean) = self.classify(input);
        let raw = clean.as_ref();
        // Keep at most one line pending until the next edit is known.
        // Both boundaries must be complete, same-color Git marker pairs.
        if kind == Record::Inline {
            self.changes.flush(text);
            let (mut line, edges) = inline::render(input, raw, &mut self.old, &mut self.new);
            let join = edges.start.is_some() && edges.start == self.continuation;
            if let Some(mut previous) = self.trailing.take() {
                if join {
                    previous.spans.pop();
                }
                text.lines.push(previous);
            }
            if join {
                line.spans.remove(0);
            }
            self.continuation = edges.end;
            if self.ends_in_edit() {
                self.trailing = Some(line);
            } else {
                text.lines.push(line);
            }
            return;
        }
        self.continuation = None;
        text.lines.extend(self.trailing.take());
        if matches!(kind, Record::Removed | Record::Added) {
            let removed = kind == Record::Removed;
            let (source, bg, fg) = if removed {
                (&mut self.old, Color::Rgb(49, 29, 34), Color::LightRed)
            } else {
                (&mut self.new, Color::Rgb(22, 44, 34), Color::LightGreen)
            };
            let mut line = code(source, &raw[1..]);
            line.spans.insert(
                0,
                Span::styled(raw[..1].to_owned(), Style::default().fg(fg)),
            );
            for span in &mut line.spans {
                span.style = span.style.bg(bg);
            }
            self.changes.push(line, removed, text);
            return;
        }
        self.changes.flush(text);
        let line = match kind {
            Record::GitHeader | Record::File | Record::Hunk => {
                self.old = self.parser.old.map(Source::new);
                self.new = self.parser.new.map(Source::new);
                let style = match kind {
                    Record::GitHeader => Style::default()
                        .bold()
                        .fg(Color::Rgb(0xc5, 0xd5, 0xe4))
                        .bg(Color::Rgb(0x29, 0x32, 0x40)),
                    Record::File => Style::default().bold(),
                    _ => Style::default().fg(Color::Cyan),
                };
                Line::styled(raw.to_owned(), style)
            }
            Record::Context => {
                if let Some(old) = &mut self.old {
                    old.line(&raw[1..]);
                }
                let mut line = code(&mut self.new, &raw[1..]);
                line.spans.insert(0, Span::raw(" "));
                line
            }
            _ => Line::from(raw.to_owned()),
        };
        text.lines.push(line);
    }
}

#[cfg(test)]
mod tests;
