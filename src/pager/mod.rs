#[cfg(test)]
mod tests;

use ratatui::{
    Frame,
    crossterm::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    },
    layout::Rect,
    style::{
        Color,
        Style,
        Stylize,
    },
    text::{
        Line,
        Span,
        Text,
    },
};
use unicode_width::UnicodeWidthStr;

pub struct Pager {
    document: Text<'static>,
    requested: u16,
    columns: u16,
    height: u16,
    width: u16,
    top: usize,
    rows: Vec<Row>,
}

struct Row {
    source: usize,
    line: Line<'static>,
}

impl Pager {
    pub fn new(document: Text<'static>, requested: u16) -> Self {
        Self {
            document,
            requested,
            columns: 1,
            height: 1,
            width: 0,
            top: 0,
            rows: Vec::new(),
        }
    }

    fn capacity(&self) -> usize {
        usize::from(self.columns) * usize::from(self.height)
    }

    fn end(&self) -> usize {
        self.rows.len().saturating_sub(self.capacity())
    }

    fn layout(&mut self, area: Rect) {
        self.height = area.height.saturating_sub(1).max(1);
        // Leave space for the separator and at least one wide character.
        self.columns = self.requested.min(area.width.saturating_add(1) / 3).max(1);
        let width = area.width.saturating_sub(self.columns - 1) / self.columns;
        if width != self.width {
            let source = self.rows.get(self.top).map_or(0, |row| row.source);
            let start = self.rows.partition_point(|row| row.source < source);
            let offset = (self.top - start) * usize::from(self.width);

            self.width = width.max(1);
            self.rows.clear();
            for (index, line) in self.document.lines.iter().enumerate() {
                wrap(&mut self.rows, index, line, usize::from(self.width));
            }

            let start = self.rows.partition_point(|row| row.source < source);
            let last = self
                .rows
                .partition_point(|row| row.source <= source)
                .saturating_sub(1);
            self.top = (start + offset / usize::from(self.width)).min(last);
        }
        self.top = self.top.min(self.end());
    }

    pub fn handle(&mut self, key: KeyEvent) -> bool {
        let screen = self.capacity();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let half = (screen / 2).max(1);
        match key.code {
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => return false,
            KeyCode::Char('c') if ctrl => return false,
            KeyCode::Char('j' | 'e') | KeyCode::Down | KeyCode::Enter => self.top += 1,
            KeyCode::Char('k' | 'y') | KeyCode::Up => self.top = self.top.saturating_sub(1),
            KeyCode::Char('f' | ' ') | KeyCode::PageDown => self.top += screen,
            KeyCode::Char('b') | KeyCode::PageUp => self.top = self.top.saturating_sub(screen),
            KeyCode::Char('d') => self.top += half,
            KeyCode::Char('u') => self.top = self.top.saturating_sub(half),
            KeyCode::Right | KeyCode::Char('l') => self.top += usize::from(self.height),
            KeyCode::Left | KeyCode::Char('h') => {
                self.top = self.top.saturating_sub(usize::from(self.height))
            }
            KeyCode::Char('g') | KeyCode::Home => self.top = 0,
            KeyCode::Char('G') | KeyCode::End => self.top = self.end(),
            _ => {}
        }
        self.top = self.top.min(self.end());
        true
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        if area.is_empty() {
            return;
        }
        self.layout(area);

        for col in 0..self.columns {
            let x = area.x + col * self.width.saturating_add(1);
            let first = self.top + usize::from(col) * usize::from(self.height);
            for y in 0..area.height - 1 {
                if col > 0 {
                    frame.render_widget("│".dark_gray(), Rect::new(x - 1, area.y + y, 1, 1));
                }
                if let Some(row) = self.rows.get(first + usize::from(y)) {
                    frame.render_widget(&row.line, Rect::new(x, area.y + y, self.width, 1));
                }
            }
        }

        let last = (self.top + self.capacity()).min(self.rows.len());
        let status = Line::from(vec![
            " flowless ".black().on_cyan().bold(),
            format!(
                "  {}–{} / {}   {} cols   ",
                (self.top + 1).min(last),
                last,
                self.rows.len(),
                self.columns
            )
            .white(),
            "j/k row   h/l column   f/b screen   q quit".gray(),
        ])
        .bg(Color::Indexed(236));
        frame.render_widget(status, Rect::new(area.x, area.bottom() - 1, area.width, 1));
    }
}

fn wrap(rows: &mut Vec<Row>, source: usize, line: &Line<'_>, width: usize) {
    let mut used = 0;
    let mut output = Line::default();
    for glyph in line.styled_graphemes(Style::default()) {
        let mut symbol = glyph.symbol;
        if symbol == "\t" {
            symbol = &"    "[..(4 - used % 4).min(width)];
        } else if symbol.chars().any(char::is_control) {
            continue;
        }
        if used + symbol.width() > width && used > 0 {
            rows.push(Row {
                source,
                line: std::mem::take(&mut output),
            });
            used = 0;
        }
        used += symbol.width();
        match output.spans.last_mut() {
            Some(last) if last.style == glyph.style => last.content.to_mut().push_str(symbol),
            _ => output.push_span(Span::styled(symbol.to_owned(), glyph.style)),
        }
    }
    rows.push(Row {
        source,
        line: output,
    });
}
