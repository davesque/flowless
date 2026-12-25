//! Coordinate formatted page loads with the visible region.
use crate::document::cache::{
    BLOCK,
    Edge,
    Page,
    PageCache,
};
use ratatui::layout::Rect;
use std::{
    fs::File,
    io::{
        self,
        Read,
        Seek,
    },
};

use super::{
    Pager,
    layout::Sizing,
};
use crate::document::{
    DocumentLine,
    Lines,
    SourceMap,
};
use crate::{
    decoder::{
        ColorMode,
        Decoder,
        DocumentUpdate,
    },
    pretty::{
        self,
        Paging,
        Settings,
    },
    syntax::Syntax,
};

pub struct Window {
    cache: PageCache,
    mode: ColorMode,
    syntax: Syntax,
    settings: Settings,
    table: pretty::TableLayout,
}

impl Window {
    pub fn new(
        mut file: File,
        mode: ColorMode,
        syntax: Syntax,
        settings: Settings,
    ) -> io::Result<Self> {
        let mut head = [0; BLOCK];
        file.rewind()?;
        let n = file.read(&mut head)?;
        let sample = &head[..n];
        let mode = if mode.detects_patch(syntax, sample) {
            ColorMode::Diff
        } else {
            mode
        };
        let kind = if mode == ColorMode::Diff {
            Paging::Text
        } else {
            settings.format.paging(sample)
        };
        let syntax = match syntax {
            Syntax::Detect => syntax.resolve(sample).map_or(Syntax::Off, Syntax::File),
            _ => syntax,
        };
        Ok(Self {
            cache: PageCache::new(file, kind)?,
            mode,
            syntax,
            settings,
            table: Default::default(),
        })
    }

    pub fn append(&mut self, bytes: &[u8], pager: &mut Pager) -> io::Result<()> {
        if let Some(page) = self.cache.append(bytes, pager.following)? {
            pager.update(DocumentUpdate {
                from_line: pager.document.lines.len() - page.lines,
                ..Default::default()
            });
            self.load(page.start, false, pager)?;
        }
        Ok(())
    }

    fn table_page(
        &mut self,
        data: &[u8],
        start: Edge,
        layout: &mut pretty::TableLayout,
    ) -> io::Result<Option<DocumentUpdate>> {
        let decoder = Decoder::new(self.mode).with_syntax(self.syntax);
        // Following or enabling pretty mode at EOF can skip the header page.
        if layout.revision == 0 && start.offset != 0 {
            let (_, head) = self.cache.read(Edge::default(), false)?;
            decoder.formatted_view(&head, self.settings, true, layout)?;
        }
        decoder.formatted_view(data, self.settings, start.offset == 0, layout)
    }

    // Cached records already contain the decoded fields and raw byte ranges.
    fn realign(&self, pager: &mut Pager) {
        let anchor = pager
            .rows
            .get(pager.top.max(0) as usize)
            .map(|r| (r.source, r.offset));
        let mut first = 0;
        for page in self.cache.pages() {
            let mut syntax = match self.syntax {
                Syntax::Explicit(language) => Some(crate::syntax::Source::new(language)),
                _ => None,
            };
            for index in first..first + page.lines {
                let current = &mut pager.document.lines[index];
                let SourceMap::Table(old) = &current.source else {
                    continue;
                };
                let (map, mut line) = old.realign(
                    &self.table,
                    self.settings.indent,
                    self.mode == ColorMode::Auto,
                );
                if let Some(source) = &mut syntax {
                    line = source.line(&line.to_string());
                }
                let source = SourceMap::Table(Box::new(map));
                if let Some(selection) = &mut pager.selection {
                    selection.relocate(index, &current.source, &source);
                }
                if pager.search.current.is_some_and(|hit| hit.line == index) {
                    pager
                        .search
                        .realign(index, &current.to_string(), &line.to_string());
                }
                *current = DocumentLine {
                    content: line,
                    source,
                };
            }
            first += page.lines;
        }
        if pager.width != 0 {
            pager.reflow(0);
            if !pager.chop
                && pager.top >= 0
                && let Some((source, offset)) = anchor
            {
                pager.top = pager
                    .rows
                    .partition_point(|r| {
                        r.source < source || r.source == source && r.offset <= offset
                    })
                    .saturating_sub(1) as isize;
            }
        }
    }

    fn load(&mut self, edge: Edge, back: bool, pager: &mut Pager) -> io::Result<()> {
        let (other, data) = self.cache.read(edge, back)?;
        let revision = self.table.revision;
        let mut layout = std::mem::take(&mut self.table);
        let decoded = self.decode_page(edge, back, other, data, &mut layout);
        self.table = layout;
        let (page, text) = decoded?;
        if revision != self.table.revision && !self.cache.pages().is_empty() {
            self.realign(pager);
        }
        self.cache.push(page, back);
        if self.cache.pretty && self.cache.kind == Paging::Table {
            pager.header = self.table.header.clone();
        }
        pager.insert(text, back);
        Ok(())
    }

    fn decode_page(
        &mut self,
        edge: Edge,
        back: bool,
        other: Edge,
        data: Vec<u8>,
        layout: &mut pretty::TableLayout,
    ) -> io::Result<(Page, Lines)> {
        let (start, end) = if back { (other, edge) } else { (edge, other) };
        let table = if self.cache.pretty && self.cache.kind == Paging::Table {
            self.table_page(&data, start, layout)?
        } else {
            None
        };
        let is_table = table.is_some();
        let formatted = if self.cache.pretty {
            self.settings.render_page(
                self.cache.kind,
                &data,
                start.context,
                self.mode == ColorMode::Never || matches!(self.syntax, Syntax::Explicit(_)),
            )
        } else {
            None
        };
        let syntax = if self.mode == ColorMode::Auto
            && (formatted.is_some() || self.cache.kind == Paging::Records)
            && !matches!(self.syntax, Syntax::Explicit(_))
        {
            self.settings.format.syntax()
        } else {
            self.syntax
        };
        let mut patch = None;
        let mut text = if let Some(view) = table {
            view.text
        } else if !self.cache.pretty
            && let Some(text) = match self.cache.kind {
                Paging::Table => syntax.csv_page(&data),
                Paging::Json => syntax.json_page(&data, start.context.quoted),
                _ => None,
            }
        {
            text.into()
        } else if self.mode == ColorMode::Diff {
            let mut state = self.cache.patch_at(start.offset)?;
            let clean = anstream::adapter::strip_bytes(&data).into_vec();
            let text = state.page(&String::from_utf8_lossy(&clean));
            patch = Some(state);
            text.into()
        } else {
            let mode = if self.mode == ColorMode::Auto {
                ColorMode::Preserve
            } else {
                self.mode
            };
            Decoder::new(mode)
                .with_syntax(syntax)
                .refresh(formatted.as_deref().unwrap_or(&data))?
                .unwrap_or_default()
                .text
        };
        // Even a block of invisible ANSI sequences must consume a row.
        if text.lines.is_empty() {
            text.lines.push(Default::default());
        }
        let page = Page {
            start,
            end,
            lines: text.lines.len(),
            ends_line: matches!(data.last(), Some(b'\n' | b'\r')),
            formatted: is_table || formatted.is_some(),
            patch,
        };
        Ok((page, text))
    }

    // Scan outside the cache in two disjoint intervals. Keep the live viewport
    // and its table widths intact until a page actually contains a match.
    pub(super) fn search_pages(
        &mut self,
        pager: &mut Pager,
        scan: &mut super::search::Scan<'_>,
        wrapped: &mut bool,
    ) -> io::Result<Option<super::search::Hit>> {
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
                let (other, data) = self.cache.read_to(edge, back, limit.offset)?;
                let (page, text) = self.decode_page(edge, back, other, data, &mut layout)?;
                if let Some(hit) = scan.find(&text, 0..page.lines, 0..usize::MAX)? {
                    self.cache.clear();
                    self.cache.push(page, false);
                    self.table = layout;
                    pager.update(DocumentUpdate { from_line: 0, text });
                    if self.cache.pretty && self.cache.kind == Paging::Table {
                        pager.header = self.table.header.clone();
                    }
                    return Ok(Some(hit));
                }
                edge = other;
            }
        }
        Ok(None)
    }

    fn trim(&mut self, pager: &mut Pager) {
        while self.cache.pages().len() > 4 {
            let first = (pager.top - pager.capacity()).max(0) as usize;
            let end = (pager.top + 2 * pager.capacity()).max(0) as usize;
            let count = pager.document.lines.len();
            let before = pager.rows.get(first).map_or(count, |row| row.source);
            let after = pager
                .rows
                .get(end.saturating_sub(1))
                .map_or(0, |row| count - row.source - 1);
            let Some((front, lines)) = self.cache.evict(before, after) else {
                break;
            };
            pager.evict(front, lines);
        }
    }

    pub fn sync(&mut self, pager: &mut Pager, area: Rect) -> io::Result<bool> {
        let mut jump = pager.jump.take();
        if pager.following || jump.is_some() {
            let old = self.cache.refresh_len()?;
            let len = self.cache.len;
            if len < old {
                self.table = Default::default();
            }
            if pager.following
                && (len != old
                    || self
                        .cache
                        .pages()
                        .back()
                        .is_none_or(|p| p.end.offset != len))
            {
                jump = Some(true);
            }
        }
        let changed = self.cache.pretty != pager.pretty;
        self.cache.pretty = pager.pretty;
        let reload = self.cache.pages().is_empty() || jump.is_some() || changed;
        let at_end = self
            .cache
            .pages()
            .back()
            .is_some_and(|p| p.end.offset == self.cache.len)
            && pager.top >= pager.end()
            && pager.top > 0;
        let end = jump.unwrap_or(pager.following || changed && at_end);
        if reload {
            let mut edge = Edge::default();
            if end {
                edge.offset = self.cache.len;
            } else if jump.is_none()
                && let Some(page) = self.current(pager)
            {
                edge = page.start;
            }
            self.cache.clear();
            pager.update(DocumentUpdate::default());
            pager.top = 0;
            pager.left = 0;
            pager.pan_column = 0;
            pager.pan_inset = 0;
            pager.formatted = false;
            if self.cache.len == 0 {
                pager.location = None;
                pager.tail_fragment = false;
                return Ok(true);
            }
            self.load(edge, end, pager)?;
            if matches!(pager.sizing, Sizing::Auto { .. }) {
                pager.sizing = Sizing::auto(&pager.document);
            }
        }
        // Reflow can collapse an entire screen of wrapped text into a few
        // rows. Keep the last screen anchored while loading earlier blocks.
        let anchor_end = if reload {
            end
        } else {
            at_end && pager.top == pager.end()
        };
        loop {
            pager.layout(area);
            if anchor_end {
                pager.top = pager.end();
            }
            while pager.top < pager.capacity() {
                let edge = self.cache.pages().front().unwrap().start;
                if edge.offset == 0 {
                    break;
                }
                self.load(edge, true, pager)?;
                if anchor_end {
                    pager.top = pager.end();
                }
            }
            while (pager.rows.len() as isize) < pager.top + 2 * pager.capacity() {
                let edge = self.cache.pages().back().unwrap().end;
                if edge.offset == self.cache.len {
                    break;
                }
                self.load(edge, false, pager)?;
            }
            // Loading more lines can enable additional automatic panes.
            // Fill their scrollback before the next page-up key arrives.
            if pager.panes == pager.pane_count(area.width) {
                break;
            }
        }
        self.trim(pager);
        let page = self.current(pager).unwrap();
        let last = pager
            .visible()
            .last()
            .and_then(|row| self.page_for(row.source))
            .unwrap_or(page);
        pager.tail_fragment = !pager.pretty
            && self.cache.kind == Paging::Json
            && last.end.offset == self.cache.len
            && last.lines == 1
            && self
                .cache
                .pages()
                .iter()
                .rev()
                .nth(1)
                .is_some_and(|prev| !prev.ends_line);
        pager.formatted = page.formatted;
        pager.location = Some(format!(
            "bytes {}–{} / {}",
            page.start.offset + 1,
            last.end.offset,
            self.cache.len
        ));
        Ok(reload)
    }

    fn current(&self, pager: &Pager) -> Option<&Page> {
        let source = pager
            .rows
            .get(pager.top.max(0) as usize)
            .map_or(0, |r| r.source);
        self.page_for(source)
    }

    fn page_for(&self, mut source: usize) -> Option<&Page> {
        self.cache
            .pages()
            .iter()
            .find(|page| {
                if source < page.lines {
                    true
                } else {
                    source -= page.lines;
                    false
                }
            })
            .or_else(|| self.cache.pages().back())
    }
}

impl Pager {
    fn evict(&mut self, front: bool, lines: usize) {
        let boundary = if front {
            lines
        } else {
            self.document.lines.len() - lines
        };
        let rows = self.rows.partition_point(|row| row.source < boundary);
        if front {
            self.document.lines.drain(..lines);
            self.rows.drain(..rows);
            for row in &mut self.rows {
                row.source -= lines;
            }
            self.top -= rows as isize;
            self.shift_selection(-(lines as isize));
        } else {
            self.document.lines.truncate(boundary);
            self.rows.truncate(rows);
            self.shift_selection(0);
        }
        self.search.shift(
            if front { -(lines as isize) } else { 0 },
            self.document.lines.len(),
        );
    }

    fn insert(&mut self, text: Lines, front: bool) {
        let count = text.lines.len();
        if front {
            self.document.lines.splice(..0, text.lines);
            self.shift_selection(count as isize);
            self.search.shift(count as isize, self.document.lines.len());
            if self.width != 0 {
                let mut retained = std::mem::take(&mut self.rows);
                self.wrap_lines(0..count);
                self.top += self.rows.len() as isize;
                for row in &mut retained {
                    row.source += count;
                }
                self.rows.append(&mut retained);
            }
        } else {
            let from = self.document.lines.len();
            self.document.lines.extend(text.lines);
            if self.width != 0 {
                self.reflow(from);
            }
        }
    }
}

#[cfg(test)]
mod tests;
