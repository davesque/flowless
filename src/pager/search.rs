//! Search logical lines before wrapping. Only the active match survives a redraw.
use super::{
    Pager,
    window::Window,
};
use crate::document::{
    DocumentLine,
    Lines,
    SourceMap,
};
use regex::{
    Regex,
    RegexBuilder,
};
use std::{
    io,
    ops::Range,
    time::{
        Duration,
        Instant,
    },
};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Default)]
pub enum SearchCase {
    #[default]
    Sensitive,
    Smart,
    Ignore,
}

impl SearchCase {
    pub(super) fn compile(mut self, pattern: &str) -> Result<Regex, regex::Error> {
        // Consume escape pairs together so \\c still matches a literal \c.
        let mut source = String::with_capacity(pattern.len());
        let mut chars = pattern.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\'
                && let Some(escaped) = chars.next()
            {
                match escaped {
                    'c' => self = Self::Ignore,
                    'C' => self = Self::Sensitive,
                    _ => source.extend([ch, escaped]),
                }
            } else {
                source.push(ch);
            }
        }

        let insensitive = match self {
            Self::Sensitive => false,
            Self::Smart => !source.chars().any(char::is_uppercase),
            Self::Ignore => true,
        };
        RegexBuilder::new(&source)
            .case_insensitive(insensitive)
            .build()
    }
}

pub(super) enum Request {
    Pattern(bool),
    GitFile(bool),
}

#[derive(Default)]
pub(super) struct Search {
    pub history: Vec<String>,
    regex: Option<Regex>,
    backward: bool,
    pub highlighted: bool,
    pub current: Option<Hit>,
    requested: Option<Request>,
    pub reveal_pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub line: usize,
    pub byte: usize,
}

impl Search {
    pub fn shift(&mut self, delta: isize, len: usize) {
        self.current = self.current.and_then(|hit| {
            let line = hit.line.checked_add_signed(delta)?;
            (line < len).then_some(Hit { line, ..hit })
        });
    }

    pub fn realign(&mut self, line: usize, old: &str, new: &str) {
        if let Some(hit) = self.current.filter(|hit| hit.line == line)
            && let Some(regex) = &self.regex
        {
            // Width changes insert padding. Preserve the occurrence within the row.
            self.current = regex
                .find_iter(old)
                .position(|m| m.start() == hit.byte)
                .and_then(|n| regex.find_iter(new).nth(n))
                .map(|m| Hit {
                    line,
                    byte: m.start(),
                });
        }
    }

    pub fn highlights(&self, line: usize, text: &str) -> Vec<(Range<usize>, bool)> {
        let Some(regex) = self.regex.as_ref().filter(|_| self.highlighted) else {
            return Vec::new();
        };
        let mut column = 0;
        let mut previous = 0;
        regex
            .find_iter(text)
            .map(|m| {
                let start = advance(column, &text[previous..m.start()]);
                column = advance(start, m.as_str());
                previous = m.end();
                let current = self.current
                    == Some(Hit {
                        line,
                        byte: m.start(),
                    });
                (start..column.max(start + 1), current)
            })
            .collect()
    }
}

pub(super) fn advance(mut column: usize, text: &str) -> usize {
    for part in text.split_inclusive('\t') {
        if let Some(s) = part.strip_suffix('\t') {
            column += s.width();
            column += 4 - column % 4;
        } else {
            column += part.width();
        }
    }
    column
}

pub(super) struct Scan<'a> {
    pub regex: &'a Regex,
    replacement: Option<DocumentLine>,
    pub backward: bool,
    check: &'a mut dyn FnMut() -> io::Result<bool>,
    last: Option<Instant>,
    pub canceled: bool,
}

impl Scan<'_> {
    pub fn stop(&mut self) -> io::Result<bool> {
        if self
            .last
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(12))
        {
            self.canceled = (self.check)()?;
            self.last = Some(Instant::now());
        }
        Ok(self.canceled)
    }

    // Half-open ranges allow the wrap pass to include the previous match.
    pub fn find(
        &mut self,
        mut window: Option<&mut Window>,
        lines: &Lines,
        range: Range<usize>,
        bytes: Range<usize>,
    ) -> io::Result<Option<Hit>> {
        for n in 0..range.len() {
            if n % 64 == 0 && self.stop()? {
                return Ok(None);
            }
            let line = if self.backward {
                range.end - 1 - n
            } else {
                range.start + n
            };
            if let SourceMap::Long(long) = &lines.lines[line].source
                && let Some(window) = window.as_deref_mut()
            {
                let start = if line == range.start { bytes.start } else { 0 };
                let end = if line + 1 == range.end {
                    bytes.end
                } else {
                    usize::MAX
                };
                if let Some((replacement, byte)) = window.search_long(self, long, start..end)? {
                    self.replacement = Some(replacement);
                    return Ok(Some(Hit { line, byte }));
                }
                if self.canceled {
                    return Ok(None);
                }
                continue;
            }
            let text = lines.lines[line].to_string();
            let mut found = None;
            for m in self.regex.find_iter(&text) {
                if (line != range.start || m.start() >= bytes.start)
                    && (line + 1 != range.end || m.start() < bytes.end)
                {
                    found = Some(Hit {
                        line,
                        byte: m.start(),
                    });
                    if !self.backward {
                        break;
                    }
                }
            }
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }
}

impl Pager {
    pub(super) fn start_search(&mut self, pattern: String, backward: bool) {
        if !pattern.is_empty() {
            match self.search_case.compile(&pattern) {
                Ok(regex) => self.search.regex = Some(regex),
                Err(error) => {
                    self.notice = Some(format!(
                        "Invalid regex: {}",
                        error.to_string().lines().last().unwrap_or_default()
                    ));
                    return;
                }
            }
            if self.search.history.last() != Some(&pattern) {
                self.search.current = None;
                if self.search.history.len() == 100 {
                    self.search.history.remove(0);
                }
                self.search.history.push(pattern);
            }
        }
        self.search.backward = backward;
        self.repeat_search(false);
    }

    pub(super) fn repeat_search(&mut self, reverse: bool) {
        if self.search.regex.is_none() {
            self.notice = Some("No previous search".into());
            return;
        }
        self.request_search(Request::Pattern(self.search.backward ^ reverse));
    }

    pub(super) fn request_search(&mut self, request: Request) {
        self.following = false;
        self.search.requested = Some(request);
        self.notice = Some("Searching…  Ctrl+C cancel".into());
    }

    pub fn searching(&self) -> bool {
        self.search.requested.is_some()
    }

    pub fn run_search(
        &mut self,
        mut window: Option<&mut Window>,
        mut check: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<()> {
        let backward = match self.search.requested.take() {
            Some(Request::Pattern(backward)) => backward,
            Some(Request::GitFile(backward)) => return self.jump_file(window, backward, check),
            None => return Ok(()),
        };
        let regex = self.search.regex.as_ref().unwrap().clone();
        let mut scan = Scan {
            regex: &regex,
            replacement: None,
            backward,
            check: &mut check,
            last: None,
            canceled: false,
        };
        let paged = window.is_some();
        if let Some(window) = window.as_deref_mut()
            && !scan.stop()?
        {
            window.extend_line(self, true)?;
        }
        let len = self.document.lines.len();
        let mut wrapped = false;
        let mut result = None;
        if len > 0 {
            let first = if self.original_header() {
                self.header_rows.first()
            } else {
                self.visible().next()
            };
            let last = self.visible().last();
            let current = self.search.current.filter(|hit| {
                first.is_some_and(|r| r.source <= hit.line)
                    && last.is_some_and(|r| hit.line <= r.source)
            });
            let anchor = if backward { last } else { first };
            let line = current.map_or_else(|| anchor.map_or(0, |row| row.source), |h| h.line);
            let byte = current.map_or_else(
                || {
                    let Some(row) = anchor else { return 0 };
                    let edge =
                        row.offset + self.left + if backward { usize::from(self.width) } else { 0 };
                    let mut cells = 0;
                    let text = self.document.lines[line].to_string();
                    for (i, c) in text.char_indices() {
                        if cells >= edge {
                            return i;
                        }
                        cells = advance(cells, c.encode_utf8(&mut [0; 4]));
                    }
                    if backward { usize::MAX } else { text.len() }
                },
                |h| h.byte + usize::from(!backward),
            );
            let byte = if let SourceMap::Long(long) = &self.document.lines[line].source {
                // Search boundaries for a long line are absolute file offsets.
                let local = byte.min(self.document.lines[line].to_string().len());
                long.source_byte(local) as usize + usize::from(byte == usize::MAX)
            } else {
                byte
            };
            let before = (0..line + 1, 0..byte);
            let after = (line..len, byte..usize::MAX);
            let (initial, remaining) = if backward {
                (before, after)
            } else {
                (after, before)
            };
            result = scan.find(window.as_deref_mut(), &self.document, initial.0, initial.1)?;
            if result.is_none()
                && !scan.canceled
                && let Some(window) = window.as_deref_mut()
            {
                result = window.search_pages(self, &mut scan, &mut wrapped)?;
            }
            if result.is_none() && !scan.canceled {
                wrapped = true;
                result = scan.find(window, &self.document, remaining.0, remaining.1)?;
            }
        }
        if scan.canceled {
            self.notice = Some("Search canceled".into());
            return Ok(());
        }
        self.search.highlighted = true;
        self.search.current = result;
        self.notice = match result {
            None => Some("Pattern not found".into()),
            Some(hit) => {
                if let Some(replacement) = scan.replacement {
                    if self.document.lines[hit.line].source != replacement.source {
                        self.selection = None;
                        self.menu = None;
                    }
                    self.document.lines[hit.line] = replacement;
                    self.reflow(hit.line);
                }
                if paged {
                    // A resize can happen during a long search. Reveal the
                    // hit once the destination layout is known.
                    self.search.reveal_pending = true;
                } else {
                    self.reveal(hit);
                    self.top = self.top.min(self.end());
                }
                wrapped.then(|| {
                    if backward {
                        "Wrapped to bottom".into()
                    } else {
                        "Wrapped to top".into()
                    }
                })
            }
        };
        Ok(())
    }

    // A file motion is relative to the top row, independent of the active regex.
    fn jump_file(
        &mut self,
        window: Option<&mut Window>,
        backward: bool,
        mut check: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<()> {
        let header = |line: &DocumentLine| {
            matches!(line.source, SourceMap::Identity)
                && crate::highlight::has_git_header(
                    line.spans.iter().flat_map(|s| s.content.bytes()),
                )
        };
        // A wrapped continuation is below its own header. Before BOF, the
        // first real row is still ahead of us.
        let split = self.row_anchor().map_or(0, |(line, offset)| {
            line + usize::from(!backward || offset > 0)
        });
        let (before, after) = self.document.lines.split_at(split);
        let target = if backward {
            before.iter().rposition(header)
        } else {
            after.iter().position(header).map(|i| split + i)
        };

        let mut canceled = false;
        if let Some(line) = target {
            self.restore_row((line, 0));
        } else if let Some(window) = window
            && let Some(offset) = window.find_file(backward, || {
                canceled = check()?;
                Ok(canceled)
            })?
        {
            window.open_file_at(self, offset)?;
        } else {
            let message = if canceled {
                "Search canceled"
            } else if backward {
                "No previous file"
            } else {
                "No next file"
            };
            self.notice = Some(message.into());
            return Ok(());
        }
        self.pan_to(0);
        self.notice = None;
        Ok(())
    }

    pub(super) fn reveal(&mut self, hit: Hit) {
        let text = self.document.lines[hit.line].to_string();
        let cell = advance(0, &text[..hit.byte]);
        let index = self
            .rows
            .partition_point(|r| r.source < hit.line || r.source == hit.line && r.offset <= cell)
            .saturating_sub(1);
        self.top = index as isize;
        if self.chop {
            let width = usize::from(self.width).max(1);
            if cell < self.left || cell >= self.left + width {
                self.left = cell;
                if let Some(starts) = self.document.lines[hit.line].source.column_starts() {
                    self.pan_column = starts
                        .partition_point(|&start| start <= cell)
                        .saturating_sub(1);
                    self.left = starts[self.pan_column].max(cell.saturating_sub(width / 2));
                    self.pan_inset = self.left - starts[self.pan_column];
                }
            }
        }
    }
}
