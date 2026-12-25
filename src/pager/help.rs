use ratatui::{
    Frame,
    layout::Rect,
    style::{
        Color,
        Stylize,
    },
    text::Line,
};

struct Section {
    title: &'static str,
    bindings: &'static [(&'static str, &'static str)],
}

const BROWSE: &[Section] = &[
    Section {
        title: "Navigation",
        bindings: &[
            ("j / k", "Down / up one row (also Down / Up)"),
            ("f / b", "Page forward / back (also PgDn / PgUp)"),
            ("d / u", "Forward / back half a screen"),
            ("g / G", "Start / end of file (also Home / End)"),
            ("e / y", "Down / up five rows"),
            ("Space / Enter", "Forward one screen / one row"),
            ("Wheel", "Scroll one row, even past file edges"),
            ("J / K", "Down / up one row past file edges"),
            ("E / Y", "Down / up five rows past file edges"),
        ],
    },
    Section {
        title: "Display and columns",
        bindings: &[
            ("P", "Toggle pretty-printing"),
            ("S", "Toggle wrapping and reset horizontal pan"),
            ("Left / Right", "Pan one table field or half a column"),
            ("0 / $", "Pan to start / end of visible lines"),
            ("h / l", "Previous / next display column"),
        ],
    },
    Section {
        title: "Search",
        bindings: &[
            ("/ or ?", "Search forward or backward with a regex"),
            ("n / N", "Repeat search / reverse direction"),
            ("Esc / Ctrl+H", "Clear highlights and keep the pattern"),
            ("Esc / Ctrl+C", "Cancel a prompt or stop a search"),
        ],
    },
];

const TOOLS: &[Section] = &[
    Section {
        title: "Prompt editing",
        bindings: &[
            ("Enter", "Submit (empty search repeats last pattern)"),
            ("Up / Down", "Browse search history"),
            ("Left / Right", "Move the cursor"),
            ("Backspace", "Erase one character or close empty prompt"),
            ("Ctrl+W", "Erase the previous word"),
            ("Ctrl+U", "Erase to the start"),
            ("Home / End", "Start / end (also Ctrl+A / Ctrl+E)"),
            ("Tab", "Complete :h to :help"),
        ],
    },
    Section {
        title: "Selection and copy",
        bindings: &[
            ("Left drag", "Select text"),
            ("c", "Copy selection"),
            ("Right-click", "Open Copy menu on selected text"),
        ],
    },
    Section {
        title: "Follow",
        bindings: &[
            ("F", "Start or stop following new lines"),
            ("Esc / Ctrl+C", "Stop following (also Ctrl+X)"),
        ],
    },
    Section {
        title: "Help and quit",
        bindings: &[
            ("q / Q", "Quit the pager or close help"),
            (":h / :help", "Open help with Enter (also F1)"),
            ("Esc / Ctrl+C", "Quit when no other action is active"),
        ],
    },
];

fn lines(sections: impl Iterator<Item = &'static Section>, width: usize) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    for section in sections {
        if !rows.is_empty() {
            rows.push(Line::default());
        }
        rows.push(
            Line::from(format!(" {}", section.title))
                .fg(Color::Rgb(0xf0, 0xc6, 0x74))
                .bold(),
        );
        for &(keys, action) in section.bindings {
            let mut line = Line::from(format!("  {keys:<15}").cyan());
            let indent = if width >= 36 { 17 } else { 4 };
            if width < 36 {
                rows.push(line);
                line = Line::from("    ");
            }
            let mut rest = action;
            // Descriptions are ASCII. Keep continuation lines under the action.
            let room = width.saturating_sub(indent).max(1);
            while rest.len() > room {
                let end = rest[..=room].rfind(' ').unwrap_or(room);
                line.push_span(&rest[..end]);
                rows.push(line);
                line = Line::from(" ".repeat(indent));
                rest = rest[end..].trim_start();
            }
            line.push_span(rest);
            rows.push(line);
        }
    }
    rows
}

pub(super) fn draw(frame: &mut Frame, scroll: &mut usize) {
    let area = frame.area();
    let height = area.height.saturating_sub(1) as usize;
    let split = area.width >= 120;
    let width = if split {
        (area.width / 2).min(72)
    } else {
        area.width
    };
    let columns = if split {
        let width = usize::from(width);
        vec![lines(BROWSE.iter(), width), lines(TOOLS.iter(), width)]
    } else {
        vec![lines(BROWSE.iter().chain(TOOLS), area.width as usize)]
    };
    let count = columns.iter().map(Vec::len).max().unwrap_or_default();
    *scroll = (*scroll).min(count.saturating_sub(height));

    for (i, column) in columns.into_iter().enumerate() {
        for (y, line) in column.into_iter().skip(*scroll).take(height).enumerate() {
            frame.render_widget(
                line,
                Rect::new(area.x + i as u16 * width, area.y + y as u16, width, 1),
            );
        }
    }
    let footer = if count > height {
        " q/Esc close help   j/k scroll "
    } else {
        " q / Esc  close help "
    };
    frame.render_widget(
        footer.black().on_cyan(),
        Rect::new(area.x, area.bottom() - 1, area.width, 1),
    );
}
