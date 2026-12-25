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
    Auto { target: u16 },
}

impl Sizing {
    pub(super) fn auto(document: &crate::document::Lines) -> Self {
        // Ignore blank lines and occasional outliers. Measure terminal cells,
        // so syntax colors cost nothing and wide characters count twice.
        let mut widths: Vec<_> = document
            .lines
            .iter()
            .map(|line| line_width(line))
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

pub(super) struct Row {
    pub(super) source: usize,
    pub(super) offset: usize,
    pub(super) line: Line<'static>,
}

impl Pager {
    pub fn visible_lines(&mut self, area: Rect) -> usize {
        self.layout(area);
        self.rows[self.visible_range()]
            .last()
            .map_or(0, |row| row.source + 1)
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
            wrap(&mut self.rows, index, &self.document.lines[index], limit);
        }
    }

    pub(super) fn pane_count(&self, width: u16) -> u16 {
        self.sizing
            .count(width, self.height, self.document.lines.len())
    }

    pub(super) fn layout(&mut self, area: Rect) {
        let past_end = self.top > self.end();
        self.height = area.height.saturating_sub(1).max(1);
        self.panes = self.pane_count(area.width);
        let width = area.width.saturating_sub(self.panes - 1) / self.panes;
        if width != self.width {
            let top = self.top.max(0) as usize;
            let source = self.rows.get(top).map_or(0, |row| row.source);
            let start = self.rows.partition_point(|row| row.source < source);
            let offset = (top - start) * usize::from(self.width);

            self.width = width.max(1);
            self.reflow(0);

            let start = self.rows.partition_point(|row| row.source < source);
            let last = self
                .rows
                .partition_point(|row| row.source <= source)
                .saturating_sub(1);
            if self.top >= 0 {
                self.top = (start + offset / usize::from(self.width)).min(last) as isize;
            }
        }
        if self.following {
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

fn wrap(rows: &mut Vec<Row>, source: usize, line: &Line<'static>, width: usize) {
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
            line: line.clone(),
        });
        return;
    }

    let mut offset = 0;
    let mut output = Line::default();
    for glyph in glyphs(line) {
        let tab = glyph.symbol == "\t";
        let count = if tab { glyph.cells.len() } else { 1 };
        let symbol = if tab { " " } else { glyph.symbol };
        for i in 0..count {
            let start = glyph.cells.start + i;
            if start > offset && start - offset + symbol.width() > width {
                rows.push(Row {
                    source,
                    offset,
                    line: std::mem::take(&mut output),
                });
                offset = start;
            }
            match output.spans.last_mut() {
                Some(last) if last.style == glyph.style => last.content.to_mut().push_str(symbol),
                _ => output.push_span(Span::styled(symbol.to_owned(), glyph.style)),
            }
        }
    }
    rows.push(Row {
        source,
        offset,
        line: output,
    });
}
