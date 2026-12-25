//! Each logical line owns its mapping, even when adjacent pages fall back to plain text.
pub mod cache;
pub mod long;
pub mod storage;
#[cfg(test)]
pub mod tests;
use crate::pretty::TableRow;
use ratatui::text::{
    Line,
    Text,
};
use std::ops::{
    Deref,
    Range,
};

#[derive(Default, Debug, PartialEq, Clone)]
pub struct Lines {
    pub lines: Vec<DocumentLine>,
}

#[derive(Default, Debug, PartialEq, Clone)]
pub struct DocumentLine {
    pub content: Line<'static>,
    pub source: SourceMap,
}

#[derive(Default, Debug, PartialEq, Clone)]
pub enum SourceMap {
    #[default]
    Identity,
    Long(Box<long::LongLine>),
    Table(Box<TableRow>),
}

impl SourceMap {
    pub fn ending(&self) -> &str {
        match self {
            Self::Identity | Self::Long(_) => "\n",
            Self::Table(row) => row.ending(),
        }
    }

    pub fn selected(&self, cells: Range<usize>) -> Option<&str> {
        match self {
            Self::Identity | Self::Long(_) => None,
            Self::Table(row) => Some(row.selected(cells)),
        }
    }

    pub fn relocate(&self, next: &Self, cell: usize) -> usize {
        match (self, next) {
            (Self::Table(a), Self::Table(b)) => a.relocate(b, cell),
            _ => cell,
        }
    }

    pub fn column_starts(&self) -> Option<&[usize]> {
        match self {
            Self::Identity | Self::Long(_) => None,
            Self::Table(row) => Some(&row.starts),
        }
    }

    pub fn header(&self) -> Option<bool> {
        match self {
            Self::Identity | Self::Long(_) => None,
            Self::Table(row) => Some(row.header),
        }
    }
}

impl Deref for DocumentLine {
    type Target = Line<'static>;
    fn deref(&self) -> &Self::Target {
        &self.content
    }
}

impl From<Text<'static>> for Lines {
    fn from(text: Text<'static>) -> Self {
        Self {
            lines: text
                .lines
                .into_iter()
                .map(|content| DocumentLine {
                    content,
                    source: SourceMap::Identity,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
impl Lines {
    pub fn as_text(&self) -> Text<'static> {
        Text {
            lines: self.lines.iter().map(|line| line.content.clone()).collect(),
            ..Default::default()
        }
    }
}

impl std::fmt::Display for DocumentLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.content, f)
    }
}
