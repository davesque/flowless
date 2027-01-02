use super::Pager;
use ratatui::{
    layout::Rect,
    style::Style,
    text::{
        Line,
        Span,
    },
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) enum Sizing {
    Fixed(u16),
    Auto(Option<u16>),
}

impl Sizing {
    fn target_width(document: &crate::document::Lines) -> u16 {
        // Ignore blank lines and occasional outliers. Measure terminal cells,
        // so syntax colors cost nothing and wide characters count twice.
        let mut widths: Vec<_> = document
            .lines
            .iter()
            .map(|line| line_width(line))
            .filter(|&n| n > 0)
            .collect();
        let index = (widths.len() * 9).div_ceil(10).saturating_sub(1);
        if widths.is_empty() {
            60
        } else {
            (*widths.select_nth_unstable(index).1).clamp(60, 100) as u16
        }
    }
}

pub(super) struct Row {
    pub(super) source: usize,
    pub(super) offset: usize,
    pub(super) byte: usize,
    pub(super) end_byte: usize,
    pub(super) line: Line<'static>,
}

impl Pager {
    pub fn visible_lines(&mut self, area: Rect) -> usize {
        self.layout(area);
        self.visible_line_range().1
    }

    // Rewrap only the rows whose colors changed. Their source positions and
    // any user selection stay valid because highlighting preserves the text.
    pub fn restyle(&mut self, update: crate::decoder::DocumentUpdate) {
        let start = update.from_line;
        let end = start + update.text.lines.len();
        let first = self.rows.partition_point(|row| row.source < start);
        let last = self.rows.partition_point(|row| row.source < end);
        let limit = self.wrap_limit();
        let mut replacement = Vec::with_capacity(last - first);
        for (index, line) in (start..end).zip(update.text.lines) {
            wrap(&mut replacement, index, &line, limit);
            self.document.lines[index] = line;
        }
        self.rows.splice(first..last, replacement);
    }

    pub(super) fn reflow(&mut self, start: usize) {
        self.rows
            .truncate(self.rows.partition_point(|row| row.source < start));
        self.wrap_lines(start..self.document.lines.len());
    }

    pub(super) fn set_header(
        &mut self,
        header: Option<std::sync::Arc<crate::document::DocumentLine>>,
    ) {
        if let (Some(old), Some(new)) = (&self.header, &header)
            && std::sync::Arc::ptr_eq(old, new)
        {
            return;
        }
        if let (Some(old), Some(new), Some(selection)) =
            (&self.header, &header, &mut self.selection)
        {
            selection.relocate_header(&old.source, &new.source);
        }
        self.header = header;
        self.wrap_header();
    }

    fn wrap_header(&mut self) {
        self.header_rows.clear();
        if self.width > 0
            && let Some(header) = &self.header
        {
            let limit = self.wrap_limit();
            wrap(&mut self.header_rows, 0, header, limit);
        }
    }

    fn wrap_limit(&self) -> usize {
        if self.chop {
            usize::MAX
        } else {
            usize::from(self.width)
        }
    }

    pub(super) fn wrap_lines(&mut self, lines: std::ops::Range<usize>) {
        let limit = self.wrap_limit();
        for index in lines {
            // Keep the source record for selection, outside the scrolling rows.
            if index == 0
                && self.pinned() > 0
                && self.document.lines[index].source.header() == Some(true)
            {
                continue;
            }
            wrap(&mut self.rows, index, &self.document.lines[index], limit);
        }
    }

    pub(super) fn pane_count(&mut self, width: u16) -> u16 {
        let available = width.saturating_add(1);
        let lines = &self.document.lines;

        // Sample the first populated view, then reuse its target across
        // page replacements and resizes until the next `:panes auto`.
        let target = match &mut self.sizing {
            Sizing::Fixed(count) => return (*count).min(available / 3).max(1),
            Sizing::Auto(_) if lines.is_empty() => return 1,
            Sizing::Auto(target) => {
                *target.get_or_insert_with(|| Sizing::target_width(&self.document))
            }
        };
        let fit = (available / (target + 1)).max(1);
        if fit == 1 {
            return 1;
        }
        let cells = usize::from((width.saturating_sub(fit - 1) / fit).max(1));
        let mut height = usize::from(self.height);
        let mut lines = lines.as_slice();
        if let Some(header) = &self.header {
            let rows = if self.chop {
                1
            } else {
                line_width(header).max(1).div_ceil(cells)
            };
            if rows < height {
                height = height.saturating_sub(rows + 1).max(1);
                if lines[0].source.header() == Some(true) {
                    lines = &lines[1..];
                }
            }
        }
        if lines.len() > usize::from(fit - 1) * height {
            return fit;
        }
        if self.chop {
            return lines.len().div_ceil(height).max(1) as u16;
        }

        // A single wrapped line can fill every pane.
        let mut rows = 0;
        for line in lines {
            rows += line_width(line).max(1).div_ceil(cells);
            if rows > usize::from(fit - 1) * height {
                return fit;
            }
        }
        rows.div_ceil(height).max(1) as u16
    }

    pub(crate) fn row_anchor(&self) -> Option<(usize, usize)> {
        self.rows
            .get(usize::try_from(self.top).ok()?)
            .map(|r| (r.source, r.offset))
    }

    pub(crate) fn restore_row(&mut self, (source, offset): (usize, usize)) {
        self.top = self
            .rows
            .partition_point(|row| {
                row.source < source || row.source == source && row.offset <= offset
            })
            .saturating_sub(1) as isize;
    }

    pub(super) fn layout(&mut self, area: Rect) {
        let past_end = self.top > self.end();
        let was_pinned = self.pinned() > 0;
        self.height = area.height.saturating_sub(1).max(1);
        self.panes = self.pane_count(area.width);
        let width = area.width.saturating_sub(self.panes - 1) / self.panes;
        if width != self.width || was_pinned != (self.pinned() > 0) {
            let top = self.top.max(0) as usize;
            let source = self.rows.get(top).map_or(0, |row| row.source);
            // A wide glyph can leave the last cell of a row empty. Anchor
            // the actual character, not an estimate based on the row count.
            let offset = self
                .rows
                .get(top)
                .filter(|_| self.width != 0)
                .map_or(0, |row| row.offset);

            self.width = width.max(1);
            self.wrap_header();
            self.reflow(0);

            // At the start, unpinning a table header must reveal line one.
            // The old first scrolling row can be the second source line.
            if self.top > 0 {
                self.restore_row((source, offset));
            }
        }
        if self.search.reveal_pending
            && let Some(hit) = self.search.current
        {
            self.reveal(hit);
        } else if self.following {
            self.top = self.end();
        } else {
            if !past_end {
                self.top = self.top.min(self.end());
            }
            self.clamp_top();
        }
        // Preserve the data column when a later page widens an earlier field.
        if self.left > 0
            && let Some(starts) = self.column_starts()
        {
            let column = self.pan_column.min(starts.len() - 1);
            self.left = starts[column] + self.pan_inset;
            self.pan_column = column;
        } else if self.left > 0 {
            self.pan_column = 0;
            self.pan_inset = 0;
            let widest = self
                .visible()
                .map(|row| row.line.width())
                .max()
                .unwrap_or_default();
            self.left = self
                .left
                .min(widest.saturating_sub(usize::from(self.width)));
        }
    }
}

// Keep source tabs intact for copying. Ratatui filters them out before
// rendering, so calculate their cell ranges alongside other graphemes here.
pub(super) struct Glyph<'a> {
    pub symbol: &'a str,
    pub cells: std::ops::Range<usize>,
    style: Style,
}

pub(super) fn glyphs<'a>(line: &'a Line<'_>) -> impl Iterator<Item = Glyph<'a>> {
    let mut column = 0;
    line.spans
        .iter()
        .flat_map(move |span| {
            let style = line.style.patch(span.style);
            span.content
                .graphemes(true)
                .map(move |symbol| (symbol, style))
        })
        .filter_map(move |(symbol, style)| {
            let start = column;
            column += if symbol == "\t" {
                4 - column % 4
            } else if symbol.contains(char::is_control) {
                return None;
            } else {
                symbol.width()
            };
            Some(Glyph {
                symbol,
                cells: start..column,
                style,
            })
        })
}

pub(super) fn line_width(line: &Line<'_>) -> usize {
    if line.spans.iter().any(|span| span.content.contains('\t')) {
        glyphs(line).last().map_or(0, |glyph| glyph.cells.end)
    } else {
        line.width()
    }
}

fn wrap(rows: &mut Vec<Row>, source: usize, line: &crate::document::DocumentLine, width: usize) {
    // Unwrapped printable lines already have the spans needed for panning.
    if width == usize::MAX
        && !line
            .spans
            .iter()
            .any(|s| s.content.contains(char::is_control))
    {
        rows.push(Row {
            source,
            offset: 0,
            byte: 0,
            end_byte: line.spans.iter().map(|s| s.content.len()).sum(),
            line: line.content.clone(),
        });
        return;
    }

    // On a backward seek the first byte in memory need not be a row
    // boundary. Work back from the known boundary so wide glyphs cannot
    // move the following screen when earlier bytes arrive.
    let mut breaks = Vec::new();
    if width != usize::MAX
        && let crate::document::SourceMap::Long(info) = &line.source
        && info.origin > info.part.start
    {
        let pivot = info.display_byte(info.origin.min(info.part.end));
        let text = line.to_string();
        if let Some(prefix) = text.get(..pivot) {
            let mut cells = 0;
            breaks.push(pivot);
            for (i, g) in prefix.grapheme_indices(true).rev() {
                if cells + g.width() > width {
                    breaks.push(i + g.len());
                    cells = 0;
                }
                cells += g.width();
            }
        }
    }
    let mut offset = 0;
    let mut byte = 0;
    let mut consumed = 0;
    // Carry line-wide backgrounds through every wrapped row, including its padding.
    let new_row = || Line::default().style(line.style);
    let mut output = new_row();
    for glyph in glyphs(line) {
        let tab = glyph.symbol == "\t";
        let count = if tab { glyph.cells.len() } else { 1 };
        let symbol = if tab { " " } else { glyph.symbol };
        for i in 0..count {
            let start = glyph.cells.start + i;
            let boundary = i == 0 && breaks.last() == Some(&consumed);
            if boundary {
                breaks.pop();
            }
            if start > offset && (boundary || start - offset + symbol.width() > width) {
                rows.push(Row {
                    source,
                    offset,
                    byte,
                    end_byte: consumed + usize::from(i > 0),
                    line: std::mem::replace(&mut output, new_row()),
                });
                offset = start;
                byte = consumed;
            }
            match output.spans.last_mut() {
                Some(last) if last.style == glyph.style => last.content.to_mut().push_str(symbol),
                _ => output.push_span(Span::styled(symbol.to_owned(), glyph.style)),
            }
        }
        consumed += glyph.symbol.len();
    }
    rows.push(Row {
        source,
        offset,
        byte,
        end_byte: consumed,
        line: output,
    });
}
