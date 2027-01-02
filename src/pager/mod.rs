mod help;
mod layout;
mod prompt;
mod render;
mod search;
mod selection;
pub mod window;
pub use search::SearchCase;
use selection::Selection;
#[cfg(test)]
mod tests;

use layout::{
    Row,
    Sizing,
};
use ratatui::{
    crossterm::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    },
    layout::Rect,
    style::{
        Color,
        Style,
    },
    text::Text,
};

use crate::decoder::DocumentUpdate;

pub struct Pager {
    document: crate::document::Lines,
    header: Option<std::sync::Arc<crate::document::DocumentLine>>,
    header_rows: Vec<Row>,
    sizing: Sizing,
    panes: u16,
    height: u16,
    width: u16,
    // Negative positions leave space before the first display row.
    top: isize,
    pub following: bool,
    pub pretty: bool,
    pub detect_header: bool,
    pub formatted: bool,
    chop: bool,
    raw_chop: bool,
    left: usize,
    pan_column: usize,
    pan_inset: usize,
    help: Option<usize>,
    prompt: Option<prompt::Prompt>,
    pub search_case: SearchCase,
    search: search::Search,
    rows: Vec<Row>,
    selection: Option<Selection>,
    pub selection_style: Style,
    pub monochrome: bool,
    menu: Option<Rect>,
    notice: Option<String>,
    jump: Option<bool>,
    horizontal_edge: Option<bool>,
    location: Option<String>,
    pub format: crate::pretty::Format,
}

impl Pager {
    pub fn new(document: Text<'static>, requested_panes: Option<u16>) -> Self {
        Self {
            sizing: requested_panes.map_or(Sizing::Auto(None), Sizing::Fixed),
            document: document.into(),

            header: None,
            header_rows: Vec::new(),
            panes: 1,
            height: 1,
            width: 0,
            top: 0,
            following: false,
            pretty: false,
            detect_header: true,
            formatted: false,
            chop: false,
            raw_chop: false,
            left: 0,
            pan_column: 0,
            pan_inset: 0,
            help: None,
            prompt: None,
            search_case: SearchCase::default(),
            search: Default::default(),
            rows: Vec::new(),
            selection: None,
            monochrome: false,
            // Base16 Tomorrow Night, base02.
            selection_style: Style::default().bg(Color::Rgb(0x37, 0x3b, 0x41)),
            menu: None,
            notice: None,
            jump: None,
            horizontal_edge: None,
            location: None,
            format: Default::default(),
        }
    }

    pub fn update(&mut self, update: DocumentUpdate) {
        let start = update.from_line;
        if self.search.current.is_some_and(|h| h.line >= start) {
            self.search.current = None;
        }
        if self.selection.is_some_and(|s| s.last_line() >= start) {
            self.selection = None;
            self.menu = None;
            self.notice = None;
        }
        if start == 0 {
            let header = update
                .text
                .lines
                .first()
                .filter(|line| line.source.header() == Some(true))
                .map(|line| std::sync::Arc::new(line.clone()));
            self.set_header(header);
        }
        self.document.lines.truncate(start);
        self.document.lines.extend(update.text.lines);
        if self.width > 0 {
            self.reflow(start);
        }
    }

    fn pinned(&self) -> u16 {
        let rows = self.header_rows.len();
        if rows == 0 || rows >= usize::from(self.height) {
            return 0;
        }
        // Omit the separator first, then let an oversized header scroll.
        (rows as u16 + 1).min(self.height - 1)
    }

    pub(crate) fn original_header(&self) -> bool {
        self.top == 0
            && self.pinned() > 0
            && self
                .document
                .lines
                .first()
                .is_some_and(|line| line.source.header() == Some(true))
    }

    fn body_height(&self) -> u16 {
        self.height - self.pinned()
    }

    fn capacity(&self) -> isize {
        self.panes as isize * self.body_height() as isize
    }

    // The file window keeps one screen available for backward movement.
    // Refresh it before a wheel burst can outrun the cached rows.
    pub fn wheel_batch_limit(&self) -> usize {
        self.capacity().clamp(1, 128) as usize
    }

    fn visible_range(&self) -> std::ops::Range<usize> {
        let start = self.top.max(0) as usize;
        let end = (self.top + self.capacity()) as usize;
        start..end.min(self.rows.len())
    }

    // One-based logical lines, including the header only at the start.
    fn visible_line_range(&self) -> (usize, usize) {
        let rows = &self.rows[self.visible_range()];
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return (0, 0);
        };
        let start = if self.top <= 0 { 1 } else { first.source + 1 };
        (start, last.source + 1)
    }

    fn visible(&self) -> impl Iterator<Item = &Row> {
        self.rows[self.visible_range()].iter()
    }

    // G and follow mode always use the last full screen.
    fn end(&self) -> isize {
        (self.rows.len() as isize - self.capacity()).max(0)
    }

    // Always keep at least one display row on screen.
    fn clamp_top(&mut self) {
        self.top = if self.rows.is_empty() {
            0
        } else {
            self.top
                .clamp(1 - self.capacity(), self.rows.len() as isize - 1)
        };
    }

    pub fn set_pretty(&mut self, enabled: bool) {
        if self.pretty == enabled {
            return;
        }
        self.pretty = enabled;
        if self.format.table() {
            if enabled {
                self.raw_chop = self.chop;
            }
            self.set_chop(enabled || self.raw_chop);
        }
    }

    pub fn set_chop(&mut self, chop: bool) {
        if self.chop != chop {
            self.chop = chop;
            self.horizontal_edge = Some(false);
            self.left = 0;
            self.pan_column = 0;
            self.pan_inset = 0;
            // Rebuild on the next draw, keeping the first visible source line.
            self.width = 0;
        }
    }

    fn column_starts(&self) -> Option<&[usize]> {
        self.visible()
            .find_map(|row| self.document.lines[row.source].source.column_starts())
    }

    fn pan_to(&mut self, left: usize) {
        let (column, inset) = self
            .column_starts()
            .filter(|_| left > 0)
            .map_or((0, 0), |starts| {
                let column = starts
                    .partition_point(|&start| start <= left)
                    .saturating_sub(1);
                (column, left - starts[column])
            });
        self.left = left;
        self.pan_column = column;
        self.pan_inset = inset;
    }

    fn pan_to_end(&mut self) {
        let width = usize::from(self.width);
        let header = self.header.as_deref().filter(|_| self.pinned() > 0);
        let widest = self
            .visible()
            .map(|row| row.line.width())
            .chain(header.map(|line| layout::line_width(line)))
            .max()
            .unwrap_or_default();
        self.pan_to(widest.saturating_sub(width));
    }

    fn pan(&mut self, right: bool) {
        let width = usize::from(self.width);
        if let Some(starts) = self.column_starts() {
            let column = if right {
                if self.pan_column + 1 >= starts.len() {
                    return;
                }
                self.pan_column + 1
            } else if self.pan_inset > 0 {
                self.pan_column
            } else {
                self.pan_column.saturating_sub(1)
            };
            self.left = starts[column];
            self.pan_column = column;
            self.pan_inset = 0;
            return;
        }

        let step = (width / 2).max(1);
        self.left = if right {
            self.left.saturating_add(step)
        } else {
            self.left.saturating_sub(step)
        };
    }

    pub fn clears_highlights(key: KeyEvent) -> bool {
        key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('h') | KeyCode::Backspace)
    }

    fn handle(&mut self, key: KeyEvent) -> bool {
        if self.following && self.prompt.is_none() && key.code == KeyCode::Char('F') {
            return true;
        }
        self.notice = None;
        if self.prompt.is_some() {
            self.prompt_key(key);
            return true;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let cancel = key.code == KeyCode::Esc || ctrl && key.code == KeyCode::Char('c');
        let quit = matches!(key.code, KeyCode::Char('q' | 'Q'))
            && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT);
        if self.following && (cancel || ctrl && key.code == KeyCode::Char('x')) {
            self.following = false;
            self.help = None;
            return true;
        }
        if let Some(scroll) = self.help {
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => self.help = Some(scroll + 1),
                KeyCode::Char('k') | KeyCode::Up => self.help = Some(scroll.saturating_sub(1)),
                _ if quit || cancel || key.code == KeyCode::F(1) => self.help = None,
                _ => {}
            }
            return true;
        }
        if quit {
            return false;
        }

        let screen = self.capacity();
        let half = (screen / 2).max(1);
        let previous = self.top;
        match key.code {
            KeyCode::Char('F') => {
                self.following = true;
                self.top = self.end();
                return true;
            }
            KeyCode::F(1) => self.help = Some(0),
            KeyCode::Char(prefix @ ('/' | '?' | ':')) => {
                self.prompt = Some(prompt::Prompt::new(prefix, self.search.history.len()))
            }
            KeyCode::Char('n' | 'N') => self.repeat_search(key.code == KeyCode::Char('N')),
            KeyCode::Char('[' | ']') if !ctrl => {
                self.request_search(search::Request::GitFile(key.code == KeyCode::Char('[')));
            }
            KeyCode::Esc => self.search.highlighted = false,
            _ if Self::clears_highlights(key) => self.search.highlighted = false,
            KeyCode::Char('H') if self.pretty && self.format.table() => {
                self.detect_header = !self.detect_header;
                self.notice = Some(
                    if self.detect_header {
                        "Header detection on"
                    } else {
                        "Header detection off"
                    }
                    .into(),
                );
            }
            KeyCode::Char('P') => self.set_pretty(!self.pretty),
            KeyCode::Char('S') => self.set_chop(!self.chop),
            KeyCode::Char('0') if self.chop => {
                self.horizontal_edge = Some(false);
                self.pan_to(0);
            }
            KeyCode::Char('$') if self.chop => {
                self.horizontal_edge = Some(true);
                self.pan_to_end();
            }
            KeyCode::Right if self.chop => self.pan(true),
            KeyCode::Left if self.chop => self.pan(false),
            KeyCode::Char('j' | 'J') | KeyCode::Down | KeyCode::Enter => self.top += 1,
            KeyCode::Char('k' | 'K') | KeyCode::Up => self.top -= 1,
            KeyCode::Char('e' | 'E') => self.top += 5,
            KeyCode::Char('y' | 'Y') => self.top -= 5,
            KeyCode::Char('f' | ' ') | KeyCode::PageDown => self.top += screen,
            KeyCode::Char('b') | KeyCode::PageUp => self.top -= screen,
            KeyCode::Char('d') => self.top += half,
            KeyCode::Char('u') => self.top -= half,
            KeyCode::Char('l') => self.top += self.body_height() as isize,
            KeyCode::Char('h') => self.top -= self.body_height() as isize,
            KeyCode::Char('g') | KeyCode::Home => {
                self.following = false;
                self.jump = Some(false);
                self.top = 0;
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.jump = Some(true);
                self.top = self.end();
            }
            _ => {}
        }
        if !matches!(key.code, KeyCode::Char('J' | 'K' | 'E' | 'Y')) {
            // Outside the file, ordinary steps can move back in but no farther out.
            self.top = self.top.clamp(previous.min(0), previous.max(self.end()));
        }
        self.clamp_top();
        if self.top < previous || self.top > self.end() {
            self.following = false;
        }
        true
    }
}
