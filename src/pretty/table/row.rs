use super::{
    TableLayout,
    layout::cells,
    render::style,
};
use csv::StringRecord;
use ratatui::text::Line;
use std::{
    ops::Range,
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Field {
    pub shown: Range<usize>,
    pub raw: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableRow {
    pub header: bool,
    pub starts: Arc<[usize]>,
    pub(super) source: Arc<str>,
    pub(super) record: Arc<StringRecord>,
    pub(super) fields: Vec<Field>,
}

impl TableRow {
    pub fn realign(&self, layout: &TableLayout, gap: usize, color: bool) -> (Self, Line<'static>) {
        let mut fields = Vec::with_capacity(self.fields.len());
        let mut column = 0;
        let mut line = Line::default();
        for (old, cell) in self
            .fields
            .iter()
            .zip(cells(&layout.columns, gap, &self.record))
        {
            column += cell.before;
            fields.push(Field {
                shown: column..column + cell.width,
                raw: old.raw.clone(),
            });
            column += cell.width + cell.after;
            let style = style(self.header, color, cell.field);
            line.push_span(cell.span(style));
        }
        (
            Self {
                starts: layout.starts.clone(),
                source: self.source.clone(),
                record: self.record.clone(),
                fields,
                header: self.header,
            },
            line,
        )
    }

    // Preserve the selected character when a wider column moves its field.
    pub fn relocate(&self, next: &Self, cell: usize) -> usize {
        for (old, new) in self.fields.iter().zip(&next.fields) {
            if cell <= old.shown.end {
                return new
                    .shown
                    .start
                    .saturating_add_signed(cell as isize - old.shown.start as isize);
            }
        }
        cell
    }

    pub fn ending(&self) -> &str {
        &self.source[self.fields.last().unwrap().raw.end..]
    }

    pub fn selected(&self, cells: Range<usize>) -> &str {
        let mut start = None;
        let mut end = 0;
        for (field, value) in self.fields.iter().zip(self.record.iter()) {
            if cells.start <= field.shown.start && cells.end >= field.shown.end {
                start.get_or_insert(field.raw.start);
                end = field.raw.end;
            } else if cells.start < field.shown.end && cells.end > field.shown.start {
                // Only boundary fields need a character walk. A doubled quote
                // and either half of a displayed escape select one source unit.
                let raw = &self.source[field.raw.clone()];
                let quoted = raw.starts_with('"');
                let mut offset = field.raw.start + usize::from(quoted);
                let mut column = field.shown.start;
                for symbol in value.graphemes(true) {
                    let from = offset;
                    offset += symbol.len();
                    if quoted {
                        offset += symbol.matches('"').count();
                    }
                    let width = match symbol {
                        "\r\n" => 4,
                        "\t" | "\n" | "\r" => 2,
                        _ => symbol.width(),
                    };
                    if column < cells.end && column + width > cells.start {
                        start.get_or_insert(from);
                        end = offset;
                    }
                    column += width;
                }
            }
        }
        &self.source[start.unwrap_or(end)..end]
    }
}
