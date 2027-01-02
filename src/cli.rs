use crate::{
    decoder::ColorMode,
    pager::SearchCase,
    pretty::{
        self,
        Format,
        Settings,
        Strategy,
    },
    syntax::{
        self,
        Language,
        Syntax,
    },
};
use clap::{
    Parser,
    ValueEnum,
};
use std::{
    num::NonZeroU16,
    path::{
        Path,
        PathBuf,
    },
};

/// Read a file or piped text across side-by-side panes.
#[derive(Parser)]
#[command(
    version,
    disable_help_flag = true,
    disable_version_flag = true,
    arg(clap::Arg::new("help").short('h').long("help").action(clap::ArgAction::Help)
        .help_heading("General").help("Print help")),
    arg(clap::Arg::new("version").short('V').long("version").action(clap::ArgAction::Version)
        .help_heading("General").help("Print version")),
    after_help = "Quick reference
  j/k   Move one row                e/y   Move five rows
  d/u   Move half a screen          f/b   Move a full screen
  /     Search forward by regex     ?     Search backward by regex
  n     Repeat search               N     Reverse search
  [     Previous file in Git diff   ]     Next file in Git diff
  P     Toggle pretty-printing      S     Toggle wrapping
  F     Follow new lines            Esc, Ctrl+C, Ctrl+X   Stop following
  :h    Open full help              q     Quit"
)]
pub struct Options {
    /// Set the pane count (default: auto-fit)
    #[arg(
        short = 'n',
        short_alias = 'c',
        alias = "columns",
        long,
        help_heading = "Display"
    )]
    pub panes: Option<NonZeroU16>,

    /// Start with long lines clipped instead of wrapped
    #[arg(short = 'S', long, help_heading = "Display")]
    pub chop_long_lines: bool,

    /// Ignore case unless the search pattern contains uppercase letters
    #[arg(
        short = 'i',
        long,
        overrides_with = "always_ignore_case",
        help_heading = "Search"
    )]
    ignore_case: bool,

    /// Ignore case even when the search pattern contains uppercase letters
    #[arg(short = 'I', long = "IGNORE-CASE", help_heading = "Search")]
    always_ignore_case: bool,

    /// Pretty-print by extension or stdin language (default: JSON)
    /// CSV and TSV start with wrapping off
    #[arg(
        verbatim_doc_comment,
        short = 'p',
        long,
        conflicts_with = "diff",
        help_heading = "Pretty printing"
    )]
    pretty: bool,

    #[arg(short = 'f', long, value_enum, help = "Pretty-print as the specified format\n", conflicts_with_all = ["diff", "jsonl"], help_heading = "Pretty printing")]
    format: Option<Format>,

    /// Treat the first CSV or TSV row as data
    #[arg(long, help_heading = "Pretty printing")]
    no_header: bool,

    /// Spaces per level or table column gap (1–16)
    #[arg(long, default_value_t=pretty::DEFAULT_INDENT, value_parser=clap::value_parser!(u8).range(1..=16), help_heading = "Pretty printing")]
    indent: u8,

    /// Pretty-print one JSON record per line
    /// Also used by -p for .jsonl and .ndjson files
    #[arg(
        verbatim_doc_comment,
        long,
        conflicts_with = "diff",
        help_heading = "Pretty printing"
    )]
    jsonl: bool,

    /// Highlight by name or extension (rust, py, tsv)
    /// On stdin, also select the formatter for P and -p
    #[arg(short = 'l', long, verbatim_doc_comment, group = "color", value_parser = LanguageHint::parse, value_name = "LANG", help_heading = "Syntax highlighting")]
    language: Option<LanguageHint>,

    /// Guess language from the first line, even on stdin
    #[arg(long, group = "color", help_heading = "Syntax highlighting")]
    detect_syntax: bool,

    /// Show supported languages and file extensions
    #[arg(long, help_heading = "Syntax highlighting")]
    pub list_languages: bool,

    /// Keep input colors and skip automatic highlighting
    #[arg(
        short = 'R',
        long,
        alias = "plain",
        group = "color",
        help_heading = "Syntax highlighting"
    )]
    preserve_color: bool,

    /// Highlight as a Git patch, even without a header
    #[arg(long, group = "color", help_heading = "Syntax highlighting")]
    diff: bool,

    /// Remove input colors and disable highlighting
    #[arg(long, group = "color", help_heading = "Syntax highlighting")]
    pub no_color: bool,

    /// Start at the end and follow new lines (also +F)
    #[arg(short = 'F', long, help_heading = "General", display_order = 0)]
    pub follow: bool,

    /// Input file (omit or use - for standard input)
    file: Option<PathBuf>,
}

#[derive(Clone, Copy)]
struct LanguageHint {
    syntax: Language,
    format: Option<Format>,
}

impl LanguageHint {
    fn parse(token: &str) -> Result<Self, String> {
        // JSON Lines shares the JSON grammar but formats one record at a time.
        if Format::from_str(token, true) == Ok(Format::Jsonl) {
            return Ok(Self {
                syntax: syntax::language("json")?,
                format: Some(Format::Jsonl),
            });
        }
        let syntax = syntax::language(token)?;
        Ok(Self {
            syntax,
            format: Format::from_language(syntax),
        })
    }
}

impl Options {
    pub fn from_args() -> Self {
        let mut positional = false;
        Self::parse_from(std::env::args_os().map(|arg| {
            positional |= arg == "--";
            if !positional && arg == "+F" {
                "--follow".into()
            } else {
                arg
            }
        }))
    }

    pub fn search_case(&self) -> SearchCase {
        if self.always_ignore_case {
            SearchCase::Ignore
        } else if self.ignore_case {
            SearchCase::Smart
        } else {
            SearchCase::Sensitive
        }
    }

    pub fn color_mode(&self) -> ColorMode {
        if self.preserve_color {
            ColorMode::Preserve
        } else if self.diff {
            ColorMode::Diff
        } else if self.no_color {
            ColorMode::Never
        } else {
            ColorMode::Auto
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.file.as_deref().filter(|path| path.as_os_str() != "-")
    }

    pub fn settings(&self) -> Settings {
        let format = if self.jsonl {
            Format::Jsonl
        } else if let Some(format) = self.format {
            format
        } else if let Some(path) = self.path() {
            Format::detect(path)
        } else {
            self.language
                .and_then(|hint| hint.format)
                .unwrap_or_default()
        };
        Settings {
            format,
            indent: usize::from(self.indent),
            detect_header: !self.no_header,
        }
    }

    pub fn pretty_enabled(&self) -> bool {
        self.pretty || self.jsonl || self.format.is_some()
    }

    pub fn syntax(&self) -> Syntax {
        if let Some(language) = self.language {
            Syntax::Explicit(language.syntax)
        } else if self.settings().format.strategy() == Strategy::Records
            && self.color_mode() == ColorMode::Auto
        {
            self.settings().format.syntax()
        } else if self.detect_syntax {
            Syntax::Detect
        } else if self.color_mode() == ColorMode::Auto
            && let Some(path) = self.path()
        {
            Syntax::file(path)
        } else {
            Syntax::Off
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::Decoder;
    use ansi_to_tui::IntoText;

    fn parse(input: &[u8], options: &Options) -> ratatui::text::Text<'static> {
        let mut decoder = Decoder::new(options.color_mode()).with_syntax(options.syntax());
        decoder.refresh(input).unwrap().unwrap().text.as_text()
    }

    #[test]
    fn format_and_follow_short_flags_are_independent() {
        let options = Options::parse_from(["flowless", "-f", "tsv"]);
        assert_eq!(options.settings().format, Format::Tsv);
        assert!(options.pretty_enabled());
        assert!(!options.follow);

        let options = Options::parse_from(["flowless", "-F", "-f", "jsonl"]);
        assert!(options.follow);
        assert_eq!(options.settings().format, Format::Jsonl);
    }

    #[test]
    fn stdin_language_selects_a_formatter_without_enabling_it() {
        for (token, format) in [
            ("tsv", Format::Tsv),
            ("Tab Separated Values", Format::Tsv),
            ("CSV", Format::Csv),
            ("Comma Separated Values", Format::Csv),
            ("yml", Format::Yaml),
            ("TOML", Format::Toml),
            ("xml", Format::Xml),
            ("json", Format::Json),
            ("jsonl", Format::Jsonl),
            ("NDJSON", Format::Jsonl),
            ("rust", Format::Json),
        ] {
            let options = Options::parse_from(["flowless", "-l", token]);
            assert_eq!(options.settings().format, format, "{token}");
            assert!(!options.pretty_enabled());
        }
    }

    #[test]
    fn explicit_formats_and_file_extensions_win_over_language_hints() {
        for (args, format) in [
            (["--language", "tsv", "-"], Format::Tsv),
            (["-l", "tsv", "data.csv"], Format::Csv),
            (["-l", "tsv", "data.txt"], Format::Json),
            (["-l", "tsv", "--jsonl"], Format::Jsonl),
        ] {
            let options = Options::parse_from(std::iter::once("flowless").chain(args));
            assert_eq!(options.settings().format, format);
        }
        let options = Options::parse_from(["flowless", "-l", "tsv", "-f", "yaml"]);
        assert_eq!(options.settings().format, Format::Yaml);
        assert!(options.pretty_enabled());
    }

    #[test]
    fn file_and_pipe_defaults_and_overrides() {
        let code = b"fn main() {}\n";
        let plain = code.into_text().unwrap();
        let render = |args: &[&str]| parse(code, &Options::parse_from(args));
        let rust = render(&["flowless", "main.rs"]);
        assert_ne!(rust, plain);
        assert_eq!(render(&["flowless"]), plain);
        assert_eq!(render(&["flowless", "-"]), plain);
        for name in ["events.jsonl", "events.ndjson", "--jsonl"] {
            let options = Options::parse_from(["flowless", name]);
            assert_eq!(options.settings().format, Format::Jsonl);
            assert_eq!(options.syntax().resolve(b"").unwrap().name, "JSON");
        }
        assert_eq!(render(&["flowless", "-R", "main.rs"]), plain);
        assert_eq!(render(&["flowless", "--no-color", "main.rs"]), plain);
        assert_eq!(render(&["flowless", "--detect-syntax"]), rust);
        assert_eq!(render(&["flowless", "-l", "rs"]), rust);
        assert_eq!(render(&["flowless", "--language", "rust", "foo.py"]), rust);
        let colored = b"\x1b[35mfn main() {}\x1b[m\n";
        assert_eq!(
            parse(colored, &Options::parse_from(["flowless", "main.rs"])),
            colored.into_text().unwrap()
        );
        assert_eq!(
            parse(colored, &Options::parse_from(["flowless", "-l", "rust"])),
            rust
        );
    }

    const PATCH: &str = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n";

    #[test]
    fn preserve_color_keeps_git_colors_and_no_color_removes_them() {
        let colored = format!("\x1b[31m{PATCH}\x1b[0m");
        for flag in ["-R", "--preserve-color", "--plain", "--no-color"] {
            let options = Options::parse_from(["flowless", flag]);
            let text = parse(colored.as_bytes(), &options);
            assert_eq!(text.lines[0].to_string(), "diff --git a/x.rs b/x.rs");
            let fg = text.lines[0].spans[0].style.fg;
            assert_eq!(
                fg,
                (!options.no_color).then_some(ratatui::style::Color::Red)
            );
        }
    }

    #[test]
    fn patch_preserves_markers_after_split_header() {
        let mut decoder = Decoder::new(ColorMode::Auto);
        let bytes = PATCH.as_bytes();
        decoder.refresh(&bytes[..7]).unwrap();
        let update = decoder.refresh(bytes).unwrap().unwrap();
        assert_eq!(update.from_line, 0);
        assert_eq!(
            update.text.as_text(),
            parse(bytes, &Options::parse_from(["flowless", "--diff"]))
        );
    }

    #[test]
    fn patch_preserves_markers_and_replaces_input_colors() {
        let options = Options::parse_from(["flowless", "--diff"]);
        let colored = PATCH.replace("new", "\x1b[35mnew\x1b[0m");
        let expected = parse(PATCH.as_bytes(), &options);
        assert_eq!(parse(colored.as_bytes(), &options), expected);
        assert_eq!(expected.lines[5].to_string(), "+fn new() {}");
        assert!(expected.lines[5].spans[0].style.bg.is_some());
    }
}
