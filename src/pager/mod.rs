mod layout;
mod render;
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
    text::Text,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Replace,
    Append,
    CompleteLastLine,
}

pub struct Pager {
    document: Text<'static>,
    sizing: Sizing,
    columns: u16,
    height: u16,
    width: u16,
    top: usize,
    pub following: bool,
    chop: bool,
    left: usize,
    help: Option<usize>,
    rows: Vec<Row>,
}

impl Pager {
    pub fn new(document: Text<'static>, requested: Option<u16>) -> Self {
        Self {
            sizing: requested.map_or_else(|| Sizing::auto(&document), Sizing::Fixed),
            document,
            columns: 1,
            height: 1,
            width: 0,
            top: 0,
            following: false,
            chop: false,
            left: 0,
            help: None,
            rows: Vec::new(),
        }
    }

    pub fn update(&mut self, text: Text<'static>, update: Update) {
        let count = self.document.lines.len();
        let start = match update {
            Update::Replace => 0,
            Update::Append => count,
            Update::CompleteLastLine => count.saturating_sub(1),
        };
        self.document.lines.truncate(start);
        self.document.lines.extend(text.lines);
        if start == 0 && matches!(self.sizing, Sizing::Auto { .. }) {
            self.sizing = Sizing::auto(&self.document);
        }
        if self.width > 0 {
            self.reflow(start);
        }
    }

    fn capacity(&self) -> usize {
        usize::from(self.columns) * usize::from(self.height)
    }

    fn end(&self) -> usize {
        self.rows.len().saturating_sub(self.capacity())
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
                let mut visible = self.rows.iter().skip(self.top).take(self.capacity());
                if !visible.any(|row| self.document.lines[row.source].width() > width) {
                    return;
                }
                self.set_chop(true);
            }
            self.left = self.left.saturating_add(step);
        } else {
            self.left = self.left.saturating_sub(step);
        }
    }

    pub fn handle(&mut self, key: KeyEvent) -> bool {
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
            }
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('S') => self.set_chop(!self.chop),
            KeyCode::Right => self.pan(true),
            KeyCode::Left => self.pan(false),
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => return false,
            KeyCode::Char('c') if ctrl => return false,
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Enter => self.top += 1,
            KeyCode::Char('k') | KeyCode::Up => self.top = self.top.saturating_sub(1),
            KeyCode::Char('e') => self.top += 5,
            KeyCode::Char('y') => self.top = self.top.saturating_sub(5),
            KeyCode::Char('f' | ' ') | KeyCode::PageDown => self.top += screen,
            KeyCode::Char('b') | KeyCode::PageUp => self.top = self.top.saturating_sub(screen),
            KeyCode::Char('d') => self.top += half,
            KeyCode::Char('u') => self.top = self.top.saturating_sub(half),
            KeyCode::Char('l') => self.top += usize::from(self.height),
            KeyCode::Char('h') => self.top = self.top.saturating_sub(usize::from(self.height)),
            KeyCode::Char('g') | KeyCode::Home => self.top = 0,
            KeyCode::Char('G') | KeyCode::End => self.top = self.end(),
            _ => {}
        }
        if self.top < previous {
            self.following = false;
        }
        self.top = self.top.min(self.end());
        true
    }
}
