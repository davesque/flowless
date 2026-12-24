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
