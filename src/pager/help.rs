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
            ("j / k   ↓ / ↑", "Down / up one row"),
            ("f / b   PgDn / PgUp", "Forward / back one screen"),
            ("Enter / Space", "Forward one row / one screen"),
            ("d / u", "Forward / back half a screen"),
            ("g / G   Home / End", "Start / end of file"),
            ("[ / ]", "Previous / next file in Git diff"),
            ("e / y", "Down / up five rows"),
            ("Wheel", "Scroll one row, even past edges"),
            ("J / K", "Down / up one row past edges"),
            ("E / Y", "Down / up five rows past edges"),
        ],
    },
    Section {
        title: "Display and panes",
        bindings: &[
            ("P", "Toggle pretty-printing"),
            ("H", "Toggle CSV/TSV header detection"),
            ("S", "Toggle wrapping and reset pan"),
            ("← / →", "Pan left / right if unwrapped"),
            ("0 / $", "Line start / end if unwrapped"),
            ("h / l", "Previous / next pane"),
        ],
    },
    Section {
        title: "Search",
        bindings: &[
            ("/ or ?", "Search forward / back by regex"),
            ("n / N", "Repeat / reverse search"),
            (r"\c / \C", "Ignore / match case in pattern"),
            ("Esc, Ctrl+H", "Hide highlights, keep pattern"),
        ],
    },
];

const TOOLS: &[Section] = &[
    Section {
        title: "Prompt editing",
        bindings: &[
            ("Enter", "Submit or repeat last search"),
            ("Esc, Ctrl+C", "Cancel prompt or search"),
            ("↑ / ↓", "Previous / next search"),
            ("Backspace", "Close an empty prompt"),
            ("Ctrl+W / Ctrl+U", "Erase previous word / to start"),
            ("Home/End   Ctrl+A/Ctrl+E", "Start / end of input"),
            ("Tab", "Complete command or argument"),
        ],
    },
    Section {
        title: "Selection and copy",
        bindings: &[
            ("Left drag", "Select text"),
            ("c, Enter in Copy menu", "Copy selection"),
            ("Right-click", "Open Copy menu on selection"),
        ],
    },
    Section {
        title: "Follow",
        bindings: &[
            ("F", "Follow new lines"),
            ("Esc, Ctrl+C, Ctrl+X", "Stop following"),
        ],
    },
    Section {
        title: "Commands and quit",
        bindings: &[
            (":panes N", "Set the pane count"),
            (":panes auto", "Refit panes to loaded text"),
            ("q", "Quit"),
            (":h, :help, F1", "Open help"),
            ("q, Esc, Ctrl+C, F1", "Close help"),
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
            let mut line = Line::from(format!("  {keys:<26}").cyan());
            let indent = if width >= 48 { 28 } else { 4 };
            if width < 48 {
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
    let mut columns = if split {
        let width = usize::from(width);
        vec![lines(BROWSE.iter(), width), lines(TOOLS.iter(), width)]
    } else {
        vec![lines(BROWSE.iter().chain(TOOLS), area.width as usize)]
    };
    // Omit section gaps when that avoids scrolling the help panel.
    if columns.iter().any(|column| column.len() > height)
        && columns
            .iter()
            .all(|column| column.iter().filter(|line| !line.spans.is_empty()).count() <= height)
    {
        for column in &mut columns {
            column.retain(|line| !line.spans.is_empty());
        }
    }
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
    let footer = if count > height && area.width >= 54 {
        " q/Esc/F1 close help   j/k, ↓/↑, wheel scroll "
    } else if count > height {
        " q close help   j/k, ↓/↑ scroll "
    } else {
        " q/Esc/F1 close help "
    };
    frame.render_widget(
        footer.black().on_cyan(),
        Rect::new(area.x, area.bottom() - 1, area.width, 1),
    );
}
