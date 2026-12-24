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
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                };
                if tx.send(chunk).is_err() {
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

    // Return the length of the unchanged prefix, including after truncation.
    pub fn update(&mut self, bytes: &mut Vec<u8>) -> io::Result<usize> {
        let mut kept = bytes.len();
        match self {
            Self::File(file) => {
                let len = file.metadata()?.len();
                if len < kept as u64 {
                    file.rewind()?;
                    bytes.clear();
                    kept = 0;
                }
                if len > kept as u64 {
                    file.take(BATCH as u64).read_to_end(bytes)?;
                }
            }
            Self::Stream(rx) => {
                while bytes.len() - kept < BATCH {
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
        Ok(kept)
    }
}
