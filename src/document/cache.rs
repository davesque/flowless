//! Bounded, two-ended cache for seekable files. Pages carry file positions,
//! not absolute line numbers, so a jump to EOF doesn't need a full scan.
mod json;
use super::storage::Storage;
use crate::{
    highlight::Patch,
    pretty::{
        Context,
        Paging,
    },
};
pub use json::StringPage;
use std::{
    collections::VecDeque,
    io,
};

pub const LIMIT: u64 = 256 * 1024;
pub const BLOCK: usize = 8192;
pub const MAX_LINE: usize = 64 * 1024;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Edge {
    pub offset: u64,
    pub context: Context,
}

pub struct Page {
    pub start: Edge,
    pub end: Edge,
    pub lines: usize,
    pub formatted: bool,
    pub patch: Option<Box<Patch>>,
}

pub struct PageCache {
    pub(super) file: Box<dyn Storage>,
    pub len: u64,
    pub kind: Paging,
    pub pretty: bool,
    pages: VecDeque<Page>,
}

impl PageCache {
    pub fn new(file: impl Storage, kind: Paging) -> io::Result<Self> {
        Ok(Self {
            len: file.len()?,
            file: Box::new(file),
            kind,
            pretty: false,
            pages: VecDeque::new(),
        })
    }

    pub fn pages(&self) -> &VecDeque<Page> {
        &self.pages
    }

    pub fn clear(&mut self) {
        self.pages.clear();
    }

    pub fn extend_line(&mut self, back: bool, offset: u64) {
        debug_assert_eq!(self.pages.len(), 1);
        let page = self.pages.front_mut().unwrap();
        if back {
            page.start.offset = offset;
        } else {
            page.end.offset = offset;
        }
    }

    pub fn push(&mut self, page: Page, back: bool) {
        if back {
            self.pages.push_front(page);
        } else {
            self.pages.push_back(page);
        }
    }

    pub fn refresh_len(&mut self) -> io::Result<u64> {
        let len = self.file.len()?;
        Ok(std::mem::replace(&mut self.len, len))
    }

    pub fn append(&mut self, bytes: &[u8], following: bool) -> io::Result<Option<Page>> {
        self.file.append(bytes)?;
        if following {
            return Ok(None);
        }
        let old = self.len;
        self.len += bytes.len() as u64;
        Ok(self.pages.pop_back_if(|page| page.end.offset == old))
    }

    // Preserve the requested logical lines and at least four recent pages.
    pub fn evict(&mut self, before: usize, after: usize) -> Option<(bool, usize)> {
        if self.pages.len() <= 4 {
            return None;
        }
        if let Some(page) = self.pages.pop_front_if(|p| p.lines <= before) {
            return Some((true, page.lines));
        }
        self.pages
            .pop_back_if(|p| p.lines <= after)
            .map(|p| (false, p.lines))
    }

    #[cfg(test)]
    pub fn replace(&mut self, bytes: &[u8]) {
        let mut file = tempfile::tempfile().unwrap();
        file.append(bytes).unwrap();
        self.file = Box::new(file);
    }
    pub fn storage(&mut self) -> &mut dyn Storage {
        &mut *self.file
    }
    // Prefer a record boundary. Oversized lines are divided at UTF-8
    // boundaries so a single multi-gigabyte line cannot exhaust memory.
    pub fn read(&mut self, edge: Edge, back: bool) -> io::Result<(Edge, Vec<u8>)> {
        self.read_to(edge, back, if back { 0 } else { self.len })
    }

    pub fn read_to(&mut self, edge: Edge, back: bool, limit: u64) -> io::Result<(Edge, Vec<u8>)> {
        self.read_sized(
            edge,
            back,
            limit,
            if self.kind == Paging::Json {
                BLOCK
            } else {
                MAX_LINE
            },
        )
    }

    pub fn read_sized(
        &mut self,
        edge: Edge,
        back: bool,
        limit: u64,
        maximum: usize,
    ) -> io::Result<(Edge, Vec<u8>)> {
        let available = edge.offset.abs_diff(limit);
        let json = self.kind == Paging::Json;
        let mut size = BLOCK;
        loop {
            let count = available.min(size as u64);
            let start = if back {
                edge.offset - count
            } else {
                edge.offset
            };
            let mut data = self.file.read(start..start + count)?;
            let boundary = count == available;
            if !boundary {
                if back {
                    let mut skip = 0;
                    while skip + 1 < data.len()
                        && (data[skip] & 0xc0 == 0x80 || json && data[skip] == b'\\')
                    {
                        skip += 1;
                    }
                    // If the first byte follows an escape, its quote is ambiguous.
                    if json && skip + 1 < data.len() && data[skip] == b'"' {
                        skip += 1;
                    }
                    // A block of only backslashes can be split in pairs.
                    if skip + 1 == data.len() && data.iter().all(|&b| b == b'\\') {
                        skip = 0;
                    }
                    data.drain(..skip);
                } else {
                    let mut end = data.len() - 1;
                    while end > 0 && data[end] & 0xc0 == 0x80 {
                        end -= 1;
                    }
                    while end > 0 && (json && data[end - 1] == b'\\' || data[end - 1] == b'\r') {
                        end -= 1;
                    }
                    if end > 0 {
                        data.truncate(end);
                    }
                }
            }

            let (mut context, cut) = if self.kind == Paging::Table {
                edge.context.scan_table(&data, back)
            } else if json {
                edge.context.scan(&data, back)
            } else {
                (Context::default(), None)
            };
            if !boundary {
                let split = if self.pretty && (self.kind == Paging::Table || json) {
                    cut.map(|(i, state)| {
                        context = state;
                        i
                    })
                } else if back {
                    let body = data
                        .strip_suffix(b"\r\n")
                        .or_else(|| data.strip_suffix(b"\n"))
                        .or_else(|| data.strip_suffix(b"\r"))
                        .unwrap_or(&data);
                    memchr::memchr2(b'\r', b'\n', body)
                        .map(|i| i + 1 + usize::from(body[i..].starts_with(b"\r\n")))
                } else {
                    memchr::memrchr2(b'\r', b'\n', &data).map(|i| i + 1)
                };
                if let Some(i) = split {
                    if back {
                        data.drain(..i);
                    } else {
                        data.truncate(i);
                    }
                    if json && !self.pretty {
                        context = edge.context.scan(&data, back).0;
                    }
                } else if size < maximum {
                    size *= 2;
                    continue;
                }
            }
            let n = data.len() as u64;
            let offset = if back {
                edge.offset - n
            } else {
                edge.offset + n
            };
            return Ok((Edge { offset, context }, data));
        }
    }

    pub fn patch_at(&mut self, offset: u64) -> io::Result<Box<Patch>> {
        if offset == 0 {
            return Ok(Box::default());
        }
        if let Some(page) = self.pages.back()
            && page.end.offset == offset
            && let Some(patch) = &page.patch
        {
            return Ok(patch.clone());
        }
        // A backward jump has no checkpoint. Recover nearby headers without
        // scanning to the beginning of an arbitrarily large patch.
        let n = offset.min(MAX_LINE as u64);
        let prefix = self.file.read(offset - n..offset)?;
        let prefix = anstream::adapter::strip_bytes(&prefix).into_vec();
        Ok(Box::new(Patch::resume(
            &String::from_utf8_lossy(&prefix),
            offset > n,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eviction_respects_both_margins_and_minimum_retention() {
        let mut cache = PageCache::new(tempfile::tempfile().unwrap(), Paging::Text).unwrap();
        for lines in 1..=6 {
            cache.push(
                Page {
                    start: Edge::default(),
                    end: Edge::default(),
                    lines,
                    formatted: false,
                    patch: None,
                },
                false,
            );
        }
        assert_eq!(cache.evict(0, 5), None);
        assert_eq!(cache.evict(0, 6), Some((false, 6)));
        assert_eq!(cache.evict(1, 5), Some((true, 1)));
        assert_eq!(cache.evict(10, 10), None);
    }
}
