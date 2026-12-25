//! Shared CSV/TSV layout for plain redirects and interactive views.
use super::{
    Format,
    Settings,
};
use csv::{
    ReaderBuilder,
    StringRecord,
};
use ratatui::{
    style::Style,
    text::{
        Line,
        Span,
        Text,
    },
};
use std::{
    io::{
        self,
        Cursor,
        Read,
        Seek,
        Write,
    },
    ops::Range,
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn boolean(value: &str) -> bool {
    value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false")
}

fn number(value: &str) -> bool {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    // Keep zero-padded identifiers left aligned.
    !matches!(digits.as_bytes(), [b'0', b'0'..=b'9', ..])
        && value.parse::<f64>().is_ok_and(f64::is_finite)
}

fn escaped(field: &str) -> String {
    field
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Column {
    width: usize,
    numeric: Option<bool>,
}

// One schema per open table. Retain widths and type evidence across page
// eviction, without retaining the records or measuring the whole file.
#[derive(Default, Clone)]
pub struct TableLayout {
    columns: Vec<Column>,
    limit: Option<u64>,
    pub revision: usize,
    // Retain just the labels so a later page can widen the pinned header.
    labels: Option<Arc<StringRecord>>,
    pub header: Option<Arc<Line<'static>>>,
}

impl TableLayout {
    fn include(&mut self, table: &mut Table) -> bool {
        if !self.columns.is_empty() && self.columns.len() != table.columns.len() {
            return false;
        }
        for (column, previous) in table.columns.iter_mut().zip(&self.columns) {
            column.width = column.width.max(previous.width);
            column.numeric = match (column.numeric, previous.numeric) {
                (Some(a), Some(b)) => Some(a && b),
                (a, b) => a.or(b),
            };
        }
        let limit = self.limit.unwrap_or(u64::MAX).min(table.limit);
        if table.padding() > limit {
            return false;
        }
        self.limit = Some(limit);
        if self.columns != table.columns {
            self.columns.clone_from(&table.columns);
            self.revision += 1;
        }
        true
    }
}

struct Table {
    reader: ReaderBuilder,
    columns: Vec<Column>,
    header: bool,
    gap: usize,
    limit: u64,
}

impl Table {
    // Measure once and replay so redirected tables don't retain the input.
    fn measure(
        settings: Settings,
        input: &mut (impl Read + Seek),
        first: bool,
    ) -> io::Result<Option<Self>> {
        let mut reader = ReaderBuilder::new();
        reader
            .has_headers(false)
            .delimiter(if settings.format == Format::Tsv {
                b'\t'
            } else {
                b','
            });
        let mut columns = Vec::new();
        let mut header = false;
        let mut count = 0u64;
        let mut valid = true;
        for record in reader.from_reader(&mut *input).records() {
            let record = match record {
                Ok(record) => record,
                Err(e) if e.is_io_error() => return Err(e.into()),
                Err(_) => {
                    valid = false;
                    break;
                }
            };
            if count == 0 {
                columns.resize_with(record.len(), Column::default);
                header = first
                    && record
                        .iter()
                        .all(|s| !s.is_empty() && !boolean(s) && s.parse::<f64>().is_err());
            }
            for (field, column) in record.iter().zip(&mut columns) {
                column.width = column.width.max(escaped(field).width());
                if !(header && count == 0) && !field.is_empty() {
                    column.numeric = Some(column.numeric.unwrap_or(true) && number(field));
                }
            }
            count += 1;
        }
        let size = input.stream_position()?;
        input.rewind()?;
        if !valid || columns.len() < 2 {
            return Ok(None);
        }
        let table = Self {
            reader,
            columns,
            header: header && count > 1,
            gap: settings.indent,
            limit: size.saturating_mul(32) / count,
        };
        Ok((table.padding() <= table.limit).then_some(table))
    }

    // Bound padding expansion, including the final right-aligned column.
    fn padding(&self) -> u64 {
        self.columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if i + 1 < self.columns.len() {
                    c.width + self.gap
                } else if c.numeric == Some(true) {
                    c.width
                } else {
                    0
                }
            })
            .sum::<usize>() as u64
    }

    fn cells<'a>(&'a self, record: &'a StringRecord) -> impl Iterator<Item = Cell<'a>> {
        record
            .iter()
            .zip(&self.columns)
            .enumerate()
            .map(|(i, (field, column))| {
                let shown = escaped(field);
                let width = shown.width();
                let extra = column.width.saturating_sub(width);
                let before = if column.numeric == Some(true) {
                    extra
                } else {
                    0
                };
                let after = if i + 1 < self.columns.len() {
                    extra - before + self.gap
                } else {
                    0
                };
                Cell {
                    field,
                    shown,
                    width,
                    before,
                    after,
                }
            })
    }
}

struct Cell<'a> {
    field: &'a str,
    shown: String,
    width: usize,
    before: usize,
    after: usize,
}

impl Cell<'_> {
    fn span(self, style: Style) -> Span<'static> {
        Span::styled(
            format!(
                "{}{}{}",
                " ".repeat(self.before),
                self.shown,
                " ".repeat(self.after)
            ),
            style,
        )
    }
}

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
            for cell in table.cells(&record?) {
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
    ) -> Option<(Text<'static>, Vec<TableRow>)> {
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
        let mut text = Text::default();
        let mut rows = Vec::new();
        let header_style = if color {
            Style::default().cyan().bold()
        } else {
            Style::default()
        };
        if first {
            candidate.labels = None;
            candidate.header = None;
        } else if candidate.revision != layout.revision
            && let Some(labels) = &candidate.labels
        {
            candidate.header = Some(Arc::new(
                table
                    .cells(labels)
                    .map(|cell| cell.span(header_style))
                    .collect(),
            ));
        }
        for record in table.reader.from_reader(input).records() {
            let record = record.ok()?;
            let header = table.header && rows.is_empty();
            let mut line = Line::default();
            let mut fields = Vec::with_capacity(record.len());
            let mut column = 0;
            source = source.trim_start_matches(['\r', '\n']);
            let mut pos = 0;
            for cell in table.cells(&record) {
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
                let style = if !color {
                    Style::default()
                } else if header {
                    header_style
                } else if boolean(cell.field) {
                    Style::default().blue()
                } else {
                    Style::default()
                };
                line.push_span(cell.span(style));
            }
            if header {
                candidate.labels = Some(Arc::new(record));
                candidate.header = Some(Arc::new(line.clone()));
            }
            let rest = source.get(pos..)?;
            if !rest.is_empty() && !rest.starts_with(['\r', '\n']) {
                return None;
            }
            let next = rest.trim_start_matches(['\r', '\n']);
            rows.push(TableRow {
                header,
                source: source[..source.len() - next.len()].to_owned(),
                fields,
            });
            source = next;
            text.lines.push(line);
        }
        *layout = candidate;
        Some((text, rows))
    }
}

fn unbalanced(input: &[u8]) -> bool {
    input.iter().filter(|&&b| b == b'"').count() % 2 != 0
}

struct Field {
    shown: Range<usize>,
    raw: Range<usize>,
}

pub struct TableRow {
    pub header: bool,
    source: String,
    fields: Vec<Field>,
}

impl TableRow {
    pub fn original(&self) -> &str {
        &self.source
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
        for field in &self.fields {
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
                let decoded;
                let value = if quoted {
                    decoded = raw[1..raw.len() - 1].replace("\"\"", "\"");
                    decoded.as_str()
                } else {
                    raw
                };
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{
        Color,
        Modifier,
    };

    fn csv() -> Settings {
        Settings {
            format: Format::Csv,
            ..Default::default()
        }
    }

    #[test]
    fn table_layout_ignores_empty_values_and_rejects_incompatible_pages() {
        let mut layout = TableLayout::default();
        let settings = csv();
        let (_, rows) = settings
            .table_view(b"qty,id\n,x\n", true, false, &mut layout)
            .unwrap();
        let (text, next) = settings
            .table_view(b"3,x\n", false, false, &mut layout)
            .unwrap();
        assert_eq!(text.to_string(), "  3  x");
        assert_eq!(rows[1].relocate(&next[0], 100), 100);
        let revision = layout.revision;
        for bad in ["a,b,c\n".to_string(), format!("{},x\n", "z".repeat(1024))] {
            assert!(
                settings
                    .table_view(bad.as_bytes(), false, false, &mut layout)
                    .is_none()
            );
            assert_eq!(layout.revision, revision);
        }
        let (text, _) = settings
            .table_view(b"4,x\n", false, false, &mut layout)
            .unwrap();
        assert_eq!(text.to_string(), "  4  x");
    }

    #[test]
    fn numeric_alignment_preserves_spelling_and_excludes_identifiers_and_mixed_columns() {
        for value in ["0", "-0.25", "+1.20", "12", "1e-4"] {
            assert!(number(value));
        }
        for value in ["", "001", "-09", "0x2", "NaN", "inf", "1,234", "5%", "a"] {
            assert!(!number(value));
        }
        let data = b"id,qty,mix,total\n0001,4,4,1e-4\n2,-123,abc,\n3,,9,+0.25\n";
        let out = csv().render(data).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "id     qty  mix  total\n0001     4  4     1e-4\n2     -123  abc       \n3           9    +0.25\n"
        );
        assert_eq!(csv().render(b"2,x\n100,yy").unwrap(), b"  2  x\n100  yy\n");
    }

    #[test]
    fn csv_and_tsv_share_styles_and_do_not_color_the_first_row_of_every_page() {
        let data = "name,qty,ready\na,1,true\nb,100,FALSE\n";
        let mut expected = None;
        for format in [Format::Csv, Format::Tsv] {
            let data = if format == Format::Tsv {
                data.replace(',', "\t")
            } else {
                data.to_string()
            };
            let settings = Settings {
                format,
                ..Default::default()
            };
            let (text, _) = settings
                .table_view(data.as_bytes(), true, true, &mut TableLayout::default())
                .unwrap();
            assert_eq!(text.lines[0].spans[0].style.fg, Some(Color::Cyan));
            assert!(
                text.lines[0].spans[0]
                    .style
                    .add_modifier
                    .contains(Modifier::BOLD)
            );
            for row in &text.lines[1..] {
                assert_eq!(row.spans[0].style, Style::default());
                assert_eq!(row.spans[1].style, Style::default());
                assert_eq!(row.spans[2].style.fg, Some(Color::Blue));
            }
            assert_eq!(text, *expected.get_or_insert_with(|| text.clone()));
            let (later, _) = settings
                .table_view(data.as_bytes(), false, true, &mut TableLayout::default())
                .unwrap();
            assert_eq!(later.lines[0].spans[0].style, Style::default());
        }
    }

    #[test]
    fn selection_maps_full_fields_partial_glyphs_and_escapes_to_source() {
        let data = "\u{feff}key,value,flag\r\n界,\"a\"\"b\r\nc\td\",\r\n,plain,x";
        let (text, rows) = csv()
            .table_view(data.as_bytes(), true, false, &mut TableLayout::default())
            .unwrap();
        assert_eq!(rows[0].selected(0..usize::MAX), "key,value,flag");
        assert_eq!(rows[1].ending(), "\r\n");
        assert_eq!(rows[1].selected(0..2), "界");
        assert_eq!(rows[1].selected(2..5), "");
        assert_eq!(rows[1].selected(5..16), "\"a\"\"b\r\nc\td\"");
        assert_eq!(rows[1].selected(6..8), "\"\"b");
        assert_eq!(rows[1].selected(8..12), "\r\n");
        assert_eq!(rows[1].selected(13..14), "\t");
        assert_eq!(
            rows[1].selected(0..text.lines[1].width()),
            "界,\"a\"\"b\r\nc\td\","
        );
        assert_eq!(rows[2].selected(6..9), "lai");
        assert_eq!(rows[2].selected(0..usize::MAX), ",plain,x");
        assert_eq!(rows[2].ending(), "");
        for invalid in ["a,\"bad", "a,b\n1,2,3", "a,\"a\"x", "a,b\"x\"\nc,d,e"] {
            assert!(
                csv()
                    .table_view(invalid.as_bytes(), true, true, &mut TableLayout::default())
                    .is_none()
            );
        }
    }
}
