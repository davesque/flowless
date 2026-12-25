//! Byte ranges for lines too large to decode as a unit. The file owns the
//! complete line. Only a movable part of that line lives in the pager.
use super::{
    cache::MAX_LINE,
    storage::Storage,
};
use memchr::{
    memchr2,
    memrchr2,
};
use std::{
    io,
    ops::Range,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq)]
pub struct LongLine {
    /// Logical bytes excluding the line ending. For raw text these are
    /// absolute file offsets. Formatted lines start at zero.
    pub full: Range<u64>,
    pub formatted: Option<Arc<FormattedString>>,
    /// Bytes currently decoded, always on UTF-8 boundaries.
    pub part: Range<u64>,
    /// Absolute byte from which to lay out complete rows in both directions.
    pub origin: u64,
    pub quoted: bool,
    json: bool,
    // (source, decoded) offsets after each length-changing edit. Ordinary
    // UTF-8 needs no entries. Both offsets are relative to this slice.
    offsets: Vec<(usize, usize)>,
}

// JSON preserves the bytes between the quotes. Only the surrounding
// punctuation and indentation have to come from the formatted view.
#[derive(Clone, Debug, PartialEq)]
pub struct FormattedString {
    pub prefix: Vec<u8>,
    pub body: Range<u64>,
    pub suffix: Vec<u8>,
}

impl FormattedString {
    pub fn into_line(self) -> LongLine {
        let len = (self.prefix.len() + self.suffix.len()) as u64 + self.body.end - self.body.start;
        let mut line = LongLine::new(0..len, true);
        line.formatted = Some(Arc::new(self));
        line
    }

    fn read(&self, file: &mut dyn Storage, range: Range<u64>) -> io::Result<Vec<u8>> {
        let start = self.prefix.len() as u64;
        let end = start + self.body.end - self.body.start;
        let mut bytes = Vec::with_capacity((range.end - range.start) as usize);
        if range.start < start {
            bytes.extend_from_slice(
                &self.prefix[range.start as usize..range.end.min(start) as usize],
            );
        }
        let from = range.start.max(start);
        let to = range.end.min(end);
        if from < to {
            let pos = bytes.len();
            bytes.resize(pos + (to - from) as usize, 0);
            file.read_at(self.body.start + (from - start), &mut bytes[pos..])?;
        }
        if range.end > end {
            bytes.extend_from_slice(
                &self.suffix[range.start.saturating_sub(end) as usize..(range.end - end) as usize],
            );
        }
        Ok(bytes)
    }
}

// Scan only for separators, without allocating or highlighting the skipped
// bytes. Stop at the first real line ending in the requested direction.
pub fn boundary(file: &mut dyn Storage, from: u64, limit: u64) -> io::Result<u64> {
    scan_line(file, from, limit, true).map(|(offset, _)| offset)
}

// A wrapped screen needs only the nearby bytes. Return a continuation
// when a single read did not reach the other end of the logical line.
pub fn scan_line(
    file: &mut dyn Storage,
    from: u64,
    limit: u64,
    complete: bool,
) -> io::Result<(u64, bool)> {
    let back = limit < from;
    let mut buf = vec![0; (1024 * 1024).min(limit.abs_diff(from) as usize)];
    let mut pos = from;
    while pos != limit {
        let size = buf.len().min(pos.abs_diff(limit) as usize);
        let start = if back { pos - size as u64 } else { pos };
        file.read_at(start, &mut buf[..size])?;
        if back {
            if let Some(i) = memrchr2(b'\r', b'\n', &buf[..size]) {
                return Ok((start + i as u64 + 1, false));
            }
            pos = start;
        } else {
            if let Some(i) = memchr2(b'\r', b'\n', &buf[..size]) {
                let end = pos + i as u64 + 1;
                let crlf = buf[i] == b'\r'
                    && end < limit
                    && if i + 1 < size {
                        buf[i + 1] == b'\n'
                    } else {
                        file.read(end..end + 1)? == b"\n"
                    };
                return Ok((end + u64::from(crlf), false));
            }
            pos += size as u64;
        }
        if !complete {
            break;
        }
    }
    Ok((pos, pos != limit))
}

impl LongLine {
    pub fn new(full: Range<u64>, json: bool) -> Self {
        Self {
            origin: full.start,
            formatted: None,
            quoted: false,
            json,
            offsets: Vec::new(),
            part: full.clone(),
            full,
        }
    }

    pub fn source_byte(&self, decoded: usize) -> u64 {
        let i = self.offsets.partition_point(|&(_, d)| d <= decoded);
        let (raw, shown) = self.offsets[..i].last().copied().unwrap_or_default();
        self.part.start + (raw + decoded - shown) as u64
    }

    pub fn display_byte(&self, absolute: u64) -> usize {
        let raw = absolute.saturating_sub(self.part.start) as usize;
        let i = self.offsets.partition_point(|&(r, _)| r <= raw);
        let (source, shown) = self.offsets[..i].last().copied().unwrap_or_default();
        shown + raw - source
    }

    fn map_bytes(&mut self, bytes: &[u8]) {
        self.offsets.clear();
        let mut raw = 0;
        let mut decoded = 0;
        let mut record = |part: &[u8]| {
            // ANSI escapes have source bytes but no printed characters.
            let offset = part.as_ptr() as usize - bytes.as_ptr() as usize;
            if offset != raw {
                raw = offset;
                self.offsets.push((raw, decoded));
            }
            for chunk in part.utf8_chunks() {
                raw += chunk.valid().len();
                decoded += chunk.valid().len();
                if !chunk.invalid().is_empty() {
                    raw += chunk.invalid().len();
                    decoded += char::REPLACEMENT_CHARACTER.len_utf8();
                    self.offsets.push((raw, decoded));
                }
            }
        };
        if bytes.contains(&0x1b) {
            anstream::adapter::strip_bytes(bytes).for_each(record);
        } else {
            record(bytes);
        }
    }

    fn read(&self, file: &mut dyn Storage, range: Range<u64>) -> io::Result<Vec<u8>> {
        match &self.formatted {
            Some(formatted) => formatted.read(file, range),
            None => file.read(range),
        }
    }

    // Count bytes already read from an incomplete JSON escape. For a run
    // of backslashes, only an odd count escapes the character that follows.
    fn partial_escape(
        &self,
        file: &mut dyn Storage,
        mut from: u64,
        prefix: &[u8],
    ) -> io::Result<usize> {
        let last = &prefix[prefix.len().saturating_sub(5)..];
        let Some(index) = memchr::memrchr(b'\\', last) else {
            return Ok(0);
        };
        let tail = &last[index..];
        if tail.len() > 1 && !(tail[1] == b'u' && tail[2..].iter().all(u8::is_ascii_hexdigit)) {
            return Ok(0);
        }
        let slashes = |s: &[u8]| s.iter().rev().take_while(|b| **b == b'\\').count();
        let before = &prefix[..prefix.len() - tail.len() + 1];
        let mut count = slashes(before);
        if count == before.len() {
            while from > self.full.start {
                let start = from.saturating_sub(MAX_LINE as u64).max(self.full.start);
                let earlier = self.read(file, start..from)?;
                let n = slashes(&earlier);
                count += n;
                if n < earlier.len() {
                    break;
                }
                from = start;
            }
        }
        Ok(if count.is_multiple_of(2) {
            0
        } else {
            tail.len()
        })
    }

    pub fn load(&mut self, file: &mut dyn Storage, range: Range<u64>) -> io::Result<Vec<u8>> {
        // A JSON escape uses at most six bytes. Keep enough lookbehind to
        // distinguish an escaped quote from one that opens or closes a string.
        let from = if self.json {
            range.start.saturating_sub(6).max(self.full.start)
        } else {
            range.start
        };
        let read = from..(range.end + 1).min(self.full.end);
        let mut data = self.read(file, read)?;
        let mut start = (range.start - from) as usize;
        let mut end = (range.end - from) as usize;
        if self.json && data.iter().all(|b| *b == b'\\') {
            // Keep pairs together at artificial cuts. An unterminated
            // escape at the real end still belongs to the displayed text.
            if range.end < self.full.end {
                end -= (end - start) % 2;
            }
        } else if self.json {
            if range.end < self.full.end {
                end -= self
                    .partial_escape(file, from, &data[..end])?
                    .min(end - start);
            }
            let prefix = self.partial_escape(file, from, &data[..start])?;
            if prefix != 0 {
                let len = if data.get(start - prefix + 1) == Some(&b'u') {
                    6
                } else {
                    2
                };
                start = (start + len - prefix).min(end);
            }
        }
        let min = end.saturating_sub(3).max(start);
        while end > min && data.get(end).is_some_and(|b| b & 0xc0 == 0x80) {
            end -= 1;
        }
        data.truncate(end);
        if range.start > self.full.start {
            start += data[start..]
                .iter()
                .take_while(|b| **b & 0xc0 == 0x80)
                .count()
                .min(3);
        }
        data.drain(..start);
        self.part = from + start as u64..from + end as u64;
        self.map_bytes(&data);
        Ok(data)
    }

    pub fn edge(&mut self, file: &mut dyn Storage, tail: bool) -> io::Result<Vec<u8>> {
        let start = self.full.start;
        let end = self.full.end;
        self.origin = if tail { end } else { start };
        let size = MAX_LINE as u64;
        self.load(
            file,
            if tail {
                end.saturating_sub(size).max(start)..end
            } else {
                start..(start + size).min(end)
            },
        )
    }
}
