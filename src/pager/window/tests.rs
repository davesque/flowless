use super::*;
use crate::pager::KeyCode;
use crate::pretty::Format;
use crate::{
    document::cache::{
        LIMIT,
        MAX_LINE,
    },
    pretty::Context,
};
use ratatui::text::Text;
use std::collections::VecDeque;
use std::io::Write;
use tempfile::tempfile;

fn fixture(data: &[u8], records: bool) -> Window {
    let mut file = tempfile().unwrap();
    file.write_all(data).unwrap();
    Window::new(
        file,
        ColorMode::Never,
        Syntax::Detect,
        Settings {
            format: if records { Format::Jsonl } else { Format::Json },
            ..Default::default()
        },
    )
    .unwrap()
}

fn page(window: &mut Window, pager: &mut Pager) {
    window.sync(pager, Rect::new(0, 0, 80, 21)).unwrap();
}

#[test]
fn scrolling_in_both_directions_evicts_pages_without_losing_rows() {
    let data = (0..10000)
        .map(|i| format!("row {i:05}\n"))
        .collect::<String>();
    let mut window = fixture(data.as_bytes(), false);
    let mut pager = Pager::new(Text::default(), Some(1));
    page(&mut window, &mut pager);
    for (key, steps) in [
        ('f', (20..=9980).step_by(20).collect::<Vec<_>>()),
        ('b', (0..9980).step_by(20).rev().collect()),
    ] {
        for expected in steps {
            pager.handle(KeyCode::Char(key).into());
            page(&mut window, &mut pager);
            assert_eq!(
                pager.visible().next().unwrap().line.to_string(),
                format!("row {expected:05}")
            );
            assert!(window.cache.pages().len() <= 4);
        }
    }
}

#[test]
fn checkpointed_json_matches_whole_file_from_either_direction() {
    let item = r#"{"x":"{a,b} \" [\"] ☃ \\","nest":[1.00,true,{}]}"#;
    let data = format!(r#"{{"list":[{}]}}"#, vec![item; 1400].join(","));
    let expected = pretty::json(data.as_bytes(), 2).unwrap();
    let mut window = fixture(data.as_bytes(), false);
    window.cache.pretty = true;
    for back in [false, true] {
        let mut edge = Edge {
            offset: if back { window.cache.len } else { 0 },
            ..Edge::default()
        };
        let mut chunks = VecDeque::new();
        while edge.offset != if back { 0 } else { window.cache.len } {
            let (next, bytes) = window.cache.read(edge, back).unwrap();
            assert_ne!(next.offset, edge.offset);
            if back {
                chunks.push_front(pretty::fragment(&bytes, next.context, 2).unwrap());
            } else {
                chunks.push_back(pretty::fragment(&bytes, edge.context, 2).unwrap());
            }
            edge = next;
        }
        assert_eq!(edge.context, Context::default());
        let result = chunks.make_contiguous().concat();
        assert_eq!(result.iter().zip(&expected).position(|(a, b)| a != b), None);
        assert_eq!(result.len(), expected.len());
    }
}

#[test]
fn raw_and_pretty_jump_to_eof_then_follow_truncation() {
    let data = format!("[{}{{\"last\":true}}]", r#"{"first":1},"#.repeat(4000));
    let mut window = fixture(data.as_bytes(), false);
    let mut pager = Pager::new(Text::default(), None);
    page(&mut window, &mut pager);
    assert!(window.cache.pages().back().unwrap().end.offset < window.cache.len);
    pager.handle(KeyCode::Char('P').into());
    page(&mut window, &mut pager);
    assert_eq!(pager.rows[0].line.to_string(), "[");
    pager.handle(KeyCode::End.into());
    page(&mut window, &mut pager);
    assert!(
        pager
            .visible()
            .any(|r| r.line.to_string() == "    \"last\": true")
    );
    pager.handle(KeyCode::Home.into());
    page(&mut window, &mut pager);
    assert_eq!(pager.rows[0].line.to_string(), "[");
    pager.handle(KeyCode::Char('F').into());
    page(&mut window, &mut pager);
    window.cache.file().set_len(0).unwrap();
    page(&mut window, &mut pager);
    assert!(pager.rows.is_empty());
    window.cache.file().rewind().unwrap();
    window.cache.file().write_all(b"[42]").unwrap();
    page(&mut window, &mut pager);
    assert_eq!(pager.rows[1].line.to_string(), "  42");
}

#[test]
fn records_on_each_side_of_bad_data_are_independent() {
    let record = b"{\"a\":1}\nbroken\n[2]\n";
    let mut window = fixture(&record.repeat(1000), true);
    window.mode = ColorMode::Auto;
    let mut pager = Pager::new(Text::default(), None);
    pager.pretty = true;
    page(&mut window, &mut pager);
    let lines = pager
        .visible()
        .take(7)
        .map(|r| r.line.to_string())
        .collect::<Vec<_>>();
    assert_eq!(lines, ["{", "  \"a\": 1", "}", "broken", "[", "  2", "]"]);
    assert!(
        pager.document.lines[1]
            .spans
            .iter()
            .any(|s| s.style.fg.is_some())
    );
}

#[test]
fn appending_to_cached_tail_replaces_unfinished_record() {
    let mut window = fixture(b"[1]\n[2,", true);
    let mut pager = Pager::new(Text::default(), None);
    pager.pretty = true;
    page(&mut window, &mut pager);
    window.append(b"3]\n", &mut pager).unwrap();
    page(&mut window, &mut pager);
    assert_eq!(pager.rows.len(), 7);
    assert_eq!(pager.rows[5].line.to_string(), "  3");
}

#[test]
fn selection_survives_prepend_and_clears_when_evicted() {
    use crossterm::event::{
        KeyModifiers,
        MouseButton,
        MouseEvent,
        MouseEventKind,
    };
    let mut window = fixture(&b"abcdefghij\n".repeat(6000), false);
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.handle(KeyCode::End.into());
    page(&mut window, &mut pager);
    for (column, kind) in [
        (0, MouseEventKind::Down(MouseButton::Left)),
        (2, MouseEventKind::Up(MouseButton::Left)),
    ] {
        pager.mouse(
            MouseEvent {
                column,
                row: 0,
                kind,
                modifiers: KeyModifiers::NONE,
            },
            |_| panic!(),
        );
    }
    for i in 0..5 {
        pager.top = 0;
        page(&mut window, &mut pager);
        if i == 0 {
            assert!(pager.key(KeyCode::Char('c').into(), |s| {
                assert_eq!(s, "abc");
                Ok(())
            }));
        }
    }
    assert!(pager.selection.is_none());
}

#[test]
fn oversized_lines_in_chop_mode_still_fill_the_screen_from_the_end() {
    let mut window = fixture(&vec![b'x'; MAX_LINE * 6], false);
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.set_chop(true);
    pager.handle(KeyCode::End.into());
    window.sync(&mut pager, Rect::new(0, 0, 30, 5)).unwrap();
    assert_eq!(pager.visible().count(), 4);
    assert!(window.cache.pages().len() > 4);
}

#[test]
fn seams_avoid_escapes_and_keep_raw_json_line_context() {
    let data = format!(
        "[\"{}\\\"{}\",\n1]",
        "x".repeat(BLOCK - 4),
        "z".repeat(BLOCK - 4)
    );
    let mut window = fixture(data.as_bytes(), false);
    let (first, bytes) = window.cache.read(Edge::default(), false).unwrap();
    assert!(!bytes.ends_with(b"\\"));
    let (next, bytes) = window.cache.read(first, false).unwrap();
    assert!(!bytes.is_empty());
    let mut offset = data.find("\\\"").unwrap() as u64 + BLOCK as u64 + 1;
    while offset <= window.cache.len {
        let (prev, chunk) = window
            .cache
            .read(
                Edge {
                    offset,
                    ..Edge::default()
                },
                true,
            )
            .unwrap();
        assert!(prev.offset < offset);
        assert!(!chunk.is_empty());
        offset += 1;
    }
    assert!(next.offset > first.offset);
    let mut window = fixture(&b"[1,\n2]\n".repeat(2000), false);
    let (_, raw) = window.cache.read(Edge::default(), false).unwrap();
    assert!(raw.ends_with(b"\n"));
}

#[test]
fn invisible_blocks_and_escape_runs_still_make_progress() {
    let mut window = fixture(&b"\x1b[0m".repeat(BLOCK), false);
    let mut pager = Pager::new(Text::default(), Some(1));
    page(&mut window, &mut pager);
    assert!(!pager.rows.is_empty());

    let data = format!("[\"{}\"]", "\\\\".repeat(BLOCK));
    let mut window = fixture(data.as_bytes(), false);
    let (_, chunk) = window
        .cache
        .read(
            Edge {
                offset: window.cache.len - 2,
                ..Edge::default()
            },
            true,
        )
        .unwrap();
    assert_eq!(chunk.len(), BLOCK);
}

#[test]
fn giant_utf8_lines_are_bounded_and_lossless() {
    let input = "🌎☃".repeat(30000);
    let mut window = fixture(input.as_bytes(), false);
    for back in [true, false] {
        let mut edge = Edge {
            offset: if back { window.cache.len } else { 0 },
            ..Edge::default()
        };
        while edge.offset != if back { 0 } else { window.cache.len } {
            let (next, data) = window.cache.read(edge, back).unwrap();
            assert!(data.len() <= MAX_LINE);
            assert!(std::str::from_utf8(&data).is_ok());
            let i = next.offset.min(edge.offset) as usize;
            assert_eq!(data, input.as_bytes()[i..i + data.len()]);
            edge = next;
        }
    }
}

// Check both the size and the contents of the live cache. Raw mode must
// recover every byte in these single-line fixtures, even after a bad seek.
fn check_cache(window: &Window, pager: &Pager, input: &[u8]) {
    let first = window.cache.pages().front().unwrap().start;
    let mut edge = first;
    let mut lines = 0;
    for page in window.cache.pages() {
        assert_eq!(page.start, edge);
        assert!((1..=BLOCK as u64).contains(&(page.end.offset - edge.offset)));
        assert!(page.lines > 0);
        lines += page.lines;
        edge = page.end;
    }
    assert_eq!(lines, pager.document.lines.len());
    assert!(pager.visible().next().is_some());
    assert!(window.cache.pages().len() <= 4 + 3 * pager.capacity() as usize);
    let source = &input[first.offset as usize..edge.offset as usize];
    let text = pager
        .document
        .lines
        .iter()
        .map(ToString::to_string)
        .collect::<String>();
    if pager.pretty {
        // A broken string can change the interpretation of whitespace.
        let tokens = |b: &u8| !b.is_ascii_whitespace();
        assert!(
            text.bytes()
                .filter(tokens)
                .eq(source.iter().copied().filter(tokens))
        );
    } else {
        assert!(text.as_bytes() == source, "raw view changed the input");
    }
}

#[test]
fn damaged_boundaries_make_progress_and_preserve_bytes_in_both_directions() {
    // A comma just inside the block limit would normally end the page.
    let seam = BLOCK - 12;
    let record = format!("\"{}\",", "a".repeat(seam - 3));
    let original = format!("[{}0]", record.repeat(8));
    for back in [false, true] {
        let boundary = if back {
            original.len() - seam - 2
        } else {
            seam + 1
        };
        for at in boundary - 1..=boundary + 1 {
            for damage in [b"]}".as_slice(), b"\\\"", b"\"", b"[[[", b"\xff", b"\\\\\\"] {
                let mut bytes = original.as_bytes().to_vec();
                bytes[at..at + damage.len()].copy_from_slice(damage);
                let mut window = fixture(&bytes, false);
                window.cache.pretty = true;
                let mut edge = Edge {
                    offset: if back { window.cache.len } else { 0 },
                    ..Edge::default()
                };
                let target = if back { 0 } else { window.cache.len };
                for _ in 0..32 {
                    if edge.offset == target {
                        break;
                    }
                    let (next, chunk) = window.cache.read(edge, back).unwrap();
                    assert_eq!(next.offset.abs_diff(edge.offset), chunk.len() as u64);
                    assert!(next.offset.abs_diff(target) < edge.offset.abs_diff(target));
                    let start = edge.offset.min(next.offset) as usize;
                    assert_eq!(&bytes[start..start + chunk.len()], chunk);
                    // A bad delimiter may change depth, but checkpoints must
                    // still agree with a continuous scan from the same end.
                    let consumed = if back {
                        &bytes[next.offset as usize..]
                    } else {
                        &bytes[..next.offset as usize]
                    };
                    assert_eq!(next.context, Context::default().scan(consumed, back).0);
                    let context = if back { next.context } else { edge.context };
                    if let Some(formatted) = pretty::fragment(&chunk, context, 2) {
                        assert!(formatted.len() <= chunk.len() * 258 + 1);
                    }
                    edge = next;
                }
                assert_eq!(edge.offset, target, "stalled reading from {boundary}");
            }
        }
    }
}

#[test]
fn damaged_context_is_discarded_on_jump_and_file_replacement() {
    let data = format!(r#"{{"start":1,"broken":"{}"#, "a,{}[".repeat(60000));
    let mut window = fixture(data.as_bytes(), false);
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    page(&mut window, &mut pager);
    for _ in 0..8 {
        pager.top = pager.end();
        page(&mut window, &mut pager);
        check_cache(&window, &pager, data.as_bytes());
    }
    assert!(window.cache.pages().front().unwrap().start.offset > 0);
    for key in ['G', 'g', 'F'] {
        pager.handle(KeyCode::Char(key).into());
        page(&mut window, &mut pager);
        check_cache(&window, &pager, data.as_bytes());
        if key == 'g' {
            assert_eq!(window.cache.pages().front().unwrap().start, Edge::default());
            assert_eq!(pager.rows[1].line.to_string(), r#"  "start": 1,"#);
        } else {
            assert_eq!(
                window.cache.pages().back().unwrap().end,
                Edge {
                    offset: window.cache.len,
                    ..Edge::default()
                }
            );
        }
    }
    window.cache.file().set_len(0).unwrap();
    window.cache.file().rewind().unwrap();
    window
        .cache
        .file()
        .write_all(br#"{"restored":[42]}"#)
        .unwrap();
    page(&mut window, &mut pager);
    assert_eq!(pager.rows[2].line.to_string(), "    42");
}

mod generated {
    use super::*;
    use proptest::prelude::*;

    fn document(symbols: &[char], depth: usize, damage: &str, offset: usize) -> String {
        let mut value = symbols.iter().collect::<String>();
        value.push_str(&"x".repeat(128));
        let quoted = serde_json::to_string(&value).unwrap();
        let item = format!("{}{}{},", "[".repeat(depth), quoted, "]".repeat(depth));
        let mut data = format!(
            r#"{{"head":[{}0],"end":true}}"#,
            item.repeat(LIMIT as usize / item.len() + 1)
        );
        if !damage.is_empty() {
            let mut index = 1 + offset;
            while !data.is_char_boundary(index) {
                index += 1;
            }
            data.insert_str(index, damage);
            // A mutation inside a string can still be legal JSON.
            data.pop();
        }
        assert_eq!(
            serde_json::from_str::<&serde_json::value::RawValue>(&data).is_ok(),
            damage.is_empty()
        );
        data
    }

    fn exercise(data: &str, steps: &[(char, u16, u16)]) {
        let mut window = fixture(data.as_bytes(), false);
        let mut pager = Pager::new(Text::default(), Some(1));
        pager.pretty = true;
        page(&mut window, &mut pager);
        for &(key, w, h) in steps {
            pager.handle(KeyCode::Char(key).into());
            window.sync(&mut pager, Rect::new(0, 0, w, h)).unwrap();
            check_cache(&window, &pager, data.as_bytes());
        }

        if pager.pretty {
            pager.handle(KeyCode::Char('P').into());
        }
        for key in [KeyCode::End, KeyCode::Home] {
            pager.handle(key.into());
            page(&mut window, &mut pager);
            check_cache(&window, &pager, data.as_bytes());
            if key == KeyCode::End {
                assert_eq!(
                    window.cache.pages().back().unwrap().end.offset,
                    window.cache.len
                );
            } else {
                assert_eq!(window.cache.pages().front().unwrap().start.offset, 0);
            }
        }
    }

    fn steps() -> impl Strategy<Value = Vec<(char, u16, u16)>> {
        let key = prop::sample::select("gGjkfbJKPSdu".chars().collect::<Vec<_>>());
        prop::collection::vec((key, 24..120u16, 4..14u16), 3..10)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(12))]

        #[test]
        fn browsing_valid_and_damaged_files_keeps_raw_text_reachable(
            symbols in prop::collection::vec(prop::sample::select(
                vec!['界', 'é', '"', '\\', '[', ']', '{', '}', ',', ':', ' ', 'a']
            ), 1..40),
            depth in 0..8usize,
            damage in prop::sample::select(vec!["]", "}", "\\", "\"", "[}", "{]"]),
            offset in 0..BLOCK * 2,
            actions in steps(),
        ) {
            for mutation in ["", damage] {
                let data = document(&symbols, depth, mutation, offset);
                exercise(&data, &actions);
            }
        }
    }
}

#[test]
fn large_csv_keeps_quoted_records_together_from_either_end() {
    let row = "a,\"b\n\"\"c\"\"\"\r\n";
    let bytes = row.repeat(32000);
    let mut file = tempfile().unwrap();
    file.write_all(bytes.as_bytes()).unwrap();
    let settings = Settings {
        format: Format::Csv,
        indent: 4,
    };
    let mut window = Window::new(file, ColorMode::Never, Syntax::Off, settings).unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    for key in [KeyCode::Home, KeyCode::End] {
        pager.handle(key.into());
        page(&mut window, &mut pager);
        assert!(pager.formatted);
        assert!(
            pager
                .visible()
                .all(|r| r.line.to_string() == "a    b\\n\"c\"")
        );
        let page = window.current(&pager).unwrap();
        assert_eq!(page.start.offset as usize % row.len(), 0);
        assert_eq!(page.end.offset as usize % row.len(), 0);
    }
}

#[test]
fn patch_pages_carry_syntax_forward_and_recover_headers_after_a_jump() {
    let header = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -0,0 +1,900 @@\n";
    let data = format!("{header}{}", "+fn hello() {}\n".repeat(900));
    let mut file = tempfile().unwrap();
    file.write_all(data.as_bytes()).unwrap();
    let mut window = Window::new(file, ColorMode::Auto, Syntax::Off, Settings::default()).unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    page(&mut window, &mut pager);
    let first = pager.document.lines[4].clone();
    assert!(first.spans[1].style.fg.is_some());
    let edge = window.cache.pages().back().unwrap().end;
    window.load(edge, false, &mut pager).unwrap();
    assert_eq!(pager.document.lines.len(), 904);
    assert_eq!(pager.document.lines.last(), Some(&first));
    pager.handle(KeyCode::Char('G').into());
    page(&mut window, &mut pager);
    assert_eq!(pager.document.lines.last(), Some(&first));
}

#[test]
fn patch_jump_in_a_huge_hunk_keeps_change_colors_without_scanning_the_file() {
    let mut file = tempfile().unwrap();
    writeln!(file, "@@ -0,0 +1,30000 @@").unwrap();
    file.write_all("+hello world\n".repeat(30000).as_bytes())
        .unwrap();
    let mut window = Window::new(file, ColorMode::Diff, Syntax::Off, Settings::default()).unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.jump = Some(true);
    page(&mut window, &mut pager);
    assert!(window.cache.pages().front().unwrap().start.offset > LIMIT);
    assert!(
        pager
            .document
            .lines
            .iter()
            .all(|l| l.spans[0].style.bg.is_some())
    );
}

#[test]
fn table_maps_follow_page_boundaries_eviction_and_prepend() {
    use crossterm::event::{
        MouseButton::Left,
        MouseEvent,
        MouseEventKind::*,
    };
    let mut file = tempfile().unwrap();
    for i in 0..18000 {
        writeln!(file, "{i:05},\"x,y\"").unwrap();
    }
    let settings = Settings {
        format: Format::Csv,
        ..Default::default()
    };
    let mut window = Window::new(file, ColorMode::Auto, Syntax::Off, settings).unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    page(&mut window, &mut pager);
    for _ in 0..6 {
        let edge = window.cache.pages().back().unwrap().end;
        window.load(edge, false, &mut pager).unwrap();
    }
    let split = window.cache.pages().front().unwrap().lines;
    pager.top = split as isize - 1;
    for (kind, column, row) in [(Down(Left), 0, 0), (Up(Left), 12, 1)] {
        pager.mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: crossterm::event::KeyModifiers::NONE,
            },
            |_| unreachable!(),
        );
    }
    let mut result = String::new();
    pager.key(KeyCode::Char('c').into(), |s| {
        result = s.to_string();
        Ok(())
    });
    assert_eq!(
        result,
        format!("{:05},\"x,y\"\n{split:05},\"x,y\"", split - 1)
    );
    pager.top = pager.end();
    window.trim(&mut pager);
    assert!(window.cache.pages().front().unwrap().start.offset > 0);
    pager.top = 0;
    page(&mut window, &mut pager);

    for line in &pager.document.lines {
        assert_eq!(line.source.selected(0..5).unwrap(), &line.to_string()[..5]);
    }
}

#[test]
fn table_growth_keeps_selection_and_corrects_mixed_column_types() {
    use crossterm::event::{
        KeyModifiers,
        MouseButton::Left,
        MouseEvent,
        MouseEventKind::*,
    };
    let mut file = tempfile().unwrap();
    let data = format!("A,B,C\n{}longer,word,last\n", "x,1,\"keep\"\n".repeat(800));
    file.write_all(data.as_bytes()).unwrap();
    let settings = Settings {
        format: Format::Csv,
        ..Default::default()
    };
    let mut window = Window::new(file, ColorMode::Auto, Syntax::Off, settings).unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    page(&mut window, &mut pager);
    assert_eq!(pager.document.lines[1].to_string(), "x  1  keep");
    pager.start_search("keep".into(), false);
    pager.run_search(Some(&mut window), || Ok(false)).unwrap();
    pager.top = 0;
    for (kind, column) in [(Down(Left), 6), (Up(Left), 9)] {
        pager.mouse(
            MouseEvent {
                kind,
                column,
                row: 1,
                modifiers: KeyModifiers::NONE,
            },
            |_| unreachable!(),
        );
    }
    pager.top = 2;
    let edge = window.cache.pages().back().unwrap().end;
    window.load(edge, false, &mut pager).unwrap();
    assert_eq!(pager.top, 2);
    assert_eq!(pager.document.lines[1].to_string(), "x       1     keep");
    assert_eq!(pager.search.current.unwrap().byte, 14);
    let mut copied = String::new();
    pager.key(KeyCode::Char('c').into(), |s| {
        copied = s.to_string();
        Ok(())
    });
    assert_eq!(copied, "\"keep\"");
}

#[test]
fn tsv_open_at_end_uses_header_widths_and_resets_after_truncation() {
    let mut file = tempfile().unwrap();
    writeln!(file, "Seconds\tName").unwrap();
    file.write_all(&b"1\ta\n".repeat(70000)).unwrap();
    let settings = Settings {
        format: Format::Tsv,
        ..Default::default()
    };
    let mut window = Window::new(file, ColorMode::Auto, Syntax::Off, settings).unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    pager.following = true;
    page(&mut window, &mut pager);
    assert!(pager.visible().all(|r| r.line.to_string() == "      1  a"));
    window.cache.file().set_len(0).unwrap();
    window.cache.file().rewind().unwrap();
    window.cache.file().write_all(b"N\tName\n2\tb\n").unwrap();
    page(&mut window, &mut pager);
    assert_eq!(pager.document.lines[1].to_string(), "2  b");
}

fn growing_table(format: Format) -> Window {
    let delimiter = if format == Format::Csv { "," } else { "\t" };
    let mut file = tempfile().unwrap();
    for i in 0..500 {
        let mut fields = vec![
            format!("{i:04}"),
            "\"line one\nsecond \"\"line\"\"\"".into(),
        ];
        fields.extend((0..48).map(|n| (n + i % 10).to_string()));
        if i == 499 {
            fields[2] = "new mixed column".into();
        }
        writeln!(file, "{}", fields.join(delimiter)).unwrap();
    }
    Window::new(
        file,
        ColorMode::Auto,
        Syntax::Off,
        Settings { format, indent: 2 },
    )
    .unwrap()
}

#[test]
fn table_layout_changes_preserve_records_and_raw_toggle() {
    for format in [Format::Csv, Format::Tsv] {
        let mut window = growing_table(format);
        let mut pager = Pager::new(Text::default(), Some(1));
        pager.pretty = true;
        pager.set_chop(true);
        page(&mut window, &mut pager);
        let original = pager.document.lines[0]
            .source
            .selected(0..usize::MAX)
            .unwrap()
            .to_owned();
        assert!(original.contains("\"line one\nsecond \"\"line\"\"\""));
        while window.cache.pages().back().unwrap().end.offset < window.cache.len {
            window
                .load(window.cache.pages().back().unwrap().end, false, &mut pager)
                .unwrap();
        }
        assert_eq!(pager.document.lines.len(), 500);
        assert_eq!(
            pager.document.lines[0]
                .source
                .selected(0..usize::MAX)
                .unwrap(),
            original
        );
        assert_eq!(
            pager.document.lines[0].to_string().len(),
            pager.document.lines[499].to_string().len()
        );
        pager.pretty = false;
        page(&mut window, &mut pager);
        assert!(
            pager
                .document
                .lines
                .iter()
                .all(|l| l.source.header().is_none())
        );
        assert!(pager.document.lines[0].to_string().contains("\"line one"));
    }
}

#[test]
#[ignore = "run with make bench-table"]
fn benchmark_table() {
    use std::time::Instant;
    for format in [Format::Csv, Format::Tsv] {
        let mut window = growing_table(format);
        let mut initial = Vec::new();
        let mut growth = Vec::new();
        for _ in 0..21 {
            window.cache.clear();
            window.table = Default::default();
            let mut pager = Pager::new(Text::default(), Some(1));
            pager.pretty = true;
            pager.set_chop(true);
            let start = Instant::now();
            page(&mut window, &mut pager);
            initial.push(start.elapsed());
            while window.cache.pages().back().unwrap().end.offset < window.cache.len {
                let edge = window.cache.pages().back().unwrap().end;
                let start = Instant::now();
                window.load(edge, false, &mut pager).unwrap();
                if window.cache.pages().back().unwrap().end.offset == window.cache.len {
                    growth.push(start.elapsed());
                }
            }
            assert!(
                pager.document.lines[499]
                    .to_string()
                    .contains("new mixed column")
            );
        }
        for (name, mut samples) in [("first page", initial), ("width change", growth)] {
            samples.sort();
            println!(
                "{format:?} {name} p50 {:.3?} p95 {:.3?}",
                samples[10], samples[19]
            );
        }
    }
}

#[test]
fn explicit_syntax_realigns_only_mapped_pages() {
    let mut file = tempfile().unwrap();
    // Both long runs fill one read each. The middle page has inconsistent field counts.
    write!(
        file,
        "a,b\n{}bad!\n{}longer,word\n",
        "x,1\n".repeat(2046),
        "x,1\n".repeat(2045)
    )
    .unwrap();
    let mut window = Window::new(
        file,
        ColorMode::Auto,
        Syntax::Explicit(crate::syntax::language("json").unwrap()),
        Settings {
            format: Format::Csv,
            indent: 2,
        },
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    page(&mut window, &mut pager);
    while window.cache.pages().back().unwrap().end.offset < window.cache.len {
        let edge = window.cache.pages().back().unwrap().end;
        window.load(edge, false, &mut pager).unwrap();
    }
    let lines = &pager.document.lines;
    assert_eq!(lines[1].to_string(), "x       1");
    assert!(lines[1].spans.iter().any(|span| span.style.fg.is_some()));
    assert_eq!(lines[1].source.selected(0..usize::MAX), Some("x,1"));
    assert_eq!(lines[2047].to_string(), "bad!");
    assert_eq!(lines[2047].source, SourceMap::Identity);
    assert_eq!(lines.last().unwrap().to_string(), "longer  word");
}

#[test]
fn pan_stays_on_the_same_field_when_a_later_page_widens_the_first_column() {
    let mut file = tempfile().unwrap();
    write!(file, "A,B,C\n{}longer,2,last\n", "x,1,keep\n".repeat(1000)).unwrap();
    let mut window = Window::new(
        file,
        ColorMode::Auto,
        Syntax::Off,
        Settings {
            format: Format::Csv,
            ..Default::default()
        },
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    pager.set_chop(true);
    let area = Rect::new(0, 0, 6, 5);
    window.sync(&mut pager, area).unwrap();
    pager.handle(KeyCode::Right.into());
    pager.layout(area);
    assert_eq!(pager.left, 3);

    let edge = window.cache.pages().back().unwrap().end;
    window.load(edge, false, &mut pager).unwrap();
    pager.layout(area);
    assert_eq!(pager.left, 8);
    pager.handle(KeyCode::Left.into());
    assert_eq!(pager.left, 0);
}

#[test]
fn search_reaches_uncached_pages_wraps_and_preserves_the_view_on_failure() {
    let data = format!(
        "target A\n{}target B\n{}target C\n",
        "other\n".repeat(20000),
        "plain\n".repeat(20000)
    );
    let mut window = fixture(data.as_bytes(), false);
    let mut pager = Pager::new(Text::default(), Some(1));
    page(&mut window, &mut pager);
    pager.start_search("target".into(), false);
    for (reverse, expected) in [
        (false, "target A"),
        (false, "target B"),
        (false, "target C"),
        (false, "target A"),
        (true, "target C"),
        (true, "target B"),
    ] {
        pager.repeat_search(reverse);
        pager.run_search(Some(&mut window), || Ok(false)).unwrap();
        page(&mut window, &mut pager);
        let hit = pager.search.current.unwrap();
        assert_eq!(pager.document.lines[hit.line].to_string(), expected);
        assert!(pager.visible().any(|r| r.source == hit.line));
        assert!(window.cache.pages().len() <= 4);
    }
    let original = window.current(&pager).unwrap().start;
    for cancel in [false, true] {
        pager.start_search("missing".into(), true);
        pager.run_search(Some(&mut window), || Ok(cancel)).unwrap();
        assert_eq!(window.current(&pager).unwrap().start, original);
        assert_eq!(
            pager.notice.as_deref(),
            Some(if cancel {
                "Search canceled"
            } else {
                "Pattern not found"
            })
        );
    }
}

#[test]
fn search_reveals_offscreen_csv_fields() {
    let mut window = growing_table(Format::Csv);
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    pager.set_chop(true);
    let area = Rect::new(0, 0, 10, 6);
    window.sync(&mut pager, area).unwrap();
    pager.start_search("column".into(), false);
    pager.run_search(Some(&mut window), || Ok(false)).unwrap();
    window.sync(&mut pager, area).unwrap();
    let hit = pager.search.current.unwrap();
    let line = pager.document.lines[hit.line].to_string();
    assert!(line[hit.byte..].starts_with("column"));
    assert!(pager.left <= hit.byte && hit.byte < pager.left + 10);
}

#[test]
#[ignore = "run with make bench-table"]
fn benchmark_table_raw_backward() {
    use std::time::Instant;
    let mut file = tempfile().unwrap();
    let values = ",12345".repeat(96);
    for n in 0..5000 {
        writeln!(file, "{n},\"Orion, Nebula\",Calibration\tverified{values}").unwrap();
    }
    let mut window = Window::new(
        file,
        ColorMode::Auto,
        Syntax::File(crate::syntax::language("csv").unwrap()),
        Settings {
            format: Format::Csv,
            indent: 2,
        },
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), None);
    let area = Rect::new(0, 0, 223, 86);
    pager.pretty = true;
    pager.set_chop(true);
    window.sync(&mut pager, area).unwrap();
    for key in ['P', 'G'] {
        pager.handle(KeyCode::Char(key).into());
        window.sync(&mut pager, area).unwrap();
        pager.layout(area);
    }
    let mut samples = Vec::new();
    for _ in 0..21 {
        let previous = window.cache.pages().front().unwrap().start.offset;
        let start = Instant::now();
        pager.handle(KeyCode::Char('b').into());
        window.sync(&mut pager, area).unwrap();
        pager.layout(area);
        samples.push(start.elapsed());
        assert!(window.cache.pages().front().unwrap().start.offset < previous);
    }
    samples.sort();
    println!(
        "Raw CSV page back p50 {:.3?} p95 {:.3?}",
        samples[10], samples[19]
    );
}

#[test]
fn raw_csv_paging_retains_colors_and_records_when_moving_backward() {
    let mut file = tempfile().unwrap();
    for n in 0..1600 {
        writeln!(
            file,
            "row{n:04},\"a,b\",{},Calibration\tverified,\"a\"\"b\"",
            "x".repeat(160)
        )
        .unwrap();
    }
    let mut window = Window::new(
        file,
        ColorMode::Auto,
        Syntax::file(std::path::Path::new("data.csv")),
        Settings {
            format: Format::Csv,
            indent: 2,
        },
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.pretty = true;
    pager.set_chop(true);
    page(&mut window, &mut pager);
    for key in ['P', 'G'] {
        pager.handle(KeyCode::Char(key).into());
        page(&mut window, &mut pager);
    }
    for n in 1..=40 {
        pager.handle(KeyCode::Char('b').into());
        page(&mut window, &mut pager);
        let first = pager.visible().next().unwrap();
        assert!(
            first
                .line
                .to_string()
                .starts_with(&format!("row{:04},\"a,b\",", 1580 - 20 * n))
        );
        assert_eq!(
            first.line.spans[0].style.fg,
            Some(ratatui::style::Color::Indexed(6))
        );
        assert!(window.cache.pages().len() <= 4);
    }
}
