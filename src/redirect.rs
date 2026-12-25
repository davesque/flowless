use crate::{
    cli::Options,
    pretty::Strategy,
};
use std::{
    fs::File,
    io::{
        self,
        BufRead,
        BufReader,
        Read,
        Seek,
        Write,
    },
};

impl Options {
    pub fn redirect_file(&self, file: File) -> io::Result<()> {
        let settings = self.settings();
        if self.pretty_enabled()
            && settings.supports_seek()
            && !self.no_color
            && file.metadata()?.is_file()
            && file.metadata()?.len() > settings.limit()
        {
            return settings.redirect_large(file, io::stdout().lock());
        }
        self.redirect(file)
    }

    fn copy(
        &self,
        mut input: impl Read,
        mut output: impl Write + anstream::stream::AsLockedWrite,
    ) -> io::Result<()> {
        if self.no_color {
            io::copy(&mut input, &mut anstream::StripStream::new(output))?;
        } else {
            io::copy(&mut input, &mut output)?;
        }
        Ok(())
    }

    pub fn redirect(&self, mut input: impl Read) -> io::Result<()> {
        let mut output = io::stdout().lock();
        let settings = self.settings();
        if !self.pretty_enabled() {
            return self.copy(input, output);
        }
        if settings.format.strategy() == Strategy::Records {
            let mut reader = BufReader::new(input);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line)? != 0 {
                if self.no_color {
                    line = anstream::adapter::strip_bytes(&line).into_vec();
                }
                output.write_all(
                    &settings
                        .render(&line)
                        .unwrap_or_else(|| std::mem::take(&mut line)),
                )?;
                line.clear();
            }
            return Ok(());
        }

        let mut bytes = Vec::new();
        (&mut input)
            .take(settings.limit() + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > settings.limit() {
            let source = bytes.as_slice().chain(input);
            if settings.format.whole() {
                return self.copy(source, output);
            }
            let mut spool = tempfile::tempfile()?;
            self.copy(source, &mut spool)?;
            spool.rewind()?;
            return settings.redirect_large(spool, output);
        }
        if self.no_color {
            bytes = anstream::adapter::strip_bytes(&bytes).into_vec();
        }
        output.write_all(&settings.render(&bytes).unwrap_or(bytes))
    }
}
