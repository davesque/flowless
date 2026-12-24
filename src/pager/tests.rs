use ansi_to_tui::IntoText;
use ratatui::{
    Terminal,
    backend::TestBackend,
};

use super::*;

fn numbered() -> Pager {
    let lines = (1..=100)
        .map(|n| Line::from(n.to_string()))
        .collect::<Vec<_>>();
    Pager::new(Text::from(lines), 3)
}

fn press(pager: &mut Pager, key: char) -> bool {
    pager.handle(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE))
}

#[test]
fn single_steps_move_all_three_columns_in_lockstep() {
    let mut pager = numbered();
    let mut screen = Terminal::new(TestBackend::new(32, 11)).unwrap();
    for (key, offset) in [('g', 0), ('j', 1), ('e', 2), ('k', 1), ('y', 0)] {
        assert!(press(&mut pager, key));
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        for col in 0..3u16 {
            for row in 0..10u16 {
                let number = (1 + offset + col * 10 + row).to_string();
                let x = col * 11;
                let actual: String = (x..x + 3)
                    .map(|i| frame.buffer[(i, row)].symbol())
                    .collect();
                assert_eq!(actual.trim(), number);
            }
        }
    }
}

#[test]
fn movements_are_bounded_at_both_ends() {
    let mut pager = numbered();
    pager.layout(Rect::new(0, 0, 32, 11));
    for (key, top) in [
        ('k', 0),
        ('f', 30),
        ('b', 0),
        (' ', 30),
        ('d', 45),
        ('u', 30),
        ('l', 40),
        ('h', 30),
        ('G', 70),
        ('j', 70),
        ('g', 0),
    ] {
        assert!(press(&mut pager, key));
        assert_eq!(pager.top, top);
    }
    assert!(!press(&mut pager, 'q'));
}

#[test]
fn wrapping_preserves_empty_lines_wide_characters_and_color() {
    let text = "\x1b[31mab界cd\x1b[0m\n\nlast"
        .as_bytes()
        .into_text()
        .unwrap();
    let mut pager = Pager::new(text, 1);
    pager.layout(Rect::new(0, 0, 4, 3));
    let lines: Vec<_> = pager.rows.iter().map(|r| r.line.to_string()).collect();
    assert_eq!(lines, ["ab界", "cd", "", "last"]);
    assert_eq!(pager.rows[1].line.spans[0].style.fg, Some(Color::Red));
}

#[test]
fn resizing_preserves_the_first_visible_source_line() {
    let mut pager = Pager::new(Text::from("long line\nsecond\nthird\nlast"), 1);
    pager.layout(Rect::new(0, 0, 4, 3));
    for _ in 0..3 {
        press(&mut pager, 'e');
    }
    pager.layout(Rect::new(0, 0, 20, 3));
    assert_eq!(pager.rows[pager.top].line.to_string(), "second");
}
