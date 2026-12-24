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

enum Sizing {
    Fixed(u16),
    Auto { target: u16 },
}

impl Sizing {
    fn auto(document: &Text<'_>) -> Self {
        // Ignore blank lines and occasional outliers. Measure terminal cells,
        // so syntax colors cost nothing and wide characters count twice.
        let mut widths: Vec<_> = document
            .lines
            .iter()
            .map(Line::width)
            .filter(|&n| n > 0)
            .collect();
        let index = (widths.len() * 9).div_ceil(10).saturating_sub(1);
        let target = if widths.is_empty() {
            60
        } else {
            (*widths.select_nth_unstable(index).1).clamp(60, 100) as u16
        };
        Self::Auto { target }
    }

    fn count(&self, width: u16, height: u16, lines: usize) -> u16 {
        let available = width.saturating_add(1);
        match *self {
            Self::Fixed(count) => count.min(available / 3).max(1),
            Self::Auto { target } => {
                let fit = available / (target + 1);
                let needed = lines.div_ceil(usize::from(height));
                usize::from(fit).min(needed).max(1) as u16
            }
        }
    }
}

struct Row {
    source: usize,
    line: Line<'static>,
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

    pub fn update(&mut self, text: Text<'static>, replace: bool, partial: bool) {
        let start = if replace {
            0
        } else {
            self.document
                .lines
                .len()
                .saturating_sub(usize::from(partial))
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

    fn reflow(&mut self, start: usize) {
        self.rows
            .truncate(self.rows.partition_point(|row| row.source < start));
        let limit = if self.chop {
            usize::MAX
        } else {
            usize::from(self.width)
        };
        for (index, line) in self.document.lines.iter().enumerate().skip(start) {
            wrap(&mut self.rows, index, line, limit);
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

    fn layout(&mut self, area: Rect) {
        self.height = area.height.saturating_sub(1).max(1);
        self.columns = self
            .sizing
            .count(area.width, self.height, self.document.lines.len());
        let width = area.width.saturating_sub(self.columns - 1) / self.columns;
        if width != self.width {
            let source = self.rows.get(self.top).map_or(0, |row| row.source);
            let start = self.rows.partition_point(|row| row.source < source);
            let offset = (self.top - start) * usize::from(self.width);

            self.width = width.max(1);
            self.reflow(0);

            let start = self.rows.partition_point(|row| row.source < source);
            let last = self
                .rows
                .partition_point(|row| row.source <= source)
                .saturating_sub(1);
            self.top = (start + offset / usize::from(self.width)).min(last);
        }
        self.top = if self.following {
            self.end()
        } else {
            self.top.min(self.end())
        };
        if self.left > 0 {
            let widest = self
                .rows
                .iter()
                .skip(self.top)
                .take(self.capacity())
                .map(|row| row.line.width())
                .max()
                .unwrap_or_default();
            self.left = self
                .left
                .min(widest.saturating_sub(usize::from(self.width)));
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

    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        if area.is_empty() {
            return;
        }
        self.layout(area);

        if let Some(scroll) = &mut self.help {
            let start = (*scroll).min(HELP.len().saturating_sub(usize::from(self.height)));
            *scroll = start;
            for (y, &(keys, action)) in HELP.iter().skip(start).take(self.height.into()).enumerate()
            {
                let line = Line::from(vec![format!(" {keys:<14}").cyan().bold(), action.into()]);
                frame.render_widget(line, Rect::new(area.x, area.y + y as u16, area.width, 1));
            }
            frame.render_widget(
                " ? / q / Esc  close help    j/k  scroll ".black().on_cyan(),
                Rect::new(area.x, area.bottom() - 1, area.width, 1),
            );
            return;
        }

        for col in 0..self.columns {
            let x = area.x + col * self.width.saturating_add(1);
            let first = self.top + usize::from(col) * usize::from(self.height);
            for y in 0..area.height - 1 {
                if col > 0 {
                    frame.render_widget("│".dark_gray(), Rect::new(x - 1, area.y + y, 1, 1));
                }
                if let Some(row) = self.rows.get(first + usize::from(y)) {
                    let rect = Rect::new(x, area.y + y, self.width, 1);
                    if self.left == 0 {
                        frame.render_widget(&row.line, rect);
                    } else {
                        draw_slice(frame, rect, &row.line, self.left);
                    }
                }
            }
        }

        let last = (self.top + self.capacity()).min(self.rows.len());
        let status = Line::from(vec![
            if self.following {
                " FOLLOW  ^C stop ".black().on_green().bold()
            } else {
                " flowless ".black().on_cyan().bold()
            },
            format!(
                "  {}–{} / {}   {} cols   ",
                (self.top + 1).min(last),
                last,
                self.rows.len(),
                self.columns
            )
            .white(),
            if self.chop {
                format!("x+{}   S wrap   ", self.left).cyan()
            } else {
                Span::default()
            },
            "? help   q quit   F follow   j/k row   e/y 5 rows   h/l column   ←/→ pan".gray(),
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

// Clip by display cells, preserving styles and leaving partial wide glyphs blank.
fn draw_slice(frame: &mut Frame, rect: Rect, line: &Line<'_>, left: usize) {
    let mut pos = 0;
    let right = left + usize::from(rect.width);
    for glyph in line.styled_graphemes(Style::default()) {
        let end = pos + glyph.symbol.width();
        if end > right {
            break;
        }
        if pos >= left && end > pos {
            frame.buffer_mut().set_string(
                rect.x + (pos - left) as u16,
                rect.y,
                glyph.symbol,
                glyph.style,
            );
        }
        pos = end;
    }
}

const HELP: &[(&str, &str)] = &[
    ("j / k", "One row forward / back (also Down / Up)"),
    ("e / y", "Five rows forward / back"),
    ("h / l", "Previous / next column"),
    ("Left / Right", "Pan long lines by half a column"),
    ("S", "Toggle wrapping and reset horizontal position"),
    ("d / u", "Half a screen forward / back"),
    ("f / b", "Full screen forward / back"),
    ("Space / PgDn", "Next screen"),
    ("PgUp", "Previous screen"),
    ("g / G", "Start / end (also Home / End)"),
    ("Enter", "One row forward"),
    ("q / Esc", "Quit the pager or close help"),
    ("F", "Follow new lines / stop following"),
    ("Ctrl+C / ^X", "Stop following (Esc also works)"),
    ("Ctrl+C", "Quit when not following"),
];
