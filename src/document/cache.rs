//! Bounded, two-ended cache for seekable files. Pages carry file positions,
//! not absolute line numbers, so a jump to EOF doesn't need a full scan.
use std::{
    collections::VecDeque,
    fs::File,
    io::{
        self,
        Read,
        Seek,
        SeekFrom,
        Write,
    },
};

use crate::{
    highlight::Patch,
    pretty::{
        Context,
        Paging,
    },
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
    pub ends_line: bool,
    pub patch: Option<Box<Patch>>,
}

pub struct PageCache {
    file: File,
    pub len: u64,
    pub kind: Paging,
    pub pretty: bool,
    pages: VecDeque<Page>,
}

impl PageCache {
    pub fn new(file: File, kind: Paging) -> io::Result<Self> {
        Ok(Self {
            len: file.metadata()?.len(),
            file,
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

    pub fn push(&mut self, page: Page, back: bool) {
        if back {
            self.pages.push_front(page);
        } else {
            self.pages.push_back(page);
        }
    }

    pub fn refresh_len(&mut self) -> io::Result<u64> {
        let len = self.file.metadata()?.len();
        Ok(std::mem::replace(&mut self.len, len))
    }

    pub fn append(&mut self, bytes: &[u8], following: bool) -> io::Result<Option<Page>> {
        self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(bytes)?;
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
    pub fn file(&mut self) -> &mut File {
        &mut self.file
    }
    // Prefer a record boundary. Oversized lines are divided at UTF-8
    // boundaries so a single multi-gigabyte line cannot exhaust memory.
    pub fn read(&mut self, edge: Edge, back: bool) -> io::Result<(Edge, Vec<u8>)> {
        self.read_to(edge, back, if back { 0 } else { self.len })
    }

    pub fn read_to(&mut self, edge: Edge, back: bool, limit: u64) -> io::Result<(Edge, Vec<u8>)> {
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
            let mut data = vec![0; count as usize];
            self.file.seek(SeekFrom::Start(start))?;
            self.file.read_exact(&mut data)?;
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
                let split = if self.kind == Paging::Table || json && self.pretty {
                    cut.map(|(i, state)| {
                        context = state;
                        i
                    })
                } else if back {
                    data[..data.len() - 1]
                        .iter()
                        .position(|&b| b == b'\n')
                        .map(|i| i + 1)
                } else {
                    data.iter().rposition(|&b| b == b'\n').map(|i| i + 1)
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
                } else if size < MAX_LINE && !json {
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
        self.file.seek(SeekFrom::Start(offset - n))?;
        let mut prefix = vec![0; n as usize];
        self.file.read_exact(&mut prefix)?;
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
                    ends_line: true,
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
