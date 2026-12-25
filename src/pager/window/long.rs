//! Bridge a file-backed logical line to the pager's ordinary line layout.
use super::*;
use crate::document::{
    cache::StringPage,
    long::scan_line,
};
use crate::pager::layout;
use std::ops::Range;

impl Window {
    pub(super) fn read_page(
        &mut self,
        edge: Edge,
        back: bool,
        limit: u64,
        wrap: bool,
        layout: &mut pretty::TableLayout,
    ) -> io::Result<(Page, Lines)> {
        // In formatted JSON, prefer a comma outside a string even when a
        // single value or deeply nested item spans several I/O blocks.
        let json = self.cache.pretty && self.cache.kind == Paging::Json;
        let (other, data) = self.cache.read_sized(edge, back, limit, MAX_LINE)?;
        if json
            && other.offset != limit
            && other.context.quoted
            && !edge.context.quoted
            && let Some(StringPage {
                far,
                shell,
                string,
                index,
            }) = self
                .cache
                .string_page(other, &data, back, limit, self.settings)?
        {
            let (page, mut text) = self.decode_page(edge, back, far, shell, None, layout)?;
            let mut long = string.into_line();
            let bytes = long.edge(self.cache.storage(), back && wrap)?;
            long.quoted = long.part.start > 0;
            if let Some(line) = text.lines.get_mut(index) {
                line.content = self.line_content(&bytes, &long)?;
                line.source = SourceMap::Long(Box::new(long));
            }
            return Ok((page, text));
        }
        let raw = !self.cache.pretty || self.cache.kind == Paging::Text;
        let split = raw
            && other.offset != limit
            && if back {
                !matches!(
                    self.cache.storage().read(other.offset - 1..other.offset)?[0],
                    b'\n' | b'\r'
                )
            } else {
                !matches!(data.last(), Some(b'\r' | b'\n'))
            };
        if !split {
            return self.decode_page(edge, back, other, data, None, layout);
        }

        // The next separator may be gigabytes away. Find its byte offset,
        // without retaining the intervening text or making it a display row.
        let extent = if let Some(known) = &self.extent
            && (back && known.end == edge.offset && known.start >= limit
                || !back && known.start == edge.offset && known.end <= limit)
        {
            known.clone()
        } else {
            let initial = self.cache.pages().is_empty()
                && edge.offset == if back { self.cache.len } else { 0 };
            let (stop, more) = scan_line(
                self.cache.storage(),
                other.offset,
                limit,
                !(wrap && initial),
            )?;
            self.pending_line = more.then_some(back);
            let span = if back {
                stop..edge.offset
            } else {
                edge.offset..stop
            };
            self.extent = (!more).then(|| span.clone());
            span
        };
        let mut long = LongLine::new(
            self.content_range(extent.clone())?,
            self.cache.kind == Paging::Json,
        );
        let bytes = long.edge(self.cache.storage(), back && wrap)?;
        long.quoted = back
            && wrap
            && self.cache.kind == Paging::Json
            && edge.context.scan(&bytes, true).0.quoted;
        // The visible slice can start inside a string. Its quote state
        // belongs to the slice, not the page edge that moves as we scan.
        let offset = if back { extent.start } else { extent.end };
        let other = self.line_edge(edge, offset)?;
        self.decode_page(edge, back, other, bytes, Some(long), layout)
    }
}

impl Window {
    fn line_edge(&mut self, from: Edge, offset: u64) -> io::Result<Edge> {
        if self.cache.kind == Paging::Json && self.pending_line.is_none() {
            self.cache.json_edge(from, offset)
        } else {
            Ok(Edge {
                offset,
                ..Edge::default()
            })
        }
    }

    fn content_range(&mut self, mut extent: Range<u64>) -> io::Result<Range<u64>> {
        let suffix = self
            .cache
            .storage()
            .read(extent.end.saturating_sub(2).max(extent.start)..extent.end)?;
        extent.end -= if suffix.ends_with(b"\r\n") {
            2
        } else {
            u64::from(matches!(suffix.last(), Some(b'\r' | b'\n')))
        };
        Ok(extent)
    }

    // A wrapped jump can start in a line whose opposite end is unknown.
    // Resolve more of that first page before its margin could be mistaken
    // for a line break. Horizontal mode and regex anchors need both ends.
    pub(in crate::pager) fn extend_line(
        &mut self,
        pager: &mut Pager,
        complete: bool,
    ) -> io::Result<()> {
        let Some(back) = self.pending_line else {
            return Ok(());
        };
        let SourceMap::Long(line) = &mut pager.document.lines[0].source else {
            unreachable!()
        };
        let margin = if back {
            line.part.start - line.full.start
        } else {
            line.full.end - line.part.end
        };
        if !complete && margin > MAX_LINE as u64 {
            return Ok(());
        }

        let len = self.cache.len;
        let (from, limit) = if back {
            (line.full.start, 0)
        } else {
            (line.full.end, len)
        };
        let (offset, more) = scan_line(self.cache.storage(), from, limit, complete)?;
        let extent = if back { offset..len } else { 0..offset };
        line.full = self.content_range(extent.clone())?;
        self.pending_line = more.then_some(back);
        self.extent = (!more).then_some(extent);
        let edge = self.line_edge(Edge::default(), offset)?;
        self.cache.extend_line(back, edge);
        Ok(())
    }

    // Recenter a resident slice with enough margin for the next key. We
    // never turn the end of a slice into a vertical or horizontal limit.
    pub(super) fn slide_lines(
        &mut self,
        pager: &mut Pager,
        edge: Option<bool>,
    ) -> io::Result<bool> {
        let capacity = pager.capacity() as usize;
        let top = pager.top.max(0) as usize;
        let first = top.saturating_sub(capacity);
        let end = (top + 2 * capacity).min(pager.rows.len());
        if first >= end {
            return Ok(false);
        }
        let start = pager.rows[first].source;
        let last = pager.rows[end - 1].source;
        let width = usize::from(pager.width);
        for line in start..=last {
            let SourceMap::Long(info) = &pager.document.lines[line].source else {
                continue;
            };
            let rows = pager.rows.partition_point(|r| r.source < line)
                ..pager.rows.partition_point(|r| r.source <= line);
            if pager.chop && !pager.visible_range().contains(&rows.start) {
                continue;
            }
            let mut long = (**info).clone();
            let old = long.part.clone();
            let before = old.start > long.full.start;
            let after = old.end < long.full.end;
            let prev_width = || pager.rows[rows.start].line.width();
            let (earlier, later) = if pager.chop {
                (
                    before && pager.left < width,
                    after && pager.left + 2 * width > prev_width(),
                )
            } else {
                (before && first <= rows.start, after && end >= rows.end)
            };
            let bytes = if let Some(tail) = edge {
                if (tail && !after) || (!tail && !before) {
                    continue;
                }
                long.edge(self.cache.storage(), tail)?
            } else if earlier || later {
                let step = MAX_LINE as u64 / 2;
                let mut range = old.clone();
                if earlier {
                    range.start = old.start.saturating_sub(step).max(long.full.start);
                    if !later && !pager.chop && top + 3 * capacity < rows.end {
                        range.end = info.source_byte(pager.rows[top + 3 * capacity].byte);
                    } else if pager.chop && !later {
                        range.end = range.end.min(old.start + step);
                    }
                }
                if later {
                    range.end = (old.end + step).min(long.full.end);
                    if !earlier && !pager.chop && top > rows.start + 2 * capacity {
                        range.start = info.source_byte(pager.rows[top - 2 * capacity].byte);
                    } else if pager.chop && !earlier {
                        range.start = range.start.max(old.end.saturating_sub(step));
                    }
                }
                // UTF-8 and escape alignment can move either physical edge.
                // Keep a known row boundary inside the retained overlap.
                if !pager.chop {
                    let anchor = if earlier { top + capacity } else { top };
                    let pivot = anchor.clamp(rows.start, rows.end - 1);
                    long.origin = info.source_byte(pager.rows[pivot].byte);
                }
                long.load(self.cache.storage(), range)?
            } else {
                continue;
            };
            if old == long.part {
                continue;
            }
            if self.cache.kind == Paging::Json {
                long.quoted = if long.formatted.is_some() {
                    long.part.start > 0
                } else if long.part.start == long.full.start {
                    false
                } else if long.part.end == long.full.end {
                    pretty::Context::default().scan(&bytes, true).0.quoted
                } else {
                    let a = old.start.min(long.part.start);
                    let b = old.start.max(long.part.start);
                    let data = self.cache.storage().read(a..b)?;
                    long.quoted ^ pretty::Context::default().scan(&data, false).0.quoted
                };
            }
            let content = self.line_content(&bytes, &long)?;
            pager.replace_slice(line, rows, long, content, edge);
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn line_content(
        &mut self,
        data: &[u8],
        long: &LongLine,
    ) -> io::Result<ratatui::text::Line<'static>> {
        if self.cache.kind == Paging::Json
            && let Some(mut text) = self.syntax.json_page(data, long.quoted)
        {
            return Ok(text.lines.pop().unwrap_or_default());
        }
        let mut decoder = Decoder::new(self.mode).with_syntax(self.syntax);
        let update = decoder.refresh(data)?.unwrap_or_default();
        Ok(update
            .text
            .lines
            .into_iter()
            .next()
            .unwrap_or_default()
            .content)
    }
}

impl Pager {
    // Keep the top row tied to its byte offset. Selection and horizontal
    // pan are measured in terminal cells, whereas regex hits use bytes.
    fn replace_slice(
        &mut self,
        line: usize,
        rows: Range<usize>,
        long: LongLine,
        content: ratatui::text::Line<'static>,
        edge: Option<bool>,
    ) {
        let current = &self.document.lines[line];
        let SourceMap::Long(original) = &current.source else {
            unreachable!()
        };
        let old = &original.part;
        let next = &long.part;
        let delta = if self.selection.is_none() && (!self.chop || edge.is_some()) {
            0
        } else if next.start < old.start {
            prefix_width(&content, long.display_byte(old.start))
        } else {
            -prefix_width(current, original.display_byte(next.start))
        };
        let top = self.top.max(0) as usize;
        let anchor = self
            .rows
            .get(top)
            .filter(|r| r.source == line)
            .map(|r| long.display_byte(original.source_byte(r.byte)));

        if let Some(hit) = self.search.current.filter(|hit| hit.line == line) {
            let absolute = original.source_byte(hit.byte);
            self.search.current = next.contains(&absolute).then(|| super::super::search::Hit {
                line,
                byte: long.display_byte(absolute),
            });
        }
        if let Some(selection) = &mut self.selection
            && !selection.slide(line, delta, layout::line_width(&content))
        {
            self.selection = None;
            self.menu = None;
        }
        self.document.lines[line] = DocumentLine {
            content,
            source: SourceMap::Long(Box::new(long)),
        };
        self.reflow(line);
        if self.chop {
            match edge {
                Some(true) => self.pan_to_end(),
                Some(false) => self.left = 0,
                None => self.left = self.left.saturating_add_signed(delta),
            }
        } else if edge == Some(false) && anchor.is_some() {
            self.top = rows.start as isize;
        } else if let Some(byte) = anchor {
            self.top = self
                .rows
                .partition_point(|r| r.source < line || r.source == line && r.byte <= byte)
                .saturating_sub(1) as isize;
        } else if top >= rows.end {
            let new_end = self.rows.partition_point(|r| r.source <= line);
            self.top += new_end as isize - rows.end as isize;
        }
    }

    // Report the actual glyphs on screen. A file-backed line may cover far
    // more bytes than its resident slice or the horizontal viewport.
    pub(super) fn visible_bytes(&self, row: &layout::Row) -> Option<Range<u64>> {
        let SourceMap::Long(long) = &self.document.lines[row.source].source else {
            return None;
        };
        if long.formatted.is_some() {
            return None;
        }
        if !self.chop {
            return Some(long.source_byte(row.byte)..long.source_byte(row.end_byte));
        }
        let mut byte = 0;
        let mut first = None;
        let right = self.left + usize::from(self.width);
        for glyph in layout::glyphs(&self.document.lines[row.source]) {
            if glyph.cells.end > right {
                break;
            }
            if glyph.cells.start >= self.left {
                first.get_or_insert(byte);
            }
            byte += glyph.symbol.len();
        }
        Some(long.source_byte(first.unwrap_or(byte))..long.source_byte(byte))
    }
}

fn prefix_width(line: &ratatui::text::Line<'_>, bytes: usize) -> isize {
    let text = line.to_string();
    super::super::search::advance(0, text.get(..bytes).unwrap_or(&text)) as isize
}

#[cfg(test)]
mod tests;
