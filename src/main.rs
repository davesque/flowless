mod highlight;
mod pager;

use std::{
    fs,
    io::{
        self,
        IsTerminal,
        Read,
        Write,
    },
    num::NonZeroU16,
    path::PathBuf,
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

use pager::Pager;

/// Read a file or piped text in continuous, top-to-bottom columns.
#[derive(Parser)]
#[command(
    version,
    after_help = "j/e and k/y move one row. Space/f and b move one screen. g/G jump to the ends. q quits."
)]
struct Options {
    /// Number of columns across the terminal
    #[arg(short = 'n', visible_short_alias = 'c', long, default_value = "2")]
    columns: NonZeroU16,

    /// Skip automatic Git diff highlighting
    #[arg(long)]
    plain: bool,

    /// Highlight a patch even without a Git header
    #[arg(long, conflicts_with = "plain")]
    diff: bool,

    /// Input file (omit or use - for standard input)
    file: Option<PathBuf>,
}

fn main() -> io::Result<()> {
    let options = Options::parse();
    let input = match options.file {
        Some(path) if path.as_os_str() != "-" => fs::read(path)?,
        _ if io::stdin().is_terminal() => {
            Options::command().print_help()?;
            return Ok(());
        }
        _ => {
            let mut data = Vec::new();
            io::stdin().read_to_end(&mut data)?;
            data
        }
    };

    if !io::stdout().is_terminal() {
        return io::stdout().write_all(&input);
    }
    if input.is_empty() {
        return Ok(());
    }

    let text = String::from_utf8_lossy(&input);
    let highlighted = if options.diff || (!options.plain && highlight::is_patch(&text)) {
        match highlight::delta(&input) {
            Ok(bytes) => Some(bytes),
            Err(error) if !options.diff && error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("delta failed ({error}). Use --plain to read the original patch."),
                ));
            }
        }
    } else {
        None
    };
    let colored = highlighted.as_deref().unwrap_or(text.as_bytes());
    let document = colored.into_text().map_err(io::Error::other)?;
    let mut pager = Pager::new(document, options.columns.get());

    let mut terminal = ratatui::try_init()?;
    let result = (|| loop {
        terminal.draw(|frame| pager.draw(frame))?;
        if let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
            && !pager.handle(key)
        {
            break Ok(());
        }
    })();
    ratatui::restore();
    result
}
