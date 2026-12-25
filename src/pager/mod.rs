mod help;
mod layout;
mod prompt;
mod render;
mod search;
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
    document: crate::document::Lines,
    header: Option<std::sync::Arc<ratatui::text::Line<'static>>>,
    sizing: Sizing,
    panes: u16,
    height: u16,
    width: u16,
    // Negative positions leave space before the first display row.
    top: isize,
    pub following: bool,
    pub pretty: bool,
    pub formatted: bool,
    chop: bool,
    raw_chop: bool,
    left: usize,
    pan_column: usize,
    pan_inset: usize,
    help: Option<usize>,
    prompt: Option<prompt::Prompt>,
    search: search::Search,
    rows: Vec<Row>,
    selection: Option<Selection>,
    pub selection_style: Style,
    pub monochrome: bool,
    menu: Option<Rect>,
    notice: Option<String>,
    jump: Option<bool>,
    location: Option<String>,
    tail_fragment: bool,
    pub format: crate::pretty::Format,
}

impl Pager {
    pub fn new(document: Text<'static>, requested_panes: Option<u16>) -> Self {
        let document = document.into();
        Self {
            sizing: requested_panes.map_or_else(|| Sizing::auto(&document), Sizing::Fixed),
            document,

            header: None,
            panes: 1,
            height: 1,
            width: 0,
            top: 0,
            following: false,
            pretty: false,
            formatted: false,
            chop: false,
            raw_chop: false,
            left: 0,
            pan_column: 0,
            pan_inset: 0,
            help: None,
            prompt: None,
            search: Default::default(),
            rows: Vec::new(),
            selection: None,
            monochrome: false,
            // Base16 Tomorrow Night, base02.
            selection_style: Style::default().bg(Color::Rgb(0x37, 0x3b, 0x41)),
            menu: None,
            notice: None,
            jump: None,
            location: None,
            tail_fragment: false,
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
            self.header = update
                .text
                .lines
                .first()
                .filter(|line| line.source.header() == Some(true))
                .map(|line| std::sync::Arc::new(line.content.clone()));
        }
        self.document.lines.truncate(start);
        self.document.lines.extend(update.text.lines);
        if start == 0 && matches!(self.sizing, Sizing::Auto { .. }) {
            self.sizing = Sizing::auto(&self.document);
        }
        if self.width > 0 {
            self.reflow(start);
        }
    }

    // Reserve space only once the original header and all its wrapped
    // continuations have scrolled away. Always leave a row for data.
    fn pinned_at(&self, top: isize) -> u16 {
        if self.header.is_none() || self.height < 2 || self.rows.is_empty() {
            return 0;
        }
        let source = self.rows[(top.max(0) as usize).min(self.rows.len() - 1)].source;
        // A wrapping change can leave old rows in place until the next layout.
        match self
            .document
            .lines
            .get(source)
            .and_then(|line| line.source.header())
        {
            Some(false) => (self.height - 1).min(2),
            _ => 0,
        }
    }

    fn body_height(&self) -> u16 {
        self.height - self.pinned_at(self.top)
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

    fn visible(&self) -> impl Iterator<Item = &Row> {
        self.rows[self.visible_range()].iter()
    }

    // G and follow mode always use the last full screen.
    fn end(&self) -> isize {
        let panes = self.panes as isize;
        let unpinned = self.rows.len() as isize - panes * self.height as isize;
        let reserved = self.pinned_at(unpinned) as isize * panes;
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
        // A split line ends in its last fragment, even if earlier fragments
        // occupy more terminal cells. Keep the closing bytes reachable.
        if self.tail_fragment && self.chop {
            let last = self.visible().last().map_or(0, |row| row.line.width());
            self.pan_to(last.saturating_sub(width));
            return;
        }
        // Wrapped continuations share one logical line. Measure each only once.
        let mut previous = None;
        let mut widest = if self.pinned_at(self.top) > 0 {
            self.header.as_deref().map_or(0, layout::line_width)
        } else {
            0
        };
        for row in self.visible() {
            if previous != Some(row.source) {
                widest = widest.max(layout::line_width(&self.document.lines[row.source]));
                previous = Some(row.source);
            }
        }
        if widest > width {
            self.set_chop(true);
        }
        self.pan_to(widest.saturating_sub(width));
    }

    fn pan(&mut self, right: bool) {
        let width = usize::from(self.width);
        if !self.chop {
            if !right
                || !self
                    .visible()
                    .any(|row| layout::line_width(&self.document.lines[row.source]) > width)
            {
                return;
            }
            self.set_chop(true);
        }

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
        let screen = self.capacity();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let half = (screen / 2).max(1);
        if self.following
            && (key.code == KeyCode::Esc || ctrl && matches!(key.code, KeyCode::Char('c' | 'x')))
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
                KeyCode::F(1) | KeyCode::Char('q' | 'Q') | KeyCode::Esc => self.help = None,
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
            KeyCode::F(1) => self.help = Some(0),
            KeyCode::Char(prefix @ ('/' | '?' | ':')) => {
                self.prompt = Some(prompt::Prompt::new(prefix, self.search.history.len()))
            }
            KeyCode::Char('n' | 'N') => self.repeat_search(key.code == KeyCode::Char('N')),
            KeyCode::Esc if self.search.highlighted => self.search.highlighted = false,
            _ if Self::clears_highlights(key) => self.search.highlighted = false,
            KeyCode::Char('P') => self.set_pretty(!self.pretty),
            KeyCode::Char('S') => self.set_chop(!self.chop),
            KeyCode::Char('0') => self.pan_to(0),
            KeyCode::Char('$') => self.pan_to_end(),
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
