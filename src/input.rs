use std::{
    fs::File,
    io::{
        self,
        Read,
        Seek,
    },
    sync::mpsc::{
        self,
        Receiver,
        TryRecvError,
    },
    thread,
};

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
