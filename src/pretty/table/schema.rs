use super::{
    Format,
    Settings,
    layout::escaped,
};
use csv::{
    ReaderBuilder,
    StringRecord,
};
use ratatui::text::Line;
use std::{
    io::{
        self,
        Read,
        Seek,
    },
    sync::Arc,
};
use unicode_width::UnicodeWidthStr;

pub(super) fn boolean(value: &str) -> bool {
    value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false")
}

pub(super) fn number(value: &str) -> bool {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    // Keep zero-padded identifiers left aligned.
    !matches!(digits.as_bytes(), [b'0', b'0'..=b'9', ..])
        && value.parse::<f64>().is_ok_and(f64::is_finite)
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Column {
    pub(super) width: usize,
    pub(super) numeric: Option<bool>,
}

// One schema per open table. Retain widths and type evidence across page
// eviction, without retaining the records or measuring the whole file.
#[derive(Default, Clone)]
pub struct TableLayout {
    pub(super) columns: Vec<Column>,
    pub(super) starts: Arc<[usize]>,
    limit: Option<u64>,
    pub revision: usize,
    // Retain just the labels so a later page can widen the pinned header.
    pub(super) labels: Option<Arc<StringRecord>>,
    pub header: Option<Arc<Line<'static>>>,
}

impl TableLayout {
    pub(super) fn include(&mut self, table: &mut Table) -> bool {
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
            // Share terminal-cell offsets across rows, including numeric left padding.
            let mut offset = 0;
            self.starts = table
                .columns
                .iter()
                .map(|column| {
                    let start = offset;
                    offset += column.width + table.gap;
                    start
                })
                .collect();
            self.columns.clone_from(&table.columns);
            self.revision += 1;
        }
        true
    }
}

pub(super) struct Table {
    pub(super) reader: ReaderBuilder,
    pub(super) columns: Vec<Column>,
    pub(super) header: bool,
    pub(super) gap: usize,
    limit: u64,
}

impl Table {
    // Measure once and replay so redirected tables don't retain the input.
    pub(super) fn measure(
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
}
