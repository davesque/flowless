//! Time the real release binary through a PTY without emulator or screen-paint costs.
#![cfg(unix)]

use pty_process::{
    Size,
    blocking::{
        self,
        Command,
        Pty,
    },
};
use rustix::event::{
    PollFd,
    PollFlags,
    poll,
};
use std::{
    io::{
        Read,
        Write,
    },
    process::{
        Child,
        Stdio,
    },
    time::{
        Duration,
        Instant,
    },
};
use tempfile::NamedTempFile;

struct Display {
    pty: Pty,
    child: Child,
}

impl Display {
    fn start(file: Option<&NamedTempFile>) -> Self {
        let (pty, pts) = blocking::open().unwrap();
        pty.resize(Size::new(60, 240)).unwrap();
        let binary = std::env::var_os("FLOWLESS_BENCH_BIN")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_flowless").into());
        let command = Command::new(binary)
            .env("TERM", "xterm-256color")
            .env_remove("NO_COLOR");
        let command = match file {
            Some(file) => command.arg(file.path()),
            None => command.stdin(Stdio::piped()),
        };
        Self {
            pty,
            child: command.spawn(pts).unwrap(),
        }
    }

    fn frame(&mut self) {
        // Ratatui hides the cursor after flushing the changed cells.
        const END: &[u8] = b"\x1b[?25l";
        let start = Instant::now();
        let mut bytes = Vec::new();
        let mut buf = [0; 16384];
        while !bytes.ends_with(END) {
            let remaining = Duration::from_secs(10)
                .checked_sub(start.elapsed())
                .expect("frame timed out");
            let mut fds = [PollFd::new(&self.pty, PollFlags::IN)];
            assert_ne!(
                poll(&mut fds, Some(&remaining.try_into().unwrap())).unwrap(),
                0,
                "missing end of frame"
            );
            let n = self.pty.read(&mut buf).unwrap();
            assert!(n > 0, "pager exited before drawing");
            bytes.extend_from_slice(&buf[..n]);
        }
    }

    fn key(&mut self, key: u8) -> Duration {
        let start = Instant::now();
        self.pty.write_all(&[key]).unwrap();
        self.frame();
        start.elapsed()
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn report(name: &str, mut samples: Vec<Duration>) {
    samples.sort();
    let ms =
        |percent: usize| samples[(samples.len() * percent).div_ceil(100) - 1].as_secs_f64() * 1000.;
    println!(
        "{name:<24} n={:3}   p50 {:8.2} ms   p95 {:8.2} ms   max {:8.2} ms",
        samples.len(),
        ms(50),
        ms(95),
        ms(100)
    );
}

#[test]
#[ignore = "run with make bench-display"]
fn display_latency() {
    let mut patch = NamedTempFile::with_suffix(".patch").unwrap();
    for i in 0..40 {
        writeln!(
            patch,
            "diff --git a/lib{i}.rs b/lib{i}.rs\n--- a/lib{i}.rs\n+++ b/lib{i}.rs"
        )
        .unwrap();
        for j in 0..20 {
            let n = j * 5 + 1;
            writeln!(patch,
                "@@ -{n},3 +{n},3 @@\n fn entry_{j}(count: usize) -> usize {{\n-    count + {j}\n+    count + {}\n }}",
                j+1
            ).unwrap();
        }
    }
    println!(
        "Measuring {} byte Rust patch, 240 × 60 terminal...",
        patch.as_file().metadata().unwrap().len()
    );
    let mut startup = Vec::new();
    let mut scroll = Vec::new();
    let mut paging = Vec::new();
    let mut resize = Vec::new();
    for _ in 0..25 {
        let start = Instant::now();
        let mut display = Display::start(Some(&patch));
        display.frame();
        startup.push(start.elapsed());
        for _ in 0..12 {
            scroll.push(display.key(b'j'));
        }
        for _ in 0..10 {
            paging.push(display.key(b'f'));
        }
        for width in [180, 240] {
            let start = Instant::now();
            display.pty.resize(Size::new(60, width)).unwrap();
            display.frame();
            resize.push(start.elapsed());
        }
    }
    report("First patch frame", startup);
    report("Row scroll", scroll);
    report("Page forward", paging);
    report("Resize", resize);

    println!("Measuring updates on an open pipe...");
    let mut display = Display::start(None);
    display.frame();
    let mut updates = Vec::new();
    for n in 0..24 {
        let start = Instant::now();
        display
            .child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("entry {n}\n").as_bytes())
            .unwrap();
        display.frame();
        updates.push(start.elapsed());
    }
    report("Pipe write to frame", updates);
}

#[test]
#[ignore = "run with make bench-display"]
fn wrapped_paging_and_unwrapped_panning() {
    let mut file = NamedTempFile::with_suffix(".json").unwrap();
    let item = format!(
        r#"{{"quoted":"漢字 🌎 é \" , {{ [ ] }} : \n\t\r \\","flags":[true,false,null,{{}},[]],"reading":{{"value":-9.12e-43,"id":123456789012345678901234567890}},"text":"{}"}},"#,
        "x".repeat(380)
    );
    println!("Measuring wrapped paging and single-line panning through JSON, 240 × 60...");
    file.write_all(b"[").unwrap();
    let batch = item.repeat(1024);
    for _ in 0..64 {
        file.write_all(batch.as_bytes()).unwrap();
    }
    file.write_all(b"null]").unwrap();
    let mut display = Display::start(Some(&file));
    display.frame();
    display.key(b'G');
    report(
        "JSON page backward",
        (0..24).map(|_| display.key(b'b')).collect(),
    );
    display.key(b'S');
    report(
        "JSON pan to edge",
        (0..24)
            .map(|i| display.key(if i % 2 == 0 { b'$' } else { b'0' }))
            .collect(),
    );
}
