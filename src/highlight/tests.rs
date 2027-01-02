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
fn patch_word_colors_keep_syntax_and_headers_across_reads() {
    let header = "\x1b[1mdiff --git a/x.rs b/x.rs\x1b[m\n--- a/x.rs\n+++ b/x.rs\n\x1b[36m@@ -1,2 +1,2 @@\x1b[m\n";
    let edit = "\tfn \x1b[31mold\x1b[m\x1b[32mnew\x1b[m() { /* café */ }\x1b[m\n";
    let input = format!(
        "{header}{edit}\x1b[32mfn extra() {{}}\x1b[m\n{header}\x1b[31m-old\x1b[m\n\x1b[32m+new\x1b[m\n"
    );
    let expected = Patch::default().page(&input);
    assert_eq!(expected.lines[0], expected.lines[6]);
    assert!(expected.lines[0].style.bg.is_some());
    let line = &expected.lines[4];
    assert_eq!(line.to_string(), "\tfn oldnew() { /* café */ }");
    let style = |word: &str| line.spans.iter().find(|s| s.content == word).unwrap().style;
    assert_ne!(style("fn").fg, style("old").fg);
    assert_eq!(style("old").fg, style("new").fg);
    assert_eq!(style("old").bg, Some(Color::Rgb(86, 42, 48)));
    assert_eq!(style("new").bg, Some(Color::Rgb(31, 73, 52)));
    assert_eq!(style("fn").bg, None);
    assert_eq!(expected.lines[5].spans[0].style.bg, style("new").bg);
    assert_eq!(expected.lines[10].spans[0].content, "-");
    assert_eq!(expected.lines[11].spans[0].content, "+");
    let mut decoder = Decoder::default();
    let mut text = Text::default();
    for end in 1..=input.len() {
        let update = decoder.refresh(&input.as_bytes()[..end]).unwrap().unwrap();
        text.lines.truncate(update.from_line);
        text.lines.extend(update.text.as_text().lines);
    }
    assert_eq!(text, expected);
}

#[test]
fn patch_groups_word_markers_across_lines_reads_and_pages() {
    let header = "diff --git a/x b/x\n@@ -1,3 +1,3 @@\n";
    let first = "prefix \x1b[31m[-old-]\x1b[m\n";
    let middle = "\x1b[31m[-more-]\x1b[m\x1b[32m{+new+}\x1b[m\n";
    let last = "\x1b[32m{+  next+}\x1b[m\n\x1b[32m{+end+}\x1b[m suffix\n";
    let input = format!("{header}{first}{middle}{last}");
    let expected = Patch::default().page(&input);
    assert_eq!(
        expected.to_string(),
        format!("{header}prefix [-old\nmore-]{{+new\n  next\nend+}} suffix")
    );
    assert_eq!(expected.lines[4].spans[0].style.bg, Some(words::ADDED));
    let prefix = format!("{header}{first}{middle}");
    let mut patch = Patch::default();
    let mut pages = patch.page(&prefix);
    patch.finish_page(&mut pages, last);
    let tail = patch.page(last);
    assert_eq!(Patch::resume(&prefix, false).page(last), tail);
    pages.lines.extend(tail.lines);
    assert_eq!(pages, expected);
    let mut decoder = Decoder::default();
    let mut text = Text::default();
    for end in 1..=input.len() {
        let update = decoder.refresh(&input.as_bytes()[..end]).unwrap().unwrap();
        text.lines.truncate(update.from_line);
        text.lines.extend(update.text.as_text().lines);
    }
    assert_eq!(text, expected);
}

#[test]
fn patch_does_not_join_literal_or_incomplete_markers() {
    let header = "@@ -1 +1,2 @@\n";
    for next in [
        "{+literal+}",
        "\x1b[32m{+unfinished\x1b[m",
        "\x1b[31m{+wrong color+}\x1b[m",
        "\x1b[32m{+next+}\x1b[m",
    ] {
        let prefix = format!("{header}\x1b[32m{{+first+}}\x1b[m\n");
        let mut state = Patch::default();
        let mut page = state.page(&prefix);
        state.finish_page(&mut page, next);
        page.lines.extend(state.page(next).lines);
        let whole = Patch::default().page(&format!("{prefix}{next}"));
        assert_eq!(page, whole);
        let joined = next.contains("next");
        assert_eq!(whole.lines[1].to_string().ends_with("+}"), !joined);
        assert_eq!(whole.lines[2].to_string().starts_with("{+"), !joined);
    }
}

#[test]
fn patch_keeps_separate_regions_around_context_and_blank_lines() {
    let input = "@@ -1 +1,5 @@\n\x1b[32m{+one+}\x1b[m\n\n\x1b[32m{+two+}\x1b[m\n  \x1b[32m{+three+}\x1b[m\n\x1b[31m[-four-]\x1b[m\n";
    assert_eq!(
        Patch::default().page(input).to_string(),
        "@@ -1 +1,5 @@\n{+one+}\n\n{+two+}\n  {+three+}\n[-four-]"
    );
}

#[test]
fn patch_word_markers_keep_rust_syntax_outside_the_delimiters() {
    let input =
        "--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\nfn \x1b[31m[-old-]\x1b[m\x1b[32m{+new+}\x1b[m() {}\n";
    let text = Patch::default().page(input);
    let line = &text.lines[3];
    assert_eq!(line.to_string(), "fn [-old-]{+new+}() {}");
    let style = |word: &str| line.spans.iter().find(|s| s.content == word).unwrap().style;
    for (open, name, close, bg) in [
        ("[-", "old", "-]", words::REMOVED),
        ("{+", "new", "+}", words::ADDED),
    ] {
        assert_eq!(style(open).bg, Some(bg));
        assert_eq!(style(name).bg, Some(bg));
        assert_eq!(style(close).bg, Some(bg));
        assert_ne!(style(name).fg, style("fn").fg);
        assert_ne!(style(name).fg, style(open).fg);
    }
}

#[test]
fn patch_word_hunk_without_ansi_keeps_syntax_after_crlf_and_jumps() {
    let prefix =
        "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,3 +1,3 @@\n//! Example\r\n\r\n";
    let body = "fn example() {}\r\n";
    let expected = Source::new(crate::syntax::language("rs").unwrap()).line(body.trim_end());
    let text = Patch::default().page(&format!("{prefix}{body}"));
    assert_eq!(text.lines[6], expected);
    assert_eq!(Patch::resume(prefix, false).page(body).lines[0], expected);
}

#[test]
fn patch_word_colors_distinguish_list_items_from_line_markers() {
    let text = Patch::default().page("@@ -1 +1 @@\n- item \x1b[32madded\x1b[m\n");
    assert_eq!(text.lines[1].spans[0].style.bg, None);
    assert_eq!(text.lines[1].spans[1].style.bg, Some(words::ADDED));
}

#[test]
fn patch_word_colors_resume_after_reflow_and_blank_lines() {
    let prefix = "diff --git a/x b/x\n@@ -1,4 +1,3 @@\nfirst\x1b[m\n\n\x1b[31mold\x1b[m\n";
    let mut patch = Patch::resume(prefix, false);
    let line = patch.page("  \x1b[32m🦀\x1b[m tail\n");
    assert_eq!(line.to_string(), "  🦀 tail");
    assert_eq!(
        line.lines[0].spans[1].style.bg,
        Some(Color::Rgb(31, 73, 52))
    );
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
