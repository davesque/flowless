use ansi_to_tui::IntoText;
use ratatui::{
    Terminal,
    backend::TestBackend,
    layout::Rect,
    style::Color,
    text::Line,
};

use super::*;
use crate::decoder::{
    ColorMode,
    Decoder,
};

fn numbered() -> Pager {
    let lines = (1..=100)
        .map(|n| Line::from(n.to_string()))
        .collect::<Vec<_>>();
    Pager::new(Text::from(lines), Some(3))
}

fn update(from_line: usize, text: &'static str) -> DocumentUpdate {
    DocumentUpdate {
        from_line,
        text: Text::from(text).into(),
    }
}

fn press(pager: &mut Pager, key: char) -> bool {
    pager.handle(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE))
}

fn move_file(pager: &mut Pager, key: char) {
    assert!(press(pager, key));
    assert!(pager.searching());
    pager.run_search(None, || Ok(false)).unwrap();
}

#[test]
fn git_file_jumps_use_the_top_row_and_leave_search_alone() {
    let text = "diff --git a/one b/one\n--- a/one\n+++ b/one\n@@ -1 +1 @@\n-diff --git x y\n+diff --git a b\n diff --git a b\ndiff --git a/two b/two\nend";
    let mut pager = Pager::new(Text::from(text), Some(2));
    let area = Rect::new(0, 0, 81, 6);
    pager.layout(area);
    pager.start_search("one".into(), false);
    pager.run_search(None, || Ok(false)).unwrap();
    let current = pager.search.current;

    move_file(&mut pager, ']');
    pager.layout(area);
    assert_eq!(pager.row_anchor(), Some((7, 0)));
    assert_eq!(pager.search.current, current);
    assert!(pager.search.highlighted);
    assert_eq!(pager.search.history, ["one"]);
    move_file(&mut pager, ']');
    assert_eq!(pager.top, 7);
    assert_eq!(pager.notice.as_deref(), Some("No next file"));
    move_file(&mut pager, '[');
    assert_eq!(pager.top, 0);
    move_file(&mut pager, '[');
    assert_eq!(pager.notice.as_deref(), Some("No previous file"));

    press(&mut pager, 'K');
    assert_eq!(pager.top, -1);
    move_file(&mut pager, ']');
    assert_eq!(pager.top, 0);
    press(&mut pager, 'n');
    pager.run_search(None, || Ok(false)).unwrap();
    assert!(pager.search.current.unwrap().byte > current.unwrap().byte);
}

#[test]
fn git_headers_fill_wrapped_rows_and_jumps_reset_pan() {
    let input = "intro\ndiff --git a/long-name b/long-name\n--- a/long-name\n+++ b/long-name\ndiff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new";
    let mut pager = Pager::new(crate::highlight::Patch::default().page(input), Some(2));
    let mut screen = Terminal::new(TestBackend::new(41, 5)).unwrap();
    screen.draw(|f| pager.draw(f)).unwrap();
    move_file(&mut pager, ']');
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    let band = frame.buffer[(0, 0)].bg;
    assert_ne!(band, Color::Reset);
    assert_eq!(frame.buffer[(19, 1)].bg, band);
    assert_eq!(frame.buffer[(0, 2)].bg, Color::Reset);
    assert_eq!(frame.buffer[(20, 0)].bg, Color::Reset);

    press(&mut pager, 'j');
    assert_eq!(pager.row_anchor(), Some((1, 20)));
    move_file(&mut pager, '[');
    assert_eq!(pager.row_anchor(), Some((1, 0)));
    press(&mut pager, 'S');
    screen.draw(|f| pager.draw(f)).unwrap();
    pager.handle(KeyCode::Right.into());
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(frame.buffer[(19, 3)].bg, band);
    assert!(pager.left > 0);
    move_file(&mut pager, ']');
    assert_eq!(pager.left, 0);
    assert_eq!(pager.row_anchor(), Some((4, 0)));
}

#[test]
fn logical_lines_stay_stable_across_wrapping_and_resize() {
    let mut pager = Pager::new(Text::from("abcdefghijklmnop\nlast"), Some(1));
    pager.layout(Rect::new(0, 0, 4, 3));
    assert_eq!(pager.visible_line_range(), (1, 1));
    press(&mut pager, 'j');
    assert_eq!(pager.top, 1);
    assert_eq!(pager.visible_line_range(), (1, 1));
    press(&mut pager, 'G');
    assert_eq!(pager.visible_line_range(), (1, 2));

    pager.layout(Rect::new(0, 0, 40, 3));
    assert_eq!(pager.visible_line_range(), (1, 2));
    pager.update(DocumentUpdate::default());
    assert_eq!(pager.visible_line_range(), (0, 0));
}

#[test]
fn row_steps_move_all_three_panes_in_lockstep() {
    let mut pager = numbered();
    let mut screen = Terminal::new(TestBackend::new(32, 11)).unwrap();
    for (key, offset) in [('g', 0), ('j', 1), ('e', 6), ('y', 1), ('k', 0)] {
        assert!(press(&mut pager, key));
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        for pane in 0..3u16 {
            for row in 0..10u16 {
                let number = (1 + offset + pane * 10 + row).to_string();
                let x = pane * 11;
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
        ('j', 1),
        ('y', 0),
        ('f', 30),
        ('b', 0),
        (' ', 30),
        ('d', 45),
        ('u', 30),
        ('l', 40),
        ('h', 30),
        ('G', 70),
        ('k', 69),
        ('e', 70),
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
    let mut pager = Pager::new(text, Some(1));
    pager.layout(Rect::new(0, 0, 4, 3));
    let lines: Vec<_> = pager.rows.iter().map(|r| r.line.to_string()).collect();
    assert_eq!(lines, ["ab界", "cd", "", "last"]);
    assert_eq!(pager.rows[1].line.spans[0].style.fg, Some(Color::Red));
}

#[test]
fn resizing_preserves_the_first_visible_source_line() {
    let mut pager = Pager::new(Text::from("long line\nsecond\nthird\nlast"), Some(1));
    pager.layout(Rect::new(0, 0, 4, 3));
    for _ in 0..3 {
        press(&mut pager, 'j');
    }
    pager.layout(Rect::new(0, 0, 20, 3));
    assert_eq!(pager.visible().next().unwrap().line.to_string(), "second");
}

#[test]
fn automatic_panes_fit_content_and_ignore_rare_outliers() {
    for (length, expected) in [(25, 4), (76, 3), (92, 2)] {
        let mut lines = vec![Line::from("x".repeat(length)); 99];
        lines.push(Line::from("x".repeat(500)));
        let mut pager = Pager::new(Text::from(lines), None);
        pager.layout(Rect::new(0, 0, 250, 21));
        assert_eq!(pager.panes, expected);
    }
}

#[test]
fn automatic_panes_account_for_separators_and_resize() {
    let text = ("\x1b[32m".to_owned() + &"界".repeat(40) + "\x1b[0m\n").repeat(100);
    let mut pager = Pager::new(text.as_bytes().into_text().unwrap(), None);
    for (width, expected) in [(100, 1), (160, 1), (161, 2), (242, 3)] {
        pager.layout(Rect::new(0, 0, width, 11));
        assert_eq!(pager.panes, expected);
    }
    press(&mut pager, 'e');
    pager.layout(Rect::new(0, 0, 162, 11));
    assert_eq!(pager.visible().next().unwrap().source, 5);
}

#[test]
fn automatic_panes_measure_tab_stops_and_handle_blank_samples() {
    for (line, expected) in [("\t".repeat(20), 3), (String::new(), 4)] {
        let lines = vec![Line::from(line); 100];
        let mut pager = Pager::new(Text::from(lines), None);
        pager.layout(Rect::new(0, 0, 250, 21));
        assert_eq!(pager.panes, expected);
    }
}

#[test]
fn automatic_panes_wait_for_input_and_keep_the_first_width_on_updates() {
    let mut pager = Pager::new(Text::default(), None);
    let area = Rect::new(0, 0, 240, 21);
    pager.layout(area);
    assert_eq!(pager.panes, 1);

    let wide = format!("{}\n", "x".repeat(98));
    for (text, panes) in [(wide, 1), ("short\n".repeat(100), 2)] {
        pager.update(DocumentUpdate {
            from_line: 0,
            text: Text::from(text).into(),
        });
        pager.layout(area);
        assert_eq!(pager.panes, panes);
    }
}

#[test]
fn short_input_avoids_empty_panes_unless_requested() {
    let text = Text::from("first\nsecond");
    let area = Rect::new(0, 0, 300, 11);
    let mut auto = Pager::new(text.clone(), None);
    auto.layout(area);
    assert_eq!(auto.panes, 1);
    let mut fixed = Pager::new(text, Some(3));
    fixed.layout(area);
    assert_eq!(fixed.panes, 3);
}

#[test]
fn arrows_pan_all_panes_and_keep_styles() {
    let text = "\x1b[31mabcdefghij\x1b[0m\n0123456789\nnext\nline"
        .as_bytes()
        .into_text()
        .unwrap();
    let mut pager = Pager::new(text, Some(2));
    pager.set_chop(true);
    let mut screen = Terminal::new(TestBackend::new(13, 2)).unwrap();
    screen.draw(|f| pager.draw(f)).unwrap();
    pager.handle(KeyCode::Right.into());
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(frame.buffer[(0, 0)].symbol(), "d");
    assert_eq!(frame.buffer[(0, 0)].fg, Color::Red);
    assert_eq!(frame.buffer[(7, 0)].symbol(), "3");
    assert_eq!(pager.top, 0);

    pager.handle(KeyCode::Left.into());
    screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(pager.left, 0);
    press(&mut pager, 'l');
    assert_eq!(pager.top, 1);
    press(&mut pager, 'h');
    assert_eq!(pager.top, 0);
    press(&mut pager, 'S');
    screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(pager.rows[1].line.to_string(), "ghij");
}

#[test]
fn pan_stops_at_end_and_clamps_on_resize() {
    let mut pager = Pager::new(Text::from("abcdefg"), Some(1));
    pager.set_chop(true);
    pager.layout(Rect::new(0, 0, 6, 5));
    pager.handle(KeyCode::Right.into());
    pager.layout(Rect::new(0, 0, 6, 5));
    assert_eq!(pager.left, 1);
    pager.layout(Rect::new(0, 0, 12, 5));
    assert_eq!(pager.left, 0);
}

#[test]
fn help_scrolls_independently_and_returns_to_the_same_row() {
    let mut pager = numbered();
    let mut screen = Terminal::new(TestBackend::new(60, 6)).unwrap();
    screen.draw(|f| pager.draw(f)).unwrap();
    press(&mut pager, 'e');
    pager.handle(KeyCode::F(1).into());
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(frame.buffer[(1, 0)].symbol(), "N");
    assert_eq!(frame.buffer[(2, 1)].symbol(), "j");
    press(&mut pager, 'j');
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(frame.buffer[(2, 0)].symbol(), "j");
    press(&mut pager, 'k');
    press(&mut pager, 'k');
    press(&mut pager, 'x');
    assert_eq!(pager.help, Some(0));
    assert!(press(&mut pager, 'q'));
    assert_eq!(pager.help, None);
    assert_eq!(pager.top, 5);
    assert!(!press(&mut pager, 'q'));
}

#[test]
fn follow_pins_the_last_row_until_paused_then_catches_up() {
    let mut pager = numbered();
    let area = Rect::new(0, 0, 32, 11);
    pager.layout(area);
    press(&mut pager, 'F');
    assert_eq!(pager.top, 70);
    pager.update(update(100, "101\n102"));
    pager.layout(area);
    assert_eq!(pager.top, 72);
    pager.layout(Rect::new(0, 0, 32, 10));
    assert_eq!(pager.top, 75);
    assert!(pager.handle(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    pager.update(update(102, "103"));
    pager.layout(Rect::new(0, 0, 32, 10));
    assert_eq!(pager.top, 75);
    press(&mut pager, 'F');
    assert_eq!(pager.top, 76);
    assert!(press(&mut pager, 'F'));
    assert!(pager.following);
    assert_eq!(pager.top, 76);
    press(&mut pager, 'k');
    assert!(!pager.following);
    assert_eq!(pager.top, 75);
}

#[test]
fn all_follow_interrupts_leave_the_pager_open() {
    let mut pager = numbered();
    pager.layout(Rect::new(0, 0, 32, 11));
    for key in [
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        KeyCode::Esc.into(),
    ] {
        press(&mut pager, 'F');
        assert!(pager.following);
        assert!(pager.handle(key));
        assert!(!pager.following);
    }
    press(&mut pager, 'F');
    assert!(!press(&mut pager, 'q'));
}

#[test]
fn completing_a_partial_line_reflows_only_the_tail() {
    let mut pager = Pager::new(Text::from("one\ntw"), Some(1));
    let area = Rect::new(0, 0, 3, 3);
    pager.layout(area);
    press(&mut pager, 'F');
    pager.update(update(1, "two!\nend"));
    pager.layout(area);
    let lines: Vec<_> = pager.rows.iter().map(|row| row.line.to_string()).collect();
    assert_eq!(lines, ["one", "two", "!", "end"]);
    assert_eq!(pager.top, 2);
    pager.update(DocumentUpdate::default());
    pager.layout(area);
    assert!(pager.rows.is_empty());
    assert_eq!(pager.top, 0);
}

#[test]
fn split_input_matches_one_pass_at_every_byte() {
    let bytes =
        "head\n\x1b[31m紅\r\nred\x1b[1m\n\nbold\x1b[0m\nplain\n\x1b[38;2;1;2;3m🌱\x1b[m\nend"
            .as_bytes();
    for mode in [ColorMode::Auto, ColorMode::Preserve, ColorMode::Never] {
        let expected = if mode == ColorMode::Never {
            "head\n紅\r\nred\n\nbold\nplain\n🌱\nend".as_bytes()
        } else {
            bytes
        }
        .into_text()
        .unwrap();
        for size in 1..=bytes.len() {
            let mut decoder = Decoder::new(mode);
            let mut pager = Pager::new(Text::default(), Some(1));
            for start in (0..bytes.len()).step_by(size) {
                let update = decoder
                    .refresh(&bytes[..(start + size).min(bytes.len())])
                    .unwrap()
                    .unwrap();
                assert!(update.from_line <= pager.document.lines.len());
                pager.update(update);
            }
            assert_eq!(
                pager.document.as_text(),
                expected,
                "mode {mode:?}, chunk size {size}"
            );
        }
    }
}

#[test]
fn syntax_stream_matches_a_single_read() {
    use crate::syntax::{
        self,
        Syntax,
    };
    for (syntax, input) in [
        (
            Syntax::Detect,
            "#!/usr/bin/env python3\nname = '🌱'\nprint(name)",
        ),
        (
            Syntax::Explicit(syntax::language("rs").unwrap()),
            "/* comment\r\nfn ignored()\n*/\n\x1b[31mfn test()\x1b[0m {}",
        ),
        (
            Syntax::file("x.rs".as_ref()),
            "fn main() {}\n\x1b[31mcolored\x1b[0m\nnext",
        ),
    ] {
        let bytes = input.as_bytes();
        let mut decoder = Decoder::default().with_syntax(syntax);
        let expected = decoder.refresh(bytes).unwrap().unwrap().text;
        let mut decoder = Decoder::default().with_syntax(syntax);
        let mut pager = Pager::new(Text::default(), Some(1));
        for end in 1..=bytes.len() {
            pager.update(decoder.refresh(&bytes[..end]).unwrap().unwrap());
        }
        assert_eq!(pager.document, expected);
        let reset = decoder.refresh(b"fn x() {}").unwrap().unwrap();
        let fresh = Decoder::default()
            .with_syntax(syntax)
            .refresh(b"fn x() {}")
            .unwrap()
            .unwrap();
        assert_eq!(reset.text, fresh.text);
    }
}

#[test]
fn screen_and_pane_steps_stop_at_file_edges() {
    let mut pager = numbered();
    pager.layout(Rect::new(0, 0, 32, 11));
    for (jump, keys, top) in [('g', "buh", 0), ('G', "fdl", 70)] {
        press(&mut pager, jump);
        for key in keys.chars() {
            press(&mut pager, key);
            assert_eq!(pager.top, top, "after {key}");
        }
    }
}

#[test]
fn scrolling_past_either_edge_keeps_one_real_row_across_three_panes() {
    let mut pager = numbered();
    let mut screen = Terminal::new(TestBackend::new(62, 4)).unwrap();
    screen.draw(|f| pager.draw(f)).unwrap();
    for (jump, step, position, value, range) in [
        ('g', 'K', 8, "1", "lines 1–1/100"),
        ('G', 'J', 0, "100", "lines 100–100/100"),
    ] {
        press(&mut pager, jump);
        for _ in 0..12 {
            press(&mut pager, step);
        }
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        for slot in 0..9u16 {
            let x = slot / 3 * 21;
            let actual: String = (x..x + 3)
                .map(|i| frame.buffer[(i, slot % 3)].symbol())
                .collect();
            assert_eq!(actual.trim(), if slot == position { value } else { "~" });
        }
        let status: String = (0..62).map(|x| frame.buffer[(x, 3)].symbol()).collect();
        assert!(status.contains(range), "{status}");
    }
}

#[test]
fn padding_survives_reflow_and_is_clamped_on_resize_and_truncation() {
    let mut pager = Pager::new(Text::from("abcdefghij\nlast"), Some(1));
    pager.layout(Rect::new(0, 0, 4, 9));
    press(&mut pager, 'Y');
    press(&mut pager, 'Y');
    assert_eq!(pager.top, -7);
    pager.layout(Rect::new(0, 0, 5, 4));
    assert_eq!(pager.top, -2);
    assert_eq!(pager.visible().count(), 1);
    press(&mut pager, 'G');
    assert_eq!(pager.top, 0);
    press(&mut pager, 'E');
    assert_eq!(pager.top, 2);
    assert_eq!(pager.visible().next().unwrap().line.to_string(), "last");
    press(&mut pager, 'F');
    assert!(pager.following);
    assert_eq!(pager.top, 0);
    press(&mut pager, 'J');
    assert!(!pager.following);
    pager.update(DocumentUpdate::default());
    pager.layout(Rect::new(0, 0, 5, 4));
    press(&mut pager, 'K');
    assert_eq!(pager.top, 0);
    assert_eq!(pager.visible().count(), 0);
}

#[test]
fn uppercase_steps_cross_edges_without_changing_lowercase_limits() {
    let mut pager = numbered();
    let mut screen = Terminal::new(TestBackend::new(32, 11)).unwrap();
    screen.draw(|f| pager.draw(f)).unwrap();
    for (key, top) in [
        ('K', -1),
        ('Y', -6),
        ('k', -6),
        ('j', -5),
        ('e', 0),
        ('y', 0),
        ('G', 70),
        ('J', 71),
        ('E', 76),
        ('j', 76),
        ('k', 75),
        ('y', 70),
        ('e', 70),
        ('E', 75),
        ('G', 70),
        ('g', 0),
        ('Y', -5),
        ('g', 0),
    ] {
        press(&mut pager, key);
        screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(pager.top, top, "after {key}");
    }
}

#[test]
fn uppercase_steps_stop_at_one_visible_row_and_pause_following() {
    let mut pager = numbered();
    pager.layout(Rect::new(0, 0, 32, 4));
    press(&mut pager, 'F');
    press(&mut pager, 'E');
    assert!(!pager.following);
    press(&mut pager, 'E');
    assert_eq!(pager.visible_range(), 99..100);
    press(&mut pager, 'g');
    press(&mut pager, 'Y');
    press(&mut pager, 'Y');
    assert_eq!(pager.visible_range(), 0..1);
    assert_eq!(pager.top, -8);
}

#[test]
fn short_lines_ignore_pan_and_control_characters() {
    let mut pager = Pager::new(Text::from("a\tb\x07c"), Some(1));
    pager.layout(Rect::new(0, 0, 20, 3));
    assert_eq!(pager.rows[0].line.to_string(), "a   bc");
    pager.handle(KeyCode::Right.into());
    assert!(!pager.chop);
    assert_eq!(pager.left, 0);
}

#[test]
fn only_q_and_uppercase_q_quit_while_browsing() {
    let mut pager = numbered();
    for key in [
        KeyCode::Esc.into(),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('q'), KeyModifiers::ALT),
    ] {
        assert!(pager.handle(key));
    }
    assert!(!press(&mut pager, 'q'));
    assert!(!press(&mut pager, 'Q'));
    assert!(!pager.handle(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT)));
}

#[test]
fn closing_help_returns_to_browsing() {
    let mut pager = numbered();
    for key in [
        KeyCode::Char('q').into(),
        KeyCode::Char('Q').into(),
        KeyCode::Esc.into(),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    ] {
        pager.handle(KeyCode::F(1).into());
        assert!(pager.help.is_some());
        assert!(pager.handle(key));
        assert!(pager.help.is_none());
    }
}

#[test]
fn tab_stops_span_colors_and_wide_glyphs_before_wrapping() {
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.layout(Rect::new(0, 0, 4, 5));
    let text = "界\x1b[31m\tR\t\tX".as_bytes().into_text().unwrap();
    pager.update(DocumentUpdate {
        from_line: 0,
        text: text.into(),
    });
    let rows: Vec<_> = pager.visible().map(|row| row.line.to_string()).collect();
    assert_eq!(rows, ["界  ", "R   ", "    ", "X"]);
    assert_eq!(pager.rows[1].line.spans[0].style.fg, Some(Color::Red));
}

mod mouse {
    use super::*;
    use crossterm::event::{
        MouseButton::*,
        MouseEvent,
        MouseEventKind::{
            self,
            *,
        },
    };
    use ratatui::style::Modifier;

    fn event(kind: MouseEventKind, (column, row): (u16, u16)) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    pub(super) fn send(pager: &mut Pager, kind: MouseEventKind, pos: (u16, u16)) {
        pager.mouse(event(kind, pos), |_| panic!("unexpected copy"));
    }

    #[test]
    fn status_offers_copy_only_for_a_finished_selection() {
        let mut pager = Pager::new(Text::from("abcdef"), Some(1));
        let mut screen = Terminal::new(TestBackend::new(80, 3)).unwrap();
        screen.draw(|f| pager.draw(f)).unwrap();
        for (kind, x, copyable) in [
            (Down(Left), 0, false),
            (Drag(Left), 3, false),
            (Up(Left), 3, true),
            (Down(Left), 2, false),
            (Up(Left), 2, false),
        ] {
            send(&mut pager, kind, (x, 0));
            let frame = screen.draw(|f| pager.draw(f)).unwrap();
            let status = (0..80)
                .map(|x| frame.buffer[(x, 2)].symbol())
                .collect::<String>();
            let suffix = if copyable {
                ":h help   c copy"
            } else {
                ":h help"
            };
            assert!(status.trim_end().ends_with(suffix), "{status}");
        }
    }

    fn release_and_copy(pager: &mut Pager, pos: (u16, u16)) -> String {
        let mut copied = String::new();
        send(pager, Up(Left), pos);
        pager.key(KeyCode::Char('c').into(), |text| {
            copied.push_str(text);
            Ok(())
        });
        copied
    }

    #[test]
    fn table_copy_uses_original_records_in_both_directions_and_reverts_in_raw_mode() {
        use crate::pretty::{
            Format,
            Settings,
        };
        for (format, sep) in [(Format::Csv, ','), (Format::Tsv, '\t')] {
            let settings = Settings {
                format,
                ..Default::default()
            };
            let records = format!("a{sep}\"one{sep}two\"{sep}123\r\nb{sep}\"line\nnext\"{sep}4");
            let data = format!("id{sep}label{sep}count\r\n{records}\r\n");
            let mut decoder = Decoder::default();
            let mut pager = Pager::new(Text::default(), Some(1));
            pager.update(
                decoder
                    .view(data.as_bytes(), true, settings)
                    .unwrap()
                    .unwrap(),
            );
            pager.layout(Rect::new(0, 0, 40, 8));
            send(&mut pager, Down(Left), (0, 2));
            assert_eq!(release_and_copy(&mut pager, (39, 3)), records);
            send(&mut pager, Down(Left), (39, 3));
            send(&mut pager, Up(Left), (0, 2));
            send(&mut pager, Down(Right), (2, 2));
            let mut copied = String::new();
            pager.key(KeyCode::Enter.into(), |s| {
                copied.push_str(s);
                Ok(())
            });
            assert_eq!(copied, records);
            send(&mut pager, Down(Left), (4, 2));
            assert_eq!(release_and_copy(&mut pager, (6, 2)), "one");
            pager.update(
                decoder
                    .view(data.as_bytes(), false, settings)
                    .unwrap()
                    .unwrap(),
            );
            assert!(
                pager
                    .document
                    .lines
                    .iter()
                    .all(|l| l.source.header().is_none())
            );
        }
    }

    #[test]
    fn auto_panes_count_data_rows_and_search_the_original_header_once() {
        let mut pager = Pager::new(Text::default(), None);
        pager.set_chop(true);
        pager.update(
            Decoder::default()
                .view(
                    b"Item,Qty\nfirst,1\nsecond,2\nItem,3\nlast,4\n",
                    true,
                    crate::pretty::Settings {
                        format: crate::pretty::Format::Csv,
                        ..Default::default()
                    },
                )
                .unwrap()
                .unwrap(),
        );
        let area = Rect::new(0, 0, 130, 6);
        pager.layout(area);
        assert_eq!((pager.panes, pager.capacity()), (2, 6));
        pager.start_search("Item".into(), false);
        for expected in [0, 3, 0] {
            pager.run_search(None, || Ok(false)).unwrap();
            assert_eq!(pager.search.current.unwrap().line, expected);
            if expected == 3 {
                pager.layout(Rect::new(0, 0, 80, 6));
            }
            pager.repeat_search(false);
        }
        press(&mut pager, 'K');
        assert!(!pager.original_header());
        assert_eq!(pager.top, -1);
        press(&mut pager, 'g');
        assert!(pager.original_header());
    }

    #[test]
    fn pinned_header_prefix_stays_anchored_while_scrolling() {
        use crate::pretty::{
            Format,
            Settings,
        };
        let settings = Settings {
            format: Format::Csv,
            ..Default::default()
        };
        let data = format!(
            "Item,Qty\n{}",
            (1..=20)
                .map(|n| format!("r{n:02},{n}\n"))
                .collect::<String>()
        );
        let mut pager = Pager::new(Text::default(), Some(2));
        let mut decoder = Decoder::default();
        pager.update(
            decoder
                .view(data.as_bytes(), true, settings)
                .unwrap()
                .unwrap(),
        );
        let mut screen = Terminal::new(TestBackend::new(41, 7)).unwrap();
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(pager.visible_line_range(), (1, 9));
        assert_eq!(pager.capacity(), 8);
        for x in [0, 21] {
            assert_eq!(frame.buffer[(x, 0)].symbol(), "I");
            assert_eq!(frame.buffer[(x, 1)].symbol(), "─");
        }
        assert_eq!(frame.buffer[(2, 2)].symbol(), "1");
        assert_eq!(frame.buffer[(23, 2)].symbol(), "5");
        for pos in [(0, 1), (21, 1)] {
            send(&mut pager, Down(Left), pos);
            assert!(pager.selection.is_none());
        }
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(release_and_copy(&mut pager, (3, 0)), "Item");
        send(&mut pager, Down(Left), (0, 0));
        let expected = "Item,Qty\nr01,1\nr02,2";
        assert_eq!(release_and_copy(&mut pager, (19, 3)), expected);
        press(&mut pager, 'j');
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(pager.capacity(), 8);
        assert_eq!(pager.visible_line_range(), (3, 10));
        assert_eq!(frame.buffer[(2, 2)].symbol(), "2");
        assert_eq!(frame.buffer[(23, 2)].symbol(), "6");
        for x in [0, 21] {
            assert_eq!(frame.buffer[(x, 0)].symbol(), "I");
            assert_ne!(frame.buffer[(x, 0)].bg, pager.selection_style.bg.unwrap());
            assert_eq!(frame.buffer[(x, 1)].fg, Color::DarkGray);
        }
        let mut copied = String::new();
        pager.key(KeyCode::Char('c').into(), |s| {
            copied.push_str(s);
            Ok(())
        });
        assert_eq!(copied, expected);
        press(&mut pager, 'k');
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(frame.buffer[(0, 0)].bg, pager.selection_style.bg.unwrap());
        assert_ne!(frame.buffer[(21, 0)].bg, pager.selection_style.bg.unwrap());
        send(&mut pager, Down(Left), (0, 5));
        assert_eq!(release_and_copy(&mut pager, (30, 2)), "r04,4\nr05,5");
        send(&mut pager, ScrollDown, (0, 2));
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(release_and_copy(&mut pager, (3, 0)), "Item");
        press(&mut pager, 'G');
        screen.draw(|f| pager.draw(f)).unwrap();
        send(&mut pager, Down(Left), (21, 5));
        assert_eq!(release_and_copy(&mut pager, (34, 5)), "r20,20");
        press(&mut pager, 'g');
        screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(pager.capacity(), 8);
        pager.update(
            decoder
                .view(data.as_bytes(), false, settings)
                .unwrap()
                .unwrap(),
        );
        press(&mut pager, 'j');
        screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(pager.capacity(), 12);
    }

    #[test]
    fn dragging_over_table_headers_pins_to_each_pane_and_resumes_in_data() {
        use crate::pretty::{
            Format,
            Settings,
        };
        for (format, sep) in [(Format::Csv, ","), (Format::Tsv, "\t")] {
            let data = format!(
                "Item{sep}Qty\n{}",
                (1..=12)
                    .map(|n| format!("r{n:02}{sep}{n}\n"))
                    .collect::<String>()
            );
            let mut pager = Pager::new(Text::default(), Some(2));
            pager.set_chop(true);
            pager.update(
                Decoder::default()
                    .view(
                        data.as_bytes(),
                        true,
                        Settings {
                            format,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                    .unwrap(),
            );
            pager.layout(Rect::new(0, 0, 41, 7));
            press(&mut pager, 'j');

            for (x, first) in [(0, 2), (21, 6)] {
                send(&mut pager, Down(Left), (x + 19, 5));
                for pos in [(x + 12, 1), (x + 18, 0), (x, 1)] {
                    send(&mut pager, Drag(Left), pos);
                    assert_eq!(pager.highlight(&pager.rows[first - 1]), 0..20);
                    assert!(pager.copyable_selection().is_none());
                }
                send(&mut pager, Drag(Left), (x, 4));
                assert!(pager.highlight(&pager.rows[first - 1]).is_empty());
                let records = |start| {
                    (start..=first + 3)
                        .map(|n| format!("r{n:02}{sep}{n}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                assert_eq!(release_and_copy(&mut pager, (x, 4)), records(first + 2));

                send(&mut pager, Down(Left), (x + 19, 5));
                assert_eq!(release_and_copy(&mut pager, (x + 15, 0)), records(first));

                let header = (x + 6, 0);
                let end = (x + 19, 5);
                for (a, b) in [(header, end), (end, header)] {
                    send(&mut pager, Down(Left), a);
                    assert_eq!(
                        release_and_copy(&mut pager, b),
                        format!("Qty\n{}", records(first))
                    );
                }
                send(&mut pager, Down(Left), header);
                assert_eq!(release_and_copy(&mut pager, (x + 7, 0)), "Qt");
                send(&mut pager, Down(Right), (x + 7, 0));
                assert!(pager.menu.is_some());
                pager.key(KeyCode::Esc.into(), |_| Ok(()));
            }

            let previous = format!("r03{sep}3\nr04{sep}4\nr05{sep}5");
            for (a, b) in [((0, 3), (27, 0)), ((27, 0), (0, 3)), ((0, 3), (27, 1))] {
                send(&mut pager, Down(Left), a);
                assert_eq!(release_and_copy(&mut pager, b), previous);
                assert!(pager.header_highlight(1, &pager.header_rows[0]).is_empty());
            }
            send(&mut pager, Down(Left), (0, 3));
            send(&mut pager, Drag(Left), (27, 0));
            assert_eq!(
                release_and_copy(&mut pager, (40, 2)),
                format!("{previous}\nr06{sep}6")
            );

            press(&mut pager, 'g');
            for _ in 0..2 {
                send(&mut pager, ScrollUp, (0, 2));
            }
            send(&mut pager, Down(Left), (6, 0));
            assert_eq!(
                release_and_copy(&mut pager, (19, 5)),
                format!("Qty\nr01{sep}1\nr02{sep}2")
            );
        }
    }

    #[test]
    fn pinned_header_keeps_original_encoding_outside_the_cached_pages() {
        use crate::{
            pager::window::Window,
            pretty::{
                Format,
                Settings,
            },
            syntax::Syntax,
        };
        use std::io::Write;

        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"\"Name\",Qty\r\n").unwrap();
        file.write_all(&b"item,5\r\n".repeat(40000)).unwrap();
        let settings = Settings {
            format: Format::Csv,
            ..Default::default()
        };
        let mut window = Window::new(file, ColorMode::Never, Syntax::Off, settings).unwrap();
        let mut pager = Pager::new(Text::default(), Some(1));
        pager.pretty = true;
        pager.following = true;
        window.sync(&mut pager, Rect::new(0, 0, 41, 7)).unwrap();
        assert_eq!(pager.document.lines[0].source.header(), Some(false));

        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(
            release_and_copy(&mut pager, (19, 2)),
            "\"Name\",Qty\r\nitem,5"
        );
    }

    #[test]
    fn sticky_tsv_header_follows_pan_and_leaves_room_for_data_on_small_screens() {
        use crate::pretty::{
            Format,
            Settings,
        };
        let data = format!("ABCDEFGHIJKL\tValue\n{}", "abcdefghijkl\t9\n".repeat(15));
        let mut pager = Pager::new(Text::default(), Some(1));
        pager.set_chop(true);
        pager.update(
            Decoder::new(ColorMode::Never)
                .view(
                    data.as_bytes(),
                    true,
                    Settings {
                        format: Format::Tsv,
                        ..Default::default()
                    },
                )
                .unwrap()
                .unwrap(),
        );
        pager.layout(Rect::new(0, 0, 10, 5));
        press(&mut pager, 'j');
        pager.handle(KeyCode::Right.into());
        let mut screen = Terminal::new(TestBackend::new(10, 3)).unwrap();
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(frame.buffer[(0, 0)].symbol(), "V");
        assert_eq!(frame.buffer[(4, 1)].symbol(), "9");
        assert_eq!(pager.capacity(), 1);
        pager.layout(Rect::new(0, 0, 10, 2));
        assert_eq!(pager.pinned(), 0);
        pager.set_chop(false);
        press(&mut pager, 'g');
        pager.layout(Rect::new(0, 0, 10, 6));
        assert_eq!(pager.pinned(), 3);
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(release_and_copy(&mut pager, (9, 1)), "ABCDEFGHIJKL\tValue");
        press(&mut pager, 'j');
        assert_eq!(pager.pinned(), 3);
        pager.layout(Rect::new(0, 0, 10, 3));
        assert_eq!(pager.pinned(), 0);
    }

    #[test]
    fn menu_stays_on_screen_and_dismissal_preserves_selection() {
        let mut pager = Pager::new(Text::from("one\ntwo\nthree"), Some(1));
        let mut screen = Terminal::new(TestBackend::new(16, 4)).unwrap();
        screen.draw(|f| pager.draw(f)).unwrap();
        send(&mut pager, Down(Left), (1, 2));
        send(&mut pager, Up(Left), (3, 2));
        send(&mut pager, Down(Right), (0, 1));
        assert!(pager.menu.is_none());

        send(&mut pager, Down(Right), (15, 2));
        assert!(pager.menu.is_none());
        send(&mut pager, Down(Left), (0, 2));
        send(&mut pager, Up(Left), (4, 2));
        send(&mut pager, Down(Right), (15, 2));
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(frame.buffer[(6, 2)].symbol(), "C");
        send(&mut pager, Down(Left), (0, 0));
        send(&mut pager, Up(Left), (0, 0));
        assert!(pager.menu.is_none());

        send(&mut pager, Down(Right), (1, 2));
        assert!(pager.key(KeyCode::Esc.into(), |_| panic!("unexpected copy")));
        assert!(pager.menu.is_none());
        send(&mut pager, Down(Right), (1, 2));
        let mut tiny = Terminal::new(TestBackend::new(4, 2)).unwrap();
        let frame = tiny.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(frame.buffer[(0, 1)].symbol(), "C");
        assert!(pager.key(KeyCode::Enter.into(), |s| {
            assert_eq!(s, "three");
            Ok(())
        }));
        assert!(pager.menu.is_none());
        assert_eq!(pager.notice.as_deref(), Some("Copied"));
    }

    #[test]
    fn menu_closes_on_scroll_interrupt_or_replacement() {
        let mut pager = numbered();
        pager.layout(Rect::new(0, 0, 32, 4));
        send(&mut pager, Down(Left), (0, 0));
        send(&mut pager, Up(Left), (0, 1));
        send(&mut pager, Down(Right), (0, 0));
        assert!(pager.menu.is_some());
        send(&mut pager, ScrollUp, (0, 0));
        assert!(pager.menu.is_none());
        send(&mut pager, Down(Right), (0, 1));
        assert!(pager.menu.is_some());
        assert!(pager.key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            |_| panic!("unexpected copy")
        ));
        assert!(pager.menu.is_none());
        send(&mut pager, Down(Right), (0, 1));
        assert!(pager.menu.is_some());
        pager.update(update(0, "replacement"));
        assert!(pager.menu.is_none());
        assert!(pager.key(KeyCode::Char('c').into(), |_| panic!("unexpected copy")));
    }

    #[test]
    fn reverse_drag_across_panes_highlights_and_copies_in_source_order() {
        let mut pager = Pager::new(Text::from("ab界cde\n\nlast"), Some(2));
        let mut screen = Terminal::new(TestBackend::new(9, 3)).unwrap();
        screen.draw(|f| pager.draw(f)).unwrap();
        send(&mut pager, Down(Left), (6, 1));
        send(&mut pager, Drag(Left), (3, 0));
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        for y in 0..2 {
            for x in 0..9 {
                let expected = if y == 0 {
                    matches!(x, 2..=3 | 5..=8)
                } else {
                    matches!(x, 0..=2 | 5..=6)
                };
                assert_eq!(
                    frame.buffer[(x, y)].bg == pager.selection_style.bg.unwrap(),
                    expected,
                    "{x},{y}"
                );
            }
        }
        // Releasing over the divider keeps the last valid drag position.
        assert_eq!(release_and_copy(&mut pager, (4, 1)), "界cde\n\nla");
        send(&mut pager, Up(Left), (1, 0));
    }

    #[test]
    fn selection_keeps_syntax_colors_and_restores_the_original_background() {
        let mut pager = Pager::new("\x1b[32;41mcode".into_text().unwrap(), Some(1));
        let mut screen = Terminal::new(TestBackend::new(8, 2)).unwrap();
        screen.draw(|f| pager.draw(f)).unwrap();
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(release_and_copy(&mut pager, (1, 0)), "co");
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        let cell = &frame.buffer[(0, 0)];
        assert_eq!(cell.fg, Color::Green);
        assert!(!cell.modifier.contains(Modifier::REVERSED));
        assert_ne!(cell.bg, Color::Reset);
        assert_eq!(cell.bg, pager.selection_style.bg.unwrap());
        assert_eq!(frame.buffer[(2, 0)].bg, Color::Red);
        assert_eq!(frame.buffer[(7, 0)].bg, Color::Reset);

        send(&mut pager, Down(Left), (2, 0));
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        assert_eq!(frame.buffer[(0, 0)].bg, Color::Red);
    }

    #[test]
    fn copies_tabs_and_combining_marks_without_styles_or_wrap_padding() {
        let mut pager = Pager::new("a\t\x1b[31me\u{301}x!界".into_text().unwrap(), Some(1));
        pager.layout(Rect::new(0, 0, 4, 5));
        send(&mut pager, Down(Left), (2, 0));
        assert_eq!(release_and_copy(&mut pager, (3, 1)), "\te\u{301}x!");
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(release_and_copy(&mut pager, (0, 2)), "a\te\u{301}x!界");
    }

    #[test]
    fn panned_selection_tracks_source_and_cancels_on_replacement() {
        let mut pager = Pager::new(Text::from("abcdefghij"), Some(1));
        let area = Rect::new(0, 0, 6, 3);
        pager.set_chop(true);
        pager.layout(area);
        pager.handle(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        pager.layout(area);
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(release_and_copy(&mut pager, (2, 0)), "def");
        assert_eq!(pager.highlight(&pager.rows[0]), 0..3);
        send(&mut pager, Down(Left), (0, 0));
        pager.update(update(0, "new"));
        send(&mut pager, Up(Left), (1, 0));
    }

    #[test]
    fn wheel_during_drag_keeps_the_anchor_even_when_it_scrolls_offscreen() {
        let mut pager = numbered();
        pager.layout(Rect::new(0, 0, 32, 4));
        send(&mut pager, Down(Left), (0, 1));
        for _ in 0..3 {
            send(&mut pager, ScrollDown, (11, 1));
        }
        assert_eq!(release_and_copy(&mut pager, (11, 1)), "2\n3\n4\n5\n6\n7\n8");
        send(&mut pager, ScrollUp, (0, 0));
        assert!(pager.selection.unwrap().highlights(1));
        assert!(pager.notice.is_none());
    }

    #[test]
    fn padding_lights_up_only_when_drag_covers_the_entire_line() {
        let mut pager = Pager::new(Text::from("first\nmid\nlast"), Some(1));
        pager.layout(Rect::new(0, 0, 10, 4));
        send(&mut pager, Down(Left), (2, 0));
        send(&mut pager, Drag(Left), (1, 2));
        assert_eq!(pager.highlight(&pager.rows[0]), 2..5);
        assert_eq!(pager.highlight(&pager.rows[1]), 0..10);
        assert_eq!(pager.highlight(&pager.rows[2]), 0..2);
        send(&mut pager, Drag(Left), (3, 2));
        assert_eq!(pager.highlight(&pager.rows[2]), 0..10);
        assert_eq!(release_and_copy(&mut pager, (2, 2)), "rst\nmid\nlas");
        assert_eq!(pager.highlight(&pager.rows[2]), 0..3);
    }

    #[test]
    fn partial_highlight_follows_selected_text_through_scroll_and_reflow() {
        let mut pager = Pager::new(Text::from("before\nabcdefghij\nafter"), Some(1));
        pager.layout(Rect::new(0, 0, 12, 5));
        send(&mut pager, Down(Left), (5, 1));
        assert_eq!(release_and_copy(&mut pager, (6, 1)), "fg");
        press(&mut pager, 'J');

        let mut screen = Terminal::new(TestBackend::new(4, 6)).unwrap();
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        for y in 0..5 {
            for x in 0..4 {
                assert_eq!(
                    frame.buffer[(x, y)].bg == pager.selection_style.bg.unwrap(),
                    y == 1 && matches!(x, 1 | 2)
                );
            }
        }
        send(&mut pager, Down(Left), (0, 0));
        send(&mut pager, Up(Left), (0, 0));
        assert!(pager.selection.is_none());
    }

    #[test]
    fn wheel_reaches_both_edges_and_scrolls_help_independently() {
        let mut pager = numbered();
        pager.layout(Rect::new(0, 0, 32, 4));
        for top in (-8..=-1).rev().chain([-8]) {
            send(&mut pager, ScrollUp, (0, 0));
            assert_eq!(pager.top, top);
        }
        send(&mut pager, ScrollDown, (0, 0));
        assert_eq!(pager.top, -7);
        for pos in [(0, 0), (10, 2), (11, 3), (32, 1)] {
            send(&mut pager, Down(Left), pos);
            send(&mut pager, Up(Left), (22, 2));
        }
        send(&mut pager, Down(Right), (22, 0));
        send(&mut pager, Down(Left), (22, 0));
        send(&mut pager, Up(Left), (22, 0));
        press(&mut pager, 'F');
        for top in (92..=99).chain([99]) {
            send(&mut pager, ScrollDown, (0, 0));
            assert_eq!(pager.top, top);
            assert!(!pager.following);
        }
        pager.handle(KeyCode::F(1).into());
        send(&mut pager, ScrollDown, (0, 0));
        send(&mut pager, Down(Left), (0, 0));
        assert_eq!(pager.help, Some(1));
        assert_eq!(pager.top, 99);
        assert!(pager.selection.is_none());
    }
}

#[test]
fn deferred_syntax_matches_full_decode_after_resize_jumps_and_truncation() {
    use crate::{
        input::{
            Document,
            Input,
        },
        syntax::Syntax,
    };
    use std::io::Write;
    let syntax = Syntax::file("demo.rs".as_ref());
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let data = format!(
        "{}/* comment\r\n{}*/\r\nfn finish() {{}}",
        "fn start() {}\r\n".repeat(24),
        "fn ignored() {}\n".repeat(70)
    );
    file.write_all(data.as_bytes()).unwrap();
    let mut doc = Document::open(
        Input::File(file.reopen().unwrap()),
        ColorMode::Auto,
        syntax,
        Default::default(),
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    let area = Rect::new(0, 0, 60, 9);
    let expected = Decoder::default()
        .with_syntax(syntax)
        .refresh(data.as_bytes())
        .unwrap()
        .unwrap()
        .text;
    assert!(doc.refresh(&mut pager, area).unwrap());
    assert_eq!(pager.document.lines.len(), expected.lines.len());
    assert_eq!(pager.document.lines[0], expected.lines[0]);
    assert_ne!(pager.document.lines[50], expected.lines[50]);
    assert!(!doc.refresh(&mut pager, area).unwrap());
    doc.refresh(&mut pager, Rect::new(0, 0, 60, 55)).unwrap();
    assert_eq!(pager.document.lines[50], expected.lines[50]);
    doc.refresh(&mut pager, area).unwrap();
    press(&mut pager, 'G');
    doc.refresh(&mut pager, area).unwrap();
    assert_eq!(pager.document, expected);
    press(&mut pager, 'g');
    assert!(!doc.refresh(&mut pager, area).unwrap());
    std::fs::write(file.path(), "fn new() {}\n").unwrap();
    doc.poll(true).unwrap();
    doc.refresh(&mut pager, area).unwrap();
    assert_eq!(pager.document.as_text().to_string(), "fn new() {}");
    file.as_file().set_len(0).unwrap();
    doc.poll(true).unwrap();
    assert!(doc.refresh(&mut pager, area).unwrap());
    assert!(pager.document.lines.is_empty());
}

#[test]
fn deferred_patch_pairs_changes_across_the_visible_prefix_and_keeps_selection() {
    use crate::{
        input::{
            Document,
            Input,
        },
        syntax::Syntax,
    };
    let (tx, rx) = crossbeam_channel::bounded(1);
    let mut doc = Document::open(
        Input::Stream(rx),
        ColorMode::Auto,
        Syntax::Off,
        Default::default(),
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    let area = Rect::new(0, 0, 60, 9);
    let data = format!(
        "diff --git a/x b/x\n@@ -1,22 +1,22 @@\n{}-old name\n+new name\n",
        " hello\n".repeat(21)
    );
    tx.send(Ok(data.as_bytes().to_vec())).unwrap();
    doc.poll(false).unwrap();
    doc.refresh(&mut pager, area).unwrap();
    use crossterm::event::{
        MouseButton::Left,
        MouseEventKind::{
            Down,
            Drag,
            Up,
        },
    };
    mouse::send(&mut pager, Down(Left), (1, 3));
    mouse::send(&mut pager, Drag(Left), (4, 3));
    mouse::send(&mut pager, Up(Left), (4, 3));
    let before = pager.document.lines[23].clone();
    press(&mut pager, 'j');
    doc.refresh(&mut pager, area).unwrap();
    assert_ne!(pager.document.lines[23], before);
    assert!(pager.selection.is_some());
    assert_eq!(
        pager.document,
        Decoder::default()
            .refresh(data.as_bytes())
            .unwrap()
            .unwrap()
            .text
    );
}

#[test]
fn table_arrows_snap_to_field_edges_and_stop_at_both_ends() {
    use crate::pretty::{
        Format,
        Settings,
    };
    for format in [Format::Csv, Format::Tsv] {
        let data = "界界,Qty,Note\nx,1,abc\ny,1200,def\n";
        let data = if format == Format::Tsv {
            data.replace(',', "\t")
        } else {
            data.to_owned()
        };
        let mut pager = Pager::new(Text::default(), Some(1));
        pager.set_chop(true);
        pager.update(
            Decoder::new(ColorMode::Never)
                .view(
                    data.as_bytes(),
                    true,
                    Settings {
                        format,
                        indent: 3,
                        ..Default::default()
                    },
                )
                .unwrap()
                .unwrap(),
        );
        let area = Rect::new(0, 0, 10, 6);
        pager.layout(area);
        for (key, expected) in [
            (KeyCode::Right, 7),
            (KeyCode::Right, 14),
            (KeyCode::Right, 14),
            (KeyCode::Left, 7),
            (KeyCode::Left, 0),
            (KeyCode::Left, 0),
        ] {
            pager.handle(key.into());
            pager.layout(area);
            assert_eq!(pager.left, expected);
        }
    }
}

mod searching {
    use super::*;
    use KeyCode::*;
    use ratatui::style::Modifier;

    fn key(p: &mut Pager, k: impl Into<KeyEvent>) {
        assert!(p.key(k.into(), |_| panic!("copied from prompt")));
    }
    fn type_text(p: &mut Pager, text: &str) {
        for c in text.chars() {
            key(p, Char(c));
        }
    }
    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(Char(c), KeyModifiers::CONTROL)
    }
    fn submit(p: &mut Pager) {
        key(p, Enter);
        p.run_search(None, || Ok(false)).unwrap();
    }
    fn find(p: &mut Pager, query: &str) -> (usize, usize) {
        type_text(p, query);
        if p.prompt.is_some() {
            key(p, Enter);
        }
        p.run_search(None, || Ok(false)).unwrap();
        let hit = p.search.current.unwrap();
        (hit.line, hit.byte)
    }
    #[test]
    fn case_overrides_apply_to_one_pattern_and_survive_repeats() {
        let mut p = Pager::new(Text::from("DOG dog Dog"), Some(1));
        p.layout(Rect::new(0, 0, 40, 6));
        assert_eq!(find(&mut p, r"/dog\c"), (0, 0));
        assert_eq!(find(&mut p, "n"), (0, 4));
        assert_eq!(find(&mut p, "N"), (0, 0));
        assert_eq!(p.search.history, [r"dog\c"]);
        assert_eq!(p.search.highlights(0, "DOG dog Dog").len(), 3);
        assert_eq!(find(&mut p, "/dog"), (0, 4));

        p.search_case = SearchCase::Ignore;
        assert_eq!(find(&mut p, r"?\Cdog"), (0, 4));
        assert_eq!(p.search.highlights(0, "DOG dog Dog").len(), 1);
        assert_eq!(find(&mut p, "?DOG"), (0, 8));
    }

    #[test]
    fn case_modifiers_preserve_regex_escapes_and_local_flags() {
        use SearchCase::*;
        for (mode, pattern, input, expected) in [
            (Smart, "é", "É", true),
            (Smart, "É", "é", false),
            (Smart, r"\cÉ", "é", true),
            (Smart, r"dog\C", "DOG", false),
            (Sensitive, r"\\cat", r"\cat", true),
            (Sensitive, r"\\cat", r"\CAT", false),
            (Sensitive, r"\\\cat", r"\AT", true),
            (Sensitive, r"\cdo\Cg", "DOG", false),
            (Sensitive, r"\Cdo\cg", "DOG", true),
            (Sensitive, r"\c\bcat\d+", "CAT3", true),
            (Ignore, r"(?-i:cat)", "CAT", false),
            (Sensitive, r"(?i:cat)", "CAT", true),
        ] {
            assert_eq!(
                mode.compile(pattern).unwrap().is_match(input),
                expected,
                "{pattern}"
            );
        }
        assert!(Sensitive.compile("cat\\").is_err());
    }

    #[test]
    fn directions_repeats_wrap_and_clear() {
        let mut p = Pager::new(Text::from("cat CAT\ncow\ncat"), Some(1));
        p.layout(Rect::new(0, 0, 40, 6));
        key(&mut p, Char('n'));
        assert_eq!(p.notice.as_deref(), Some("No previous search"));
        assert_eq!(find(&mut p, r"/(?i)c[a]t"), (0, 0));
        assert_eq!(find(&mut p, "n"), (0, 4));
        key(&mut p, ctrl('h'));
        assert!(!p.search.highlighted);
        assert_eq!(find(&mut p, "n"), (2, 0));
        assert!(p.search.highlighted);
        assert_eq!(find(&mut p, "n"), (0, 0));
        assert_eq!(p.notice.as_deref(), Some("Wrapped to top"));
        assert_eq!(find(&mut p, "N"), (2, 0));
        assert_eq!(p.notice.as_deref(), Some("Wrapped to bottom"));
        assert_eq!(find(&mut p, "?"), (0, 4));
        assert_eq!(find(&mut p, "n"), (0, 0));
        assert_eq!(find(&mut p, "N"), (0, 4));
        key(&mut p, Esc);
        assert!(!p.search.highlighted);
        assert_eq!(find(&mut p, r"?^cat"), (2, 0));
        assert_eq!(find(&mut p, "n"), (0, 0));
        type_text(&mut p, "/[");
        submit(&mut p);
        assert!(p.notice.as_ref().unwrap().starts_with("Invalid regex"));
        type_text(&mut p, "/bad");
        submit(&mut p);
        assert_eq!(p.notice.as_deref(), Some("Pattern not found"));
    }
    #[test]
    fn invalid_pane_commands_leave_the_current_layout_alone() {
        let mut p = numbered();
        for arg in ["", "0", "-1", "65536", "foo", "auto 2", "2 3"] {
            type_text(&mut p, &format!(":panes {arg}"));
            key(&mut p, Enter);
            assert!(p.notice.as_deref().unwrap().contains(":panes auto"));
            assert!(matches!(p.sizing, Sizing::Fixed(3)));
        }
    }

    #[test]
    fn changing_panes_while_following_keeps_the_end_visible() {
        let mut p = numbered();
        let area = Rect::new(0, 0, 200, 11);
        p.layout(area);
        type_text(&mut p, "F:panes  2 ");
        key(&mut p, Enter);
        p.layout(area);
        assert!(p.following);
        assert_eq!((p.panes, p.top), (2, 80));
    }

    #[test]
    fn prompt_editing_history_and_commands() {
        let mut p = Pager::new(Text::from("猫cat"), Some(1));
        p.layout(Rect::new(0, 0, 40, 6));
        for k in [ctrl('c'), Esc.into()] {
            type_text(&mut p, "/cancel");
            key(&mut p, k);
            assert!(p.prompt.is_none());
        }
        type_text(&mut p, "?");
        key(&mut p, Backspace);
        assert!(p.prompt.is_none());
        type_text(&mut p, "/delete this");
        key(&mut p, ctrl('w'));
        key(&mut p, ctrl('u'));
        type_text(&mut p, "猫xct");
        key(&mut p, Home);
        key(&mut p, Right);
        key(&mut p, Delete);
        key(&mut p, End);
        key(&mut p, Left);
        key(&mut p, Char('a'));
        key(&mut p, ctrl('a'));
        key(&mut p, ctrl('e'));
        submit(&mut p);
        assert_eq!(p.search.history, ["猫cat"]);
        type_text(&mut p, "/cat!");
        key(&mut p, Up);
        key(&mut p, Down);
        key(&mut p, Backspace);
        submit(&mut p);
        assert_eq!(p.search.history, ["猫cat", "cat"]);
        type_text(&mut p, "?");
        key(&mut p, Up);
        key(&mut p, Up);
        submit(&mut p);
        assert_eq!(p.search.current.unwrap().byte, 0);
        for command in [":help", ":h"] {
            type_text(&mut p, command);
            key(&mut p, Enter);
            assert_eq!(p.help, Some(0));
            key(&mut p, Esc);
        }
        type_text(&mut p, ":nope");
        key(&mut p, Enter);
        assert_eq!(p.notice.as_deref(), Some("Unknown command"));
    }
    #[test]
    fn highlights_include_tabs_wide_glyphs_and_wrapped_matches() {
        let mut p = Pager::new(Text::from("猫\tabcd abcd"), Some(1));
        let mut screen = Terminal::new(TestBackend::new(6, 6)).unwrap();
        screen.draw(|f| p.draw(f)).unwrap();
        assert_eq!(find(&mut p, "/abcd"), (0, 4));
        let frame = screen.draw(|f| p.draw(f)).unwrap();
        for (x, y) in [(4, 0), (5, 0), (0, 1), (1, 1)] {
            let cell = &frame.buffer[(x, y)];
            assert_eq!(cell.fg, Color::Rgb(0x28, 0x2a, 0x2e));
            assert_eq!(cell.bg, Color::Rgb(0xde, 0x93, 0x5f));
            assert!(cell.modifier.contains(Modifier::BOLD));
        }
        assert_eq!(frame.buffer[(3, 1)].bg, Color::Rgb(0xf0, 0xc6, 0x74));
        assert_eq!(frame.buffer[(3, 1)].fg, Color::Rgb(0x28, 0x2a, 0x2e));
        p.monochrome = true;
        let frame = screen.draw(|f| p.draw(f)).unwrap();
        assert!(frame.buffer[(4, 0)].modifier.contains(Modifier::REVERSED));
        assert!(frame.buffer[(3, 1)].modifier.contains(Modifier::UNDERLINED));
        type_text(&mut p, "/long界query");
        let frame = screen.draw(|f| p.draw(f)).unwrap();
        assert_eq!(frame.buffer[(0, 5)].symbol(), "/");
        assert_eq!(frame.buffer[(4, 5)].symbol(), "y");
        key(&mut p, ctrl('h'));
        assert!(p.prompt.is_some());
        key(&mut p, Esc);
        p.set_chop(true);
        screen.draw(|f| p.draw(f)).unwrap();
        assert_eq!(find(&mut p, "n"), (0, 9));
        screen.draw(|f| p.draw(f)).unwrap();
        assert!(p.left > 0);
    }
}

#[test]
fn history_and_match_positions_stay_bounded() {
    let mut pager = numbered();
    pager.layout(Rect::new(0, 0, 40, 6));
    for i in 0..101 {
        pager.start_search(format!("^{i}$"), false);
    }
    assert_eq!(pager.search.history.len(), 100);
    pager.run_search(None, || Ok(false)).unwrap();
    assert_eq!(pager.search.current.unwrap().line, 99);
    pager.search.shift(2, 102);
    assert_eq!(pager.search.current.unwrap().line, 101);
    pager.search.shift(-102, 1);
    assert!(pager.search.current.is_none());
}

#[test]
fn horizontal_edges_share_the_visible_range_across_panes() {
    let mut pager = Pager::new(
        Text::from("abcdefghij\nx\n12\na\t界12345\nnot visible and much wider"),
        Some(2),
    );
    pager.set_chop(true);
    let mut screen = Terminal::new(TestBackend::new(13, 3)).unwrap();
    screen.draw(|f| pager.draw(f)).unwrap();
    press(&mut pager, '$');
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(pager.left, 5);
    assert_eq!(frame.buffer[(0, 0)].symbol(), "f");
    assert_eq!(frame.buffer[(12, 1)].symbol(), "5");
    assert_eq!(pager.top, 0);
    press(&mut pager, '0');
    let frame = screen.draw(|f| pager.draw(f)).unwrap();
    assert_eq!(frame.buffer[(0, 0)].symbol(), "a");
    assert_eq!(frame.buffer[(7, 1)].symbol(), "a");
    assert_eq!(pager.left, 0);
    assert!(pager.chop);
}

#[test]
fn horizontal_keys_only_work_after_explicitly_disabling_wrap() {
    let mut pager = Pager::new(Text::from("abcdefghij\nshort"), Some(1));
    let area = Rect::new(0, 0, 6, 4);
    pager.layout(area);
    for code in [
        KeyCode::Right,
        KeyCode::Left,
        KeyCode::Char('$'),
        KeyCode::Char('0'),
    ] {
        pager.handle(code.into());
        pager.layout(area);
        assert!(!pager.chop);
        assert_eq!(pager.left, 0);
        assert_eq!(pager.rows[1].line.to_string(), "ghij");
    }
    press(&mut pager, 'S');
    pager.layout(area);
    press(&mut pager, '$');
    pager.layout(area);
    assert!(pager.chop);
    assert_eq!(pager.left, 4);
    press(&mut pager, '0');
    assert_eq!(pager.left, 0);
}

#[test]
fn end_accounts_for_the_pinned_header_and_preserves_field_navigation() {
    use crate::pretty::{
        Format,
        Settings,
    };
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.set_chop(true);
    pager.update(
        Decoder::new(ColorMode::Never)
            .view(
                b"A,B,LongHeader\nx,y,z\nx,y,z\nx,y,z\nx,y,z\n",
                true,
                Settings {
                    format: Format::Csv,
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap(),
    );
    let area = Rect::new(0, 0, 6, 5);
    pager.layout(area);
    press(&mut pager, 'j');
    press(&mut pager, '$');
    pager.layout(area);
    assert_eq!(pager.left, 10);
    pager.handle(KeyCode::Right.into());
    assert_eq!(pager.left, 10);
    pager.handle(KeyCode::Left.into());
    assert_eq!(pager.left, 6);
    press(&mut pager, '0');
    pager.handle(KeyCode::Right.into());
    assert_eq!(pager.left, 3);
}

#[test]
fn entering_table_mode_clips_rows_and_restores_the_raw_preference() {
    use crate::pretty::Format;
    for raw_chop in [false, true] {
        for format in [Format::Csv, Format::Tsv, Format::Json, Format::Yaml] {
            let mut pager = numbered();
            pager.format = format;
            pager.set_chop(raw_chop);
            let table = matches!(format, Format::Csv | Format::Tsv);
            press(&mut pager, 'H');
            assert!(pager.detect_header);
            press(&mut pager, 'P');
            assert_eq!(pager.chop, raw_chop || table);
            press(&mut pager, 'H');
            assert_eq!(pager.detect_header, !table);
            if table {
                press(&mut pager, 'S');
                pager.set_pretty(true);
                assert!(!pager.chop);
            }
            press(&mut pager, 'P');
            assert_eq!(pager.chop, raw_chop);
            press(&mut pager, 'P');
            assert_eq!(pager.chop, raw_chop || table);
        }
    }
}

#[test]
fn help_groups_commands_and_reflows_on_resize() {
    let mut pager = numbered();
    pager.handle(KeyCode::F(1).into());
    for (width, height) in [(144, 32), (120, 24), (80, 55), (32, 10)] {
        let mut screen = Terminal::new(TestBackend::new(width, height)).unwrap();
        let frame = screen.draw(|f| pager.draw(f)).unwrap();
        let row = |y| {
            (0..width)
                .map(|x| frame.buffer[(x, y)].symbol())
                .collect::<String>()
        };
        let text = (0..height).map(row).collect::<Vec<_>>().join("\n");
        assert!(row(0).contains("Navigation"));
        assert_eq!(row(0).contains("Prompt editing"), width >= 120);
        assert!(row(height - 1).contains("close help"));
        if width >= 80 {
            for title in [
                "Search",
                "Display and panes",
                "Prompt editing",
                "Selection and copy",
                "Follow",
                "Commands and quit",
            ] {
                assert!(text.contains(title), "{title} missing at {width}");
            }
            for keys in [
                "j / k   ↓ / ↑",
                "f / b   PgDn / PgUp",
                "g / G   Home / End",
                "[ / ]",
                "← / →",
                "↑ / ↓",
                "Home/End   Ctrl+A/Ctrl+E",
                "Esc, Ctrl+C, Ctrl+X",
                ":panes N",
                ":panes auto",
                ":h, :help, F1",
            ] {
                assert!(text.contains(keys), "{keys} missing at {width}");
            }
            assert!(!text.contains("(also"));
            assert!(!row(height - 1).contains("scroll"));
        } else {
            assert!(row(height - 1).contains("scroll"));
            assert!(row(2).contains("Down / up"));
            pager.help = Some(999);
            let frame = screen.draw(|f| pager.draw(f)).unwrap();
            let last = (0..width)
                .map(|x| frame.buffer[(x, height - 2)].symbol())
                .collect::<String>();
            assert!(last.contains("Close help"));
        }
    }
}
