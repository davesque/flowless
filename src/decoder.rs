use std::{
    io,
    time::Duration,
};

use ansi_to_tui::IntoText;
use anstream::adapter::StripStr;
use ratatui::{
    style::Style,
    text::Text,
};

use crate::{
    highlight,
    pager::Update,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Preserve,
    Diff,
    Never,
}

pub struct Decoder {
    mode: ColorMode,
    patch: bool,
    // Checkpoint at the start of the unfinished line. A split UTF-8 character
    // or escape is decoded again when the rest of the line arrives.
    offset: usize,
    partial_visible: bool,
    style: Style,
    stripper: StripStr,
}

impl Decoder {
    pub fn new(mode: ColorMode) -> Self {
        Self {
            mode,
            patch: mode == ColorMode::Diff,
            offset: 0,
            partial_visible: false,
            style: Style::default(),
            stripper: StripStr::new(),
        }
    }

    // Batch rapid patch updates, but flush on the first quiet poll.
    pub fn should_batch(&self, kept: usize, len: usize, elapsed: Duration) -> bool {
        self.patch && kept > 0 && kept < len && elapsed < Duration::from_millis(400)
    }

    pub fn decode(&mut self, input: &[u8], kept: usize) -> io::Result<(Text<'static>, Update)> {
        if kept == 0 {
            *self = Self::new(self.mode);
        }
        if self.mode == ColorMode::Auto && !self.patch {
            self.patch = highlight::is_patch(&String::from_utf8_lossy(&input[self.offset..]));
        }
        if self.patch && !input.is_empty() {
            match self.highlight_patch(input) {
                Ok(text) => return Ok((text, Update::Replace)),
                Err(error)
                    if self.mode == ColorMode::Auto && error.kind() == io::ErrorKind::NotFound =>
                {
                    // Delta is optional. Avoid retrying on every append.
                    *self = Self::new(ColorMode::Preserve);
                    return self.decode(input, 0);
                }
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!(
                            "delta failed ({error}). Use --preserve-color to read the original patch."
                        ),
                    ));
                }
            }
        }

        let update = if kept == 0 {
            Update::Replace
        } else if self.partial_visible {
            Update::CompleteLastLine
        } else {
            Update::Append
        };
        let text = self.decode_tail(&input[self.offset..])?;
        Ok((text, update))
    }

    fn highlight_patch(&self, input: &[u8]) -> io::Result<Text<'static>> {
        // Delta needs the file header and earlier hunks for syntax context.
        let mut source = String::from_utf8_lossy(input);
        if self.mode == ColorMode::Diff && input.contains(&0x1b) {
            source = anstream::adapter::strip_str(&source).to_string().into();
        }
        ansi(&highlight::delta(source.as_bytes())?, Style::default())
    }

    fn decode_tail(&mut self, bytes: &[u8]) -> io::Result<Text<'static>> {
        // A trailing CR may still become CRLF.
        let end = bytes
            .strip_suffix(b"\r")
            .unwrap_or(bytes)
            .iter()
            .rposition(|b| matches!(b, b'\n' | b'\r'))
            .map_or(0, |n| n + 1);
        self.offset += end;
        let (complete, partial) = bytes.split_at(end);
        let mut text = self.complete(&String::from_utf8_lossy(complete))?;
        self.partial_visible = false;
        if !partial.is_empty() {
            let partial = String::from_utf8_lossy(partial);
            let line = if self.mode == ColorMode::Never {
                self.stripper
                    .clone()
                    .strip_next(&partial)
                    .collect::<String>()
                    .into()
            } else {
                partial
            };
            let tail = ansi(line.as_bytes(), self.style)?;
            self.partial_visible = !tail.lines.is_empty();
            text.lines.extend(tail.lines);
        }
        Ok(text)
    }

    fn complete(&mut self, lines: &str) -> io::Result<Text<'static>> {
        if self.mode == ColorMode::Never {
            let clean: String = self.stripper.strip_next(lines).collect();
            return ansi(clean.as_bytes(), Style::default());
        }
        if !lines.contains('\x1b') {
            return ansi(lines.as_bytes(), self.style);
        }

        // ansi-to-tui omits empty spans. A temporary character on the next
        // line exposes the final style even after an invisible reset.
        let mut probe = lines.to_owned();
        probe.push('.');
        let mut text = ansi(probe.as_bytes(), self.style)?;
        self.style = text
            .lines
            .pop()
            .and_then(|line| line.spans.into_iter().next())
            .ok_or_else(|| io::Error::other("Missing ANSI style checkpoint"))?
            .style;
        Ok(text)
    }
}

fn ansi(bytes: &[u8], initial: Style) -> io::Result<Text<'static>> {
    if bytes.is_empty() {
        return Ok(Text::default());
    }
    let mut text = bytes.into_text().map_err(io::Error::other)?;
    if initial != Style::default() {
        for span in text.lines.iter_mut().flat_map(|line| &mut line.spans) {
            span.style = initial.patch(span.style);
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::Pager;

    #[test]
    fn split_input_matches_one_pass_at_every_byte() {
        let bytes =
            "head\n\x1b[31m紅\r\nred\x1b[1m\n\nbold\x1b[0m\nplain\n\x1b[38;2;1;2;3m🌱\x1b[m\nend"
                .as_bytes();
        for mode in [ColorMode::Auto, ColorMode::Preserve, ColorMode::Never] {
            let expected = if mode == ColorMode::Never {
                anstream::adapter::strip_bytes(bytes)
                    .into_vec()
                    .into_text()
                    .unwrap()
            } else {
                bytes.into_text().unwrap()
            };
            for size in 1..=bytes.len() {
                let mut decoder = Decoder::new(mode);
                let mut actual = Text::default();
                for start in (0..bytes.len()).step_by(size) {
                    let (text, update) = decoder
                        .decode(&bytes[..(start + size).min(bytes.len())], start)
                        .unwrap();
                    match update {
                        Update::Replace => assert_eq!(start, 0),
                        Update::Append => (),
                        Update::CompleteLastLine => {
                            actual.lines.pop();
                        }
                    }
                    actual.lines.extend(text.lines);
                }
                assert_eq!(actual, expected, "mode {mode:?}, chunk size {size}");
            }
        }
    }

    #[test]
    fn only_batches_busy_patch_streams() {
        let patch = Decoder::new(ColorMode::Diff);
        let soon = Duration::from_millis(100);
        assert!(patch.should_batch(20, 30, soon));
        assert!(!patch.should_batch(0, 30, soon));
        assert!(!patch.should_batch(30, 30, soon));
        assert!(!patch.should_batch(20, 30, Duration::from_millis(400)));
        assert!(!Decoder::new(ColorMode::Auto).should_batch(20, 30, soon));
    }

    #[test]
    fn truncation_resets_style_and_partial_line() {
        let mut decoder = Decoder::new(ColorMode::Auto);
        decoder.decode(b"\x1b[31mred\npartial", 0).unwrap();
        let (text, update) = decoder.decode(b"fresh", 0).unwrap();
        assert_eq!(update, Update::Replace);
        assert_eq!(text, Text::from("fresh"));
    }

    #[test]
    #[ignore = "run with make bench"]
    fn benchmark_stream() {
        let chunk = "\x1b[32mINFO\x1b[0m  example log entry\n".repeat(100);
        for batches in [50, 100, 200] {
            let mut decoder = Decoder::new(ColorMode::Auto);
            let mut input = String::new();
            let mut pager = Pager::new(Default::default(), Some(1));
            let start = std::time::Instant::now();
            for _ in 0..batches {
                let kept = input.len();
                input.push_str(&chunk);
                let (text, update) = decoder.decode(input.as_bytes(), kept).unwrap();
                pager.update(text, update);
            }
            std::hint::black_box(pager);
            eprintln!("{} lines in {:?}", batches * 100, start.elapsed());
        }
    }
}
