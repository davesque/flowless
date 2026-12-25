use super::Pager;
use crossterm::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize,
    text::Line,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) struct Prompt {
    prefix: char,
    text: String,
    cursor: usize,
    history: usize,
    draft: String,
}

impl Prompt {
    pub(super) fn new(prefix: char, history: usize) -> Self {
        Self {
            prefix,
            text: String::new(),
            cursor: 0,
            history,
            draft: String::new(),
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect) {
        let (before, after) = self.text.split_at(self.cursor);
        let current = after.graphemes(true).next().unwrap_or("");
        let room = usize::from(area.width).saturating_sub(1 + current.width().max(1));
        let mut width = 0;
        let mut start = before.len();
        for (i, g) in before.grapheme_indices(true).rev() {
            width += g.width();
            if width > room {
                break;
            }
            start = i;
        }
        let cursor = if current.is_empty() { " " } else { current };
        let line = Line::from(vec![
            self.prefix.to_string().cyan(),
            before[start..].into(),
            cursor.reversed(),
            after[current.len()..].into(),
        ]);
        frame.render_widget(line, area);
    }

    fn edit(&mut self, key: KeyEvent, history: &[String]) {
        use KeyCode::*;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let before = &self.text[..self.cursor];
        let prev = before
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len);
        match key.code {
            Tab if self.prefix == ':'
                && self.cursor == self.text.len()
                && !self.text.is_empty()
                && "help".starts_with(&self.text) =>
            {
                self.text.push_str(&"help"[self.cursor..]);
                self.cursor = self.text.len();
            }
            Left => self.cursor = prev,
            Right => self.cursor = next,
            Home | Char('a') if ctrl || key.code == Home => self.cursor = 0,
            End | Char('e') if ctrl || key.code == End => self.cursor = self.text.len(),
            Backspace => {
                self.text.drain(prev..self.cursor);
                self.cursor = prev;
            }
            Delete => {
                self.text.drain(self.cursor..next);
            }
            Char('u') if ctrl => {
                self.text.drain(..self.cursor);
                self.cursor = 0;
            }
            Char('w') if ctrl => {
                let start = before
                    .trim_end()
                    .trim_end_matches(|c: char| !c.is_whitespace())
                    .len();
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            Up | Down if self.prefix != ':' => {
                if self.history == history.len() {
                    self.draft.clone_from(&self.text);
                }
                self.history = if key.code == Up {
                    self.history.saturating_sub(1)
                } else {
                    (self.history + 1).min(history.len())
                };
                self.text
                    .clone_from(history.get(self.history).unwrap_or(&self.draft));
                self.cursor = self.text.len();
            }
            Char(c) if !ctrl && !c.is_control() => {
                self.text.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            _ => {}
        }
    }
}

impl Pager {
    pub(super) fn prompt_key(&mut self, key: KeyEvent) {
        if Self::clears_highlights(key) {
            return;
        }
        let mut prompt = self.prompt.take().unwrap();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == KeyCode::Esc
            || ctrl && key.code == KeyCode::Char('c')
            || key.code == KeyCode::Backspace && prompt.text.is_empty()
        {
            return;
        }
        if key.code != KeyCode::Enter {
            prompt.edit(key, &self.search.history);
            self.prompt = Some(prompt);
        } else if prompt.prefix == ':' {
            match prompt.text.trim() {
                "h" | "help" => self.help = Some(0),
                _ => self.notice = Some("Unknown command".into()),
            }
        } else {
            self.start_search(prompt.text, prompt.prefix == '?');
        }
    }
}
