use super::schema::Column;
use csv::StringRecord;
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

pub(super) fn escaped(field: &str) -> Cow<'_, str> {
    if !field.contains(['\n', '\r', '\t']) {
        return Cow::Borrowed(field);
    }
    field
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
        .into()
}

pub(super) fn cells<'a>(
    columns: &'a [Column],
    gap: usize,
    record: &'a StringRecord,
) -> impl Iterator<Item = Cell<'a>> {
    record
        .iter()
        .zip(columns)
        .enumerate()
        .map(move |(i, (field, column))| {
            let shown = escaped(field);
            let width = shown.width();
            let extra = column.width.saturating_sub(width);
            let before = if column.numeric == Some(true) {
                extra
            } else {
                0
            };
            let after = if i + 1 < columns.len() {
                extra - before + gap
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
pub(super) struct Cell<'a> {
    pub field: &'a str,
    pub shown: Cow<'a, str>,
    pub width: usize,
    pub before: usize,
    pub after: usize,
}
