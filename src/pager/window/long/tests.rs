use super::*;
use crate::{
    pager::KeyCode,
    pretty::Format,
};
use ratatui::{
    style::Color,
    text::Text,
};
use std::io::Write;

fn open(bytes: &[u8], chop: bool) -> (Window, Pager) {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(bytes).unwrap();
    let mut window = Window::new(
        file,
        ColorMode::Auto,
        Format::Json.syntax(),
        Settings::default(),
    )
    .unwrap();
    let mut pager = Pager::new(Text::default(), Some(1));
    pager.set_chop(chop);
    window.sync(&mut pager, Rect::new(0, 0, 80, 12)).unwrap();
    (window, pager)
}

fn keys(window: &mut Window, pager: &mut Pager, input: &str) {
    for key in input.chars() {
        pager.handle(KeyCode::Char(key).into());
        window.sync(pager, Rect::new(0, 0, 80, 12)).unwrap();
    }
}

fn search(window: &mut Window, pager: &mut Pager, needle: &str, back: bool) {
    pager.start_search(needle.into(), back);
    pager.run_search(Some(window), || Ok(false)).unwrap();
    window.sync(pager, Rect::new(0, 0, 80, 12)).unwrap();
    let hit = pager.search.current.expect("expected a search result");
    let displayed = pager.document.lines[hit.line].to_string();
    assert!(displayed[hit.byte..].starts_with(needle));
}

#[test]
fn search_reconstructs_string_state_in_the_middle_of_a_raw_line() {
    let data = format!(
        r#"{{"foo":"{}needle{}"}}"#,
        "x".repeat(2 * MAX_LINE),
        "y".repeat(3 * MAX_LINE)
    );
    for back in [false, true] {
        let (mut window, mut pager) = open(data.as_bytes(), true);
        if back {
            keys(&mut window, &mut pager, "$");
        }
        search(&mut window, &mut pager, "needle", back);
        let line = &pager.document.lines[0];
        let SourceMap::Long(info) = &line.source else {
            panic!()
        };
        assert!(info.quoted);
        assert_eq!(line.spans[0].style.fg, Some(Color::Indexed(2)));
    }
}

#[test]
fn lossy_utf8_before_a_search_hit_keeps_it_on_a_character_boundary() {
    let mut data = vec![b'x'; 5 * MAX_LINE];
    data[0] = 0xff;
    data[100_000..100_003].copy_from_slice("界".as_bytes());
    let (mut window, mut pager) = open(&data, false);
    search(&mut window, &mut pager, "界", false);
}

#[test]
fn toggling_pretty_in_a_multiline_array_preserves_depth_across_oversized_records() {
    let data = format!(
        "[\n\"{}\",\n{}0\n]",
        "x".repeat(5 * MAX_LINE),
        "1,\n".repeat(7000)
    );
    let (mut window, mut pager) = open(data.as_bytes(), true);
    keys(&mut window, &mut pager, "jjP");
    assert!(pager.formatted);
    assert_eq!(pager.visible().next().unwrap().line.to_string(), "  1,");
    keys(&mut window, &mut pager, "PP");
    assert_eq!(pager.visible().next().unwrap().line.to_string(), "  1,");
}

#[test]
fn resizing_keeps_the_first_visible_character_on_the_top_row() {
    let data = format!(r#"["{}"]"#, "界".repeat(140_000));
    let (mut window, mut pager) = open(data.as_bytes(), false);
    window.sync(&mut pager, Rect::new(0, 0, 41, 12)).unwrap();
    pager.top = 500;
    window.sync(&mut pager, Rect::new(0, 0, 41, 12)).unwrap();
    let old = pager
        .visible_bytes(pager.visible().next().unwrap())
        .unwrap();
    window.sync(&mut pager, Rect::new(0, 0, 80, 12)).unwrap();
    let new = pager
        .visible_bytes(pager.visible().next().unwrap())
        .unwrap();
    assert!(new.contains(&old.start), "{old:?} -> {new:?}");
}

#[test]
fn wrapped_byte_ranges_count_a_tab_once() {
    let mut data = vec![b'x'; MAX_LINE * 5];
    data[0] = b'\t';
    let (_, pager) = open(&data, false);
    let mut rows = pager.visible();
    let first = pager.visible_bytes(rows.next().unwrap()).unwrap();
    let next = pager.visible_bytes(rows.next().unwrap()).unwrap();
    assert_eq!(first, 0..77);
    assert_eq!(first.end, next.start);
}

#[test]
fn escapes_at_either_slice_edge_preserve_json_colors() {
    let run = format!("{}u0041", "\\".repeat(11));
    for escape in [r#"\""#, r"\u0041", r"\\", &run] {
        for split in 1..escape.len() {
            let data = format!(
                r#"["{}{escape}{}{escape}{}"]"#,
                "a".repeat(MAX_LINE - 2 - split),
                "y".repeat(MAX_LINE * 3),
                "z".repeat(MAX_LINE - 2 - (escape.len() - split))
            );
            let (mut window, mut pager) = open(data.as_bytes(), false);
            for jump in ["g", "G"] {
                keys(&mut window, &mut pager, jump);
                let row = &pager.document.lines[0];
                let SourceMap::Long(info) = &row.source else {
                    panic!()
                };
                assert!(row.to_string() == data[info.part.start as usize..info.part.end as usize]);
                for span in row.spans.iter().filter(|s| s.content.contains("u0041")) {
                    assert_eq!(
                        span.style.fg,
                        Some(Color::Indexed(6)),
                        "escape {jump} {escape} at {split}"
                    );
                }
                let sample = if jump == "g" { "aaaa" } else { "zzzz" };
                let text = row
                    .spans
                    .iter()
                    .find(|s| s.content.contains(sample))
                    .unwrap();
                assert_eq!(
                    text.style.fg,
                    Some(Color::Indexed(2)),
                    "{jump} {escape} at {split}"
                );
            }
        }
    }
}

#[test]
fn colored_search_counts_the_hidden_ansi_bytes_once() {
    let mut data = "x".repeat(2 * MAX_LINE);
    data.push_str("\x1b[31m界mark\x1b[0m");
    data.push_str(&"y".repeat(3 * MAX_LINE));
    let (mut window, mut pager) = open(data.as_bytes(), true);
    search(&mut window, &mut pager, "界mark", false);
    let row = pager.visible().next().unwrap();
    assert_eq!(
        pager.visible_bytes(row).unwrap().start as usize,
        data.find('界').unwrap()
    );
}

#[test]
fn wrapped_pages_never_drop_or_repeat_bytes_while_reversing_direction() {
    let data = format!(r#"["{}"]"#, r#"a界 🌎 é \"[]"#.repeat(84_000));
    let (mut window, mut pager) = open(data.as_bytes(), false);
    let area = Rect::new(0, 0, 241, 64);
    for (jump, direction, reverse) in [('g', 'f', 'b'), ('G', 'b', 'f')] {
        pager.handle(KeyCode::Char(jump).into());
        window.sync(&mut pager, area).unwrap();
        let mut previous = if jump == 'g' { 0 } else { data.len() as u64 };
        let mut movement = direction;
        for (n, key) in std::iter::repeat_n(direction, 65)
            .chain(std::iter::repeat_n(reverse, 40))
            .enumerate()
        {
            let start = pager
                .visible_bytes(pager.visible().next().unwrap())
                .unwrap()
                .start;
            let end = pager
                .visible_bytes(pager.visible().last().unwrap())
                .unwrap()
                .end;
            let actual = pager
                .visible()
                .map(|r| r.line.to_string())
                .collect::<String>();
            assert!(
                actual == data[start as usize..end as usize],
                "text {jump} {n}"
            );
            assert_eq!(
                if movement == 'f' { start } else { end },
                previous,
                "page {jump} {n}"
            );
            movement = key;
            previous = if key == 'f' { end } else { start };
            pager.handle(KeyCode::Char(key).into());
            window.sync(&mut pager, area).unwrap();
        }
    }
}

#[test]
fn paged_json_matches_whole_formatting_with_adjacent_long_strings() {
    let items = [
        BLOCK - 1,
        BLOCK,
        MAX_LINE - 1,
        MAX_LINE,
        MAX_LINE + 1,
        3 * MAX_LINE,
        17 * MAX_LINE,
    ]
    .into_iter()
    .map(|n| {
        format!(
            r#"{{"nested":["{}","{}"]}}"#,
            "界".repeat(n / 3),
            r#"x\u0041,[]\"\\"#.repeat(n / 14)
        )
    })
    .collect::<Vec<_>>();
    let data = format!("[{}]", items.join(",\r\n"));
    let expected = pretty::json(data.as_bytes(), 2).unwrap();
    for back in [false, true] {
        let (mut window, _) = open(data.as_bytes(), false);
        window.cache.clear();
        window.cache.pretty = true;
        let mut edge = Edge {
            offset: if back { window.cache.len } else { 0 },
            ..Default::default()
        };
        let limit = if back { 0 } else { window.cache.len };
        let mut pages = std::collections::VecDeque::new();
        while edge.offset != limit {
            let (page, lines) = window
                .read_page(edge, back, limit, true, &mut Default::default())
                .unwrap();
            assert!(page.formatted);
            let mut text = Vec::new();
            for line in lines.lines {
                if let SourceMap::Long(mut long) = line.source {
                    text.extend(
                        long.load(window.cache.storage(), long.full.clone())
                            .unwrap(),
                    );
                } else {
                    text.extend(line.content.to_string().as_bytes());
                }
                text.push(b'\n');
            }
            if back {
                pages.push_front(text);
                edge = page.start;
            } else {
                pages.push_back(text);
                edge = page.end;
            }
        }
        let actual = pages.make_contiguous().concat();
        let first_difference = actual.iter().zip(&expected).position(|(a, b)| a != b);
        assert!(
            actual == expected,
            "back={back} first difference {first_difference:?}, lengths {} vs {}",
            actual.len(),
            expected.len()
        );
    }
}
