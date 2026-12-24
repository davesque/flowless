use std::process::Command;

#[test]
fn redirected_output_preserves_the_input_bytes() {
    let output = Command::new(env!("CARGO_BIN_EXE_flowless"))
        .args(["-n", "3", "Cargo.toml"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, include_bytes!("../Cargo.toml"));
}

#[test]
fn rejects_zero_columns() {
    let output = Command::new(env!("CARGO_BIN_EXE_flowless"))
        .args(["--columns", "0"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn color_modes_are_exclusive() {
    for args in [
        ["--diff", "-R"],
        ["--no-color", "--preserve-color"],
        ["--diff", "--no-color"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_flowless"))
            .args(args)
            .output()
            .unwrap();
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
