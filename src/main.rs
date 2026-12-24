mod highlight;
mod input;
mod pager;

use std::{
    fs::File,
    io::{
        self,
        IsTerminal,
        Read,
    },
    num::NonZeroU16,
    path::PathBuf,
    time::Duration,
};

use ansi_to_tui::IntoText;
use clap::{
    CommandFactory,
    Parser,
};
use crossterm::event::{
    self,
    Event,
    KeyEventKind,
};

use input::Input;
use pager::Pager;

/// Read a file or piped text in continuous, top-to-bottom columns.
#[derive(Parser)]
#[command(
    version,
    after_help = "j/k move one row, e/y five rows, d/u half a screen, and f/b a full screen. F follows new lines. Ctrl+C or Ctrl+X stops following. ? shows help. q quits."
)]
struct Options {
    /// Fix the column count (default: fit columns to text and terminal size)
    #[arg(short = 'n', visible_short_alias = 'c', long)]
    columns: Option<NonZeroU16>,

    /// Start with long lines clipped instead of wrapped
    #[arg(short = 'S', long)]
    chop_long_lines: bool,

    /// Start at the end and follow new lines (also +F)
    #[arg(short = 'F', long)]
    follow: bool,

    /// Keep input colors and skip automatic Git diff highlighting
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
    fn auto_diff(&self) -> bool {
        !self.preserve_color && !self.no_color && !self.diff
    }

    fn redirect(&self, mut input: impl Read) -> io::Result<()> {
        let mut output = io::stdout().lock();
        if self.no_color {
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
    let result = run(&mut terminal, &options, input, bytes);
    ratatui::restore();
    result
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
    let mut full_parse = options.diff;
    let mut kept = 0;
    let mut previous_len = 0;
    let mut redraw = true;
    loop {
        if bytes.is_empty() && matches!(input, Input::Closed) {
            return Ok(());
        }
        if kept != bytes.len() || previous_len != bytes.len() {
            // Reparse the unfinished line, including a split UTF-8 character.
            // ANSI style and diff syntax can span lines, so keep their context.
            let start = bytes[..kept]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |n| n + 1);
            let tail = &bytes[start..];
            if kept == 0 {
                full_parse = options.diff;
            }
            full_parse |= tail.contains(&0x1b)
                || (options.auto_diff() && highlight::is_patch(&String::from_utf8_lossy(tail)));
            let from = if full_parse { 0 } else { start };
            let text = parse(&bytes[from..], options)?;
            pager.update(text, from == 0, from < kept);
            previous_len = bytes.len();
            redraw = true;
        }
        if redraw {
            terminal.draw(|frame| {
                pager.draw(frame);
                if options.no_color {
                    let area = frame.area();
                    frame
                        .buffer_mut()
                        .set_style(area, ratatui::style::Style::reset());
                }
            })?;
        }
        let active = input.active(pager.following);
        redraw = !active || event::poll(Duration::from_millis(100))?;
        if redraw
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
            && !pager.handle(key)
        {
            return Ok(());
        }
        kept = if input.active(pager.following) {
            input.update(&mut bytes)?
        } else {
            bytes.len()
        };
    }
}

fn parse(input: &[u8], options: &Options) -> io::Result<ratatui::text::Text<'static>> {
    if input.is_empty() {
        return Ok(ratatui::text::Text::default());
    }
    let mut text = String::from_utf8_lossy(input);
    if (options.diff || options.no_color) && input.contains(&0x1b) {
        text = anstream::adapter::strip_str(&text).to_string().into();
    }
    let highlighted = if options.diff || (options.auto_diff() && highlight::is_patch(&text)) {
        match highlight::delta(text.as_bytes()) {
            Ok(bytes) => Some(bytes),
            Err(error) if !options.diff && error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "delta failed ({error}). Use --preserve-color to read the original patch."
                    ),
                ));
            }
        }
    } else {
        None
    };
    let colored = highlighted.as_deref().unwrap_or(text.as_bytes());
    colored.into_text().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n";

    #[test]
    fn preserve_color_keeps_git_colors_and_no_color_removes_them() {
        let colored = format!("\x1b[31m{PATCH}\x1b[0m");
        for flag in ["-R", "--preserve-color", "--plain", "--no-color"] {
            let options = Options::parse_from(["flowless", flag]);
            let text = parse(colored.as_bytes(), &options).unwrap();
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
    fn delta_preserves_markers_and_replaces_input_colors() {
        let options = Options::parse_from(["flowless", "--diff"]);
        let colored = PATCH.replace("new", "\x1b[35mnew\x1b[0m");
        let expected = parse(PATCH.as_bytes(), &options).unwrap();
        assert_eq!(parse(colored.as_bytes(), &options).unwrap(), expected);
        assert_eq!(expected.lines[5].to_string(), "+fn new() {}");
        assert!(expected.lines[5].spans[0].style.bg.is_some());
    }
}
