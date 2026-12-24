use serde_json::value::RawValue;

// Validate one complete document, then change whitespace only. Round-tripping
// through a map would lose duplicate keys and could rewrite numeric literals.
pub fn json(input: &[u8]) -> Option<Vec<u8>> {
    let raw: &RawValue = serde_json::from_slice(input).ok()?;
    let mut bytes = raw.get().bytes();
    let mut output = Vec::with_capacity(raw.get().len());
    let mut depth = 0;
    let mut previous = 0;

    while let Some(byte) = bytes.next() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        let closing = matches!(byte, b'}' | b']');
        let opened = matches!(previous, b'{' | b'[');
        if closing {
            depth -= 1;
        }
        if previous == b':' {
            output.push(b' ');
        } else if previous == b',' || opened != closing {
            output.push(b'\n');
            output.extend(std::iter::repeat_n(b' ', depth * 2));
        }

        output.push(byte);
        if byte == b'"' {
            // Quoted punctuation and escaped quotes are literal content.
            loop {
                let ch = bytes.next()?;
                output.push(ch);
                match ch {
                    b'\\' => output.push(bytes.next()?),
                    b'"' => break,
                    _ => {}
                }
            }
        } else if matches!(byte, b'{' | b'[') {
            depth += 1;
            // Bound indentation growth for pathologically nested input.
            if depth > 128 {
                return None;
            }
        }
        previous = byte;
    }
    output.push(b'\n');
    Some(output)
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
        assert_eq!(json(raw.as_bytes()).unwrap(), expected.as_bytes());
        assert_eq!(json(expected.as_bytes()).unwrap(), expected.as_bytes());
        assert_eq!(json(b"  false ").unwrap(), b"false\n");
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
            assert!(json(input).is_none());
        }
        let deep = format!("{}{}", "[".repeat(129), "]".repeat(129));
        assert!(json(deep.as_bytes()).is_none());
    }
}
