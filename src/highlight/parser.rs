//! Interpret unified diff records independently of terminal styles.
use crate::syntax::{
    Language,
    Syntax,
};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Record {
    GitHeader,
    File,
    Hunk,
    Removed,
    Added,
    Context,
    Inline,
    Other,
}

#[derive(Clone, Default)]
pub(super) struct Parser {
    pub old: Option<Language>,
    pub new: Option<Language>,
    remaining: Option<(usize, usize)>,
}

fn language(name: &str) -> Option<Language> {
    let path = name.split('\t').next()?.trim_matches('"');
    Syntax::file(Path::new(path)).resolve(b"")
}

fn count(range: &str, sign: char) -> Option<usize> {
    let mut parts = range.strip_prefix(sign)?.splitn(2, ',');
    parts.next()?.parse::<usize>().ok()?;
    parts.next().unwrap_or("1").parse().ok()
}

fn ranges(line: &str) -> Option<(usize, usize)> {
    let mut fields = line.strip_prefix("@@ ")?.split_whitespace();
    let old = count(fields.next()?, '-')?;
    let new = count(fields.next()?, '+')?;
    (fields.next()? == "@@").then_some((old, new))
}

impl Parser {
    pub fn in_hunk(&self) -> bool {
        self.remaining.is_some_and(|counts| counts != (0, 0))
    }

    // A random seek can land inside a hunk whose header is outside the cache.
    pub fn fragment() -> Self {
        Self {
            remaining: Some((usize::MAX, usize::MAX)),
            ..Self::default()
        }
    }

    pub fn record(&mut self, line: &str) -> Record {
        if line.starts_with(super::GIT_HEADER) {
            *self = Self::default();
            return Record::GitHeader;
        }
        if let Some(counts) = ranges(line) {
            self.remaining = Some(counts);
            return Record::Hunk;
        }
        // Check counts before headers. Removing "-- x" produces "--- x".
        if let Some((old, new)) = &mut self.remaining {
            match line.as_bytes().first() {
                Some(b'-') if *old > 0 => {
                    *old -= 1;
                    return Record::Removed;
                }
                Some(b'+') if *new > 0 => {
                    *new -= 1;
                    return Record::Added;
                }
                Some(b' ') if *old > 0 && *new > 0 => {
                    *old -= 1;
                    *new -= 1;
                    return Record::Context;
                }
                Some(b'\\') => return Record::Other,
                _ => self.remaining = None,
            }
        }
        if let Some(path) = line.strip_prefix("--- ") {
            self.old = language(path);
            self.new = None;
            Record::File
        } else if let Some(path) = line.strip_prefix("+++ ") {
            self.new = language(path);
            Record::File
        } else {
            Record::Other
        }
    }
}
