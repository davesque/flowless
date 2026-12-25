mod clipboard;
mod decoder;
mod document;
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
    thread,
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
use pretty::{
    Format,
    Settings,
};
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
    after_help = "j/k move one row, e/y five rows, d/u half a screen, and f/b a full screen. P toggles pretty-printing. F follows new lines. Ctrl+C or Ctrl+X stops following. ? shows help. q quits."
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

    /// Pretty-print the input using its file extension (default for stdin: JSON)
    #[arg(short = 'p', long, conflicts_with = "diff")]
    pretty: bool,

    /// Select a format and start in pretty mode
    #[arg(long, value_enum, conflicts_with_all = ["diff","jsonl"])]
    format: Option<Format>,

    /// Spaces per indentation level or between table columns
    #[arg(long, default_value_t=pretty::DEFAULT_INDENT, value_parser=clap::value_parser!(u8).range(1..=16))]
    indent: u8,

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

    /// Replace input colors with Git patch highlighting, even without a Git header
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

    fn settings(&self) -> Settings {
        let format = if self.jsonl {
            Format::Jsonl
        } else {
            self.format
                .unwrap_or_else(|| Format::detect(self.file.as_deref()))
        };
        Settings {
            format,
            indent: usize::from(self.indent),
        }
    }

    fn pretty_enabled(&self) -> bool {
        self.pretty || self.jsonl || self.format.is_some()
    }

    fn syntax(&self) -> Syntax {
        if let Some(language) = self.language {
            Syntax::Explicit(language)
        } else if self.settings().format == Format::Jsonl && self.color_mode() == ColorMode::Auto {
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

    fn copy(
        &self,
        mut input: impl Read,
        mut output: impl Write + anstream::stream::AsLockedWrite,
    ) -> io::Result<()> {
        if self.no_color {
            io::copy(&mut input, &mut anstream::StripStream::new(output))?;
        } else {
            io::copy(&mut input, &mut output)?;
        }
        Ok(())
    }

    fn redirect(&self, mut input: impl Read) -> io::Result<()> {
        let mut output = io::stdout().lock();
        let settings = self.settings();
        if !self.pretty_enabled() {
            return self.copy(input, output);
        }
        if settings.format == Format::Jsonl {
            let mut reader = BufReader::new(input);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line)? != 0 {
                if self.no_color {
                    line = anstream::adapter::strip_bytes(&line).into_vec();
                }
                output.write_all(
                    &settings
                        .render(&line)
                        .unwrap_or_else(|| std::mem::take(&mut line)),
                )?;
                line.clear();
            }
            return Ok(());
        }

        let mut bytes = Vec::new();
        (&mut input)
            .take(settings.limit() + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > settings.limit() {
            let source = bytes.as_slice().chain(input);
            if settings.format.whole() {
                return self.copy(source, output);
            }
            let mut spool = tempfile::tempfile()?;
            self.copy(source, &mut spool)?;
            spool.rewind()?;
            return settings.redirect_large(spool, output);
        }
        if self.no_color {
            bytes = anstream::adapter::strip_bytes(&bytes).into_vec();
        }
        output.write_all(&settings.render(&bytes).unwrap_or(bytes))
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
                let settings = options.settings();
                if options.pretty_enabled()
                    && settings.format != Format::Jsonl
                    && !settings.format.whole()
                    && !options.no_color
                    && file.metadata()?.is_file()
                    && file.metadata()?.len() > settings.limit()
                {
                    return settings.redirect_large(file, io::stdout().lock());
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

// A pipe and the controlling terminal can both block indefinitely. Keep
// exactly one terminal reader, including after the pipe reaches EOF.
struct Events {
    keys: Option<crossbeam_channel::Receiver<io::Result<Event>>>,
}

impl Events {
    fn new(doc: &Document) -> Self {
        let keys = doc.chunks().map(|_| {
            let (tx, rx) = crossbeam_channel::bounded(1);
            thread::spawn(move || {
                loop {
                    let event = event::read();
                    let failed = event.is_err();
                    if tx.send(event).is_err() || failed {
                        break;
                    }
                }
            });
            rx
        });
        Self { keys }
    }

    fn wait(&self, doc: &Document, following: bool) -> io::Result<Option<Event>> {
        if let Some(keys) = &self.keys {
            if let Some(chunks) = doc.chunks() {
                // Readiness leaves the chunk queued for the bounded batch drain.
                let mut pending = crossbeam_channel::Select::new();
                pending.recv(keys);
                pending.recv(chunks);
                pending.ready();
                // Always check keys first. The next loop drains input even
                // when a key and a chunk arrive together.
                return match keys.try_recv() {
                    Ok(event) => event.map(Some),
                    Err(crossbeam_channel::TryRecvError::Empty) => Ok(None),
                    Err(e) => Err(io::Error::other(e)),
                };
            }
            return keys.recv().map_err(io::Error::other)?.map(Some);
        }

        // Regular files have no readable edge on append.
        if doc.active(following) && !event::poll(Duration::from_millis(100))? {
            return Ok(None);
        }
        event::read().map(Some)
    }
}

fn run(terminal: &mut ratatui::DefaultTerminal, options: &Options, input: Input) -> io::Result<()> {
    let mut pager = Pager::new(
        ratatui::text::Text::default(),
        options.columns.map(NonZeroU16::get),
    );
    pager.set_chop(options.chop_long_lines);
    pager.following = options.follow;
    pager.pretty = options.pretty_enabled();
    pager.format = options.settings().format;
    pager.scroll_past_start = options.scroll_past_start;
    pager.scroll_past_end = options.scroll_past_end;
    let mode = options.color_mode();
    if mode == ColorMode::Never {
        pager.selection_style = Style::default().add_modifier(Modifier::UNDERLINED);
    }
    let mut document = Document::open(input, mode, options.syntax(), options.settings())?;
    let events = Events::new(&document);
    let mut redraw = true;
    while !document.empty_pipe() {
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
        redraw = false;
        if let Some(event) = events.wait(&document, pager.following)? {
            redraw = true;
            match event {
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

    #[test]
    fn pipe_readiness_prioritizes_keys_without_consuming_data() {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut doc = Document::open(
            Input::Stream(rx),
            ColorMode::Auto,
            Syntax::Off,
            Settings::default(),
        )
        .unwrap();
        let (keys, events) = crossbeam_channel::bounded(1);
        let events = Events { keys: Some(events) };
        tx.send(Ok(b"one".to_vec())).unwrap();
        let key = Event::Resize(120, 40);
        keys.send(Ok(key.clone())).unwrap();
        assert_eq!(events.wait(&doc, false).unwrap(), Some(key));
        assert_eq!(events.wait(&doc, false).unwrap(), None);
        drop(tx);
        doc.poll(false).unwrap();
        assert!(!doc.empty_pipe());
        assert!(doc.chunks().is_none());
        keys.send(Ok(Event::FocusGained)).unwrap();
        assert_eq!(events.wait(&doc, false).unwrap(), Some(Event::FocusGained));
        let (_tx, rx) = crossbeam_channel::bounded(1);
        let doc = Document::open(
            Input::Stream(rx),
            ColorMode::Auto,
            Syntax::Off,
            Settings::default(),
        )
        .unwrap();
        drop(keys);
        assert!(events.wait(&doc, false).is_err());
    }

    fn parse(input: &[u8], options: &Options) -> ratatui::text::Text<'static> {
        let mut decoder = Decoder::new(options.color_mode()).with_syntax(options.syntax());
        decoder.refresh(input).unwrap().unwrap().text.as_text()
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
