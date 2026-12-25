use crossbeam_channel::{
    Receiver,
    TryRecvError,
};
use std::{
    fs::File,
    io::{
        self,
        Read,
        Seek,
        Write,
    },
    thread,
};

use crate::{
    decoder::{
        ColorMode,
        Decoder,
    },
    pager::{
        Pager,
        window::Window,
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
        let (tx, rx) = crossbeam_channel::bounded(16);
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
    colors: Option<Box<Decoder>>,
    window: Option<Window>,
    mode: ColorMode,
    syntax: Syntax,
    settings: crate::pretty::Settings,
}

impl Document {
    pub fn open(
        mut input: Input,
        mode: ColorMode,
        syntax: Syntax,
        settings: crate::pretty::Settings,
    ) -> io::Result<Self> {
        let mut bytes = Vec::new();
        let mut large = false;
        if let Input::File(file) = &mut input {
            let len = file.metadata()?.len();
            large = len > settings.limit();
            if !large {
                file.read_to_end(&mut bytes)?;
            }
        }
        let mut doc = Self {
            input,
            bytes,
            decoder: Decoder::new(mode).with_syntax(syntax),
            colors: None,
            window: None,
            mode,
            syntax,
            settings,
        };
        if large {
            doc.promote()?;
        }
        Ok(doc)
    }

    fn promote(&mut self) -> io::Result<()> {
        let file = match &self.input {
            Input::File(file) => file.try_clone()?,
            _ => {
                let mut file = tempfile::tempfile()?;
                file.write_all(&self.bytes)?;
                file
            }
        };
        self.window = Some(Window::new(file, self.mode, self.syntax, self.settings)?);
        self.bytes = Vec::new();
        Ok(())
    }

    pub fn chunks(&self) -> Option<&Receiver<io::Result<Vec<u8>>>> {
        match &self.input {
            Input::Stream(rx) => Some(rx),
            _ => None,
        }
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

    pub fn search(
        &mut self,
        pager: &mut Pager,
        check: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<()> {
        pager.run_search(self.window.as_mut(), check)
    }

    pub fn refresh(&mut self, pager: &mut Pager, area: Rect) -> io::Result<bool> {
        if self.window.is_none() && self.bytes.len() as u64 > self.settings.limit() {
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
        let mut anchor = None;
        if self.settings.detect_header != pager.detect_header {
            anchor = pager.row_anchor().filter(|_| !pager.original_header());
            self.settings.detect_header = pager.detect_header;
            self.decoder = Decoder::new(self.mode).with_syntax(self.syntax);
        }
        let mut changed = false;
        if !self.decoder.current(self.bytes.len(), pager.pretty) {
            if self.bytes.is_empty() {
                self.colors = None;
                self.decoder = Decoder::new(self.mode).with_syntax(self.syntax);
                pager.update(Default::default());
                pager.formatted = false;
                return Ok(true);
            }
            self.configure_colors(pager.pretty);
        }
        if let Some(update) = self
            .decoder
            .view_input(&self.bytes, pager.pretty, self.settings)?
        {
            if update.from_line == 0
                && let Some(colors) = &mut self.colors
            {
                **colors = Decoder::new(colors.mode()).with_syntax(self.syntax);
            }
            pager.update(update);
            if let Some(anchor) = anchor {
                pager.restore_row(anchor);
            }
            pager.formatted = self.decoder.formatted;
            changed = true;
        }
        if let Some(colors) = &mut self.colors {
            let visible = pager.visible_lines(area);
            if let Some(update) = colors.through(&self.bytes, visible + 16)? {
                pager.restyle(update);
                changed = true;
            }
        }
        Ok(changed)
    }

    // Index plain rows once for exact navigation. A separate decoder advances
    // the grammar through the visible prefix and a small margin as we scroll.
    fn configure_colors(&mut self, pretty: bool) {
        let deferred = if pretty {
            None
        } else {
            self.mode.deferred(self.syntax, &self.bytes)
        };
        if deferred != self.colors.as_deref().map(Decoder::mode) {
            self.decoder = match deferred {
                Some(_) => Decoder::new(ColorMode::Never),
                None => Decoder::new(self.mode).with_syntax(self.syntax),
            };
            self.colors =
                deferred.map(|mode| Box::new(Decoder::new(mode).with_syntax(self.syntax)));
        }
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
        let (tx, rx) = crossbeam_channel::unbounded();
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
