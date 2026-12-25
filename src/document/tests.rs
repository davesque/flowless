//! Random access to the pathological JSON demo, without a file or a GiB buffer.
use super::storage::Storage;
use std::io;

pub const MIB: u64 = 1 << 20;
pub const SIZE: u64 = 1024 * MIB;
const QUOTED: &str = r#"漢字 🌎 é \\\" , { [ ] } : \n\t\r \\\\"#;

pub struct Pathological {
    depth: String,
    row: String,
}

impl Default for Pathological {
    fn default() -> Self {
        let mut depth = String::new();
        for level in (0..100).step_by(2).rev() {
            depth.push_str(&format!(r#"[{{"level{level}":"#));
        }
        depth.push_str(r#""deepest leaf""#);
        depth.push_str(&"}]".repeat(50));
        let row = format!(
            r#"{{"quoted":"{QUOTED}","flags":[true,false,null,{{}},[]],"reading":{{"value":-9.12e-43,"id":123456789012345678901234567890}},"text":"{}"}},"#,
            "x".repeat(361)
        );
        Self { depth, row }
    }
}

impl Pathological {
    fn segment(&self, index: u64, mut skip: usize, mut out: &mut [u8]) {
        let lead = if index == 0 {
            r#"{"marker":"START-FLOWLESS","segments":["#
        } else {
            ","
        };
        let head = format!(r#"{lead}{{"index":{index},"depth":{},"rows":["#, self.depth);
        let rows = if index.is_multiple_of(16) { 1739 } else { 1986 };
        let boundary = r#"0],"boundary":""#;
        let tail = if index == 1023 {
            r#""}],"markerEnd":"END-FLOWLESS"}"#
        } else {
            r#""}"#
        };
        let padding =
            MIB as usize - head.len() - self.row.len() * rows - boundary.len() - tail.len();
        for (pattern, count) in [
            (head.as_str(), 1),
            (&self.row, rows),
            (boundary, 1),
            (QUOTED, padding / QUOTED.len()),
            ("z", padding % QUOTED.len()),
            (tail, 1),
        ] {
            let len = pattern.len() * count;
            if skip >= len {
                skip -= len;
                continue;
            }
            let n = out.len().min(len - skip);
            let (chunk, rest) = out.split_at_mut(n);
            let start = skip % pattern.len();
            let first = n.min(pattern.len() - start);
            chunk[..first].copy_from_slice(&pattern.as_bytes()[start..start + first]);
            let mut filled = first;
            while filled < n {
                let span = (n - filled).min(pattern.len());
                chunk[filled..filled + span].copy_from_slice(&pattern.as_bytes()[..span]);
                filled += span;
            }
            out = rest;
            if out.is_empty() {
                break;
            }
            skip = 0;
        }
    }
}

impl Storage for Pathological {
    fn len(&self) -> io::Result<u64> {
        Ok(SIZE)
    }

    fn read_at(&mut self, mut offset: u64, mut out: &mut [u8]) -> io::Result<()> {
        if offset > SIZE || out.len() as u64 > SIZE - offset {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        while !out.is_empty() {
            let skip = (offset % MIB) as usize;
            let n = out.len().min(MIB as usize - skip);
            self.segment(offset / MIB, skip, &mut out[..n]);
            out = &mut out[n..];
            offset += n as u64;
        }
        Ok(())
    }

    fn append(&mut self, _: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[test]
#[ignore = "optional comparison with local 1 GiB scratch file"]
fn compare_scratch() {
    let mut file = std::fs::File::open("scratch/pathological.json").unwrap();
    assert_eq!(file.len().unwrap(), SIZE);
    let mut demo = Pathological::default();
    for i in 0..1024 {
        if i % 128 == 0 {
            println!("Comparing segment {i} of 1024...");
        }
        let range = i * MIB..(i + 1) * MIB;
        let expected = file.read(range.clone()).unwrap();
        let actual = demo.read(range).unwrap();
        if let Some(j) = actual.iter().zip(&expected).position(|(a, b)| a != b) {
            panic!(
                "segment {i} byte {j}: {:?} vs {:?}",
                &actual[j..(j + 40).min(actual.len())],
                &expected[j..(j + 40).min(actual.len())]
            );
        }
    }
}

#[test]
fn overlapping_reads_are_consistent_across_segments_and_unicode() {
    let mut file = Pathological::default();
    for index in [0, 1, 9, 10, 16, 99, 100, 999, 1000, 1023] {
        let start = (index * MIB).saturating_sub(4096);
        let end = index * MIB + 4096;
        let whole = file.read(start..end).unwrap();
        for step in [1, 43, 173, 511] {
            let mut pieces = vec![0; whole.len()];
            for (n, chunk) in pieces.chunks_mut(step).enumerate() {
                file.read_at(start + (n * step) as u64, chunk).unwrap();
            }
            assert!(pieces == whole);
        }
        assert!(String::from_utf8_lossy(&whole).contains(&format!(r#""index":{index},"depth""#)));
    }
    assert_eq!(file.read(SIZE - 14..SIZE).unwrap(), br#"END-FLOWLESS"}"#);
    assert!(file.read(SIZE..SIZE).unwrap().is_empty());
    assert_eq!(
        file.read(SIZE..SIZE + 1).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn multibyte_characters_and_crlf_survive_a_read_boundary() {
    use super::long::{
        LongLine,
        boundary,
    };
    use std::io::Write;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all("a界🌎".as_bytes()).unwrap();
    let mut line = LongLine::new(0..8, false);
    assert_eq!(line.load(&mut file, 0..6).unwrap(), "a界".as_bytes());
    assert_eq!(line.load(&mut file, 2..8).unwrap(), "🌎".as_bytes());
    assert_eq!(line.part, 4..8);
    file.write_all(&vec![b'x'; MIB as usize - 9]).unwrap();
    file.write_all(b"\r\nnext").unwrap();
    assert_eq!(boundary(&mut file, 0, MIB + 5).unwrap(), MIB + 1);
    assert_eq!(boundary(&mut file, MIB + 5, 0).unwrap(), MIB + 1);
}

#[test]
fn a_slice_can_end_inside_a_run_of_escapes_or_at_a_damaged_eof() {
    use super::long::LongLine;
    use std::io::Write;

    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&[b'\\'; 101]).unwrap();
    let mut line = LongLine::new(0..101, true);
    assert_eq!(line.load(&mut file, 20..71).unwrap().len(), 50);
    assert_eq!(line.load(&mut file, 20..101).unwrap().len(), 81);
    assert_eq!(line.part.end, 101);
}
