use std::{
    io,
    time::{
        Duration,
        Instant,
    },
};

use ansi_to_tui::IntoText;
use anstream::adapter::StripStr;
use ratatui::{
    style::Style,
    text::Text,
};

use crate::{
    highlight,
    pretty,
    syntax::{
        Source,
        Syntax,
    },
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Auto,
    Preserve,
    Diff,
    Never,
}

#[derive(Default)]
pub struct DocumentUpdate {
    pub from_line: usize,
    pub text: Text<'static>,
}

#[derive(Default)]
pub struct Decoder {
    mode: ColorMode,
    syntax: Syntax,
    source: Option<Source>,
    seen: usize,
    pretty: bool,
    pub formatted: bool,
    // Only Delta needs the full history. Remember the last highlighted input
    // length so a quiet poll can flush any batches that arrived since then.
    last_patch: Option<(usize, Instant)>,
    // Byte and line positions at the start of the unfinished line.
    offset: usize,
    line: usize,
    style: Style,
    stripper: StripStr,
}

impl Decoder {
    pub fn new(mode: ColorMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    pub fn with_syntax(mut self, syntax: Syntax) -> Self {
        self.syntax = syntax;
        self
    }

    pub fn view_input(
        &mut self,
        input: &[u8],
        active: bool,
        pretty: bool,
        records: bool,
    ) -> io::Result<Option<DocumentUpdate>> {
        if !records || !pretty {
            return self.view(input, active, pretty);
        }
        if !self.pretty {
            *self = Self::new(self.mode).with_syntax(self.syntax);
        }
        if input.len() < self.seen {
            *self = Self::new(self.mode).with_syntax(self.syntax);
        } else if input.len() == self.seen {
            return Ok(None);
        }
        self.seen = input.len();
        self.pretty = true;
        self.formatted = true;
        let tail = &input[self.offset..];
        let done = tail.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        self.offset += done;
        let from_line = self.line;
        let strip = self.mode == ColorMode::Never || matches!(self.syntax, Syntax::Explicit(_));
        let mut formatted = pretty::records(&tail[..done], strip);
        self.line += formatted.iter().filter(|&&b| b == b'\n').count();
        formatted.extend(pretty::records(&tail[done..], strip));
        let mut update = Self::new(self.mode)
            .with_syntax(self.syntax)
            .decode(&formatted)?;
        update.from_line = from_line;
        Ok(Some(update))
    }

    pub fn view(
        &mut self,
        input: &[u8],
        active: bool,
        pretty: bool,
    ) -> io::Result<Option<DocumentUpdate>> {
        if self.pretty != pretty {
            *self = Self::new(self.mode).with_syntax(self.syntax);
        }
        if pretty && self.seen != input.len() {
            let clean;
            let source = if input.contains(&0x1b)
                && (self.mode == ColorMode::Never || matches!(self.syntax, Syntax::Explicit(_)))
            {
                clean = anstream::adapter::strip_bytes(input).into_vec();
                &clean
            } else {
                input
            };
            if let Some(json) = pretty::json(source) {
                // Formatted offsets cannot be used to resume decoding raw bytes.
                let syntax = match (self.mode, self.syntax) {
                    (ColorMode::Auto, Syntax::Explicit(_)) => self.syntax,
                    (ColorMode::Auto | ColorMode::Diff, _) => {
                        Syntax::File(crate::syntax::language("json").unwrap())
                    }
                    _ => Syntax::Off,
                };
                let update = Self::new(ColorMode::Auto)
                    .with_syntax(syntax)
                    .decode(&json)?;
                self.pretty = true;
                self.formatted = true;
                self.seen = input.len();
                self.last_patch = None;
                return Ok(Some(update));
            }
            if self.formatted {
                *self = Self::new(self.mode).with_syntax(self.syntax);
                if input.is_empty() {
                    self.pretty = true;
                    return Ok(Some(DocumentUpdate::default()));
                }
            }
        }
        let update = self.refresh(input, active)?;
        self.pretty = pretty;
        Ok(update)
    }

    pub fn refresh(&mut self, input: &[u8], active: bool) -> io::Result<Option<DocumentUpdate>> {
        let len = input.len();
        let previous = self.seen;
        if len < previous {
            *self = Self::new(self.mode).with_syntax(self.syntax);
        } else if let Some((rendered, when)) = self.last_patch {
            // Flush on idle or EOF, and cap the delay on a busy stream.
            let busy = active && previous < len && when.elapsed() < Duration::from_millis(400);
            if rendered == len || busy {
                self.seen = len;
                return Ok(None);
            }
        } else if previous == len {
            return Ok(None);
        }
        let update = self.decode(input)?;
        self.seen = len;
        Ok(Some(update))
    }

    fn decode(&mut self, input: &[u8]) -> io::Result<DocumentUpdate> {
        let tail = &input[self.offset..];
        let explicit = matches!(self.syntax, Syntax::Explicit(_));
        let patch = self.last_patch.is_some()
            || self.mode == ColorMode::Diff
            || (!explicit
                && self.mode == ColorMode::Auto
                && highlight::is_patch(&String::from_utf8_lossy(tail)));
        if !patch || input.is_empty() {
            // Incoming colors win over automatic source highlighting, even if
            // the first escape arrives after an uncolored prefix.
            if !explicit && tail.contains(&0x1b) {
                if self.source.is_some() {
                    *self = Self::new(self.mode).with_syntax(self.syntax);
                    return self.decode_tail(input);
                }
            } else if self.offset == 0 {
                self.source = self.syntax.resolve(input).map(Source::new);
            }
            return self.decode_tail(tail);
        }

        match self.highlight_patch(input) {
            Ok(text) => {
                self.last_patch = Some((input.len(), Instant::now()));
                Ok(DocumentUpdate { from_line: 0, text })
            }
            Err(e) if self.mode == ColorMode::Auto && e.kind() == io::ErrorKind::NotFound => {
                // Delta is optional. Avoid retrying on every append.
                *self = Self::new(ColorMode::Preserve);
                self.decode_tail(input)
            }
            Err(e) => Err(io::Error::new(
                e.kind(),
                format!("delta failed ({e}). Use --preserve-color to read the original patch."),
            )),
        }
    }

    fn highlight_patch(&self, input: &[u8]) -> io::Result<Text<'static>> {
        // Delta needs the file header and earlier hunks for syntax context.
        let mut source = String::from_utf8_lossy(input);
        if self.mode == ColorMode::Diff && input.contains(&0x1b) {
            source = anstream::adapter::strip_str(&source).to_string().into();
        }
        ansi(&highlight::delta(source.as_bytes())?, Style::default())
    }

    fn decode_tail(&mut self, bytes: &[u8]) -> io::Result<DocumentUpdate> {
        let from_line = self.line;
        // A trailing CR may still become CRLF.
        let end = bytes
            .strip_suffix(b"\r")
            .unwrap_or(bytes)
            .iter()
            .rposition(|b| matches!(b, b'\n' | b'\r'))
            .map_or(0, |n| n + 1);
        self.offset += end;
        let (complete, partial) = bytes.split_at(end);
        let mut text = self.parse_lines(complete, true)?;
        self.line += text.lines.len();
        if !partial.is_empty() {
            text.lines.extend(self.parse_lines(partial, false)?.lines);
        }
        Ok(DocumentUpdate { from_line, text })
    }

    fn parse_lines(&mut self, bytes: &[u8], complete: bool) -> io::Result<Text<'static>> {
        if bytes.is_empty() {
            return Ok(Text::default());
        }
        let mut lines = String::from_utf8_lossy(bytes);
        if self.mode == ColorMode::Never || matches!(self.syntax, Syntax::Explicit(_)) {
            let mut stripper = self.stripper.clone();
            let clean: String = stripper.strip_next(&lines).collect();
            if complete {
                self.stripper = stripper;
            }
            lines = clean.into();
        }
        if let Some(source) = &mut self.source {
            return Ok(if complete {
                source.highlight(&lines)
            } else {
                source.clone().highlight(&lines)
            });
        }
        if !complete || !lines.contains('\x1b') {
            return ansi(lines.as_bytes(), self.style);
        }

        // ansi-to-tui omits empty spans. A temporary character on the next
        // line exposes the final style even after an invisible reset.
        let mut probe = lines.into_owned();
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
    fn pretty_stream_switches_between_original_and_formatted_without_stale_offsets() {
        let mut decoder = Decoder::new(ColorMode::Never);
        let mut view = |bytes: &[u8], pretty| {
            decoder.view(bytes, true, pretty).unwrap().map(|update| {
                assert_eq!(update.from_line, 0);
                update
                    .text
                    .lines
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        };
        assert_eq!(view(b"[1,", true).unwrap(), "[1,");
        assert_eq!(view(b"[1,2]", true).unwrap(), "[\n  1,\n  2\n]");
        assert_eq!(view(b"[1,2]", true), None);
        assert_eq!(view(b"[1,2] []", true).unwrap(), "[1,2] []");
        assert_eq!(view(b"[3]", true).unwrap(), "[\n  3\n]");
        assert_eq!(view(b"", true).unwrap(), "");
        assert_eq!(view(b"\x1b[32m[4]\x1b[m", true).unwrap(), "[\n  4\n]");
        assert_eq!(view(b"\x1b[32m[4]\x1b[m", false).unwrap(), "[4]");
    }

    #[test]
    fn pretty_json_respects_color_modes_and_explicit_language() {
        for (mode, syntax, colored) in [
            (ColorMode::Auto, Syntax::Off, true),
            (
                ColorMode::Auto,
                Syntax::Explicit(crate::syntax::language("json").unwrap()),
                true,
            ),
            (ColorMode::Preserve, Syntax::Off, false),
            (ColorMode::Never, Syntax::Off, false),
        ] {
            let mut decoder = Decoder::new(mode).with_syntax(syntax);
            let text = decoder
                .view(br#"{"a":1}"#, false, true)
                .unwrap()
                .unwrap()
                .text;
            assert_eq!(text.lines[1].to_string(), "  \"a\": 1");
            assert_eq!(
                text.lines[1].spans.iter().any(|s| s.style.fg.is_some()),
                colored
            );
        }
    }

    #[test]
    fn jsonl_tracks_original_offsets_through_ansi_and_truncation() {
        let mut decoder = Decoder::new(ColorMode::Never);
        let mut read = |data: &[u8]| decoder.view_input(data, true, true, true).unwrap().unwrap();
        let mut bytes = b"\x1b[32m[1]\x1b[m\n[2,".to_vec();
        let first = read(&bytes);
        assert_eq!(first.text.lines[1].to_string(), "  1");
        bytes.extend(b"3]\n");
        assert_eq!(read(&bytes).from_line, 3);
        let replacement = read(b"[4]");
        assert_eq!(replacement.from_line, 0);
        assert_eq!(replacement.text.lines[1].to_string(), "  4");
    }

    #[test]
    fn only_batches_busy_patch_streams() {
        let mut decoder = Decoder::default();
        assert!(decoder.refresh(b"one", true).unwrap().is_some());
        assert!(decoder.refresh(b"one", true).unwrap().is_none());
        assert!(decoder.refresh(b"one!", true).unwrap().is_some());
        decoder.last_patch = Some((4, Instant::now()));
        assert!(decoder.refresh(b"one!", true).unwrap().is_none());
        assert!(decoder.refresh(b"one!!", true).unwrap().is_none());
        assert_eq!(decoder.seen, 5);
    }

    #[test]
    fn malformed_utf8_does_not_discard_later_lines() {
        let mut decoder = Decoder::default().with_syntax(Syntax::Detect);
        let update = decoder
            .refresh(b"bad\xffdata\nnext", false)
            .unwrap()
            .unwrap();
        assert_eq!(update.text.to_string(), "bad�data\nnext");
    }

    #[test]
    fn truncation_resets_style_and_partial_line() {
        let mut decoder = Decoder::new(ColorMode::Auto);
        let original = b"\x1b[31mred\npartial";
        decoder.refresh(original, true).unwrap();
        let update = decoder.refresh(b"fresh", true).unwrap().unwrap();
        assert_eq!(update.from_line, 0);
        assert_eq!(update.text, Text::from("fresh"));
        let cleared = decoder.refresh(b"", true).unwrap().unwrap();
        assert_eq!(cleared.from_line, 0);
        assert!(cleared.text.lines.is_empty());
        assert!(decoder.refresh(b"", true).unwrap().is_none());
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
                input.push_str(&chunk);
                pager.update(decoder.refresh(input.as_bytes(), true).unwrap().unwrap());
            }
            std::hint::black_box(pager);
            eprintln!("{} lines in {:?}", batches * 100, start.elapsed());
        }
    }
}
