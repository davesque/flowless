mod cli;
mod clipboard;
mod decoder;
mod document;
mod events;
mod highlight;
mod input;
mod pager;
mod pretty;
mod redirect;
mod syntax;

use clap::CommandFactory;
use cli::Options;
use crossterm::event;
use decoder::ColorMode;
use events::{
    Action,
    Events,
};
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
use std::{
    fs::File,
    io::{
        self,
        IsTerminal,
    },
    num::NonZeroU16,
};

fn main() -> io::Result<()> {
    let options = Options::from_args();
    if options.list_languages {
        return syntax::list(io::stdout().lock());
    }
    let input = match options.file.as_deref() {
        Some(path) if path.as_os_str() != "-" => {
            let file = File::open(path)?;
            if !io::stdout().is_terminal() {
                return options.redirect_file(file);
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
        options.panes.map(NonZeroU16::get),
    );
    pager.set_chop(options.chop_long_lines);
    pager.search_case = options.search_case();
    pager.following = options.follow;
    let settings = options.settings();
    pager.format = settings.format;
    pager.detect_header = settings.detect_header;
    pager.set_pretty(options.pretty_enabled());
    let mode = options.color_mode();
    if mode == ColorMode::Never {
        pager.monochrome = true;
        pager.selection_style = Style::default().add_modifier(Modifier::UNDERLINED);
    }
    let mut document = Document::open(input, mode, options.syntax(), settings)?;
    let mut events = Events::new(&document);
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
        if pager.searching() {
            document.search(&mut pager, || events.interrupt_search())?;
            redraw = true;
            continue;
        }
        redraw = match events.dispatch(&document, &mut pager)? {
            Action::Redraw => true,
            Action::Idle => false,
            Action::Quit => return Ok(()),
        };
        document.poll(pager.following)?;
    }
    Ok(())
}
