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

use ratatui::{
    layout::Rect,
    text::Text,
};

use super::{
    Pager,
    layout::Sizing,
};
use crate::{
    decoder::{
        ColorMode,
        Decoder,
        DocumentUpdate,
    },
    highlight::Patch,
    pretty::{
        self,
        Context,
        Paging,
        Settings,
    },
    syntax::Syntax,
};

pub const LIMIT: u64 = 256 * 1024;
const BLOCK: usize = 8192;
const MAX_LINE: usize = 64 * 1024;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Edge {
    offset: u64,
    context: Context,
}

struct Page {
    start: Edge,
    end: Edge,
    lines: usize,
    formatted: bool,
    patch: Option<Box<Patch>>,
}

pub struct Window {
    file: File,
    len: u64,
    mode: ColorMode,
    syntax: Syntax,
    kind: Paging,
    settings: Settings,
    pages: VecDeque<Page>,
    pretty: bool,
    table: pretty::TableLayout,
}

impl Window {
    pub fn new(
        mut file: File,
        mode: ColorMode,
        syntax: Syntax,
        settings: Settings,
    ) -> io::Result<Self> {
        let len = file.metadata()?.len();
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
            file,
            len,
            mode,
            syntax,
            kind,
            settings,
            pages: VecDeque::new(),
            pretty: false,
            table: Default::default(),
        })
    }

    pub fn append(&mut self, bytes: &[u8], pager: &mut Pager) -> io::Result<()> {
        self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(bytes)?;
        if !pager.following {
            let old = self.len;
            self.len += bytes.len() as u64;
            if let Some(page) = self.pages.pop_back_if(|p| p.end.offset == old) {
                let start = pager.document.lines.len() - page.lines;
                pager.update(DocumentUpdate {
                    from_line: start,
                    ..Default::default()
                });
                self.load(page.start, false, pager)?;
            }
        }
        Ok(())
    }

    // Prefer a record boundary. Oversized lines are divided at UTF-8
    // boundaries so a single multi-gigabyte line cannot exhaust memory.
    fn read(&mut self, edge: Edge, back: bool) -> io::Result<(Edge, Vec<u8>)> {
        let available = if back {
            edge.offset
        } else {
            self.len - edge.offset
        };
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

    fn patch_at(&mut self, offset: u64) -> io::Result<Box<Patch>> {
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

    fn table_page(
        &mut self,
        data: &[u8],
        start: Edge,
        pager: &mut Pager,
    ) -> io::Result<Option<DocumentUpdate>> {
        let decoder = Decoder::new(self.mode).with_syntax(self.syntax);
        // Following or enabling pretty mode at EOF can skip the header page.
        if self.table.revision == 0 && start.offset != 0 {
            let (_, head) = self.read(Edge::default(), false)?;
            decoder.formatted_view(&head, self.settings, true, &mut self.table)?;
        }
        let revision = self.table.revision;
        let view =
            decoder.formatted_view(data, self.settings, start.offset == 0, &mut self.table)?;
        if revision != self.table.revision && !pager.table.is_empty() {
            self.realign(pager, &decoder)?;
        }
        Ok(view)
    }

    // Replay only resident pages when a new width or type changes the layout.
    // Use the original records held by the source maps, even for live pipes.
    fn realign(&self, pager: &mut Pager, decoder: &Decoder) -> io::Result<()> {
        let anchor = pager
            .rows
            .get(pager.top.max(0) as usize)
            .map(|row| (row.source, row.offset));
        let mut first = 0;
        for page in &self.pages {
            let end = first + page.lines;
            if pager.table[first].is_some() {
                let mut data = String::new();
                for row in pager.table.range(first..end).flatten() {
                    data.push_str(row.original());
                }
                let mut layout = self.table.clone();
                let view = decoder
                    .formatted_view(
                        data.as_bytes(),
                        self.settings,
                        page.start.offset == 0,
                        &mut layout,
                    )?
                    .ok_or_else(|| io::Error::other("Failed to realign table"))?;
                for (index, (map, line)) in
                    (first..end).zip(view.table.into_iter().zip(view.text.lines))
                {
                    let old = pager.table[index].replace(map).unwrap();
                    if let Some(selection) = &mut pager.selection {
                        selection.relocate(index, &old, pager.table[index].as_ref().unwrap());
                    }
                    pager.document.lines[index] = line;
                }
            }
            first = end;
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
        Ok(())
    }

    fn load(&mut self, edge: Edge, back: bool, pager: &mut Pager) -> io::Result<()> {
        let (other, data) = self.read(edge, back)?;
        let (start, end) = if back { (other, edge) } else { (edge, other) };
        let table = if self.pretty && self.kind == Paging::Table {
            self.table_page(&data, start, pager)?
        } else {
            None
        };
        let is_table = table.is_some();
        let formatted = match (self.pretty, self.kind) {
            (true, Paging::Json) => pretty::fragment(&data, start.context, self.settings.indent),

            (true, Paging::Records) => Some(pretty::records(
                &data,
                self.mode == ColorMode::Never || matches!(self.syntax, Syntax::Explicit(_)),
                self.settings.indent,
            )),
            _ => None,
        };
        let syntax = if self.mode == ColorMode::Auto
            && (formatted.is_some() || self.kind == Paging::Records)
            && !matches!(self.syntax, Syntax::Explicit(_))
        {
            self.settings.format.syntax()
        } else {
            self.syntax
        };
        let mut patch = None;
        let mut maps = Vec::new();
        let mut text = if let Some(view) = table {
            maps = view.table;
            view.text
        } else if self.mode == ColorMode::Diff {
            let mut state = self.patch_at(start.offset)?;
            let clean = anstream::adapter::strip_bytes(&data).into_vec();
            let text = state.page(&String::from_utf8_lossy(&clean));
            patch = Some(state);
            text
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
            formatted: is_table || formatted.is_some(),
            patch,
        };
        if back {
            self.pages.push_front(page);
        } else {
            self.pages.push_back(page);
        }
        if self.pretty && self.kind == Paging::Table {
            pager.header = self.table.header.clone();
        }
        pager.map_table(maps, text.lines.len(), back);
        pager.insert(text, back);
        Ok(())
    }

    // Keep at least a screen on either side, plus a few recently used
    // pages. A resize can change every page's display row count.
    fn trim(&mut self, pager: &mut Pager) {
        while self.pages.len() > 4 {
            let first = self.pages.front().unwrap().lines;
            let last = pager.document.lines.len() - self.pages.back().unwrap().lines;
            let front_rows = pager.rows.partition_point(|r| r.source < first);
            let back_row = pager.rows.partition_point(|r| r.source < last);
            if pager.top - front_rows as isize >= pager.capacity() {
                self.pages.pop_front();
                pager.table.drain(..first.min(pager.table.len()));
                pager.document.lines.drain(..first);
                pager.rows.drain(..front_rows);
                for row in &mut pager.rows {
                    row.source -= first;
                }
                pager.top -= front_rows as isize;
                pager.shift_selection(-(first as isize));
            } else if back_row as isize >= pager.top + 2 * pager.capacity() {
                self.pages.pop_back();
                pager.table.truncate(last);
                pager.document.lines.truncate(last);
                pager.rows.truncate(back_row);
                pager.shift_selection(0);
            } else {
                break;
            }
        }
    }

    pub fn sync(&mut self, pager: &mut Pager, area: Rect) -> io::Result<bool> {
        let mut jump = pager.jump.take();
        if pager.following || jump.is_some() {
            let len = self.file.metadata()?.len();
            if len < self.len {
                self.table = Default::default();
            }
            if pager.following
                && (len != self.len || self.pages.back().is_none_or(|p| p.end.offset != len))
            {
                jump = Some(true);
            }
            self.len = len;
        }
        let changed = self.pretty != pager.pretty;
        self.pretty = pager.pretty;
        let reload = self.pages.is_empty() || jump.is_some() || changed;
        let at_end = self.pages.back().is_some_and(|p| p.end.offset == self.len)
            && pager.top >= pager.end()
            && pager.top > 0;
        let end = jump.unwrap_or(pager.following || changed && at_end);
        if reload {
            let mut edge = Edge::default();
            if end {
                edge.offset = self.len;
            } else if jump.is_none()
                && let Some(page) = self.current(pager)
            {
                edge = page.start;
            }
            self.pages.clear();
            pager.update(DocumentUpdate::default());
            pager.top = 0;
            pager.left = 0;
            pager.formatted = false;
            if self.len == 0 {
                pager.location = None;
                return Ok(true);
            }
            self.load(edge, end, pager)?;
            if matches!(pager.sizing, Sizing::Auto { .. }) {
                pager.sizing = Sizing::auto(&pager.document);
            }
        }
        pager.layout(area);
        if reload && end {
            pager.top = pager.end();
        }
        while pager.top < pager.capacity() {
            let edge = self.pages.front().unwrap().start;
            if edge.offset == 0 {
                break;
            }
            self.load(edge, true, pager)?;
            if reload && end {
                pager.top = pager.end();
            }
        }
        while (pager.rows.len() as isize) < pager.top + 2 * pager.capacity() {
            let edge = self.pages.back().unwrap().end;
            if edge.offset == self.len {
                break;
            }
            self.load(edge, false, pager)?;
        }
        self.trim(pager);
        let page = self.current(pager).unwrap();
        pager.formatted = page.formatted;
        pager.location = Some(format!(
            "bytes {}–{} / {}",
            page.start.offset + 1,
            page.end.offset,
            self.len
        ));
        Ok(reload)
    }

    fn current(&self, pager: &Pager) -> Option<&Page> {
        let mut source = pager
            .rows
            .get(pager.top.max(0) as usize)
            .map_or(0, |r| r.source);
        self.pages
            .iter()
            .find(|page| {
                if source < page.lines {
                    true
                } else {
                    source -= page.lines;
                    false
                }
            })
            .or_else(|| self.pages.back())
    }
}

impl Pager {
    fn insert(&mut self, text: Text<'static>, front: bool) {
        let count = text.lines.len();
        if front {
            self.document.lines.splice(..0, text.lines);
            self.shift_selection(count as isize);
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
