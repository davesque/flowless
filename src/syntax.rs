mod csv;
mod json;

use std::{
    io,
    path::Path,
    sync::LazyLock,
};

use ratatui::{
    style::{
        Color,
        Style,
    },
    text::{
        Line,
        Span,
        Text,
    },
};
use syntect::{
    highlighting::{
        HighlightIterator,
        HighlightState,
        Highlighter,
    },
    parsing::{
        ParseState,
        ScopeStack,
        SyntaxReference,
        SyntaxSet,
    },
};
use two_face::theme::{
    self,
    EmbeddedThemeName,
};

const MAX_SYNTAX_LINE: usize = 16 * 1024;
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_no_newlines);
static THEMES: LazyLock<theme::EmbeddedLazyThemeSet> = LazyLock::new(theme::extra);
static COLORS: LazyLock<Highlighter> =
    LazyLock::new(|| Highlighter::new(THEMES.get(EmbeddedThemeName::Ansi)));

pub type Language = &'static SyntaxReference;

pub fn language(token: &str) -> Result<Language, String> {
    SYNTAXES.find_syntax_by_token(token).ok_or_else(|| {
        format!("unknown language '{token}'. Run flowless --list-languages to see available names")
    })
}

pub fn list(mut output: impl io::Write) -> io::Result<()> {
    writeln!(output, "Language\tExtensions")?;
    for syntax in SYNTAXES.syntaxes() {
        writeln!(
            output,
            "{}\t{}",
            syntax.name,
            syntax.file_extensions.join(", ")
        )?;
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
pub enum Syntax {
    #[default]
    Off,
    Detect,
    File(Language),
    Explicit(Language),
}

impl Syntax {
    pub fn file(path: &Path) -> Self {
        [path.file_name(), path.extension()]
            .into_iter()
            .flatten()
            .filter_map(|part| part.to_str())
            .find_map(|part| SYNTAXES.find_syntax_by_extension(part))
            .map_or(Self::Detect, Self::File)
    }

    pub fn resolve(self, input: &[u8]) -> Option<Language> {
        match self {
            Self::Off => None,
            Self::File(language) | Self::Explicit(language) => Some(language),
            Self::Detect => {
                // Bound detection work even when a pipe sends one very long line.
                let first = input[..input.len().min(4096)]
                    .split(|b| matches!(b, b'\n' | b'\r'))
                    .next()?;
                let first = std::str::from_utf8(first).ok()?;
                SYNTAXES
                    .find_syntax_by_first_line(first)
                    .or_else(|| guess(first.trim()))
            }
        }
    }
}

// Keep ambiguous fragments plain. A lone opening brace could start many languages.
fn guess(first: &str) -> Option<Language> {
    let token = if first.starts_with("fn main(") || first.starts_with("pub fn ") {
        "rs"
    } else if first.starts_with("def ") && first.contains('(') && first.ends_with(':') {
        "py"
    } else if first == "package main" {
        "go"
    } else {
        let key = first.strip_prefix('{')?.trim_start().strip_prefix('"')?;
        key.split_once('"')?.1.trim_start().strip_prefix(':')?;
        "json"
    };
    SYNTAXES.find_syntax_by_extension(token)
}

// Treat CR, LF and CRLF like the ANSI decoder.
pub fn lines(mut rest: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
        let line = &rest[..end];
        rest = rest[end..].strip_prefix('\r').unwrap_or(&rest[end..]);
        rest = rest.strip_prefix('\n').unwrap_or(rest);
        Some(line)
    })
}

// Keep the parser at the last complete line, including multiline comment and string scopes.
#[derive(Clone)]
pub struct Source {
    parser: ParseState,
    state: HighlightState,
}

impl Source {
    pub fn new(language: Language) -> Self {
        Self {
            parser: ParseState::new(language),
            state: HighlightState::new(&COLORS, ScopeStack::new()),
        }
    }

    pub fn highlight(&mut self, text: &str) -> Text<'static> {
        let mut output = Text::default();
        for line in lines(text) {
            output.lines.push(self.line(line));
        }
        output
    }

    pub fn line(&mut self, line: &str) -> Line<'static> {
        // Keep pathological minified lines readable without running the grammar on them.
        if line.len() > MAX_SYNTAX_LINE {
            return Line::from(line.to_owned());
        }
        let Ok(ops) = self.parser.parse_line(line, &SYNTAXES) else {
            return Line::from(line.to_owned());
        };
        HighlightIterator::new(&mut self.state, &ops, line, &COLORS)
            .map(|(style, text)| {
                let fg = style.foreground;
                let color = match fg.a {
                    0 => Color::Indexed(fg.r),
                    1 => Color::Reset,
                    _ => Color::Rgb(fg.r, fg.g, fg.b),
                };
                Span::styled(text.to_owned(), Style::default().fg(color))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_extensions_and_tokens() {
        for (file, name) in [
            ("src/main.rs", "Rust"),
            ("Makefile", "Makefile"),
            ("Cargo.toml", "TOML"),
            ("app.ts", "TypeScript"),
            ("Dockerfile", "Dockerfile"),
        ] {
            assert_eq!(
                Syntax::file(Path::new(file)).resolve(b"").unwrap().name,
                name
            );
        }
        for token in ["Rust", "rust", "rs"] {
            assert_eq!(language(token).unwrap().name, "Rust");
        }
    }

    #[test]
    fn detects_strong_first_lines_and_leaves_ambiguous_text_alone() {
        for (first, token) in [
            ("#!/usr/bin/env python3\nprint(1)", "py"),
            ("#!/bin/bash\nls", "bash"),
            ("fn main() {}", "rs"),
            ("def main():", "py"),
            ("package main", "go"),
            (r#"{ "status": "ok" }"#, "json"),
        ] {
            let detected = Syntax::Detect.resolve(first.as_bytes()).map(|s| &s.name);
            assert_eq!(detected, Some(&language(token).unwrap().name), "{first}");
        }
        for text in [
            "",
            "hello world",
            "{",
            "x = 42",
            "2026-10-15 INFO started",
            "let x = 1;",
        ] {
            assert!(Syntax::Detect.resolve(text.as_bytes()).is_none(), "{text}");
        }
    }

    #[test]
    fn preserves_lines_and_highlights_keywords() {
        let mut source = Source::new(language("rust").unwrap());
        let text = source.highlight("fn hello() {}\r\n\r\n// 🌱\rend");
        assert_eq!(text.to_string(), "fn hello() {}\n\n// 🌱\nend");
        let spans = &text.lines[0].spans;
        assert!(
            spans.iter().any(|span| span.style.fg != spans[0].style.fg),
            "{spans:?}"
        );
    }

    #[test]
    fn oversized_line_is_preserved_and_next_line_still_gets_colors() {
        let mut source = Source::new(language("rs").unwrap());
        let long = "/*".repeat(8193);
        let text = source.highlight(&format!("{long}\nfn main() {{}}"));
        assert_eq!(text.lines[0], Line::from(long));
        assert_eq!(text.lines[1].to_string(), "fn main() {}");
        assert!(text.lines[1].spans.len() > 1);
    }
}
