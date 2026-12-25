use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_flowless"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn help_groups_options_and_explains_pager_defaults() {
    for flag in ["-h", "--help"] {
        let output = run(&[flag]);
        assert!(output.status.success());
        let help = String::from_utf8(output.stdout).unwrap();
        for expected in [
            "Display:",
            "--panes <PANES>",
            "Pretty printing:",
            "Syntax highlighting:",
            "General:",
            "CSV and TSV start with wrapping off",
            "1–16",
            "Quick reference",
            "Esc, Ctrl+C, Ctrl+X",
        ] {
            assert!(help.contains(expected), "{flag} missing {expected}");
        }
    }
}

#[test]
fn redirected_output_preserves_the_input_bytes() {
    let output = run(&["-n", "3", "Cargo.toml"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, include_bytes!("../Cargo.toml"));
}

#[test]
fn pane_count_and_legacy_aliases_require_a_positive_number() {
    for flag in ["--panes", "-n", "--columns", "-c"] {
        assert!(run(&[flag, "2", "Cargo.toml"]).status.success());
        assert_eq!(run(&[flag, "0"]).status.code(), Some(2));
    }
}

#[test]
fn color_modes_are_exclusive() {
    for args in [
        ["--diff", "-R"],
        ["--no-color", "--preserve-color"],
        ["--diff", "--no-color"],
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2));
    }
}

#[test]
fn only_no_color_strips_redirected_ansi() {
    use std::{
        io::Write,
        process::Stdio,
    };

    let colored = b"\x1b[38;2;40;90;100mhello\x1b[0m\tworld\n";
    for flag in ["-R", "--diff", "--no-color"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_flowless"))
            .arg(flag)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(colored).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let expected: &[u8] = if flag == "--no-color" {
            b"hello\tworld\n"
        } else {
            colored
        };
        assert_eq!(output.stdout, expected);
    }
}

#[test]
fn language_options_are_validated() {
    let languages = run(&["--list-languages"]);
    assert!(languages.status.success());
    let list = String::from_utf8(languages.stdout).unwrap();
    assert!(list.starts_with("Language\tExtensions\nPlain Text\ttxt\n"));
    assert!(list.contains("Rust\trs"));
    for args in [
        &["-l", "not-a-real-language"][..],
        &["-l", "py", "--diff"],
        &["--language", "json", "--detect-syntax"],
        &["--detect-syntax", "--no-color"],
        &["--language", "rust", "-R"],
    ] {
        assert_eq!(run(args).status.code(), Some(2));
    }
    let output = run(&["--language", "rust", "Cargo.toml"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, include_bytes!("../Cargo.toml"));
}

#[test]
fn redirected_stdin_respects_explicit_and_inferred_formats() {
    use std::{
        io::Write,
        process::Stdio,
    };
    for (flags, input, expected) in [
        (&["-p"][..], "[1,2]", "[\n  1,\n  2\n]\n"),
        (
            &["--pretty", "--no-color"][..],
            "\x1b[31m[3]\x1b[m",
            "[\n  3\n]\n",
        ),
        (&["--pretty"][..], "{broken", "{broken"),
        (&["-l", "tsv"][..], "a\tb\nx\ty\n", "a\tb\nx\ty\n"),
        (
            &["-p", "-l", "tsv", "-"][..],
            "a\tb\nx\ty\n",
            "a  b\nx  y\n",
        ),
        (
            &["-l", "tsv", "-f", "csv"][..],
            "a,b\nx,y\n",
            "a  b\nx  y\n",
        ),
        (
            &["-l", "ndjson", "-p"][..],
            "[1]\n[2]",
            "[\n  1\n]\n[\n  2\n]\n",
        ),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_flowless"))
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, expected.as_bytes());
    }
    assert_eq!(run(&["-p", "--diff"]).status.code(), Some(2));
}

#[test]
fn jsonl_redirect_preserves_bad_records_and_formats_neighbors() {
    use std::{
        io::Write,
        process::Stdio,
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_flowless"))
        .args(["--jsonl", "--no-color"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"\x1b[32m[1]\x1b[m\r\nbad\n[2]")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"[\n  1\n]\nbad\n[\n  2\n]\n");
}

#[test]
fn large_json_redirects_keep_literal_content_across_buffer_boundaries() {
    use std::{
        io::Write,
        process::Stdio,
    };
    let raw = format!(
        r#"{{"key":"{}","a":1.00}}"#,
        r#"abc \" [ , \\ "#.repeat(25000)
    );
    let expected = format!(
        "{{\n  \"key\": \"{}\",\n  \"a\": 1.00\n}}\n",
        r#"abc \" [ , \\ "#.repeat(25000)
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), &raw).unwrap();
    let output = run(&["-p", file.path().to_str().unwrap()]);
    assert!(output.status.success());
    assert_eq!(output.stdout, expected.as_bytes());

    for args in [&["-p"][..], &["-p", "--no-color"][..]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_flowless"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(raw.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, expected.as_bytes());
    }
}

#[test]
fn pretty_detects_files_and_accepts_explicit_formats_and_indent() {
    let cases = [
        (".csv", "x,y\na,b\n", "x  y\na  b\n", "x    y\na    b\n"),
        (".tsv", "x\ty\na\tb\n", "x  y\na  b\n", "x    y\na    b\n"),
        (
            ".toml",
            "key=[\n1\n]",
            "key = [\n  1,\n]\n",
            "key = [\n    1,\n]\n",
        ),
        (".yml", "a:\n      b: 2", "a:\n  b: 2\n", "a:\n    b: 2\n"),
        (
            ".xml",
            "<a><b/></a>",
            "<a>\n  <b/>\n</a>\n",
            "<a>\n    <b/>\n</a>\n",
        ),
        (".json", "[1]", "[\n  1\n]\n", "[\n    1\n]\n"),
        (
            ".jsonl",
            "[1]\n[2]",
            "[\n  1\n]\n[\n  2\n]\n",
            "[\n    1\n]\n[\n    2\n]\n",
        ),
    ];
    for (ext, source, default, custom) in cases {
        let file = tempfile::NamedTempFile::with_suffix(ext).unwrap();
        std::fs::write(file.path(), source).unwrap();
        let path = file.path().to_str().unwrap();
        assert_eq!(run(&[path]).stdout, source.as_bytes());
        assert_eq!(run(&["-p", path]).stdout, default.as_bytes(), "{ext}");
        assert_eq!(
            run(&["--format", &ext[1..], "--indent", "4", path]).stdout,
            custom.as_bytes(),
            "{ext}"
        );
    }
    for args in [
        &["--format", "csv", "--diff"][..],
        &["--indent", "0"],
        &["--indent", "17"],
        &["--format", "xml", "--jsonl"],
    ] {
        assert_eq!(run(args).status.code(), Some(2));
    }
}

#[test]
fn large_table_redirect_measures_all_rows_before_aligning() {
    let file = tempfile::NamedTempFile::with_suffix(".csv").unwrap();
    std::fs::write(file.path(), format!("{}widest,2\n", "x,1\n".repeat(70000))).unwrap();
    let output = run(&["-p", file.path().to_str().unwrap()]);
    assert!(output.status.success());
    assert!(output.stdout.starts_with(b"x       1\n"));
    assert!(output.stdout.ends_with(b"widest  2\n"));
}

#[test]
fn oversized_config_redirect_preserves_input_and_respects_no_color() {
    let file = tempfile::NamedTempFile::with_suffix(".toml").unwrap();
    let content = format!("\x1b[32mx=1\x1b[m\n#{}", " ".repeat(2 * 1024 * 1024));
    std::fs::write(file.path(), &content).unwrap();
    let path = file.path().to_str().unwrap();
    let original = run(&["-p", path]);
    assert!(original.status.success() && original.stdout == content.as_bytes());
    let stripped = run(&["-p", "--no-color", path]);
    assert!(stripped.status.success() && stripped.stdout.starts_with(b"x=1\n#"));
    assert_eq!(stripped.stdout.len(), content.len() - 8);
}
