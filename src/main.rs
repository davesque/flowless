mod decoder;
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
    time::{
        Duration,
        Instant,
    },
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

    fn redirect(&self, mut input: impl Read) -> io::Result<()> {
        let mut output = io::stdout().lock();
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
    let mode = options.color_mode();
    let mut decoder = Decoder::new(mode);
    let mut kept = 0;
    let mut previous_len = 0;
    let mut last_decode = Instant::now();
    let mut redraw = true;
    loop {
        if bytes.is_empty() && matches!(input, Input::Closed) {
            return Ok(());
        }
        let active = input.active(pager.following);
        let changed = kept != bytes.len() || previous_len != bytes.len();
        if changed && !(active && decoder.should_batch(kept, bytes.len(), last_decode.elapsed())) {
            let (text, update) = decoder.decode(&bytes, kept)?;
            pager.update(text, update);
            previous_len = bytes.len();
            last_decode = Instant::now();
            redraw = true;
        }
        if redraw {
            terminal.draw(|frame| {
                pager.draw(frame);
                if mode == ColorMode::Never {
                    let area = frame.area();
                    frame
                        .buffer_mut()
                        .set_style(area, ratatui::style::Style::reset());
                }
            })?;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use ansi_to_tui::IntoText;

    fn parse(input: &[u8], options: &Options) -> io::Result<ratatui::text::Text<'static>> {
        Ok(Decoder::new(options.color_mode()).decode(input, 0)?.0)
    }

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
    fn delta_preserves_markers_after_split_header() {
        let mut decoder = Decoder::new(ColorMode::Auto);
        let bytes = PATCH.as_bytes();
        decoder.decode(&bytes[..7], 0).unwrap();
        let (text, update) = decoder.decode(bytes, 7).unwrap();
        assert_eq!(update, pager::Update::Replace);
        assert_eq!(text, highlight::delta(bytes).unwrap().into_text().unwrap());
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
