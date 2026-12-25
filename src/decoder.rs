use ansi_to_tui::IntoText;
use anstream::adapter::StripStr;
use ratatui::{
    style::Style,
    text::Text,
};
use std::io;

use crate::{
    highlight,
    pretty::{
        self,
        Settings,
        Strategy,
    },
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

impl ColorMode {
    pub fn deferred(self, syntax: Syntax, input: &[u8]) -> Option<Self> {
        if self.detects_patch(syntax, input) {
            Some(Self::Diff)
        } else if self == Self::Auto
            && (matches!(syntax, Syntax::Explicit(_))
                || (!input.contains(&0x1b) && syntax.resolve(input).is_some()))
        {
            Some(Self::Auto)
        } else {
            None
        }
    }

    pub fn detects_patch(self, syntax: Syntax, sample: &[u8]) -> bool {
        self == Self::Diff
            || (self == Self::Auto
                && !matches!(syntax, Syntax::Explicit(_))
                && highlight::is_patch(&String::from_utf8_lossy(sample)))
    }
}

#[derive(Default)]
pub struct DocumentUpdate {
    pub from_line: usize,
    pub text: crate::document::Lines,
}

#[derive(Default)]
pub struct Decoder {
    mode: ColorMode,
    syntax: Syntax,
    source: Option<Source>,
    seen: usize,
    pretty: bool,
    pub formatted: bool,
    patch: Option<Box<highlight::Patch>>,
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

    pub fn current(&self, len: usize, pretty: bool) -> bool {
        self.seen == len && (len == 0 || self.pretty == pretty)
    }

    pub fn mode(&self) -> ColorMode {
        self.mode
    }

    pub fn view_input(
        &mut self,
        input: &[u8],
        pretty: bool,
        settings: Settings,
    ) -> io::Result<Option<DocumentUpdate>> {
        if settings.format.strategy() != Strategy::Records || !pretty {
            return self.view(input, pretty, settings);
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
        let mut formatted = settings.records(&tail[..done], strip);
        self.line += formatted.iter().filter(|&&b| b == b'\n').count();
        formatted.extend(settings.records(&tail[done..], strip));
        let mut update = Self::new(self.mode)
            .with_syntax(self.syntax)
            .decode(&formatted)?;
        update.from_line = from_line;
        Ok(Some(update))
    }

    pub fn view(
        &mut self,
        input: &[u8],
        pretty: bool,
        settings: Settings,
    ) -> io::Result<Option<DocumentUpdate>> {
        if self.pretty != pretty {
            *self = Self::new(self.mode).with_syntax(self.syntax);
        }
        if pretty && self.seen != input.len() {
            if let Some(update) =
                self.formatted_view(input, settings, true, &mut pretty::TableLayout::default())?
            {
                self.pretty = true;
                self.formatted = true;
                self.seen = input.len();
                self.patch = None;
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
        let update = self.refresh(input)?;
        self.pretty = pretty;
        Ok(update)
    }

    pub fn formatted_view(
        &self,
        source: &[u8],
        settings: Settings,
        first: bool,
        layout: &mut pretty::TableLayout,
    ) -> io::Result<Option<DocumentUpdate>> {
        let clean;
        let source = if source.contains(&0x1b)
            && (self.mode == ColorMode::Never
                || matches!(self.syntax, Syntax::Explicit(_))
                || settings.format.table() && self.mode == ColorMode::Auto)
        {
            clean = anstream::adapter::strip_bytes(source).into_vec();
            &clean
        } else {
            source
        };
        if settings.format.table() && !source.contains(&0x1b) {
            let Some(mut text) =
                settings.table_view(source, first, self.mode == ColorMode::Auto, layout)
            else {
                return Ok(None);
            };
            if let Syntax::Explicit(language) = self.syntax {
                let mut source = Source::new(language);
                for line in &mut text.lines {
                    line.content = source.line(&line.to_string());
                }
            }
            return Ok(Some(DocumentUpdate { from_line: 0, text }));
        }
        let Some(rendered) = settings.render(source) else {
            return Ok(None);
        };
        let syntax = match (self.mode, self.syntax) {
            (ColorMode::Auto, Syntax::Explicit(_)) => self.syntax,
            (ColorMode::Auto | ColorMode::Diff, _) if !settings.format.table() => {
                settings.format.syntax()
            }
            _ => Syntax::Off,
        };
        Self::new(ColorMode::Auto)
            .with_syntax(syntax)
            .decode(&rendered)
            .map(Some)
    }

    pub fn refresh(&mut self, input: &[u8]) -> io::Result<Option<DocumentUpdate>> {
        let len = input.len();
        let previous = self.seen;
        if len < previous {
            *self = Self::new(self.mode).with_syntax(self.syntax);
        } else if previous == len {
            return Ok(None);
        }
        let update = self.decode(input)?;
        self.seen = len;
        Ok(Some(update))
    }

    // Extend the syntax checkpoint just beyond the last visible source line.
    // Complete CRLF as a unit, including when a pipe splits the pair.
    pub fn through(&mut self, input: &[u8], lines: usize) -> io::Result<Option<DocumentUpdate>> {
        if self.line >= lines || self.seen == input.len() {
            return Ok(None);
        }
        let mut end = self.offset;
        for _ in self.line..lines {
            let Some(n) = input[end..].iter().position(|b| matches!(b, b'\r' | b'\n')) else {
                end = input.len();
                break;
            };
            end += n + 1;
            if input[end - 1] == b'\r' && input.get(end) == Some(&b'\n') {
                end += 1;
            }
        }
        self.refresh(&input[..end])
    }

    fn decode(&mut self, input: &[u8]) -> io::Result<DocumentUpdate> {
        let tail = &input[self.offset..];
        let explicit = matches!(self.syntax, Syntax::Explicit(_));
        if self.patch.is_none() && self.mode.detects_patch(self.syntax, tail) {
            // A split header may change how the preamble was decoded.
            *self = Self::new(self.mode).with_syntax(self.syntax);
            self.patch = Some(Box::default());
            return self.decode_tail(input);
        }
        if self.patch.is_none() {
            if !explicit && tail.contains(&0x1b) {
                if self.source.is_some() {
                    *self = Self::new(self.mode).with_syntax(self.syntax);
                    return self.decode_tail(input);
                }
            } else if self.offset == 0 {
                self.source = self.syntax.resolve(input).map(Source::new);
            }
        }
        self.decode_tail(tail)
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
        if let Some(patch) = &mut self.patch {
            let from_line = from_line - patch.pending();
            let mut stripper = self.stripper.clone();
            let complete: String = stripper
                .strip_next(&String::from_utf8_lossy(complete))
                .collect();
            self.stripper = stripper.clone();
            let partial: String = stripper
                .strip_next(&String::from_utf8_lossy(partial))
                .collect();
            let text = patch.render(&complete, &partial);
            self.line = from_line + text.lines.len() - usize::from(!partial.is_empty());
            return Ok(DocumentUpdate {
                from_line,
                text: text.into(),
            });
        }
        let mut text = self.parse_lines(complete, true)?;
        self.line += text.lines.len();
        if !partial.is_empty() {
            text.lines.extend(self.parse_lines(partial, false)?.lines);
        }
        Ok(DocumentUpdate {
            from_line,
            text: text.into(),
        })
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
    use crate::pretty::Format;

    #[test]
    fn pretty_tables_handle_color_overrides_and_clear_maps_on_malformed_input() {
        let settings = Settings {
            format: Format::Csv,
            ..Default::default()
        };
        let input = b"name,qty\n\x1b[31mfoo\x1b[0m,1\n";
        for syntax in [
            Syntax::Off,
            Syntax::Explicit(crate::syntax::language("rs").unwrap()),
        ] {
            let mut decoder = Decoder::default().with_syntax(syntax);
            let update = decoder.view(input, true, settings).unwrap().unwrap();
            assert_eq!(
                update.text.lines[1].source.selected(0..usize::MAX).unwrap(),
                "foo,1"
            );
            assert_eq!(update.text.lines[1].to_string(), "foo     1");
            let invalid = decoder
                .view(b"a,b\n1,2,3", true, settings)
                .unwrap()
                .unwrap();
            assert!(
                invalid
                    .text
                    .lines
                    .iter()
                    .all(|l| l.source.header().is_none())
            );
            assert!(!decoder.formatted);
            assert_eq!(invalid.text.as_text().to_string(), "a,b\n1,2,3");
        }
    }

    #[test]
    fn pretty_stream_switches_between_original_and_formatted_without_stale_offsets() {
        let mut decoder = Decoder::new(ColorMode::Never);
        let mut view = |bytes: &[u8], pretty| {
            decoder
                .view(bytes, pretty, Settings::default())
                .unwrap()
                .map(|update| {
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
                .view(br#"{"a":1}"#, true, Settings::default())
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
        let mut read = |data: &[u8]| {
            decoder
                .view_input(
                    data,
                    true,
                    Settings {
                        format: Format::Jsonl,
                        ..Default::default()
                    },
                )
                .unwrap()
                .unwrap()
        };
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
    fn patch_updates_revisit_only_pending_changes() {
        let mut decoder = Decoder::default();
        let input = "diff --git a/x b/x\n@@ -1 +1 @@\n-old name\n";
        decoder.refresh(input.as_bytes()).unwrap();
        assert!(decoder.refresh(input.as_bytes()).unwrap().is_none());
        let input = format!("{input}+new name\n");
        let update = decoder.refresh(input.as_bytes()).unwrap().unwrap();
        assert_eq!(update.from_line, 2);
        assert_eq!(update.text.lines.len(), 2);
        let input = format!("{input}done\n");
        decoder.refresh(input.as_bytes()).unwrap();
        let update = decoder
            .refresh(format!("{input}next").as_bytes())
            .unwrap()
            .unwrap();
        assert_eq!(update.from_line, 5);
    }

    #[test]
    fn malformed_utf8_does_not_discard_later_lines() {
        let mut decoder = Decoder::default().with_syntax(Syntax::Detect);
        let update = decoder.refresh(b"bad\xffdata\nnext").unwrap().unwrap();
        assert_eq!(update.text.as_text().to_string(), "bad�data\nnext");
    }

    #[test]
    fn truncation_resets_style_and_partial_line() {
        let mut decoder = Decoder::new(ColorMode::Auto);
        let original = b"\x1b[31mred\npartial";
        decoder.refresh(original).unwrap();
        let update = decoder.refresh(b"fresh").unwrap().unwrap();
        assert_eq!(update.from_line, 0);
        assert_eq!(update.text.as_text(), Text::from("fresh"));
        let cleared = decoder.refresh(b"").unwrap().unwrap();
        assert_eq!(cleared.from_line, 0);
        assert!(cleared.text.lines.is_empty());
        assert!(decoder.refresh(b"").unwrap().is_none());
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
                pager.update(decoder.refresh(input.as_bytes()).unwrap().unwrap());
            }
            std::hint::black_box(pager);
            eprintln!("{} lines in {:?}", batches * 100, start.elapsed());
        }
    }
}
