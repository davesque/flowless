use super::*;
use crate::decoder::{
    ColorMode,
    Decoder,
};

#[test]
fn patch_detection_ignores_commit_text_and_handles_colors() {
    assert!(is_patch(b"commit abc\n\ndiff --git a/x b/x"));
    assert!(is_patch(b"\x1b[1mdiff --git a/x b/x\x1b[m"));
    assert!(!is_patch(b"  example: diff --git a/x b/x"));
}

#[test]
fn git_header_offsets_respect_line_starts_and_ansi_prefixes() {
    let input = b"commit \xff\r\n+diff --git fake\r\x1b[1m\x1b[36mdiff --git a/old b/old\x1b[m\n-diff --git fake\ndiff --git a/end b/end\n diff --git fake";
    let mut headers = git_header_offsets(input);
    assert!(input[headers.next().unwrap()..].starts_with(b"\x1b[1m"));
    assert!(input[headers.next_back().unwrap()..].starts_with(b"diff --git a/end"));
    assert_eq!(headers.next(), None);
    assert!(!is_patch(
        b"-- diff --git a/b b/b\n\x1b[32m+diff --git a/x b/x"
    ));
}

#[test]
fn patch_preserves_markers_and_highlights_both_sides() {
    let patch = "diff --git a/demo.rs b/demo.rs\n--- a/demo.rs\n+++ b/demo.rs\n@@ -1 +1 @@\n-fn before() {}\n+fn after() {}\n";
    let text = Patch::default().page(patch);
    assert_eq!(text.to_string(), patch.trim_end());
    let removed = &text.lines[4];
    let added = &text.lines[5];
    assert_ne!(removed.spans[0].style.bg, added.spans[0].style.bg);
    for line in [removed, added] {
        let keyword = line.spans.iter().find(|s| s.content == "fn").unwrap();
        let name = line
            .spans
            .iter()
            .find(|s| matches!(s.content.as_ref(), "before" | "after"))
            .unwrap();
        assert_ne!(keyword.style.fg, name.style.fg);
        assert_ne!(keyword.style.bg, name.style.bg);
        assert_eq!(keyword.style.bg, line.spans[0].style.bg);
    }
}

#[test]
fn patch_stream_matches_one_read_across_color_unicode_and_crlf_boundaries() {
    let data="commit 123\r\n\x1b[1mdiff --git a/x b/x\x1b[m\r\n--- a/x\r\n+++ b/x\r\n@@ -1,3 +1,3 @@\r\n first\r\n-\x1b[31m🍎 red\x1b[m\r\n-abc\r\n+🍐 green\r\n+xyz".as_bytes();
    let expected = Decoder::default().refresh(data).unwrap().unwrap().text;
    for mode in [ColorMode::Auto, ColorMode::Diff] {
        let mut decoder = Decoder::new(mode);
        let mut text = Text::default();
        for end in 1..=data.len() {
            let update = decoder.refresh(&data[..end]).unwrap().unwrap();
            assert!(update.from_line <= text.lines.len());
            text.lines.truncate(update.from_line);
            text.lines.extend(update.text.as_text().lines);
        }
        assert_eq!(text, expected.as_text());
    }
}

#[test]
fn patch_tracks_counts_and_quoted_paths_across_files() {
    use Record::*;
    let mut parser = Parser::default();
    assert_eq!(parser.record("--- \"a/two words.rs\""), File);
    assert_eq!(parser.old.unwrap().name, "Rust");
    assert_eq!(parser.record("+++ b/x.py\tdate"), File);
    assert_eq!(parser.new.unwrap().name, "Python");
    assert_eq!(parser.record("@@ -1,2 +4,2 @@ name"), Hunk);
    assert_eq!(parser.record("--- removed"), Removed);
    assert_eq!(parser.record("\\ No newline at end of file"), Other);
    assert_eq!(parser.record("+++ added"), Added);
    assert_eq!(parser.record(" unchanged"), Context);
    assert_eq!(parser.record("--- /dev/null"), File);
    assert!(parser.old.is_none() && parser.new.is_none());
    assert_eq!(parser.record("@@ -0,0 +1 @@"), Hunk);
    assert_eq!(parser.record("+new file"), Added);
    assert_eq!(parser.record("+outside"), Other);
    assert_eq!(parser.record("@@ -bad +1 @@"), Other);
    assert_eq!(parser.record("Binary files a/x and b/x differ"), Other);
}

#[test]
fn patch_keeps_old_and_new_multiline_scopes_independent() {
    let text=Patch::default().page("--- a/x.rs\n+++ b/x.rs\n@@ -1,3 +1,3 @@\n-/*\n+//\n shared\n-fn old() {}\n+fn new() {}\n@@ -30 +30 @@\n-fn old() {}\n+fn new() {}");
    let keyword = |index: usize| text.lines[index].spans[1].style.fg;
    assert_ne!(keyword(6), keyword(7));
    assert_eq!(keyword(9), keyword(7));
}

#[test]
fn patch_emphasizes_separate_edits_and_preserves_unicode_and_blank_lines() {
    let data = "@@ -1,3 +1,4 @@\n-café and 🦀\n-\n-old\n+tea and 🌱\n+insert\n+\n+extra\n";
    let text = Patch::default().page(data);
    assert_eq!(text.to_string(), data.trim_end());
    for line in [&text.lines[1], &text.lines[4]] {
        let spans = &line.spans;
        assert_ne!(spans[0].style.bg, spans[1].style.bg);
        assert_eq!(spans[0].style.bg, spans[2].style.bg);
        assert_ne!(spans[0].style.bg, spans.last().unwrap().style.bg);
    }
}

#[test]
fn patch_bounds_comparison_work_for_wide_lines_and_large_runs() {
    let data = format!(
        "@@ -1,66 +1 @@\n{}+replacement\n@@ -90 +31 @@\n-{}\n+b\n",
        "-a\n".repeat(66),
        "word ".repeat(200)
    );
    let text = Patch::default().page(&data);
    assert_eq!(text.to_string(), data.trim_end());
    for line in [&text.lines[67], text.lines.last().unwrap()] {
        assert_eq!(line.spans[1].style.bg, line.spans[0].style.bg);
    }
}

#[test]
fn patch_starts_a_fresh_pair_after_a_short_replacement() {
    let text = Patch::default().page("@@ -1,3 +1,2 @@\n-one\n-two\n+first\n-three\n+third\n");
    assert_eq!(
        text.lines[2].spans[1].style.bg,
        text.lines[2].spans[0].style.bg
    );
    assert_ne!(
        text.lines[4].spans[1].style.bg,
        text.lines[4].spans[0].style.bg
    );
}
