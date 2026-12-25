mod table;
pub use table::{
    TableLayout,
    TableRow,
};
mod formats;
pub const DEFAULT_INDENT: u8 = 2;
pub use formats::{
    Format,
    Paging,
    Settings,
};
use serde_json::value::RawValue;
use std::io::{
    self,
    BufRead,
    BufReader,
    Read,
    Seek,
    Write,
};

// Validate one complete document, then change whitespace only. Round-tripping
// through a map would lose duplicate keys and could rewrite numeric literals.
pub fn json(input: &[u8], indent: usize) -> Option<Vec<u8>> {
    let raw: &RawValue = serde_json::from_slice(input).ok()?;
    fragment(raw.get().as_bytes(), Context::default(), indent)
}

// A checkpoint records the indentation and string context at a page edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    depth: i64,
    quoted: bool,
}

impl Context {
    // A doubled CSV quote toggles twice. Only newlines outside a quoted
    // field can separate pages, whether we seek forward or backward.
    pub fn scan_table(mut self, data: &[u8], reverse: bool) -> (Self, Option<(usize, Self)>) {
        let mut cut = None;
        for n in 0..data.len() {
            let i = if reverse { data.len() - 1 - n } else { n };
            if data[i] == b'"' {
                self.quoted = !self.quoted;
            } else if data[i] == b'\n' && !self.quoted && (!reverse || i + 1 < data.len()) {
                cut = Some((i + 1, self));
            }
        }
        (self, cut)
    }

    // Walk from either known edge. In reverse a closing bracket enters a
    // container. Only unescaped quotes change whether punctuation is literal.
    pub fn scan(mut self, data: &[u8], reverse: bool) -> (Self, Option<(usize, Self)>) {
        let mut cut = None;
        for n in 0..data.len() {
            let i = if reverse { data.len() - 1 - n } else { n };
            if data[i] == b'"' {
                if data[..i].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0 {
                    self.quoted = !self.quoted;
                }
            } else if !self.quoted {
                let delta = match data[i] {
                    b'[' | b'{' => 1,
                    b']' | b'}' => -1,
                    b',' if i + 1 < data.len() => {
                        cut = Some((i + 1, self));
                        0
                    }
                    _ => 0,
                };
                self.depth += if reverse { -delta } else { delta };
            }
        }
        (self, cut)
    }
}

#[derive(Default)]
struct Formatter {
    indent: usize,
    state: Context,
    previous: Option<u8>,
    escaped: bool,
}

impl Formatter {
    fn feed(&mut self, input: &[u8], output: &mut Vec<u8>) -> Option<()> {
        for &byte in input {
            if self.state.quoted {
                output.push(byte);
                if !self.escaped && byte == b'"' {
                    self.state.quoted = false;
                }
                self.escaped = !self.escaped && byte == b'\\';
            } else {
                if byte.is_ascii_whitespace() {
                    continue;
                }
                let closing = matches!(byte, b'}' | b']');
                let opened = matches!(self.previous, Some(b'{' | b'['));
                if closing {
                    self.state.depth -= 1;
                }
                if !(0..=128).contains(&self.state.depth) {
                    return None;
                }
                if self.previous == Some(b':') {
                    output.push(b' ');
                } else if self.previous.is_none()
                    || self.previous == Some(b',')
                    || opened != closing
                {
                    if self.previous.is_some() {
                        output.push(b'\n');
                    }
                    output.extend(std::iter::repeat_n(
                        b' ',
                        self.state.depth as usize * self.indent,
                    ));
                }
                output.push(byte);
                self.state.quoted = byte == b'"';
                if matches!(byte, b'{' | b'[') {
                    self.state.depth += 1;
                    if self.state.depth > 128 {
                        return None;
                    }
                }
            }
            self.previous = Some(byte);
        }
        Some(())
    }
}

pub fn fragment(input: &[u8], state: Context, indent: usize) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(input.len());
    Formatter {
        state,
        indent,
        ..Formatter::default()
    }
    .feed(input, &mut output)?;
    output.push(b'\n');
    Some(output)
}

// Check depth in the same pass that validates syntax. Feed the original
// bytes to serde, since changing whitespace could hide syntax errors.
struct Checked<R> {
    input: R,
    formatter: Formatter,
    scratch: Vec<u8>,
    deep: bool,
}

impl<R: Read> Read for Checked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        self.scratch.clear();
        self.deep |= self.formatter.feed(&buf[..n], &mut self.scratch).is_none();
        Ok(n)
    }
}

// A redirect must preserve invalid input, even if the error is at EOF.
// Validate without building a value tree, then replay with bounded buffers.
pub fn redirect(
    mut input: impl Read + Seek,
    mut output: impl Write,
    indent: usize,
) -> io::Result<()> {
    let mut check = Checked {
        input: &mut input,
        formatter: Formatter {
            indent,
            ..Default::default()
        },
        scratch: Vec::new(),
        deep: false,
    };
    let valid =
        serde_json::from_reader::<_, serde_core::de::IgnoredAny>(BufReader::new(&mut check));
    let deep = check.deep;
    if let Err(ref e) = valid
        && e.is_io()
    {
        return Err(io::Error::other(e.to_string()));
    }
    input.rewind()?;
    if deep || valid.is_err() {
        io::copy(&mut input, &mut output)?;
        return Ok(());
    }
    let mut reader = BufReader::new(input);
    let mut formatter = Formatter {
        indent,
        ..Default::default()
    };
    let mut buffer = Vec::new();
    loop {
        let chunk = reader.fill_buf()?;
        let n = chunk.len();
        if n == 0 {
            break;
        }
        buffer.clear();
        formatter
            .feed(chunk, &mut buffer)
            .ok_or_else(|| io::Error::other("JSON changed during formatting"))?;
        output.write_all(&buffer)?;
        reader.consume(n);
    }
    output.write_all(b"\n")
}

pub fn records(input: &[u8], strip: bool, indent: usize) -> Vec<u8> {
    let clean;
    let input = if strip && input.contains(&0x1b) {
        clean = anstream::adapter::strip_bytes(input).into_vec();
        clean.as_slice()
    } else {
        input
    };
    let mut output = Vec::new();
    for line in input.split_inclusive(|&b| b == b'\n') {
        if let Some(record) = json(line, indent) {
            output.extend(record);
        } else {
            output.extend_from_slice(line);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_spaces_per_level_preserve_order_and_literal_values() {
        let raw = r#" { "z" : [true, null, { }, [ ]], "a":1.00e+10,"a":123456789012345678901234567890, "s": "☃ \" , : {} \\ \u0041" } "#;
        let expected = r#"{
  "z": [
    true,
    null,
    {},
    []
  ],
  "a": 1.00e+10,
  "a": 123456789012345678901234567890,
  "s": "☃ \" , : {} \\ \u0041"
}
"#;
        assert_eq!(json(raw.as_bytes(), 2).unwrap(), expected.as_bytes());
        assert_eq!(json(expected.as_bytes(), 2).unwrap(), expected.as_bytes());
        assert_eq!(json(b"  false ", 2).unwrap(), b"false\n");
    }

    #[test]
    fn redirect_preserves_invalid_input_and_surfaces_read_errors() {
        use std::io::Cursor;
        for data in [
            "[1] bad".to_owned(),
            format!("{}{}", "[".repeat(129), "]".repeat(129)),
        ] {
            let mut output = Vec::new();
            redirect(Cursor::new(data.as_bytes()), &mut output, 2).unwrap();
            assert_eq!(data.as_bytes(), output);
        }
        assert!(fragment(b"]", Context::default(), 2).is_none());
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("read failed"))
            }
        }
        impl Seek for Broken {
            fn seek(&mut self, _: io::SeekFrom) -> io::Result<u64> {
                panic!()
            }
        }
        assert!(redirect(Broken, Vec::new(), 2).is_err());
    }

    #[test]
    fn leaves_non_documents_and_excessive_nesting_alone() {
        for input in [
            b"".as_slice(),
            b"{",
            b"[1,]",
            b"{}\n{}",
            b"plain",
            b"\"\xff\"",
        ] {
            assert!(json(input, 2).is_none());
        }
        let deep = format!("{}{}", "[".repeat(129), "]".repeat(129));
        assert!(json(deep.as_bytes(), 2).is_none());
    }
}
