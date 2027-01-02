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
            super::help::draw(frame, scroll);
            return;
        }

        let pinned = self.pinned();
        let overscrolled = self.top < 0 || self.top > self.end();
        let mut matches = Vec::new();
        let mut matched_line = None;
        for pane in 0..self.panes {
            let x = area.x + pane * self.width.saturating_add(1);
            let first = self.top + pane as isize * self.body_height() as isize;
            for y in 0..area.height - 1 {
                if pane > 0 {
                    frame.render_widget("│".dark_gray(), Rect::new(x - 1, area.y + y, 1, 1));
                }
                let rect = Rect::new(x, area.y + y, self.width, 1);
                let row = if y < pinned {
                    let Some(row) = self.header_rows.get(y as usize) else {
                        frame.render_widget("─".repeat(self.width as usize).dark_gray(), rect);
                        continue;
                    };
                    Some(row)
                } else {
                    let index = first + (y - pinned) as isize;
                    self.rows.get(index as usize)
                };
                if let Some(row) = row {
                    draw_slice(frame, rect, &row.line, self.left);
                    let highlight = if y < pinned {
                        self.header_highlight(pane as usize, row)
                    } else {
                        self.highlight(row)
                    };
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
                        let source = if y < pinned && (pane != 0 || !self.original_header()) {
                            usize::MAX
                        } else {
                            row.source
                        };
                        if matched_line != Some(source) {
                            matched_line = Some(source);
                            let line = if y < pinned {
                                self.header.as_deref().unwrap()
                            } else {
                                &self.document.lines[source]
                            };
                            matches = self.search.highlights(source, &line.to_string());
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
        let unit = if self.panes == 1 { "pane" } else { "panes" };
        let status = Line::from(vec![
            if let Some(message) = &self.notice {
                format!(" {message} ").black().on_cyan()
            } else if self.following {
                " FOLLOW  ^C stop ".black().on_green().bold()
            } else {
                Span::default()
            },
            if let Some(location) = &self.location {
                format!("  {location}   {} {unit}   ", self.panes)
            } else {
                let (start, end) = self.visible_line_range();
                format!(
                    "  lines {start}–{end}/{}   {} {unit}   ",
                    self.document.lines.len(),
                    self.panes
                )
            }
            .white(),
            if self.pretty {
                if self.formatted {
                    format!("{}   ", self.format.label()).cyan()
                } else {
                    format!("Raw {} (formatting unavailable)   ", self.format.label()).yellow()
                }
            } else {
                Span::default()
            },
            if self.chop
                && self.visible().any(|row| {
                    matches!(
                        self.document.lines[row.source].source,
                        crate::document::SourceMap::Long(_)
                    )
                })
            {
                "S wrap   ".cyan()
            } else if self.chop {
                format!("x+{}   S wrap   ", self.left).cyan()
            } else {
                Span::default()
            },
            if self.copyable_selection().is_some() {
                ":h help   c copy"
            } else {
                ":h help"
            }
            .gray(),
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
    frame.buffer_mut().set_style(rect, line.style);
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
