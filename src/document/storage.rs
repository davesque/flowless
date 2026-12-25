//! The cache needs exact byte ranges, including for streams spooled to disk.
use std::{
    fs::File,
    io::{
        self,
        Read,
        Seek,
        SeekFrom,
        Write,
    },
    ops::Range,
};

pub trait Storage: 'static {
    fn len(&self) -> io::Result<u64>;
    fn read_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()>;
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;

    fn read(&mut self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let mut data = vec![0; (range.end - range.start) as usize];
        self.read_at(range.start, &mut data)?;
        Ok(data)
    }
}

impl Storage for File {
    fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }
    fn read_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.read_exact(bytes)
    }
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.seek(SeekFrom::End(0))?;
        self.write_all(bytes)
    }
}
