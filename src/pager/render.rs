use super::Pager;
use ratatui::{
    Frame,
    layout::Rect,
    style::{
        Color,
        Modifier,
        Style,
        Stylize,
    },
    text::{
        Line,
        Span,
    },
};
use unicode_width::UnicodeWidthStr;

impl Pager {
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

        let overscrolled = self.top < 0 || self.top > self.end();
        for col in 0..self.columns {
            let x = area.x + col * self.width.saturating_add(1);
            let first = self.top + col as isize * self.height as isize;
            for y in 0..area.height - 1 {
                if col > 0 {
                    frame.render_widget("│".dark_gray(), Rect::new(x - 1, area.y + y, 1, 1));
                }
                let index = first + y as isize;
                let rect = Rect::new(x, area.y + y, self.width, 1);
                if index >= 0
                    && let Some(row) = self.rows.get(index as usize)
                {
                    if self.left == 0 {
                        frame.render_widget(&row.line, rect);
                    } else {
                        draw_slice(frame, rect, &row.line, self.left);
                    }
                    if let Some(selection) = self.selection {
                        let cells = selection.cells(row.source);
                        let offset = row.offset + self.left;
                        let start = cells.start.saturating_sub(offset);
                        let end = cells
                            .end
                            .saturating_sub(offset)
                            .min(row.line.width().saturating_sub(self.left))
                            .min(self.width as usize);
                        if start < end {
                            let selected =
                                Rect::new(x + start as u16, rect.y, (end - start) as u16, 1);
                            frame.buffer_mut().set_style(
                                selected,
                                Style::default().add_modifier(Modifier::REVERSED),
                            );
                        }
                    }
                } else if overscrolled {
                    frame.render_widget("~".dark_gray(), rect);
                }
            }
        }

        let visible = self.visible_range();
        let status = Line::from(vec![
            if let Some(message) = &self.notice {
                format!(" {message} ").black().on_cyan()
            } else if self.following {
                " FOLLOW  ^C stop ".black().on_green().bold()
            } else {
                " flowless ".black().on_cyan().bold()
            },
            format!(
                "  {}–{} / {}   {} cols   ",
                (visible.start + 1).min(visible.end),
                visible.end,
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
    ("J / K", "One row forward / back, even past file edges"),
    ("E / Y", "Five rows forward / back, even past file edges"),
    ("Left drag", "Select text and copy on release"),
    ("Wheel", "Scroll three rows, even past file edges"),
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
