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
        let mut line = LongLine::new(0..len);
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
    pub fn new(full: Range<u64>) -> Self {
        Self {
            origin: full.start,
            formatted: None,
            quoted: false,
            part: full.clone(),
            full,
        }
    }

    pub fn load(&mut self, file: &mut dyn Storage, range: Range<u64>) -> io::Result<Vec<u8>> {
        let read = range.start..(range.end + 1).min(self.full.end);
        let mut data = match &self.formatted {
            Some(formatted) => formatted.read(file, read)?,
            None => file.read(read)?,
        };
        let mut end = (range.end - range.start) as usize;
        let min = end.saturating_sub(3);
        while end > min && data.get(end).is_some_and(|b| b & 0xc0 == 0x80) {
            end -= 1;
        }
        data.truncate(end);
        let skip = if range.start > self.full.start {
            data.iter()
                .take_while(|b| **b & 0xc0 == 0x80)
                .count()
                .min(3)
        } else {
            0
        };
        data.drain(..skip);
        self.part = range.start + skip as u64..range.start + end as u64;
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
