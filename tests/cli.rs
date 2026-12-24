use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_flowless"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn redirected_output_preserves_the_input_bytes() {
    let output = run(&["-n", "3", "Cargo.toml"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, include_bytes!("../Cargo.toml"));
}

#[test]
fn rejects_zero_columns() {
    let output = run(&["--columns", "0"]);
    assert_eq!(output.status.code(), Some(2));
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
    assert!(
        String::from_utf8(languages.stdout)
            .unwrap()
            .contains("Rust\trs")
    );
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
fn pretty_redirect_formats_one_value_or_preserves_the_input() {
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
