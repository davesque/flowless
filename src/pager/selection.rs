use std::{
    io,
    ops::Range,
};

use crossterm::event::{
    KeyCode,
    KeyEvent,
    MouseButton,
    MouseEvent,
    MouseEventKind,
};

use ratatui::layout::{
    Position,
    Rect,
};

use super::{
    Pager,
    layout,
};

// Positions are in source lines and terminal cells, independent of wrapping.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Point {
    line: usize,
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    anchor: Point,
    head: Point,
    dragging: bool,
}

impl Selection {
    pub(super) fn relocate(
        &mut self,
        index: usize,
        old: &crate::document::SourceMap,
        new: &crate::document::SourceMap,
    ) {
        for point in [&mut self.anchor, &mut self.head] {
            if point.line == index {
                let width = point.end - point.start;
                point.start = old.relocate(new, point.start);
                point.end = point.start + width;
            }
        }
    }

    pub(super) fn slide(&mut self, line: usize, delta: isize, width: usize) -> bool {
        for point in [&mut self.anchor, &mut self.head] {
            if point.line == line {
                let Some(start) = point.start.checked_add_signed(delta) else {
                    return false;
                };
                point.start = start;
                point.end = point.end.saturating_add_signed(delta);
                if point.end > width {
                    return false;
                }
            }
        }
        true
    }

    pub(super) fn last_line(self) -> usize {
        self.anchor.max(self.head).line
    }

    pub(super) fn highlights(self, line: usize) -> bool {
        self.anchor != self.head
            && (self.anchor.min(self.head).line..=self.last_line()).contains(&line)
    }

    fn cells(self, line: usize) -> Range<usize> {
        let first = self.anchor.min(self.head);
        let last = self.anchor.max(self.head);
        let start = if line == first.line { first.start } else { 0 };
        let end = if line == last.line {
            last.end
        } else {
            usize::MAX
        };
        start..end
    }

    fn text(self, pager: &Pager) -> String {
        let mut text = String::new();
        let first = self.anchor.min(self.head).line;
        for line in first..=self.last_line() {
            if line > first {
                text.push_str(pager.document.lines[line - 1].source.ending());
            }
            let cells = self.cells(line);
            if let Some(raw) = pager.document.lines[line].source.selected(cells.clone()) {
                text.push_str(raw);
                continue;
            }
            for glyph in layout::glyphs(&pager.document.lines[line]) {
                if cells.contains(&glyph.cells.start) {
                    text.push_str(glyph.symbol);
                }
            }
        }
        text
    }
}

impl Pager {
    pub(super) fn shift_selection(&mut self, delta: isize) {
        if let Some(selection) = &mut self.selection {
            let shift = |line: usize| {
                line.checked_add_signed(delta)
                    .filter(|&i| i < self.document.lines.len())
            };
            if let (Some(a), Some(b)) = (shift(selection.anchor.line), shift(selection.head.line)) {
                selection.anchor.line = a;
                selection.head.line = b;
            } else {
                self.selection = None;
                self.menu = None;
            }
        }
    }

    // Only complete source lines get a background across the pane padding.
    pub(super) fn highlight(&self, row: &layout::Row) -> Range<u16> {
        let Some(selection) = self.selection.filter(|s| s.highlights(row.source)) else {
            return 0..0;
        };
        let cells = selection.cells(row.source);
        if cells.start == 0
            && (cells.end == usize::MAX
                || cells.end >= layout::line_width(&self.document.lines[row.source]))
        {
            return 0..self.width;
        }

        let offset = row.offset + self.left;
        let visible = row
            .line
            .width()
            .saturating_sub(self.left)
            .min(self.width as usize);
        let clip = |cell: usize| cell.saturating_sub(offset).min(visible) as u16;
        clip(cells.start)..clip(cells.end)
    }

    fn hit(&self, event: MouseEvent) -> Option<(&layout::Row, u16)> {
        let stride = self.width as usize + 1;
        let pane = event.column as usize / stride;
        let x = event.column as usize % stride;
        if pane >= self.panes as usize || x >= self.width as usize || event.row >= self.height {
            return None;
        }
        let y = event.row.checked_sub(self.pinned_at(self.top))?;
        let index = self.top + pane as isize * self.body_height() as isize + y as isize;
        let row = self.rows.get(usize::try_from(index).ok()?)?;
        Some((row, x as u16))
    }

    fn point(&self, event: MouseEvent) -> Option<Point> {
        let (row, x) = self.hit(event)?;
        let x = usize::from(x);
        let line = row.source;
        let width = row.line.width();
        if self.left + x >= width {
            let end = row.offset + width;
            return Some(Point {
                line,
                start: end,
                end,
            });
        }

        // Treat both halves of a wide glyph and all cells of a tab as one unit.
        let cell = row.offset + self.left + x;
        let glyph = layout::glyphs(&self.document.lines[line]).find(|g| g.cells.contains(&cell))?;
        Some(Point {
            line,
            start: glyph.cells.start,
            end: glyph.cells.end,
        })
    }

    pub(super) fn copyable_selection(&self) -> Option<Selection> {
        self.selection.filter(|s| !s.dragging)
    }

    fn copy_selection(&mut self, copy: impl FnOnce(&str) -> io::Result<()>) {
        if let Some(selection) = self.copyable_selection() {
            self.notice = Some(match copy(&selection.text(self)) {
                Ok(()) => "Copied".into(),
                Err(error) => format!("Copy failed: {error}"),
            });
        }
    }

    pub fn key(&mut self, key: KeyEvent, copy: impl FnOnce(&str) -> io::Result<()>) -> bool {
        let menu_open = self.menu.take().is_some();
        if menu_open && key.code == KeyCode::Esc {
            return true;
        }
        if self.prompt.is_none()
            && self.help.is_none()
            && key.modifiers.is_empty()
            && (key.code == KeyCode::Char('c') || (menu_open && key.code == KeyCode::Enter))
        {
            self.copy_selection(copy);
            return true;
        }
        self.handle(key)
    }

    pub fn mouse(&mut self, event: MouseEvent, copy: impl FnOnce(&str) -> io::Result<()>) {
        use MouseEventKind::*;
        if matches!(event.kind, ScrollUp | ScrollDown) {
            self.menu = None;
            let step = if event.kind == ScrollDown { 1 } else { -1 };
            if let Some(scroll) = &mut self.help {
                *scroll = scroll.saturating_add_signed(step);
            } else {
                self.top += step;
                self.clamp_top();
                self.following = false;
                self.notice = None;
            }
            return;
        }
        if self.help.is_some() {
            return;
        }
        match event.kind {
            Down(MouseButton::Right) => {
                self.notice = None;
                self.menu = self
                    .copyable_selection()
                    .filter(|_| {
                        self.hit(event)
                            .is_some_and(|(row, x)| self.highlight(row).contains(&x))
                    })
                    .map(|_| Rect::new(event.column, event.row, 10, 1));
            }
            Down(MouseButton::Left) => {
                if let Some(action) = self.menu.take() {
                    if action.contains(Position::new(event.column, event.row)) {
                        self.copy_selection(copy);
                    }
                    return;
                }
                self.notice = None;
                self.selection = self.point(event).map(|anchor| Selection {
                    anchor,
                    head: anchor,
                    dragging: true,
                });
            }
            Drag(MouseButton::Left) | Up(MouseButton::Left) => {
                let Some(mut selection) = self.selection.filter(|s| s.dragging) else {
                    return;
                };
                if let Some(point) = self.point(event) {
                    selection.head = point;
                }
                selection.dragging = matches!(event.kind, Drag(_));
                self.selection =
                    (selection.dragging || selection.head != selection.anchor).then_some(selection);
            }
            _ => {}
        }
    }
}
