use super::Pager;
use ratatui::{
    layout::Rect,
    style::Style,
    text::{
        Line,
        Span,
        Text,
    },
};
use unicode_width::UnicodeWidthStr;

pub(super) enum Sizing {
    Fixed(u16),
    Auto { target: u16 },
}

impl Sizing {
    pub(super) fn auto(document: &Text<'_>) -> Self {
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

pub(super) struct Row {
    pub(super) source: usize,
    pub(super) line: Line<'static>,
}

impl Pager {
    pub(super) fn reflow(&mut self, start: usize) {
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

    pub(super) fn layout(&mut self, area: Rect) {
        let past_end = self.top > self.end();
        self.height = area.height.saturating_sub(1).max(1);
        self.columns = self
            .sizing
            .count(area.width, self.height, self.document.lines.len());
        let width = area.width.saturating_sub(self.columns - 1) / self.columns;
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
            if !past_end && !self.scroll_past_end {
                self.top = self.top.min(self.end());
            }
            self.clamp_top();
        }
        if self.left > 0 {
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

// Ratatui drops tabs from styled graphemes. Expand them once before
// sizing, wrapping or panning, with tab stops shared across styled spans.
pub(super) fn expand_tabs(text: &mut Text<'_>) {
    for line in &mut text.lines {
        if !line.spans.iter().any(|span| span.content.contains('\t')) {
            continue;
        }
        let mut column = 0;
        for span in &mut line.spans {
            if !span.content.contains('\t') {
                column += span.width();
                continue;
            }
            let mut expanded = String::new();
            for part in span.content.split_inclusive('\t') {
                let content = part.trim_end_matches('\t');
                expanded.push_str(content);
                column += content.width();
                if part.ends_with('\t') {
                    let spaces = 4 - column % 4;
                    expanded.push_str(&"    "[..spaces]);
                    column += spaces;
                }
            }
            span.content = expanded.into();
        }
    }
}

fn wrap(rows: &mut Vec<Row>, source: usize, line: &Line<'_>, width: usize) {
    let mut used = 0;
    let mut output = Line::default();
    for glyph in line.styled_graphemes(Style::default()) {
        let symbol = glyph.symbol;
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
