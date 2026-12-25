//! CSV and TSV share layout for streamed output and interactive views.
mod layout;
mod render;
mod row;
mod schema;
#[cfg(test)]
mod tests;
use super::{
    Format,
    Settings,
};
use crate::document::{
    DocumentLine,
    Lines,
    SourceMap,
};
use layout::cells;
use ratatui::text::Line;
use render::style;
use row::Field;
pub use row::TableRow;
use schema::Table;
pub use schema::TableLayout;
use std::{
    io::{
        self,
        Cursor,
        Read,
        Seek,
        Write,
    },
    sync::Arc,
};

impl Settings {
    pub(super) fn table(self, input: &[u8]) -> Option<Vec<u8>> {
        if unbalanced(input) {
            return None;
        }
        let mut out = Vec::new();
        self.write_table(Cursor::new(input), &mut out)
            .ok()?
            .then_some(out)
    }

    pub(super) fn write_table(
        self,
        mut input: impl Read + Seek,
        mut out: impl Write,
    ) -> io::Result<bool> {
        let Some(table) = Table::measure(self, &mut input, true)? else {
            io::copy(&mut input, &mut out)?;
            return Ok(false);
        };
        let mut row = String::new();
        for record in table.reader.from_reader(input).records() {
            row.clear();
            for cell in cells(&table.columns, table.gap, &record?) {
                row.extend(std::iter::repeat_n(' ', cell.before));
                row.push_str(&cell.shown);
                row.extend(std::iter::repeat_n(' ', cell.after));
            }
            writeln!(out, "{row}")?;
        }
        Ok(true)
    }

    pub fn table_view(
        self,
        input: &[u8],
        first: bool,
        color: bool,
        layout: &mut TableLayout,
    ) -> Option<Lines> {
        if unbalanced(input) {
            return None;
        }
        let mut table = Table::measure(self, &mut Cursor::new(input), first).ok()??;
        let mut candidate = layout.clone();
        if !candidate.include(&mut table) {
            return None;
        }
        let mut source = std::str::from_utf8(input)
            .ok()?
            .trim_start_matches('\u{feff}');
        let mut text = Lines::default();
        let header_style = style(true, color, "");
        if first {
            candidate.labels = None;
            candidate.header = None;
        } else if candidate.revision != layout.revision
            && let Some(labels) = &candidate.labels
        {
            candidate.header = Some(Arc::new(
                cells(&table.columns, table.gap, labels)
                    .map(|cell| cell.span(header_style))
                    .collect(),
            ));
        }
        for record in table.reader.from_reader(input).records() {
            let record = record.ok()?;
            let header = table.header && text.lines.is_empty();
            let mut line = Line::default();
            let mut fields = Vec::with_capacity(record.len());
            let mut column = 0;
            source = source.trim_start_matches(['\r', '\n']);
            let mut pos = 0;
            for cell in cells(&table.columns, table.gap, &record) {
                if !fields.is_empty() {
                    pos += 1;
                }
                let start = pos;
                pos += cell.field.len();
                if source.as_bytes().get(start) == Some(&b'"') {
                    pos += 2 + cell.field.matches('"').count();
                }
                let raw = source.get(start..pos)?;
                if raw.starts_with('"') && !raw.ends_with('"') {
                    return None;
                }
                column += cell.before;
                fields.push(Field {
                    shown: column..column + cell.width,
                    raw: start..pos,
                });
                column += cell.width + cell.after;
                let style = style(header, color, cell.field);
                line.push_span(cell.span(style));
            }
            let record = Arc::new(record);
            if header {
                candidate.labels = Some(record.clone());
                candidate.header = Some(Arc::new(line.clone()));
            }
            let rest = source.get(pos..)?;
            if !rest.is_empty() && !rest.starts_with(['\r', '\n']) {
                return None;
            }
            let next = rest.trim_start_matches(['\r', '\n']);
            let row = TableRow {
                starts: candidate.starts.clone(),
                header,
                source: Arc::from(&source[..source.len() - next.len()]),
                record,
                fields,
            };
            source = next;
            text.lines.push(DocumentLine {
                content: line,
                source: SourceMap::Table(Box::new(row)),
            });
        }
        *layout = candidate;
        Some(text)
    }
}

fn unbalanced(input: &[u8]) -> bool {
    input.iter().filter(|&&b| b == b'"').count() % 2 != 0
}

impl super::Context {
    // A doubled CSV quote toggles twice. Only newlines outside a quoted
    // field can separate pages, whether we seek forward or backward.
    pub fn scan_table(mut self, data: &[u8], reverse: bool) -> (Self, Option<(usize, Self)>) {
        let mut cut = None;
        for n in 0..data.len() {
            let i = if reverse { data.len() - 1 - n } else { n };
            if data[i] == b'"' {
                self.quoted = !self.quoted;
            } else if data[i] == b'\n' && !self.quoted && (!reverse || i + 1 < data.len()) {
                cut = Some((i + 1, self));
            }
        }
        (self, cut)
    }
}
