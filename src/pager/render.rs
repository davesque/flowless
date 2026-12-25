use super::Pager;
use ratatui::{
    Frame,
    layout::Rect,
    style::{
        Color,
        Style,
        Stylize,
    },
    text::{
        Line,
        Span,
    },
    widgets::{
        Block,
        Clear,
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
                " F1 / q / Esc  close help    j/k  scroll "
                    .black()
                    .on_cyan(),
                Rect::new(area.x, area.bottom() - 1, area.width, 1),
            );
            return;
        }

        let pinned = self.pinned_at(self.top);
        let overscrolled = self.top < 0 || self.top > self.end();
        let mut matches = Vec::new();
        let mut matched_line = None;
        for col in 0..self.columns {
            let x = area.x + col * self.width.saturating_add(1);
            let first = self.top + col as isize * self.body_height() as isize;
            for y in 0..area.height - 1 {
                if col > 0 {
                    frame.render_widget("│".dark_gray(), Rect::new(x - 1, area.y + y, 1, 1));
                }
                let rect = Rect::new(x, area.y + y, self.width, 1);
                if y < pinned {
                    if y == 0 {
                        let header = self.header.as_deref().unwrap();
                        draw_slice(frame, rect, header, self.left);
                        if self.search.highlighted {
                            let marks = self.search.highlights(usize::MAX, &header.to_string());
                            self.draw_matches(frame, rect, self.left, &marks);
                        }
                    } else {
                        frame.render_widget("─".repeat(self.width as usize).dark_gray(), rect);
                    }
                    continue;
                }
                let index = first + (y - pinned) as isize;
                if index >= 0
                    && let Some(row) = self.rows.get(index as usize)
                {
                    draw_slice(frame, rect, &row.line, self.left);
                    let highlight = self.highlight(row);
                    if !highlight.is_empty() {
                        let selected = Rect::new(
                            x + highlight.start,
                            rect.y,
                            highlight.end - highlight.start,
                            1,
                        );
                        frame.buffer_mut().set_style(selected, self.selection_style);
                    }
                    if self.search.highlighted {
                        if matched_line != Some(row.source) {
                            matched_line = Some(row.source);
                            matches = self.search.highlights(
                                row.source,
                                &self.document.lines[row.source].to_string(),
                            );
                        }
                        self.draw_matches(frame, rect, row.offset + self.left, &matches);
                    }
                } else if overscrolled {
                    frame.render_widget("~".dark_gray(), rect);
                }
            }
        }

        if let Some(prompt) = &self.prompt {
            prompt.draw(frame, Rect::new(area.x, area.bottom() - 1, area.width, 1));
            return;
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
            if let Some(location) = &self.location {
                format!("  {location}   {} cols   ", self.columns)
            } else {
                format!(
                    "  {}–{} / {}   {} cols   ",
                    (visible.start + 1).min(visible.end),
                    visible.end,
                    self.rows.len(),
                    self.columns
                )
            }
            .white(),
            if self.pretty {
                if self.formatted {
                    format!("{}   ", self.format.label()).cyan()
                } else {
                    format!("Original ({} unavailable)   ", self.format.label()).yellow()
                }
            } else {
                Span::default()
            },
            if self.chop {
                format!("x+{}   S wrap   ", self.left).cyan()
            } else {
                Span::default()
            },
            ":h help   / ? search   q quit   F follow   j/k row   e/y 5 rows   h/l column   ←/→ pan".gray(),
        ])
        .bg(Color::Indexed(236));
        frame.render_widget(status, Rect::new(area.x, area.bottom() - 1, area.width, 1));

        if let Some(action) = &mut self.menu {
            // Use the rendered item's bounds for hit testing, including after resize.
            let border = area.width >= 6 && area.height >= 3;
            let block = if border {
                Block::bordered().border_style(Color::DarkGray)
            } else {
                Block::default()
            };
            let inset = u16::from(border);
            let popup = Rect::new(
                action.x.saturating_sub(inset),
                action.y.saturating_sub(inset),
                10 + 2 * inset,
                1 + 2 * inset,
            )
            .clamp(area);
            *action = block.inner(popup);
            frame.render_widget(Clear, popup);
            frame.render_widget(block, popup);
            let label = if action.width >= 10 {
                " Copy   c "
            } else {
                "Copy"
            };
            frame.render_widget(label.white().on_dark_gray().bold(), *action);
        }
    }

    fn draw_matches(
        &self,
        frame: &mut Frame,
        rect: Rect,
        start: usize,
        matches: &[(std::ops::Range<usize>, bool)],
    ) {
        let end = start + usize::from(rect.width);
        for (cells, current) in &matches[matches.partition_point(|(cells, _)| cells.end <= start)..]
        {
            if cells.start >= end {
                break;
            }
            let x = cells.start.max(start);
            // Tomorrow Night Search and IncSearch, independent of the syntax colors.
            let style = match (self.monochrome, *current) {
                (true, true) => Style::default().reversed().bold().underlined(),
                (true, false) => Style::default().underlined(),
                (false, current) => {
                    let text = Style::default()
                        .fg(Color::Rgb(0x28, 0x2a, 0x2e))
                        .not_reversed()
                        .not_dim();
                    if current {
                        text.bg(Color::Rgb(0xde, 0x93, 0x5f)).bold()
                    } else {
                        text.bg(Color::Rgb(0xf0, 0xc6, 0x74))
                    }
                }
            };
            frame.buffer_mut().set_style(
                Rect::new(
                    rect.x + (x - start) as u16,
                    rect.y,
                    (cells.end.min(end) - x) as u16,
                    1,
                ),
                style,
            );
        }
    }
}

// Clip by display cells, preserving styles and leaving partial wide glyphs blank.
fn draw_slice(frame: &mut Frame, rect: Rect, line: &Line<'_>, left: usize) {
    if left == 0 {
        frame.render_widget(line, rect);
        return;
    }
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
    ("/ and ?", "Search forward / backward with a regex"),
    ("n / N", "Repeat search / reverse direction"),
    ("Esc / Ctrl+H", "Clear highlights while browsing"),
    ("Esc / Ctrl+C", "Cancel prompt or interrupt search"),
    ("Enter", "Search (empty repeats the last pattern)"),
    ("Up / Down", "Browse search history in the prompt"),
    ("Left / Right", "Move the prompt cursor"),
    ("Ctrl+A / E", "Prompt start / end (also Home / End)"),
    ("Ctrl+U / W", "Erase to start / erase previous word"),
    (":h / :help", "Open help with Enter (also F1)"),
    ("P", "Toggle pretty-printing"),
    ("Left drag", "Highlight lines and select text"),
    ("Right-click", "Show Copy on highlighted text"),
    ("c", "Copy the selected text"),
    ("Wheel", "Scroll one row, even past file edges"),
    ("h / l", "Previous / next column"),
    (
        "Left / Right",
        "Pan one table field or half a display column",
    ),
    ("0 / $", "Pan to the start / end of visible lines"),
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
