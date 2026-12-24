use std::{
    io::{
        self,
        Write,
    },
    process::{
        Command,
        Stdio,
    },
    thread,
};

pub fn is_patch(input: &str) -> bool {
    input.lines().any(|line| {
        let mut line = line;
        while let Some(escape) = line.strip_prefix("\x1b[")
            && let Some((_, rest)) = escape.split_once('m')
        {
            line = rest;
        }
        line.starts_with("diff --git ")
    })
}

pub fn delta(input: &[u8]) -> io::Result<Vec<u8>> {
    let mut child = Command::new("delta")
        .args([
            "--no-gitconfig",
            "--color-only",
            "--detect-dark-light=never",
            "--paging=never",
            "--width=variable",
            "--minus-style=syntax auto",
            "--minus-emph-style=syntax auto",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut pipe = child.stdin.take().expect("piped stdin");

    // Drain output while sending the patch so neither pipe can fill and stall.
    thread::scope(|scope| {
        let writer = scope.spawn(move || pipe.write_all(input));
        let output = child.wait_with_output()?;
        // An early exit can also cause BrokenPipe. Report Delta's status first.
        let written = writer.join().expect("delta input thread");
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "delta exited with {}",
                output.status
            )));
        }
        written?;
        Ok(output.stdout)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_plain_and_colored_patches_after_commit_text() {
        assert!(is_patch("commit abc\n\ndiff --git a/x b/x"));
        assert!(is_patch("\x1b[1mdiff --git a/x b/x\x1b[m"));
        assert!(!is_patch("  example: diff --git a/x b/x"));
    }

    #[test]
    #[ignore = "requires git-delta on PATH"]
    fn delta_preserves_markers_and_highlights_both_sides() {
        use ansi_to_tui::IntoText;

        let patch = b"diff --git a/demo.rs b/demo.rs\n--- a/demo.rs\n+++ b/demo.rs\n@@ -1 +1 @@\n-fn before() {}\n+fn after() {}\n";
        let text = delta(patch).unwrap().into_text().unwrap();
        let removed = &text.lines[4];
        let added = &text.lines[5];
        assert_eq!(removed.to_string(), "-fn before() {}");
        assert_eq!(added.to_string(), "+fn after() {}");
        assert_ne!(removed.spans[0].style.bg, added.spans[0].style.bg);

        for line in [removed, added] {
            let keyword = line
                .spans
                .iter()
                .find(|span| span.content.contains("fn"))
                .unwrap();
            let name = line
                .spans
                .iter()
                .find(|span| span.content.contains("efore") || span.content.contains("fter"))
                .unwrap();
            assert_ne!(keyword.style.fg, name.style.fg);
        }
    }
}
