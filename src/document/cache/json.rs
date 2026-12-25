//! Locate a JSON string that spans several reads without retaining its body.
use super::{
    Edge,
    PageCache,
};
use crate::{
    document::long::FormattedString,
    pretty::{
        Paging,
        Settings,
    },
};
use std::{
    io,
    ops::Range,
};

pub struct StringPage {
    pub far: Edge,
    pub shell: Vec<u8>,
    pub string: FormattedString,
    pub index: usize,
}

impl PageCache {
    // Recover full nesting depth from a known checkpoint or either file
    // edge. An oversized raw line can cover arbitrarily many JSON values.
    pub fn json_edge(&mut self, edge: Edge, offset: u64) -> io::Result<Edge> {
        self.scan_json(edge, 0..self.len, offset, || Ok(false))
    }

    // When only quote state is needed, physical line ends are valid
    // checkpoints too. A JSON string cannot contain a literal newline.
    pub fn scan_json(
        &mut self,
        edge: Edge,
        bounds: Range<u64>,
        target: u64,
        mut stop: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<Edge> {
        let mut current = [
            edge,
            Edge {
                offset: bounds.start,
                ..Edge::default()
            },
            Edge {
                offset: bounds.end,
                ..Edge::default()
            },
        ]
        .into_iter()
        .min_by_key(|e| e.offset.abs_diff(target))
        .unwrap();
        let back = current.offset > target;
        while current.offset != target && !stop()? {
            current = self.read_to(current, back, target)?.0;
        }
        Ok(current)
    }

    // At a cut inside a string, find its two quotes. Render the surrounding
    // structure with an empty string, retaining just a range for the body.
    pub fn string_page(
        &mut self,
        cut: Edge,
        near: &[u8],
        back: bool,
        limit: u64,
        settings: Settings,
    ) -> io::Result<Option<StringPage>> {
        let Some(i) = quote(near, !back) else {
            return Ok(None);
        };
        let mut edge = cut;
        while edge.offset != limit {
            let (far, data) = self.read_to(edge, back, limit)?;
            let Some(j) = quote(&data, back) else {
                edge = far;
                continue;
            };
            let (left, right, body, state) = if back {
                (
                    &data[..=j],
                    &near[i..],
                    far.offset + j as u64 + 1..cut.offset + i as u64,
                    far.context,
                )
            } else {
                (
                    &near[..=i],
                    &data[j..],
                    cut.offset - near.len() as u64 + i as u64 + 1..edge.offset + j as u64,
                    cut.context.scan(near, true).0,
                )
            };
            // A literal control byte cannot occur in a valid JSON string.
            // Use it only for locating the insertion point before decoding.
            let mut shell = [left, &[1], right].concat();
            let Some(rendered) = settings.render_page(Paging::Json, &shell, state, false) else {
                break;
            };
            let Some(pos) = rendered.iter().position(|b| *b == 1) else {
                break;
            };
            let before = &rendered[..pos];
            let after = &rendered[pos + 1..];
            let prefix = before.rsplit(|b| *b == b'\n').next().unwrap().to_vec();
            let suffix = after.split(|b| *b == b'\n').next().unwrap().to_vec();
            let index = memchr::memchr_iter(b'\n', before).count();
            shell.remove(left.len());
            return Ok(Some(StringPage {
                far,
                shell,
                string: FormattedString {
                    prefix,
                    body,
                    suffix,
                },
                index,
            }));
        }
        Ok(None)
    }
}

fn quote(data: &[u8], back: bool) -> Option<usize> {
    let mut quotes = memchr::memchr_iter(b'"', data)
        .filter(|&i| data[..i].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0);
    if back {
        quotes.next_back()
    } else {
        quotes.next()
    }
}
