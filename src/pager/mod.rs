mod layout;
mod render;
mod selection;
pub mod window;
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
    document: Text<'static>,
    table: std::collections::VecDeque<Option<crate::pretty::TableRow>>,
    header: Option<std::sync::Arc<ratatui::text::Line<'static>>>,
    sizing: Sizing,
    columns: u16,
    height: u16,
    width: u16,
    // Negative positions leave space before the first display row.
    top: isize,
    pub scroll_past_start: bool,
    pub scroll_past_end: bool,
    pub following: bool,
    pub pretty: bool,
    pub formatted: bool,
    chop: bool,
    left: usize,
    help: Option<usize>,
    rows: Vec<Row>,
    selection: Option<Selection>,
    pub selection_style: Style,
    menu: Option<Rect>,
    notice: Option<String>,
    jump: Option<bool>,
    location: Option<String>,
    pub format: crate::pretty::Format,
}

impl Pager {
    pub fn new(document: Text<'static>, requested: Option<u16>) -> Self {
        Self {
            sizing: requested.map_or_else(|| Sizing::auto(&document), Sizing::Fixed),
            document,
            table: Default::default(),
            header: None,
            columns: 1,
            height: 1,
            width: 0,
            top: 0,
            scroll_past_start: false,
            scroll_past_end: false,
            following: false,
            pretty: false,
            formatted: false,
            chop: false,
            left: 0,
            help: None,
            rows: Vec::new(),
            selection: None,
            // Base16 Tomorrow Night, Visual (base01).
            selection_style: Style::default().bg(Color::Rgb(0x28, 0x2a, 0x2e)),
            menu: None,
            notice: None,
            jump: None,
            location: None,
            format: Default::default(),
        }
    }

    pub fn update(&mut self, update: DocumentUpdate) {
        let start = update.from_line;
        if self.selection.is_some_and(|s| s.last_line() >= start) {
            self.selection = None;
            self.menu = None;
            self.notice = None;
        }
        if start == 0 {
            self.header = update
                .table
                .first()
                .filter(|row| row.header)
                .map(|_| std::sync::Arc::new(update.text.lines[0].clone()));
        }
        self.table.truncate(start);
        self.document.lines.truncate(start);
        self.map_table(update.table, update.text.lines.len(), false);
        self.document.lines.extend(update.text.lines);
        if start == 0 && matches!(self.sizing, Sizing::Auto { .. }) {
            self.sizing = Sizing::auto(&self.document);
        }
        if self.width > 0 {
            self.reflow(start);
        }
    }

    // Pages can independently fall back to raw text. Keep source maps
    // indexed by logical line, including gaps for those unformatted pages.
    fn map_table(&mut self, rows: Vec<crate::pretty::TableRow>, count: usize, front: bool) {
        if rows.is_empty() && self.table.is_empty() {
            return;
        }
        self.table.resize_with(self.document.lines.len(), || None);
        let missing = count - rows.len();
        let rows = rows.into_iter().map(Some).chain((0..missing).map(|_| None));
        if front {
            for row in rows.rev() {
                self.table.push_front(row);
            }
        } else {
            self.table.extend(rows);
        }
    }

    // Reserve space only once the original header and all its wrapped
    // continuations have scrolled away. Always leave a row for data.
    fn pinned_at(&self, top: isize) -> u16 {
        if self.header.is_none() || self.height < 2 || self.rows.is_empty() {
            return 0;
        }
        let source = self.rows[(top.max(0) as usize).min(self.rows.len() - 1)].source;
        match self.table.get(source) {
            Some(Some(row)) if !row.header => (self.height - 1).min(2),
            _ => 0,
        }
    }

    fn body_height(&self) -> u16 {
        self.height - self.pinned_at(self.top)
    }

    fn capacity(&self) -> isize {
        self.columns as isize * self.body_height() as isize
    }

    fn visible_range(&self) -> std::ops::Range<usize> {
        let start = self.top.max(0) as usize;
        let end = (self.top + self.capacity()) as usize;
        start..end.min(self.rows.len())
    }

    fn visible(&self) -> impl Iterator<Item = &Row> {
        self.rows[self.visible_range()].iter()
    }

    // G and follow mode always use the last full screen.
    fn end(&self) -> isize {
        let columns = self.columns as isize;
        let unpinned = self.rows.len() as isize - columns * self.height as isize;
        let reserved = self.pinned_at(unpinned) as isize * columns;
        (unpinned + reserved).max(0)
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

    // Ordinary movement can return from an uppercase step one row at a time.
    fn limit_scroll(&mut self, previous: isize) {
        if !self.scroll_past_start {
            self.top = self.top.max(previous.min(0));
        }
        if !self.scroll_past_end {
            self.top = self.top.min(previous.max(self.end()));
        }
    }

    pub fn set_chop(&mut self, chop: bool) {
        if self.chop != chop {
            self.chop = chop;
            self.left = 0;
            // Rebuild on the next draw, keeping the first visible source line.
            self.width = 0;
        }
    }

    fn pan(&mut self, right: bool) {
        let width = usize::from(self.width);
        let step = (width / 2).max(1);
        if right {
            if !self.chop {
                if !self
                    .visible()
                    .any(|row| layout::line_width(&self.document.lines[row.source]) > width)
                {
                    return;
                }
                self.set_chop(true);
            }
            self.left = self.left.saturating_add(step);
        } else {
            self.left = self.left.saturating_sub(step);
        }
    }

    fn handle(&mut self, key: KeyEvent) -> bool {
        self.notice = None;
        let screen = self.capacity();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let half = (screen / 2).max(1);
        if self.following
            && (matches!(key.code, KeyCode::Char('F') | KeyCode::Esc)
                || ctrl && matches!(key.code, KeyCode::Char('c' | 'x')))
        {
            self.following = false;
            self.help = None;
            return true;
        }
        if let Some(scroll) = self.help {
            match key.code {
                KeyCode::Char('c') if ctrl => return false,
                KeyCode::Char('j') | KeyCode::Down => self.help = Some(scroll + 1),
                KeyCode::Char('k') | KeyCode::Up => self.help = Some(scroll.saturating_sub(1)),
                KeyCode::Char('?' | 'q' | 'Q') | KeyCode::Esc => self.help = None,
                _ => {}
            }
            return true;
        }
        let previous = self.top;
        match key.code {
            KeyCode::Char('F') => {
                self.following = true;
                self.top = self.end();
                return true;
            }
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('P') => self.pretty = !self.pretty,
            KeyCode::Char('S') => self.set_chop(!self.chop),
            KeyCode::Right => self.pan(true),
            KeyCode::Left => self.pan(false),
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => return false,
            KeyCode::Char('c') if ctrl => return false,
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
            self.limit_scroll(previous);
        }
        self.clamp_top();
        if self.top < previous || self.top > self.end() {
            self.following = false;
        }
        true
    }
}
