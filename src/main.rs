mod clipboard;
mod decoder;
mod highlight;
mod input;
mod pager;
mod pretty;
mod syntax;

use std::{
    fs::File,
    io::{
        self,
        BufRead,
        BufReader,
        IsTerminal,
        Read,
        Seek,
        Write,
    },
    num::NonZeroU16,
    path::PathBuf,
    time::Duration,
};

use clap::{
    CommandFactory,
    Parser,
};
use crossterm::event::{
    self,
    Event,
    KeyEventKind,
};
use decoder::ColorMode;
use input::{
    Document,
    Input,
};
use pager::Pager;
use ratatui::style::{
    Color,
    Modifier,
    Style,
};
use syntax::{
    Language,
    Syntax,
};

/// Read a file or piped text in continuous, top-to-bottom columns.
#[derive(Parser)]
#[command(
    version,
    after_help = "j/k move one row, e/y five rows, d/u half a screen, and f/b a full screen. P toggles JSON formatting. F follows new lines. Ctrl+C or Ctrl+X stops following. ? shows help. q quits."
)]
struct Options {
    /// Fix the column count (default: fit columns to text and terminal size)
    #[arg(short = 'n', visible_short_alias = 'c', long)]
    columns: Option<NonZeroU16>,

    /// Start with long lines clipped instead of wrapped
    #[arg(short = 'S', long)]
    chop_long_lines: bool,

    /// Scroll backward until the first row reaches the bottom of the last column
    #[arg(long)]
    scroll_past_start: bool,

    /// Scroll forward until the last row reaches the top of the first column
    #[arg(long)]
    scroll_past_end: bool,

    /// Start at the end and follow new lines (also +F)
    #[arg(short = 'F', long)]
    follow: bool,

    /// Pretty-print JSON or JSON Lines with two-space indentation
    #[arg(short = 'p', long, conflicts_with = "diff")]
    pretty: bool,

    /// Pretty-print each line as a separate JSON record (also .jsonl and .ndjson with -p)
    #[arg(long, conflicts_with = "diff")]
    jsonl: bool,

    /// Highlight as a language by name or extension (e.g. rust, py, json)
    #[arg(short = 'l', long, group = "color", value_parser = syntax::language, value_name = "LANG")]
    language: Option<Language>,

    /// Guess the language from the first line, including on stdin
    #[arg(long, group = "color")]
    detect_syntax: bool,

    /// Show supported languages and file extensions
    #[arg(long)]
    list_languages: bool,

    /// Keep input colors and skip automatic highlighting
    #[arg(short = 'R', long, alias = "plain", group = "color")]
    preserve_color: bool,

    /// Replace input colors with Delta highlighting, even without a Git header
    #[arg(long, group = "color")]
    diff: bool,

    /// Remove input colors and disable highlighting
    #[arg(long, group = "color")]
    no_color: bool,

    /// Input file (omit or use - for standard input)
    file: Option<PathBuf>,
}

impl Options {
    fn color_mode(&self) -> ColorMode {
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

    fn records(&self) -> bool {
        self.jsonl
            || matches!(
                self.file
                    .as_ref()
                    .and_then(|path| path.extension())
                    .and_then(|ext| ext.to_str()),
                Some("jsonl" | "ndjson")
            )
    }

    fn syntax(&self) -> Syntax {
        if let Some(language) = self.language {
            Syntax::Explicit(language)
        } else if self.records() && self.color_mode() == ColorMode::Auto {
            Syntax::File(syntax::language("json").unwrap())
        } else if self.detect_syntax {
            Syntax::Detect
        } else if self.color_mode() == ColorMode::Auto
            && let Some(path) = self.file.as_deref()
            && path.as_os_str() != "-"
        {
            Syntax::file(path)
        } else {
            Syntax::Off
        }
    }

    fn redirect(&self, mut input: impl Read) -> io::Result<()> {
        let mut output = io::stdout().lock();
        if self.jsonl || self.pretty && self.records() {
            let mut reader = BufReader::new(input);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line)? != 0 {
                if self.no_color {
                    line = anstream::adapter::strip_bytes(&line).into_vec();
                }
                output
                    .write_all(&pretty::json(&line).unwrap_or_else(|| std::mem::take(&mut line)))?;
                line.clear();
            }
            return Ok(());
        }
        if self.pretty {
            let mut bytes = Vec::new();
            (&mut input)
                .take(pager::window::LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > pager::window::LIMIT {
                let mut spool = tempfile::tempfile()?;
                let mut source = bytes.as_slice().chain(input);
                if self.no_color {
                    io::copy(&mut source, &mut anstream::StripStream::new(&mut spool))?;
                } else {
                    io::copy(&mut source, &mut spool)?;
                }
                spool.rewind()?;
                return pretty::redirect(spool, output);
            }
            if self.no_color {
                bytes = anstream::adapter::strip_bytes(&bytes).into_vec();
            }
            return output.write_all(&pretty::json(&bytes).unwrap_or(bytes));
        }
        if self.color_mode() == ColorMode::Never {
            io::copy(&mut input, &mut anstream::StripStream::new(output))?;
        } else {
            io::copy(&mut input, &mut output)?;
        }
        Ok(())
    }
}

fn main() -> io::Result<()> {
    let mut positional = false;
    let options = Options::parse_from(std::env::args_os().map(|arg| {
        positional |= arg == "--";
        if !positional && arg == "+F" {
            "--follow".into()
        } else {
            arg
        }
    }));
    if options.list_languages {
        return syntax::list(io::stdout().lock());
    }
    let input = match options.file.as_deref() {
        Some(path) if path.as_os_str() != "-" => {
            let file = File::open(path)?;
            if !io::stdout().is_terminal() {
                if options.pretty
                    && !options.records()
                    && !options.no_color
                    && file.metadata()?.is_file()
                    && file.metadata()?.len() > pager::window::LIMIT
                {
                    return pretty::redirect(file, io::stdout().lock());
                }
                return options.redirect(file);
            }
            if file.metadata()?.is_file() {
                Input::File(file)
            } else {
                Input::stream(file)
            }
        }
        _ if io::stdin().is_terminal() => return Options::command().print_help(),
        _ if !io::stdout().is_terminal() => {
            return options.redirect(io::stdin());
        }
        _ => Input::stream(io::stdin()),
    };

    let mut terminal = ratatui::try_init()?;
    let result = crossterm::execute!(io::stdout(), event::EnableMouseCapture)
        .and_then(|()| run(&mut terminal, &options, input));
    let cleanup = crossterm::execute!(io::stdout(), event::DisableMouseCapture);
    ratatui::restore();
    result.and(cleanup)
}

fn run(terminal: &mut ratatui::DefaultTerminal, options: &Options, input: Input) -> io::Result<()> {
    let mut pager = Pager::new(
        ratatui::text::Text::default(),
        options.columns.map(NonZeroU16::get),
    );
    pager.set_chop(options.chop_long_lines);
    pager.following = options.follow;
    pager.pretty = options.pretty || options.jsonl;
    pager.records = options.records();
    pager.scroll_past_start = options.scroll_past_start;
    pager.scroll_past_end = options.scroll_past_end;
    let mode = options.color_mode();
    if mode == ColorMode::Never {
        pager.selection_style = Style::default().add_modifier(Modifier::UNDERLINED);
    }
    let mut document = Document::open(input, mode, options.syntax(), pager.records)?;
    let mut redraw = true;
    while !document.empty_pipe() {
        let active = document.active(pager.following);
        redraw |= document.refresh(&mut pager, terminal.size()?.into())?;
        if redraw {
            terminal.draw(|frame| {
                pager.draw(frame);
                if mode == ColorMode::Never {
                    let area = frame.area();
                    frame
                        .buffer_mut()
                        .set_style(area, Style::default().fg(Color::Reset).bg(Color::Reset));
                }
            })?;
        }
        redraw = !active || event::poll(Duration::from_millis(100))?;
        if redraw {
            match event::read()? {
                Event::Key(key)
                    if key.kind != KeyEventKind::Release && !pager.key(key, clipboard::copy) =>
                {
                    return Ok(());
                }
                Event::Mouse(mouse) if mouse.kind == event::MouseEventKind::Moved => redraw = false,
                Event::Mouse(mouse) => pager.mouse(mouse, clipboard::copy),
                _ => {}
            }
        }
        document.poll(pager.following)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::Decoder;
    use ansi_to_tui::IntoText;

    fn parse(input: &[u8], options: &Options) -> ratatui::text::Text<'static> {
        let mut decoder = Decoder::new(options.color_mode()).with_syntax(options.syntax());
        decoder.refresh(input, false).unwrap().unwrap().text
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
            assert!(options.records());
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
    #[ignore = "requires delta"]
    fn delta_preserves_markers_after_split_header() {
        let mut decoder = Decoder::new(ColorMode::Auto);
        let bytes = PATCH.as_bytes();
        decoder.refresh(&bytes[..7], true).unwrap();
        let update = decoder.refresh(bytes, false).unwrap().unwrap();
        assert_eq!(update.from_line, 0);
        assert_eq!(
            update.text,
            highlight::delta(bytes).unwrap().into_text().unwrap()
        );
    }

    #[test]
    #[ignore = "requires delta"]
    fn delta_preserves_markers_and_replaces_input_colors() {
        let options = Options::parse_from(["flowless", "--diff"]);
        let colored = PATCH.replace("new", "\x1b[35mnew\x1b[0m");
        let expected = parse(PATCH.as_bytes(), &options);
        assert_eq!(parse(colored.as_bytes(), &options), expected);
        assert_eq!(expected.lines[5].to_string(), "+fn new() {}");
        assert!(expected.lines[5].spans[0].style.bg.is_some());
    }
}
