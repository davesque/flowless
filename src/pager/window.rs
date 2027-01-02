//! Coordinate formatted page loads with the visible region.
use super::Pager;
use crate::document::cache::{
    BLOCK,
    Edge,
    MAX_LINE,
    Page,
    PageCache,
};
use crate::document::storage::Storage;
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
use ratatui::layout::Rect;
use std::io;

mod long;
mod search;
use crate::document::long::LongLine;

pub struct Window {
    extent: Option<std::ops::Range<u64>>,
    pending_line: Option<bool>,
    cache: PageCache,
    mode: ColorMode,
    syntax: Syntax,
    settings: Settings,
    table: pretty::TableLayout,
}

impl Window {
    pub fn new(
        mut file: impl Storage,
        mode: ColorMode,
        syntax: Syntax,
        settings: Settings,
    ) -> io::Result<Self> {
        let head = file.read(0..file.len()?.min(BLOCK as u64))?;
        let sample = head.as_slice();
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
            extent: None,
            pending_line: None,
            cache: PageCache::new(file, kind)?,
            mode,
            syntax,
            settings,
            table: Default::default(),
        })
    }

    pub fn append(&mut self, bytes: &[u8], pager: &mut Pager) -> io::Result<()> {
        self.extend_line(pager, true)?;
        self.extent = None;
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
        let anchor = pager.row_anchor();
        let mut first = 0;
        for page in self.cache.pages() {
            let mut syntax = pretty::Format::table_highlighter(self.syntax);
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
                && let Some(anchor) = anchor
            {
                pager.restore_row(anchor);
            }
        }
    }

    fn load(&mut self, edge: Edge, back: bool, pager: &mut Pager) -> io::Result<()> {
        let limit = if back { 0 } else { self.cache.len };
        let revision = self.table.revision;
        let mut layout = std::mem::take(&mut self.table);
        let decoded = self.read_page(edge, back, limit, !pager.chop, &mut layout);
        self.table = layout;
        let (page, text) = decoded?;
        if self.cache.pretty && self.cache.kind == Paging::Table {
            // A wider field can make the wrapped header too tall to pin.
            pager.set_header(self.table.header.clone());
        }
        if revision != self.table.revision && !self.cache.pages().is_empty() {
            self.realign(pager);
        }
        self.cache.push(page, back);
        pager.insert(text, back);
        Ok(())
    }

    fn decode_page(
        &mut self,
        edge: Edge,
        back: bool,
        other: Edge,
        data: Vec<u8>,
        raw_line: Option<LongLine>,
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
        } else if formatted.is_none()
            && let Some(text) = match self.cache.kind {
                Paging::Table if !self.cache.pretty => syntax.csv_page(&data),
                Paging::Json => {
                    let quoted = raw_line
                        .as_ref()
                        .map_or(start.context.quoted, |line| line.quoted);
                    syntax.json_page(&data, quoted)
                }
                _ => None,
            }
        {
            text.into()
        } else if self.mode == ColorMode::Diff {
            let mut state = self.cache.patch_at(start.offset)?;
            let input = String::from_utf8_lossy(&data);
            let mut text = state.page(&input);
            if state.ends_in_edit() && end.offset < self.cache.len {
                let limit = (end.offset + MAX_LINE as u64).min(self.cache.len);
                let next = self.cache.storage().read(end.offset..limit)?;
                let len = memchr::memchr2(b'\r', b'\n', &next).unwrap_or(next.len());
                state.finish_page(&mut text, &String::from_utf8_lossy(&next[..len]));
            }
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
        if let Some(line) = raw_line
            && text.lines.len() == 1
        {
            text.lines[0].source = SourceMap::Long(Box::new(line));
        }
        let page = Page {
            start,
            end,
            lines: text.lines.len(),
            formatted: is_table || formatted.is_some(),
            patch,
        };
        Ok((page, text))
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
            if len != old {
                self.extent = None;
            }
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
        if pager.chop
            && !pager.following
            && pager.document.lines.len() == 1
            && let Some(page) = self.cache.pages().front()
            && page.start.offset == 0
            && page.end.offset == self.cache.len
            && matches!(pager.document.lines[0].source, SourceMap::Long(_))
        {
            // Vertical jumps within a single line preserve horizontal pan.
            jump = None;
        }
        let headers_changed = self.settings.detect_header != pager.detect_header;
        if headers_changed {
            self.settings.detect_header = pager.detect_header;
            // The first record affects numeric alignment throughout the table.
            self.table = Default::default();
        }
        let changed = self.cache.pretty != pager.pretty || headers_changed;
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
            // A toggle anchored at either known end does not need to
            // search the entire line for the opposite end.
            if changed && jump.is_none() && !end && self.pending_line == Some(true) {
                self.extend_line(pager, true)?;
            }
            let mut edge = Edge::default();
            let mut anchor = None;
            if end {
                edge.offset = self.cache.len;
            } else if jump.is_none()
                && let Some(page) = self.current(pager)
            {
                edge = page.start;
                if headers_changed && (edge.offset != 0 || pager.top > 0) {
                    // The reloaded page becomes the first page in the cache.
                    let skipped: usize = self
                        .cache
                        .pages()
                        .iter()
                        .take_while(|p| p.start != edge)
                        .map(|p| p.lines)
                        .sum();
                    anchor = pager
                        .row_anchor()
                        .map(|(line, offset)| (line - skipped, offset));
                }
                if changed && !pager.pretty && self.cache.kind == Paging::Json && edge.offset > 0 {
                    let offset =
                        crate::document::long::boundary(self.cache.storage(), edge.offset, 0)?;
                    edge = self.cache.json_edge(edge, offset)?;
                }
            }
            self.pending_line = None;
            self.cache.clear();
            pager.update(DocumentUpdate::default());
            pager.top = 0;
            if !headers_changed {
                pager.left = 0;
                pager.pan_column = 0;
                pager.pan_inset = 0;
            }
            pager.formatted = false;
            if self.cache.len == 0 {
                pager.location = None;
                return Ok(true);
            }
            self.load(edge, end, pager)?;
            if let Some(anchor) = anchor {
                pager.restore_row(anchor);
            }
        }
        // Reflow can collapse an entire screen of wrapped text into a few
        // rows. Keep the last screen anchored while loading earlier blocks.
        let anchor_end = if reload {
            end
        } else {
            !pager.search.reveal_pending && at_end && pager.top == pager.end()
        };
        let horizontal = pager.horizontal_edge.take();
        loop {
            pager.layout(area);
            if anchor_end {
                pager.top = pager.end();
            }
            self.extend_line(pager, pager.chop)?;
            if self.slide_lines(pager, horizontal)? {
                continue;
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
        pager.search.reveal_pending = false;
        self.trim(pager);
        let page = self.current(pager).unwrap();
        let last = pager
            .visible()
            .last()
            .and_then(|row| self.page_for(row.source))
            .unwrap_or(page);
        pager.formatted = page.formatted;
        let start = pager
            .visible()
            .next()
            .and_then(|r| pager.visible_bytes(r))
            .map_or(page.start.offset, |r| r.start);
        let stop = pager
            .visible()
            .last()
            .and_then(|r| pager.visible_bytes(r))
            .map_or(last.end.offset, |r| r.end);
        pager.location = Some(format!(
            "bytes {}–{}/{}",
            (start + 1).min(stop),
            stop,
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
