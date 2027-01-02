//! Keep the visible window intact until a matching page or line slice is ready.
use super::*;
use crate::highlight;

impl Window {
    // Skip the code between files without running either syntax highlighter.
    // Read in the direction of travel, keeping the live cache intact on a miss.
    pub(in crate::pager) fn find_file(
        &mut self,
        back: bool,
        mut cancel: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<Option<u64>> {
        if self.cache.kind != Paging::Text {
            return Ok(None);
        }
        let pages = self.cache.pages();
        let (Some(first), Some(last)) = (pages.front(), pages.back()) else {
            return Ok(None);
        };
        let mut edge = if back { first.start } else { last.end };
        let limit = if back { 0 } else { self.cache.len };
        let mut blocks = 0;
        while edge.offset != limit {
            if blocks % 32 == 0 && cancel()? {
                return Ok(None);
            }
            let (other, data) = self.cache.read(edge, back)?;
            blocks += 1;
            let start = edge.offset.min(other.offset);
            edge = other;
            let mut headers = highlight::git_header_offsets(&data);
            while let Some(i) = if back {
                headers.next_back()
            } else {
                headers.next()
            } {
                // A storage block can also start in the middle of an oversized line.
                if i == 0
                    && start > 0
                    && !matches!(
                        self.cache.storage().read(start - 1..start)?[0],
                        b'\r' | b'\n'
                    )
                {
                    continue;
                }
                return Ok(Some(start + i as u64));
            }
        }
        Ok(None)
    }

    pub(in crate::pager) fn open_file_at(
        &mut self,
        pager: &mut Pager,
        offset: u64,
    ) -> io::Result<()> {
        let edge = Edge {
            offset,
            ..Default::default()
        };
        self.pending_line = None;
        self.cache.clear();
        pager.update(DocumentUpdate::default());
        pager.top = 0;
        self.load(edge, false, pager)
    }

    // Scan outside the cache in two disjoint intervals. Keep the live viewport
    // and its table widths intact until a page actually contains a match.
    pub(in crate::pager) fn search_pages(
        &mut self,
        pager: &mut Pager,
        scan: &mut super::super::search::Scan<'_>,
        wrapped: &mut bool,
    ) -> io::Result<Option<super::super::search::Hit>> {
        let Some(first) = self.cache.pages().front().map(|p| p.start) else {
            return Ok(None);
        };
        let last = self.cache.pages().back().unwrap().end;
        let back = scan.backward;
        let bof = Edge::default();
        let eof = Edge {
            offset: self.cache.len,
            ..Default::default()
        };
        let intervals = if back {
            [(first, bof), (eof, last)]
        } else {
            [(last, eof), (bof, first)]
        };
        let mut layout = self.table.clone();
        for (i, (mut edge, limit)) in intervals.into_iter().enumerate() {
            *wrapped = i == 1;
            while edge.offset != limit.offset {
                if scan.stop()? {
                    return Ok(None);
                }
                let (page, text) =
                    self.read_page(edge, back, limit.offset, !pager.chop, &mut layout)?;
                let other = if back { page.start } else { page.end };
                if let Some(hit) = scan.find(Some(self), &text, 0..page.lines, 0..usize::MAX)? {
                    self.cache.clear();
                    self.cache.push(page, false);
                    self.table = layout;
                    pager.update(DocumentUpdate { from_line: 0, text });
                    if self.cache.pretty && self.cache.kind == Paging::Table {
                        pager.set_header(self.table.header.clone());
                    }
                    return Ok(Some(hit));
                }
                edge = other;
            }
        }
        Ok(None)
    }
}

// Search ranges overlap so a match spanning a read boundary remains
// discoverable. Keep the live viewport untouched on a miss or cancellation.
impl Window {
    pub(in crate::pager) fn search_long(
        &mut self,
        scan: &mut super::super::search::Scan<'_>,
        line: &LongLine,
        bounds: std::ops::Range<usize>,
    ) -> io::Result<Option<(DocumentLine, usize)>> {
        let lo = (bounds.start as u64).max(line.full.start);
        let hi = (bounds.end as u64).min(line.full.end + 1);
        if lo >= hi {
            return Ok(None);
        }
        let mut edge = if scan.backward { hi } else { lo };
        let mut sample = line.clone();
        let step = 4 * MAX_LINE as u64;
        while if scan.backward { edge > lo } else { edge < hi } {
            if scan.stop()? {
                return Ok(None);
            }
            let start = if scan.backward {
                edge.saturating_sub(step).max(lo)
            } else {
                edge
            };
            let end = if scan.backward {
                edge
            } else {
                (start + step).min(hi)
            };
            let data = sample.load(
                self.cache.storage(),
                start.saturating_sub(8).max(line.full.start)
                    ..(end + MAX_LINE as u64).min(line.full.end),
            )?;
            let clean;
            let input = if data.contains(&0x1b) {
                clean = anstream::adapter::strip_bytes(&data).into_vec();
                &clean
            } else {
                &data
            };
            let text = String::from_utf8_lossy(input);
            let mut matching = scan.regex.find_iter(&text).filter(|m| {
                let byte = sample.source_byte(m.start());
                (start..end).contains(&byte)
                    && (m.end() < text.len() || sample.part.end == line.full.end)
            });
            let hit = if scan.backward {
                matching.last()
            } else {
                matching.next()
            };
            if let Some(hit) = hit {
                let byte = sample.source_byte(hit.start());
                let mut result = line.clone();
                let half = MAX_LINE as u64 / 2;
                let begin = byte.saturating_sub(half).max(line.full.start);
                let data = result.load(
                    self.cache.storage(),
                    begin
                        ..(byte + half)
                            .max(sample.source_byte(hit.end()))
                            .min(line.full.end),
                )?;
                result.origin = result.part.start;
                if self.cache.kind == Paging::Json {
                    result.quoted = if line.formatted.is_some() {
                        result.part.start > 0
                    } else {
                        let mut anchor = Edge {
                            offset: line.part.start,
                            ..Edge::default()
                        };
                        anchor.context.quoted = line.quoted;
                        let state = self.cache.scan_json(
                            anchor,
                            line.full.clone(),
                            result.part.start,
                            || scan.stop(),
                        )?;
                        if scan.canceled {
                            return Ok(None);
                        }
                        state.context.quoted
                    };
                }
                let content = self.line_content(&data, &result)?;
                let relative = result.display_byte(byte);
                return Ok(Some((
                    DocumentLine {
                        content,
                        source: SourceMap::Long(Box::new(result)),
                    },
                    relative,
                )));
            }
            edge = if scan.backward { start } else { end };
        }
        Ok(None)
    }
}
