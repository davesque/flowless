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
        IsTerminal,
        Read,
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
use decoder::{
    ColorMode,
    Decoder,
};

use input::Input;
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

    /// Pretty-print a single JSON document with two-space indentation
    #[arg(short = 'p', long, conflicts_with = "diff")]
    pretty: bool,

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

    fn syntax(&self) -> Syntax {
        if let Some(language) = self.language {
            Syntax::Explicit(language)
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
        if self.pretty {
            let mut bytes = Vec::new();
            input.read_to_end(&mut bytes)?;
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
    let mut bytes = Vec::new();
    let input = match options.file.as_deref() {
        Some(path) if path.as_os_str() != "-" => {
            let mut file = File::open(path)?;
            if !io::stdout().is_terminal() {
                return options.redirect(file);
            }
            if file.metadata()?.is_file() {
                file.read_to_end(&mut bytes)?;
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
        .and_then(|()| run(&mut terminal, &options, input, bytes));
    let cleanup = crossterm::execute!(io::stdout(), event::DisableMouseCapture);
    ratatui::restore();
    result.and(cleanup)
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    options: &Options,
    mut input: Input,
    mut bytes: Vec<u8>,
) -> io::Result<()> {
    let mut pager = Pager::new(
        ratatui::text::Text::default(),
        options.columns.map(NonZeroU16::get),
    );
    pager.set_chop(options.chop_long_lines);
    pager.following = options.follow;
    pager.pretty = options.pretty;
    pager.scroll_past_start = options.scroll_past_start;
    pager.scroll_past_end = options.scroll_past_end;
    let mode = options.color_mode();
    if mode == ColorMode::Never {
        pager.selection_style = Style::default().add_modifier(Modifier::UNDERLINED);
    }
    let mut decoder = Decoder::new(mode).with_syntax(options.syntax());
    let mut redraw = true;
    loop {
        if bytes.is_empty() && matches!(input, Input::Closed) {
            return Ok(());
        }
        let active = input.active(pager.following);
        if let Some(update) = decoder.view(&bytes, active, pager.pretty)? {
            pager.update(update);
            pager.formatted = decoder.formatted;
            redraw = true;
        }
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
        if input.active(pager.following) {
            input.update(&mut bytes)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
