//! Raw CSV coloring for complete pages. Keep quotes, separators and source
//! line breaks intact. The general syntax engine handles ambiguous input.
use super::{
    Syntax,
    lines,
};
use ratatui::{
    style::{
        Color,
        Style,
    },
    text::{
        Line,
        Span,
        Text,
    },
};

// The Separated Values grammar cycles through five field scopes.
const COLORS: [u8; 5] = [6, 6, 3, 5, 2];

impl Syntax {
    pub fn csv_page(self, data: &[u8]) -> Option<Text<'static>> {
        let Self::File(language) = self else {
            return None;
        };
        if language.name != "Separated Values" || data.contains(&0x1b) {
            return None;
        }
        let text = std::str::from_utf8(data).ok()?;

        let mut output = Text::default();
        let mut column = 0;
        let mut quoted = false;
        for line in lines(text) {
            if line.is_empty() || line.len() > super::MAX_SYNTAX_LINE || line.contains('\\') {
                return None;
            }

            let mut row = Line::default();
            let mut start = 0;
            let mut bytes = line.bytes().enumerate().peekable();
            while let Some((i, byte)) = bytes.next() {
                match byte {
                    b'"' if quoted && bytes.next_if(|(_, b)| *b == b'"').is_some() => {
                        push_field(&mut row, &line[start..i], column);
                        // Escaped quotes have their own color in the grammar.
                        push(&mut row, &line[i..i + 2], Color::Indexed(6));
                        start = i + 2;
                    }
                    b'"' => quoted = !quoted,
                    b',' if !quoted => {
                        push_field(&mut row, &line[start..i], column);
                        row.push_span(Span::styled(",", Style::default().fg(Color::Reset)));
                        column += 1;
                        start = i + 1;
                    }
                    b'\t' | b';' | b'|' if !quoted && column == 0 => return None,
                    _ => {}
                }
            }
            push_field(&mut row, &line[start..], column);
            output.lines.push(row);
            if !quoted {
                column = 0;
            }
        }
        (!quoted).then_some(output)
    }
}

fn push_field(row: &mut Line<'static>, value: &str, column: usize) {
    push(row, value, Color::Indexed(COLORS[column % COLORS.len()]));
}

fn push(row: &mut Line<'static>, value: &str, color: Color) {
    if !value.is_empty() {
        row.push_span(Span::styled(value.to_owned(), Style::default().fg(color)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{
        Source,
        language,
    };

    fn compare(text: &str) {
        let csv = language("csv").unwrap();
        let expected = Source::new(csv).highlight(text);
        let actual = Syntax::File(csv).csv_page(text.as_bytes()).unwrap();
        assert_eq!(actual.lines.len(), expected.lines.len());
        for (a, b) in actual.lines.iter().zip(&expected.lines) {
            let cells = |l: &Line<'_>| {
                l.spans
                    .iter()
                    .flat_map(|s| s.content.chars().map(|c| (c, s.style)))
                    .collect::<Vec<_>>()
            };
            assert_eq!(cells(a), cells(b), "{a}");
        }
    }

    #[test]
    fn raw_page_matches_grammar() {
        compare(
            "a,b,c,d,e,f,g,h,i,j,k,l\r\n1,,3,\"quote, \"\"界\"\"\",5,6,\r\n2,3,\"first\nsecond\",4\nx,y,z",
        );
        compare("A,B,C,D,E\n100,Calibration\tverified,42,\"x,y\",last\n");
        compare(",1,2,,4,\"\",5,");
    }

    #[test]
    fn defer_ambiguous_input_and_overrides() {
        let csv = language("csv").unwrap();
        for text in [
            "a,b\n\nx,y,z",
            "a\tb,c",
            "a,\"open",
            "a,\x1b[0mb",
            &"a".repeat(17000),
        ] {
            assert!(Syntax::File(csv).csv_page(text.as_bytes()).is_none());
        }
        assert!(Syntax::Explicit(csv).csv_page(b"a,b").is_none());
    }
}
