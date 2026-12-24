use std::{
    io::{
        self,
        Write,
    },
    process::{
        Command,
        Stdio,
    },
};

pub fn copy(text: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let command = &["pbcopy"][..];
    #[cfg(windows)]
    let command = &["clip.exe"][..];
    #[cfg(not(any(target_os = "macos", windows)))]
    let command = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        &["wl-copy"][..]
    } else {
        &["xclip", "-selection", "clipboard"][..]
    };

    let mut child = Command::new(command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", command[0])))?;
    let written = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(text.as_bytes());
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{} exited with {status}",
            command[0]
        )));
    }
    written
}
