use std::{
    fs::File,
    io::{
        self,
        Read,
        Seek,
        Write,
    },
    sync::mpsc::{
        self,
        Receiver,
        TryRecvError,
    },
    thread,
};

use crate::{
    decoder::{
        ColorMode,
        Decoder,
    },
    highlight,
    pager::{
        Pager,
        window::{
            LIMIT,
            Window,
        },
    },
    syntax::Syntax,
};
use ratatui::layout::Rect;

const BATCH: usize = 1024 * 1024;

pub enum Input {
    File(File),
    Stream(Receiver<io::Result<Vec<u8>>>),
    Closed,
}

impl Input {
    pub fn stream(mut reader: impl Read + Send + 'static) -> Self {
        // A blocked pipe must never prevent the terminal from handling a key.
        let (tx, rx) = mpsc::sync_channel(16);
        thread::spawn(move || {
            let mut buffer = [0; 65536];
            loop {
                let chunk = match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => Ok(buffer[..n].to_vec()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => Err(e),
                };
                let failed = chunk.is_err();
                if tx.send(chunk).is_err() || failed {
                    break;
                }
            }
        });
        Self::Stream(rx)
    }

    pub fn active(&self, following: bool) -> bool {
        match self {
            Self::File(_) => following,
            Self::Stream(_) => true,
            Self::Closed => false,
        }
    }

    pub fn update(&mut self, bytes: &mut Vec<u8>) -> io::Result<()> {
        let previous = bytes.len();
        match self {
            Self::File(file) => {
                let len = file.metadata()?.len();
                if len < previous as u64 {
                    file.rewind()?;
                    bytes.clear();
                }
                // Read only the observed growth, even if the writer appends
                // again between checking the length and reading the file.
                let growth = len - bytes.len() as u64;
                file.take(growth.min(BATCH as u64)).read_to_end(bytes)?;
            }
            Self::Stream(rx) => {
                while bytes.len() - previous < BATCH {
                    match rx.try_recv() {
                        Ok(chunk) => bytes.extend(chunk?),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            *self = Self::Closed;
                            break;
                        }
                    }
                }
            }
            Self::Closed => {}
        }
        Ok(())
    }
}

/// Retain small documents for exact row counts. Large files use direct
/// seeks, while large pipes spill their history to an anonymous file.
pub struct Document {
    input: Input,
    bytes: Vec<u8>,
    decoder: Decoder,
    window: Option<Window>,
    mode: ColorMode,
    syntax: Syntax,
    records: bool,
    whole_patch: bool,
}

impl Document {
    pub fn open(
        mut input: Input,
        mode: ColorMode,
        syntax: Syntax,
        records: bool,
    ) -> io::Result<Self> {
        let mut bytes = Vec::new();
        let mut large = false;
        if let Input::File(file) = &mut input {
            let len = file.metadata()?.len();
            large = mode != ColorMode::Diff && len > LIMIT;
            file.take(if large { 8192 } else { len })
                .read_to_end(&mut bytes)?;
        }
        let mut doc = Self {
            input,
            bytes,
            decoder: Decoder::new(mode).with_syntax(syntax),
            window: None,
            mode,
            syntax,
            records,
            whole_patch: mode == ColorMode::Diff,
        };
        if large {
            doc.promote()?;
            if doc.whole_patch
                && let Input::File(file) = &mut doc.input
            {
                file.read_to_end(&mut doc.bytes)?;
            }
        }
        Ok(doc)
    }

    fn promote(&mut self) -> io::Result<()> {
        let head = &self.bytes[..self.bytes.len().min(8192)];
        if self.mode == ColorMode::Auto
            && !matches!(self.syntax, Syntax::Explicit(_))
            && highlight::is_patch(&String::from_utf8_lossy(head))
        {
            self.whole_patch = true;
            return Ok(());
        }
        let file = match &self.input {
            Input::File(file) => file.try_clone()?,
            _ => {
                let mut file = tempfile::tempfile()?;
                file.write_all(&self.bytes)?;
                file
            }
        };
        self.window = Some(Window::new(file, self.mode, self.syntax, self.records)?);
        self.bytes = Vec::new();
        Ok(())
    }

    pub fn empty_pipe(&self) -> bool {
        self.window.is_none() && self.bytes.is_empty() && matches!(self.input, Input::Closed)
    }

    pub fn active(&self, following: bool) -> bool {
        self.input.active(following)
    }

    pub fn poll(&mut self, following: bool) -> io::Result<()> {
        if (self.window.is_none() || matches!(self.input, Input::Stream(_)))
            && self.active(following)
        {
            self.input.update(&mut self.bytes)?;
        }
        Ok(())
    }

    pub fn refresh(&mut self, pager: &mut Pager, area: Rect) -> io::Result<bool> {
        if self.window.is_none() && !self.whole_patch && self.bytes.len() as u64 > LIMIT {
            self.promote()?;
        }
        if let Some(window) = &mut self.window {
            let appended = !self.bytes.is_empty();
            if appended {
                window.append(&self.bytes, pager)?;
                self.bytes.clear();
            }
            return Ok(window.sync(pager, area)? || appended);
        }
        if let Some(update) = self.decoder.view_input(
            &self.bytes,
            self.active(pager.following),
            pager.pretty,
            self.records,
        )? {
            pager.update(update);
            pager.formatted = self.decoder.formatted;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::Write,
    };

    #[test]
    fn follows_appends_and_rewinds_on_truncation() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("flowless-{}-follow", std::process::id()));
        let mut writer = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        let mut input = Input::File(File::open(&path)?);
        fs::remove_file(path)?;

        let mut bytes = Vec::new();
        writer.write_all(b"first")?;
        input.update(&mut bytes)?;
        assert_eq!(bytes, b"first");
        writer.write_all(b" line\n")?;
        input.update(&mut bytes)?;
        assert_eq!(bytes, b"first line\n");
        writer.set_len(0)?;
        writer.rewind()?;
        writer.write_all(b"new")?;
        input.update(&mut bytes)?;
        assert_eq!(bytes, b"new");
        writer.set_len(0)?;
        input.update(&mut bytes)?;
        assert!(bytes.is_empty());
        Ok(())
    }

    #[test]
    fn drains_chunks_in_order_before_closing() -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        let mut input = Input::Stream(rx);
        let mut bytes = Vec::new();
        tx.send(Ok(b"one".to_vec())).unwrap();
        input.update(&mut bytes)?;
        input.update(&mut bytes)?;
        assert_eq!(bytes, b"one");
        assert!(input.active(false));

        tx.send(Ok(b" two".to_vec())).unwrap();
        tx.send(Ok(b" three".to_vec())).unwrap();
        drop(tx);
        input.update(&mut bytes)?;
        assert_eq!(bytes, b"one two three");
        assert!(!input.active(true));
        assert!(matches!(input, Input::Closed));
        Ok(())
    }

    #[test]
    fn stream_retries_interrupts_and_reports_read_failures() {
        struct Reader(usize);
        impl Read for Reader {
            fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::ErrorKind::Interrupted.into()),
                    2 => (&b"prefix"[..]).read(target),
                    3 => Err(io::ErrorKind::ConnectionReset.into()),
                    _ => panic!("read after failure"),
                }
            }
        }

        let mut input = Input::stream(Reader(0));
        let mut bytes = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if let Err(error) = input.update(&mut bytes) {
                assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
                assert_eq!(bytes, b"prefix");
                break;
            }
            assert!(input.active(false) && std::time::Instant::now() < deadline);
            thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
