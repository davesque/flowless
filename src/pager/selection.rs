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
struct HeaderCell {
    pane: usize,
    start: usize,
    end: usize,
}

// A header is ordered at the boundary before its pane's first data cell.
// Its own columns never participate in the data range.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Point {
    line: usize,
    start: usize,
    end: usize,
    header: Option<HeaderCell>,
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    anchor: Point,
    head: Point,
    dragging: bool,
}

impl Point {
    fn position(self) -> (usize, usize) {
        (self.line, self.start)
    }
}

impl Selection {
    fn header_cells(self) -> Option<(usize, Range<usize>)> {
        let first = self.anchor.min(self.head).header?;
        let end = self
            .anchor
            .max(self.head)
            .header
            .filter(|last| last.pane == first.pane)
            .map_or(usize::MAX, |last| last.end);
        (self.anchor != self.head).then_some((first.pane, first.start..end))
    }

    fn data_lines(self) -> Range<usize> {
        let first = self.anchor.min(self.head);
        let last = self.anchor.max(self.head);
        if first.header.is_some() && first.header.map(|h| h.pane) == last.header.map(|h| h.pane) {
            return 0..0;
        }
        let include_last = last.header.is_none() || last.end > 0;
        first.line..last.line + usize::from(include_last)
    }

    pub(super) fn relocate_header(
        &mut self,
        old: &crate::document::SourceMap,
        new: &crate::document::SourceMap,
    ) {
        for point in [&mut self.anchor, &mut self.head] {
            if let Some(cell) = &mut point.header {
                let width = cell.end - cell.start;
                cell.start = old.relocate(new, cell.start);
                cell.end = cell.start + width;
            }
        }
    }

    pub(super) fn relocate(
        &mut self,
        index: usize,
        old: &crate::document::SourceMap,
        new: &crate::document::SourceMap,
    ) {
        for point in [&mut self.anchor, &mut self.head] {
            if point.line == index && !(point.header.is_some() && point.start == 0) {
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
        self.anchor != self.head && self.data_lines().contains(&line)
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
        let data = self.data_lines();
        if let Some((_, cells)) = self.header_cells()
            && let Some(header) = &pager.header
            && let Some(raw) = header.source.selected(cells)
            && !raw.is_empty()
        {
            text.push_str(raw);
            if !data.is_empty() {
                text.push_str(header.source.ending());
            }
        }
        for line in data.clone() {
            if line > data.start {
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
        self.highlight_cells(
            row,
            selection.cells(row.source),
            &self.document.lines[row.source],
        )
    }

    pub(super) fn header_highlight(&self, pane: usize, row: &layout::Row) -> Range<u16> {
        let Some(selection) = self.selection else {
            return 0..0;
        };
        let Some((selected, cells)) = selection.header_cells() else {
            return 0..0;
        };
        if pane != selected
            || (!selection.data_lines().is_empty()
                && self.header_boundary(pane)
                    != Some(selection.anchor.min(selection.head).position()))
        {
            return 0..0;
        }
        self.highlight_cells(row, cells, self.header.as_ref().unwrap())
    }

    fn highlight_cells(
        &self,
        row: &layout::Row,
        cells: Range<usize>,
        line: &crate::document::DocumentLine,
    ) -> Range<u16> {
        if cells.start == 0 && (cells.end == usize::MAX || cells.end >= layout::line_width(line)) {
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

    fn header_boundary(&self, pane: usize) -> Option<(usize, usize)> {
        let first = (self.top + pane as isize * self.body_height() as isize).max(0) as usize;
        if let Some(row) = self.rows.get(first) {
            Some((row.source, row.offset))
        } else {
            self.rows
                .last()
                .map(|row| (row.source, row.offset + row.line.width()))
        }
    }

    fn hit(&self, event: MouseEvent) -> Option<(&layout::Row, u16)> {
        let stride = self.width as usize + 1;
        let pane = event.column as usize / stride;
        let x = event.column as usize % stride;
        if pane >= self.panes as usize || x >= self.width as usize || event.row >= self.height {
            return None;
        }
        let height = self.body_height() as isize;
        let first = self.top + pane as isize * height;
        let Some(y) = event.row.checked_sub(self.pinned()) else {
            if let Some(row) = self.header_rows.get(event.row as usize) {
                return Some((row, x as u16));
            }
            // The separator can extend a drag but cannot start one.
            if matches!(
                event.kind,
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
            ) {
                return Some((self.header_rows.last()?, 0));
            }
            return None;
        };
        let index = first + y as isize;
        let row = self.rows.get(usize::try_from(index).ok()?)?;
        Some((row, x as u16))
    }

    fn point(&self, event: MouseEvent) -> Option<Point> {
        let (row, x) = self.hit(event)?;
        let x = usize::from(x);
        let header = event.row < self.pinned();
        let line = if header {
            self.header.as_ref()?
        } else {
            &self.document.lines[row.source]
        };
        let cell = row.offset + self.left + x;
        let width = row.line.width();
        let cells =
            if self.left + x >= width || (header && event.row as usize == self.header_rows.len()) {
                let end = row.offset + width;
                end..end
            } else {
                layout::glyphs(line)
                    .find(|g| g.cells.contains(&cell))?
                    .cells
            };
        if header {
            let pane = event.column as usize / (self.width as usize + 1);
            let (line, boundary) = self.header_boundary(pane)?;
            return Some(Point {
                line,
                start: boundary,
                end: boundary,
                header: Some(HeaderCell {
                    pane,
                    start: cells.start,
                    end: cells.end,
                }),
            });
        }
        Some(Point {
            line: row.source,
            start: cells.start,
            end: cells.end,
            header: None,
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
                        self.hit(event).is_some_and(|(row, x)| {
                            let range = if event.row < self.pinned() {
                                let pane = event.column as usize / (self.width as usize + 1);
                                self.header_highlight(pane, row)
                            } else {
                                self.highlight(row)
                            };
                            range.contains(&x)
                        })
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
