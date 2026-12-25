//! Color single-line JSON fragments using the page's string checkpoint.
//! A block can start inside a value, where restarting the full grammar
//! would mistake punctuation and escaped quotes for structure.
use super::Syntax;
use ratatui::{
    style::Color,
    text::{
        Line,
        Span,
        Text,
    },
};

impl Syntax {
    pub fn json_page(self, data: &[u8], mut quoted: bool) -> Option<Text<'static>> {
        let Self::File(language) = self else {
            return None;
        };
        if language.name != "JSON" || data.iter().any(|&b| b < b' ') {
            return None;
        }
        let text = std::str::from_utf8(data).ok()?;
        let mut line = Line::default();
        let mut i = 0;
        while i < data.len() {
            let start = i;
            if quoted || data[i] == b'"' {
                let first = line.spans.len();
                if !quoted {
                    i += 1;
                }
                quoted = false;
                let mut part = start;
                while i < data.len() {
                    match data[i] {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' => {
                            if i > part {
                                line.push_span(Span::raw(text[part..i].to_owned()));
                            }
                            let len = match data.get(i + 1)? {
                                b'u' if data
                                    .get(i + 2..i + 6)?
                                    .iter()
                                    .all(u8::is_ascii_hexdigit) =>
                                {
                                    6
                                }
                                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => 2,
                                _ => return None,
                            };
                            let escape = text.get(i..i + len)?;
                            line.push_span(Span::styled(escape.to_owned(), Color::Indexed(6)));
                            i += len;
                            part = i;
                        }
                        _ => i += 1,
                    }
                }
                if i > part {
                    line.push_span(Span::raw(text[part..i].to_owned()));
                }
                let key = text[i..].trim_start_matches(' ').starts_with(':');
                let color = Color::Indexed(if key { 4 } else { 2 });
                for span in &mut line.spans[first..] {
                    span.style.fg.get_or_insert(color);
                }
            } else {
                let punctuation =
                    |b: u8| matches!(b, b'{' | b'}' | b'[' | b']' | b',' | b':' | b' ');
                let color = if punctuation(data[i]) {
                    while i < data.len() && punctuation(data[i]) {
                        i += 1;
                    }
                    Color::Reset
                } else {
                    // Numbers and the literals true, false and null share a color.
                    while i < data.len()
                        && matches!(data[i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'a'..=b'z' | b'E')
                    {
                        i += 1;
                    }
                    if start == i {
                        return None;
                    }
                    Color::Indexed(3)
                };
                line.push_span(Span::styled(text[start..i].to_owned(), color));
            }
        }
        Some(Text::from(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{
        Source,
        language,
    };

    #[test]
    fn matches_json_grammar_including_escaped_keys_and_values() {
        let json = language("json").unwrap();
        let text = r#"{"a\t" : [-9.7e-4, true, null, false, "a\n\u1234\/\"漢字 🌎", {}, []]}"#;
        let expected = Source::new(json).line(text);
        let actual = Syntax::File(json)
            .json_page(text.as_bytes(), false)
            .unwrap();
        let cells = |line: &Line<'_>| {
            line.spans
                .iter()
                .flat_map(|s| s.content.chars().map(|c| (c, s.style)))
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(&actual.lines[0]), cells(&expected));
    }

    #[test]
    fn fragment_inside_a_string_preserves_text_and_resumes_structure() {
        let json = Syntax::File(language("json").unwrap());
        let text = r#"漢字 [123] \" }","key":"unfinished"#;
        let actual = json.json_page(text.as_bytes(), true).unwrap();
        let line = &actual.lines[0];
        assert_eq!(line.to_string(), text);
        assert_eq!(line.spans[0].style.fg, Some(Color::Indexed(2)));
        assert_eq!(line.spans[1].style.fg, Some(Color::Indexed(6)));
        assert_eq!(line.spans[4].style.fg, Some(Color::Indexed(4)));
        assert_eq!(line.spans.last().unwrap().style.fg, Some(Color::Indexed(2)));
    }

    #[test]
    fn defer_controls_incomplete_escapes_and_overrides() {
        let json = language("json").unwrap();
        for bytes in [
            b"[\n]".as_slice(),
            b"\x1b[0m",
            b"\"\\u1",
            b"\"\\",
            b"\"\\uXYZW",
            b"\xff",
        ] {
            assert!(Syntax::File(json).json_page(bytes, false).is_none());
        }
        assert!(Syntax::Explicit(json).json_page(b"[]", false).is_none());
        assert!(
            Syntax::File(language("js").unwrap())
                .json_page(b"[]", false)
                .is_none()
        );
    }
}
