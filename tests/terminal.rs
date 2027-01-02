#![cfg(unix)]

use pty_process::{
    Size,
    blocking::{
        self,
        Command,
        Pty,
    },
};
use rustix::fs::{
    OFlags,
    fcntl_getfl,
    fcntl_setfl,
};
use std::{
    fs,
    io::{
        self,
        Read,
        Write,
    },
    os::unix::fs::PermissionsExt,
    process::{
        Child,
        Stdio,
    },
    thread,
    time::{
        Duration,
        Instant,
    },
};
use tempfile::{
    NamedTempFile,
    tempdir,
};
use vt100::{
    Color,
    Parser,
};

const ROWS: u16 = 9;

fn flowless() -> Command {
    Command::new(env!("CARGO_BIN_EXE_flowless"))
        .env("TERM", "xterm-256color")
        .env_remove("NO_COLOR")
}

struct Terminal {
    child: Child,
    pty: Pty,
    parser: Parser,
    output: Vec<u8>,
}

impl Terminal {
    fn start(command: Command) -> Self {
        Self::sized(command, ROWS, 100)
    }

    fn sized(command: Command, rows: u16, columns: u16) -> Self {
        let (pty, pts) = blocking::open().unwrap();
        fcntl_setfl(&pty, fcntl_getfl(&pty).unwrap() | OFlags::NONBLOCK).unwrap();
        pty.resize(Size::new(rows, columns)).unwrap();
        Self {
            child: command.spawn(pts).unwrap(),
            pty,
            parser: Parser::new(rows.try_into().unwrap(), columns.try_into().unwrap(), 0),
            output: Vec::new(),
        }
    }

    fn resize(&mut self, width: u16) {
        self.parser
            .set_size(ROWS.try_into().unwrap(), width.try_into().unwrap());
        self.pty.resize(Size::new(ROWS, width)).unwrap();
    }

    fn key(&mut self, key: u8) {
        self.pty.write_all(&[key]).unwrap();
    }

    // Read incremental terminal updates until the expected screen or process exit.
    fn wait(&mut self, expected: Option<&str>) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut buf = [0; 8192];
        loop {
            assert!(
                Instant::now() < deadline,
                "waiting for {expected:?}, screen: {}",
                self.parser.screen().contents()
            );
            match self.pty.read(&mut buf) {
                Ok(n) if n > 0 => {
                    self.parser.process(&buf[..n]);
                    self.output.extend_from_slice(&buf[..n]);
                    if expected.is_some_and(|s| self.parser.screen().contents().contains(s)) {
                        return;
                    }
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                // Linux reports EIO on the master after the slave closes.
                Err(e) if e.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {}
                Ok(_) => {}
                Err(e) => panic!("reading terminal: {e}"),
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(
                    expected.is_none(),
                    "exited {status} waiting for {expected:?}: {}",
                    String::from_utf8_lossy(&self.output)
                );
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn expect(&mut self, text: &str) {
        self.wait(Some(text));
    }

    fn finish(mut self) -> String {
        self.wait(None);
        let output = String::from_utf8_lossy(&self.output).into_owned();
        assert!(self.child.wait().unwrap().success(), "{output}");
        assert!(
            output.contains("\x1b[?1049h") && !self.parser.screen().alternate_screen(),
            "{output}"
        );
        output
    }

    fn quit(mut self) {
        self.key(b'q');
        self.finish();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn keys_and_resize_reflow_the_screen() {
    let mut file = NamedTempFile::new().unwrap();
    for n in 1..=100 {
        writeln!(file, "row{n:03}").unwrap();
    }
    let mut term = Terminal::start(flowless().arg(file.path()));
    term.expect("lines 1–8/100   1 pane");
    term.resize(200);
    term.expect("lines 1–24/100   3 panes");
    term.key(b'K');
    term.expect("lines 1–23/100");
    assert_eq!(term.parser.screen().cell(0, 0).unwrap().contents(), "~");
    term.key(b'G');
    term.expect("lines 77–100/100");
    term.key(b'E');
    term.expect("lines 82–100/100");
    term.resize(130);
    term.expect("lines 82–97/100   2 panes");
    term.quit();
}

#[test]
fn ctrl_c_keeps_browsing_and_uppercase_q_quits() {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(&b"row\n".repeat(20)).unwrap();
    let mut term = Terminal::start(flowless().arg(file.path()));
    term.expect("lines 1–8/20");
    term.key(3);
    term.key(b'j');
    term.expect("lines 2–9/20");
    term.key(b'Q');
    term.finish();
}

#[test]
fn pane_commands_preserve_position_and_restore_auto_sizing() {
    let mut file = NamedTempFile::new().unwrap();
    for n in 1..=100 {
        writeln!(file, "row{n:03}").unwrap();
    }
    let mut term = Terminal::start(flowless().args(["-n", "1"]).arg(file.path()));
    term.expect("lines 1–8/100   1 pane");
    term.key(b'f');
    term.expect("lines 9–16/100");
    term.pty.write_all(b":p\t2\r").unwrap();
    term.expect("lines 9–24/100   2 panes");
    term.resize(200);
    term.pty.write_all(b":panes a\t").unwrap();
    term.expect(":panes auto");
    term.key(b'\r');
    term.expect("lines 9–32/100   3 panes");
    term.resize(100);
    term.expect("lines 9–16/100   1 pane");
    term.quit();
}

#[test]
fn follow_pauses_catches_up_and_handles_truncation() {
    let mut file = NamedTempFile::new().unwrap();
    let mut term = Terminal::start(flowless().arg("+F").arg(file.path()));
    term.expect("FOLLOW");
    writeln!(file, "alpha").unwrap();
    term.expect("alpha");
    term.key(3);
    term.expect("\n  lines 1–");
    writeln!(file, "bravo").unwrap();
    term.key(b'F');
    term.expect("bravo");
    fs::write(file.path(), "new\n").unwrap();
    term.expect("new");
    term.key(24);
    term.expect("\n  lines 1–");
    assert!(!term.parser.screen().contents().contains("bravo"));
    term.quit();
}

#[test]
fn keyboard_works_while_stdin_is_open() {
    let mut term = Terminal::start(flowless().arg("-F").stdin(Stdio::piped()));
    let mut pipe = term.child.stdin.take().unwrap();
    term.expect("FOLLOW");
    pipe.write_all(b"hello\n\x1b[3").unwrap();
    term.expect("hello");
    term.key(3);
    term.expect("\n  lines 1–");
    pipe.write_all(b"1mthere\x1b[0m\n").unwrap();
    term.expect("there");
    assert_ne!(
        term.parser.screen().cell(1, 0).unwrap().fgcolor(),
        Color::Default
    );
    term.quit();
}

#[test]
fn file_syntax_and_color_overrides_render_in_the_terminal() {
    let file = NamedTempFile::with_suffix(".rs").unwrap();
    fs::write(file.path(), "fn main() {}\n").unwrap();
    for (flags, colored) in [
        (&[][..], true),
        (&["-R"][..], false),
        (&["--no-color"][..], false),
    ] {
        let mut term = Terminal::start(flowless().args(flags).arg(file.path()));
        term.expect("\n  lines 1–");
        let screen = term.parser.screen();
        assert!(screen.contents().contains("fn main() {}"));
        assert_eq!(
            screen.contents().lines().last().unwrap().trim(),
            "lines 1–1/1   1 pane   :h help"
        );
        assert_eq!(
            screen.cell(0, 3).unwrap().fgcolor() != Color::Default,
            colored
        );
        term.quit();
    }
}

#[test]
fn empty_pipe_and_empty_device_exit_cleanly() {
    let mut term = Terminal::start(flowless().stdin(Stdio::piped()));
    drop(term.child.stdin.take());
    term.finish();
    Terminal::start(flowless().arg("/dev/null")).finish();
}

#[test]
fn piped_syntax_is_opt_in() {
    for (flags, colored) in [
        (&[][..], false),
        (&["--detect-syntax"][..], true),
        (&["-l", "rust"][..], true),
    ] {
        let mut term = Terminal::start(flowless().args(flags).stdin(Stdio::piped()));
        term.child
            .stdin
            .take()
            .unwrap()
            .write_all(b"fn main() {}\n")
            .unwrap();
        term.expect("fn main() {}");
        assert_eq!(
            term.parser.screen().cell(0, 3).unwrap().fgcolor() != Color::Default,
            colored
        );
        term.quit();
    }
}

#[test]
fn piped_language_list_toggles_between_raw_tsv_and_a_styled_table() {
    let languages = std::process::Command::new(env!("CARGO_BIN_EXE_flowless"))
        .arg("--list-languages")
        .output()
        .unwrap();
    assert!(languages.status.success());
    let mut term = Terminal::start(flowless().args(["-l", "tsv"]).stdin(Stdio::piped()));
    term.child
        .stdin
        .take()
        .unwrap()
        .write_all(&languages.stdout)
        .unwrap();
    let check_raw = |term: &mut Terminal| {
        term.expect("lines 1–8/");
        let screen = term.parser.screen();
        assert!(screen.contents().starts_with("Language    Extensions"));
        assert_eq!(screen.cell(1, 0).unwrap().fgcolor(), Color::Idx(6));
    };
    check_raw(&mut term);

    term.key(b'P');
    term.expect("TSV   x+0   S wrap");
    let screen = term.parser.screen();
    assert!(screen.cell(0, 0).unwrap().bold());
    assert_eq!(screen.cell(1, 0).unwrap().contents(), "─");
    assert_eq!(screen.cell(2, 0).unwrap().fgcolor(), Color::Default);
    assert!(
        screen
            .contents()
            .lines()
            .nth(2)
            .unwrap()
            .starts_with("Plain Text")
    );
    term.key(b'P');
    check_raw(&mut term);
    term.quit();
}

#[test]
fn brackets_jump_to_git_headers_in_the_first_pane_of_a_pipe() {
    let mut term = Terminal::start(flowless().args(["-n", "2"]).stdin(Stdio::piped()));
    let mut pipe = term.child.stdin.take().unwrap();
    writeln!(
        pipe,
        "commit 123\ndiff --git a/one b/one\n--- a/one\n+++ b/one"
    )
    .unwrap();
    term.expect("lines 1–4/4");
    term.key(b']');
    term.expect("lines 2–4/4");
    let screen = term.parser.screen();
    assert!(screen.contents().starts_with("diff --git a/one b/one"));
    let band = screen.cell(0, 0).unwrap().bgcolor();
    assert_ne!(band, Color::Default);
    assert_eq!(screen.cell(0, 48).unwrap().bgcolor(), band);
    assert_eq!(screen.cell(0, 49).unwrap().bgcolor(), Color::Default);
    assert_eq!(screen.cell(1, 0).unwrap().bgcolor(), Color::Default);

    writeln!(
        pipe,
        "\x1b[1mdiff --git a/two b/two\x1b[m\nBinary files differ"
    )
    .unwrap();
    term.expect("lines 2–6/6");
    term.key(b']');
    term.expect("lines 5–6/6");
    let screen = term.parser.screen();
    assert!(screen.contents().starts_with("diff --git a/two b/two"));
    assert_eq!(screen.cell(0, 0).unwrap().bgcolor(), band);
    assert_eq!(screen.cell(2, 0).unwrap().contents(), "~");
    term.key(b'[');
    term.expect("lines 2–6/6");
    assert!(
        term.parser
            .screen()
            .contents()
            .starts_with("diff --git a/one b/one")
    );
    term.quit();
}

#[test]
fn patch_colors_work_without_external_programs() {
    let dir = tempdir().unwrap();
    let mut patch = NamedTempFile::new().unwrap();
    writeln!(patch,"diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn before() {{}}\n+fn after() {{}}").unwrap();
    for args in [&[][..], &["--diff"]] {
        let mut term = Terminal::start(
            flowless()
                .env("PATH", dir.path())
                .args(args)
                .arg(patch.path()),
        );
        term.expect("+fn after() {}");
        let screen = term.parser.screen();
        let bg = |row, col| screen.cell(row, col).unwrap().bgcolor();
        assert_ne!(bg(4, 0), bg(5, 0));
        assert_ne!(bg(5, 0), bg(5, 4));
        assert_ne!(
            screen.cell(5, 1).unwrap().fgcolor(),
            screen.cell(5, 4).unwrap().fgcolor()
        );
        term.quit();
    }
}

#[test]
fn mouse_drag_waits_for_menu_copy_and_reports_clipboard_errors() {
    let dir = tempdir().unwrap();
    let helper = dir.path().join(if cfg!(target_os = "macos") {
        "pbcopy"
    } else {
        "xclip"
    });
    let clip = dir.path().join("clipboard");
    let mut file = NamedTempFile::new().unwrap();
    writeln!(file, "abcdef").unwrap();

    for (script, expected) in [
        (Some(r#"/bin/cat > "$TEST_CLIP""#), "Copied"),
        (Some("exit 23"), "exited with"),
        (None, "Copy failed"),
    ] {
        if let Some(body) = script {
            fs::write(&helper, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
        } else {
            fs::remove_file(&helper).unwrap();
        }
        let mut term = Terminal::start(
            flowless()
                .env("PATH", dir.path())
                .env_remove("WAYLAND_DISPLAY")
                .env("TEST_CLIP", &clip)
                .arg("--no-color")
                .arg(file.path()),
        );
        term.expect("abcdef");
        term.pty
            .write_all(b"\x1b[<35;1;1M\x1b[<0;2;1M\x1b[<32;4;1M\x1b[<0;4;1m")
            .unwrap();
        term.pty.write_all(b"\x1b[<2;3;1M\x1b[<2;3;1m").unwrap();
        term.expect("Copy   c");
        assert!(!clip.exists());
        term.pty.write_all(b"\x1b[<0;5;2M\x1b[<0;5;2m").unwrap();
        term.expect(expected);
        if expected == "Copied" {
            assert_eq!(fs::read_to_string(&clip).unwrap(), "bcd");
            fs::remove_file(&clip).unwrap();
            let selected = term.parser.screen().cell(0, 1).unwrap();
            assert!(selected.underline());
            assert!(!selected.inverse());
            assert_eq!(selected.bgcolor(), Color::Default);
        }
        term.key(b'g');
        term.expect("\n  lines 1–");
        term.key(b'q');
        let output = term.finish();
        assert!(output.contains("\x1b[?1006h") && output.contains("\x1b[?1006l"));
    }
}

#[test]
fn table_drag_can_return_from_the_header_before_release() {
    let mut file = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(file, "Item,Qty").unwrap();
    for i in 1..=12 {
        writeln!(file, "item{i:02},{i}").unwrap();
    }
    let mut term = Terminal::start(flowless().args(["-p", "--no-color"]).arg(file.path()));
    term.expect("item01");
    term.key(b'j');
    term.expect("item07");
    // From the sixth data row, drag through the rule and header, then
    // return to the fourth data row before releasing the mouse.
    term.pty
        .write_all(b"\x1b[<0;9;8M\x1b[<32;5;2M\x1b[<32;5;1M\x1b[<32;1;6M\x1b[<0;1;6m")
        .unwrap();
    term.expect("c copy");
    for row in 0..8 {
        assert_eq!(
            term.parser.screen().cell(row, 0).unwrap().underline(),
            row >= 5
        );
    }
    term.quit();
}

#[test]
fn wheel_burst_crosses_cached_csv_pages_before_the_next_key() {
    let mut file = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(file, "Label,Value,Padding").unwrap();
    for i in 1..=1500 {
        writeln!(file, "record-{i:04},{i},{}", "x".repeat(240)).unwrap();
    }
    let mut term = Terminal::start(flowless().arg("-pS").arg(file.path()));
    term.expect("record-0001");
    let mut burst = b"\x1b[<65;1;1M".repeat(60);
    burst.push(b'j');
    term.pty.write_all(&burst).unwrap();
    term.expect("record-0067");
    assert!(
        term.parser
            .screen()
            .contents()
            .lines()
            .nth(2)
            .unwrap()
            .starts_with("record-0062")
    );
    term.quit();
}

#[test]
fn mouse_wheel_shows_padding_at_both_edges() {
    let mut file = NamedTempFile::new().unwrap();
    for n in 1..=8 {
        writeln!(file, "row{n}").unwrap();
    }
    let mut term = Terminal::start(flowless().arg(file.path()));
    term.expect("lines 1–8/8");
    term.pty.write_all(b"\x1b[<64;1;1M").unwrap();
    term.expect("lines 1–7/8");
    assert_eq!(term.parser.screen().cell(0, 0).unwrap().contents(), "~");
    term.pty.write_all(b"\x1b[<65;1;1M\x1b[<65;1;1M").unwrap();
    term.expect("lines 2–8/8");
    assert_eq!(term.parser.screen().cell(7, 0).unwrap().contents(), "~");
    term.quit();
}

#[test]
fn pretty_json_toggles_without_changing_the_file() {
    let file = NamedTempFile::with_suffix(".json").unwrap();
    let raw = r#"{"items":[1,2]}"#;
    fs::write(file.path(), raw).unwrap();
    let mut term = Terminal::start(flowless().arg("-p").arg(file.path()));
    term.expect("lines 1–6/6");
    assert!(
        term.parser
            .screen()
            .contents()
            .contains("  \"items\": [\n    1,\n    2")
    );
    term.key(b'P');
    term.expect(raw);
    term.key(b'P');
    term.expect("lines 1–6/6");
    term.quit();
    assert_eq!(fs::read_to_string(file.path()).unwrap(), raw);
}

#[test]
fn pretty_pipe_waits_for_a_complete_document() {
    let mut term = Terminal::start(flowless().arg("--pretty").stdin(Stdio::piped()));
    let mut input = term.child.stdin.take().unwrap();
    input.write_all(b"[1,").unwrap();
    term.expect("[1,");
    input.write_all(b"2]").unwrap();
    term.expect("lines 1–4/4");
    input.write_all(b" []").unwrap();
    term.expect("[1,2] []");
    term.quit();
}

#[test]
fn large_file_jumps_across_sparse_gap_and_follows_new_records() {
    use std::io::{
        Seek,
        SeekFrom,
    };
    let mut file = NamedTempFile::with_suffix(".ndjson").unwrap();
    let block = b"{\"id\":1}\n".repeat(1200);
    file.write_all(&block).unwrap();
    // A sparse gap exercises 64-bit seeks without writing gigabytes.
    file.seek(SeekFrom::Start(5_u64 << 30)).unwrap();
    file.write_all(&block).unwrap();
    writeln!(file, "{{\"id\":987654}}").unwrap();

    let mut term = Terminal::start(flowless().args(["--no-color", "-p"]).arg(file.path()));
    term.expect("bytes 1–");
    assert!(term.parser.screen().contents().contains("\"id\": 1"));
    term.key(b'G');
    term.expect("\"id\": 987654");
    term.key(b'P');
    term.expect("{\"id\":987654}");
    term.key(b'g');
    term.expect("bytes 1–");
    term.key(b'F');
    term.expect("FOLLOW");
    writeln!(file, "{{\"id\":555555}}").unwrap();
    term.expect("{\"id\":555555}");
    term.quit();
}

#[test]
fn jsonl_pipe_updates_partial_records_and_preserves_malformed_lines() {
    let mut term = Terminal::start(
        flowless()
            .args(["--jsonl", "--no-color"])
            .stdin(Stdio::piped()),
    );
    let mut input = term.child.stdin.take().unwrap();
    input.write_all(b"[1]\nbad\n{\"ready\":").unwrap();
    term.expect("{\"ready\":");
    input.write_all(b"true}\n").unwrap();
    term.expect("\"ready\": true");
    assert!(term.parser.screen().contents().contains("bad"));
    term.key(b'P');
    term.expect("{\"ready\":true}");
    term.quit();
}

#[test]
fn large_pipe_remains_seekable_after_eof() {
    let mut term = Terminal::start(flowless().arg("--no-color").stdin(Stdio::piped()));
    let mut input = term.child.stdin.take().unwrap();
    input.write_all(b"first-row\n").unwrap();
    input.write_all(&b"body-body-body\n".repeat(24000)).unwrap();
    term.expect("bytes 1–");
    term.key(b'F');
    term.expect("FOLLOW");
    input.write_all(b"final-row\n").unwrap();
    drop(input);
    term.expect("final-row");
    term.key(b'g');
    term.expect("first-row");
    term.quit();
}

#[test]
fn json_beyond_the_formatting_depth_limit_keeps_raw_colors_and_explains_the_fallback() {
    let mut file = NamedTempFile::with_suffix(".json").unwrap();
    write!(
        file,
        r#"{{"title":"hello","nested":{}0{},"pad":"{}"}}"#,
        "[".repeat(129),
        "]".repeat(129),
        "x".repeat(300_000)
    )
    .unwrap();
    let mut term = Terminal::start(flowless().arg(file.path()));
    term.expect(r#"{"title":"hello""#);
    term.key(b'P');
    term.expect("Raw JSON (formatting unavailable)");
    let screen = term.parser.screen();
    assert!(screen.contents().starts_with(r#"{"title":"hello""#));
    assert_eq!(screen.cell(0, 2).unwrap().fgcolor(), Color::Idx(4));
    assert_eq!(screen.cell(0, 10).unwrap().fgcolor(), Color::Idx(2));
    term.quit();
}

#[test]
fn malformed_large_json_can_jump_to_end_and_return_to_raw_text() {
    for (tail, marker) in [
        (r#""end":"MISSING-ROOT""#, "MISSING-ROOT"),
        (r#""end":{"nested":[1,2},"tag":"MISMATCH"]}"#, "MISMATCH"),
        (r#""end":"UNCLOSED"#, "UNCLOSED"),
    ] {
        let mut file = NamedTempFile::with_suffix(".json").unwrap();
        write!(
            file,
            r#"{{"start":"BEGIN","values":[{}0],{tail}"#,
            "123456789,".repeat(30000)
        )
        .unwrap();
        let mut term = Terminal::start(flowless().args(["-p", "--no-color"]).arg(file.path()));
        term.expect("BEGIN");
        term.key(b'G');
        term.expect(marker);
        term.key(b'P');
        term.expect(tail);
        term.key(b'g');
        term.expect(r#"{"start":"BEGIN""#);
        term.key(b'P');
        term.expect(r#""start": "BEGIN""#);
        term.quit();
    }
}

#[test]
fn pretty_toggle_formats_config_files_and_tables_and_restores_original() {
    for (ext, raw, pretty) in [
        (".yaml", "key:\n      name: test", "key:\n  name: test"),
        (".toml", "key=3", "key = 3"),
        (".csv", "1,b\nlong,c", "1     b\nlong  c"),
        (
            ".csv",
            "a,b\nlong,c",
            &format!("a     b\n{}\nlong  c", "─".repeat(100)),
        ),
        (
            ".xml",
            "<outer><inner/></outer>",
            "<outer>\n  <inner/>\n</outer>",
        ),
    ] {
        let file = NamedTempFile::with_suffix(ext).unwrap();
        fs::write(file.path(), raw).unwrap();
        let mut term = Terminal::start(flowless().arg(file.path()));
        term.expect(raw);
        for expected in [pretty, raw] {
            term.key(b'P');
            term.expect(expected.lines().last().unwrap());
            // The terminal pads cells when the new line is shorter.
            let screen = term.parser.screen().contents();
            let lines: Vec<_> = screen
                .lines()
                .take(expected.lines().count())
                .map(str::trim_end)
                .collect();
            assert_eq!(lines.join("\n"), expected);
        }
        term.quit();
    }
}

#[test]
fn explicit_pipe_format_and_indent_apply_to_unnamed_input() {
    let mut term = Terminal::start(
        flowless()
            .args(["--format", "xml", "--indent", "4", "--no-color"])
            .stdin(Stdio::piped()),
    );
    term.child
        .stdin
        .take()
        .unwrap()
        .write_all(b"<r><n/></r>")
        .unwrap();
    term.expect("<r>\n    <n/>\n</r>");
    term.key(b'P');
    term.expect("<r><n/></r>");
    term.quit();
}

#[test]
fn patch_pipe_recolors_a_split_pair_and_pages_after_growing() {
    let mut term = Terminal::start(flowless().args(["-n", "1"]).stdin(Stdio::piped()));
    let mut pipe = term.child.stdin.take().unwrap();
    writeln!(pipe, "diff --git a/x b/x\n@@ -1 +1,30002 @@\n-old name").unwrap();
    term.expect("-old name");
    let original = term.parser.screen().cell(2, 1).unwrap().bgcolor();
    writeln!(pipe, "+new name").unwrap();
    term.expect("+new name");
    assert_ne!(term.parser.screen().cell(2, 1).unwrap().bgcolor(), original);
    pipe.write_all(&b"+other line\n".repeat(30000)).unwrap();
    term.expect("bytes 1–");
    term.key(b'F');
    term.expect("FOLLOW");
    writeln!(pipe, "+final line").unwrap();
    term.expect("+final line");
    term.key(3);
    term.expect("\n  bytes ");
    term.key(b'g');
    term.expect("-old name");
    term.quit();
}

#[test]
fn pretty_csv_and_tsv_share_header_and_body_colors() {
    for (suffix, sep) in [(".csv", ","), (".tsv", "\t")] {
        let file = NamedTempFile::with_suffix(suffix).unwrap();
        fs::write(
            file.path(),
            "id,qty,flag\na,3,true\nb,123,false".replace(',', sep),
        )
        .unwrap();
        let mut term = Terminal::start(flowless().arg("-p").arg(file.path()));
        term.expect("a     3  true");
        let screen = term.parser.screen();
        assert_eq!(screen.cell(0, 0).unwrap().fgcolor(), Color::Idx(6));
        assert!(screen.cell(0, 0).unwrap().bold());
        assert_eq!(screen.cell(2, 0).unwrap().fgcolor(), Color::Default);
        assert_eq!(screen.cell(2, 6).unwrap().fgcolor(), Color::Default);
        assert_eq!(screen.cell(2, 9).unwrap().fgcolor(), Color::Idx(4));
        term.quit();
    }
}

#[test]
fn no_header_keeps_the_first_record_in_the_scrolling_data() {
    for (suffix, sep) in [(".tsv", "\t"), (".csv", ",")] {
        let mut file = NamedTempFile::with_suffix(suffix).unwrap();
        writeln!(file, "Alice{sep}Paris").unwrap();
        for n in 1..=12 {
            writeln!(file, "Bob{n:02}{sep}London").unwrap();
        }
        let mut term = Terminal::start(flowless().args(["-p", "--no-header"]).arg(file.path()));
        term.expect("lines 1–8/13");
        assert!(term.parser.screen().contents().starts_with("Alice  Paris"));
        term.key(b'j');
        term.expect("lines 2–9/13");
        assert!(term.parser.screen().contents().starts_with("Bob01  London"));
        term.key(b'H');
        term.expect("Header detection on");
        let screen = term.parser.screen();
        assert!(
            screen.contents().starts_with("Alice  Paris"),
            "{}",
            screen.contents()
        );
        assert_eq!(screen.cell(1, 0).unwrap().contents(), "─");
        term.key(b'j');
        term.expect("lines 3–8/13");
        term.key(b'H');
        term.expect("Header detection off");
        assert!(term.parser.screen().contents().starts_with("Bob02  London"));
        term.key(b'P');
        term.expect("lines 3–10/13   1 pane   :h help");
        term.key(b'P');
        term.expect("S wrap");
        assert!(term.parser.screen().contents().starts_with("Bob02  London"));
        term.quit();
    }
}

#[test]
fn wide_tables_keep_columns_aligned_across_both_panes() {
    let mut file = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(file, "Row,Seconds,Marker,Notes").unwrap();
    let tail = "x".repeat(600);
    for n in 1..=750 {
        let seconds = if n == 110 { 12345678 } else { 5 };
        writeln!(file, "{n},{seconds},MARK,{tail}").unwrap();
    }
    let mut term = Terminal::sized(flowless().arg("-p").arg(file.path()), 86, 223);
    term.expect("2 panes");
    let screen = term.parser.screen();
    // Panes start at x=0 and x=112. Even the header, in the first
    // 8 KiB page, must reflow to accommodate row 110 in the second pane.
    for row in 0..85 {
        for left in [0, 112] {
            assert_eq!(
                screen.cell(row, left + 15).unwrap().contents(),
                if row == 1 { "─" } else { "M" },
                "row {row}, left {left}"
            );
        }
    }
    term.key(b'G');
    term.expect("750");
    for left in [0, 112] {
        let screen = term.parser.screen();
        assert_eq!(screen.cell(0, left + 15).unwrap().contents(), "M");
        assert_eq!(screen.cell(1, left).unwrap().contents(), "─");
        assert_eq!(screen.cell(2, left + 15).unwrap().contents(), "M");
    }
    term.key(b'g');
    term.expect("bytes 1–");
    assert_eq!(term.parser.screen().cell(1, 0).unwrap().contents(), "─");
    assert_eq!(term.parser.screen().cell(0, 15).unwrap().contents(), "M");
    term.quit();
}

#[test]
fn search_case_flags_and_pattern_overrides() {
    let mut file = NamedTempFile::new().unwrap();
    write!(file, "CAT\ncat\nCat\n{}", "other\n".repeat(20)).unwrap();
    for (flags, query, row) in [
        ("-i", "cat", 1),
        ("--ignore-case", "Cat", 3),
        ("-I", "Cat", 1),
        ("--IGNORE-CASE", r"\Ccat", 2),
        ("-Ii", "Cat", 3),
        ("-iI", "Cat", 1),
    ] {
        let mut term = Terminal::start(flowless().arg(flags).arg(file.path()));
        term.expect("lines 1–8/23");
        term.key(b'G');
        term.expect("lines 16–23/23");
        term.pty
            .write_all(format!("/{query}\r").as_bytes())
            .unwrap();
        term.expect(&format!("lines {row}–{}/23", row + 7));
        term.quit();
    }
}

#[test]
fn search_prompt_distinguishes_ctrl_h_backspace_and_backward_search() {
    let mut file = NamedTempFile::new().unwrap();
    for i in 1..=100 {
        writeln!(file, "line-{i:03}").unwrap();
    }
    let mut term = Terminal::start(flowless().arg(file.path()));
    term.expect("lines 1–8/100");
    term.pty.write_all(b"/discard").unwrap();
    term.expect("/discard");
    term.key(8);
    term.key(b'x');
    term.expect("/discardx");
    term.key(3);
    term.expect("lines 1–8/100");
    term.pty.write_all(b"/line-04x\x7f2\r").unwrap();
    term.expect("lines 42–49/100");
    term.key(8);
    term.pty.write_all(b"?line-0[23]0\r").unwrap();
    term.expect("lines 30–37/100");
    term.key(b'n');
    term.expect("lines 20–27/100");
    term.key(b'N');
    term.expect("lines 30–37/100");
    term.pty.write_all(b":h\t").unwrap();
    term.expect(":help");
    term.key(b'\r');
    term.expect("close help");
    term.key(b'q');
    term.expect("lines 30–37/100");
    term.quit();
}

#[test]
fn ctrl_c_interrupts_an_uncached_search_and_keeps_the_pager_open() {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(b"first row\n").unwrap();
    file.write_all(&b"another line\n".repeat(100000)).unwrap();
    let mut term = Terminal::start(flowless().arg(file.path()));
    term.expect("first row");
    term.pty.write_all(b"/absent\r\x03").unwrap();
    term.expect("Search canceled");
    assert!(term.parser.screen().contents().starts_with("first row"));
    term.quit();
}

#[test]
fn pretty_tables_start_unwrapped_on_open_and_toggle() {
    for (suffix, separator) in [(".CSV", ","), (".tsv", "\t")] {
        let file = NamedTempFile::with_suffix(suffix).unwrap();
        let data = format!(
            "Name{separator}Note\nfirst{separator}{}\nsecond{separator}ok\n",
            "x".repeat(150)
        );
        fs::write(file.path(), data).unwrap();
        let mut term = Terminal::start(flowless().arg("-p").arg(file.path()));
        term.expect("S wrap");
        assert!(
            term.parser
                .screen()
                .contents()
                .lines()
                .nth(3)
                .unwrap()
                .starts_with("second")
        );
        term.key(b'S');
        term.expect("lines 1–3/3   1 pane   ");
        assert!(!term.parser.screen().contents().contains("S wrap"));
        term.key(b'P');
        term.expect("lines 1–3/3   1 pane   :h help");
        term.key(b'P');
        term.expect("S wrap");
        term.key(b'P');
        term.expect("lines 1–3/3   1 pane   :h help");
        assert!(!term.parser.screen().contents().contains("S wrap"));
        term.quit();
    }
}

#[test]
fn explicit_table_format_clips_piped_input() {
    let mut term = Terminal::start(flowless().args(["--format", "tsv"]).stdin(Stdio::piped()));
    writeln!(
        term.child.stdin.take().unwrap(),
        "a\tb\nfirst\t{}\nsecond\tok",
        "x".repeat(150)
    )
    .unwrap();
    term.expect("second  ok");
    assert!(term.parser.screen().contents().contains("S wrap"));
    term.quit();
}

#[test]
fn one_long_json_line_pans_only_in_unwrapped_mode() {
    let mut file = NamedTempFile::with_suffix(".json").unwrap();
    write!(
        file,
        r#"{{"name":"START-FLOWLESS{}END-FLOWLESS"}}"#,
        "a".repeat(400_000)
    )
    .unwrap();
    let len = file.as_file().metadata().unwrap().len();
    let mut term = Terminal::sized(flowless().arg("-S").arg(file.path()), ROWS, 240);
    let first = format!("bytes 1–240/{len}   1 pane");
    let last = format!("bytes {}–{len}/{len}   1 pane", len - 239);
    term.expect(&first);
    term.pty.write_all(b"Gbfj$").unwrap();
    term.expect(&last);
    assert!(
        term.parser
            .screen()
            .contents()
            .contains(r#"END-FLOWLESS"}"#)
    );
    assert!(
        term.parser
            .screen()
            .cell(1, 0)
            .unwrap()
            .contents()
            .trim()
            .is_empty()
    );
    term.key(b'0');
    term.expect(&first);
    assert!(term.parser.screen().contents().contains("START-FLOWLESS"));
    term.key(b'S');
    let screen = 119 * 16;
    term.expect(&format!("bytes 1–{screen}/{len}   2 panes"));
    term.pty.write_all(b"$\x1b[C0\x1b[DG").unwrap();
    term.expect(&format!("bytes {}–{len}/{len}   2 panes", len - screen + 1));
    assert!(
        term.parser
            .screen()
            .contents()
            .contains(r#"END-FLOWLESS"}"#)
    );
    for i in 1..=20 {
        let end = len - i * screen;
        term.key(b'b');
        term.expect(&format!("bytes {}–{end}/{len}   2 panes", end - screen + 1));
    }
    term.key(b'S');
    term.expect(&first);
    term.quit();
}
