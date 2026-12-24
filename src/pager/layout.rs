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
