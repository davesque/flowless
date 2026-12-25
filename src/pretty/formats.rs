use crate::syntax::{
    self,
    Syntax,
};
use std::{
    io::{
        self,
        Read,
        Seek,
        Write,
    },
    path::Path,
};

use clap::ValueEnum;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, ValueEnum)]
pub enum Format {
    #[default]
    Json,
    #[value(alias = "ndjson")]
    Jsonl,
    Csv,
    Tsv,
    Toml,
    #[value(alias = "yml")]
    Yaml,
    Xml,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Paging {
    Text,
    Json,
    Records,
    Table,
}

impl Format {
    pub fn paging(self, sample: &[u8]) -> Paging {
        match self {
            Self::Csv | Self::Tsv => Paging::Table,
            Self::Jsonl => Paging::Records,
            Self::Json
                if matches!(
                    sample.iter().find(|b| !b.is_ascii_whitespace()),
                    Some(b'{' | b'[')
                ) =>
            {
                Paging::Json
            }
            _ => Paging::Text,
        }
    }

    pub fn detect(path: Option<&Path>) -> Self {
        path.and_then(Path::extension)
            .and_then(|ext| ext.to_str())
            .and_then(|ext| Self::from_str(ext, true).ok())
            .unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Jsonl => "JSONL",
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Toml => "TOML",
            Self::Yaml => "YAML",
            Self::Xml => "XML",
        }
    }

    pub fn syntax(self) -> Syntax {
        let token = if self == Self::Jsonl {
            "json"
        } else {
            self.label()
        };
        syntax::language(token).map_or(Syntax::Off, Syntax::File)
    }

    pub fn table(self) -> bool {
        matches!(self, Self::Csv | Self::Tsv)
    }

    pub fn whole(self) -> bool {
        matches!(self, Self::Toml | Self::Yaml | Self::Xml)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub format: Format,
    pub indent: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Json,
            indent: usize::from(super::DEFAULT_INDENT),
        }
    }
}

impl Settings {
    pub fn limit(self) -> u64 {
        if self.format.whole() {
            2 * 1024 * 1024
        } else {
            crate::document::cache::LIMIT
        }
    }

    pub fn redirect_large(self, input: impl Read + Seek, output: impl Write) -> io::Result<()> {
        if self.format.table() {
            self.write_table(input, output).map(|_| ())
        } else {
            super::redirect(input, output, self.indent)
        }
    }

    pub fn render(self, input: &[u8]) -> Option<Vec<u8>> {
        match self.format {
            Format::Json => super::json(input, self.indent),
            Format::Jsonl => Some(super::records(input, false, self.indent)),
            Format::Csv | Format::Tsv => self.table(input),
            Format::Toml | Format::Yaml | Format::Xml => {
                let source = std::str::from_utf8(input).ok()?;
                let text = match self.format {
                    Format::Toml => {
                        let doc = taplo::parser::parse(source);
                        if !doc.errors.is_empty() {
                            return None;
                        }
                        let options = taplo::formatter::Options {
                            indent_string: " ".repeat(self.indent),
                            array_auto_collapse: false,
                            ..Default::default()
                        };
                        taplo::formatter::format_syntax(doc.into_syntax(), options)
                    }
                    Format::Yaml => {
                        let mut options = pretty_yaml::config::FormatOptions::default();
                        options.layout.indent_width = self.indent;
                        pretty_yaml::format_text(source, &options).ok()?
                    }
                    _ => xml(source, self.indent)?,
                };
                Some(text.into_bytes())
            }
        }
    }
}

// Work from source ranges so entity references, namespace prefixes, quotes,
// comments, and mixed text content survive without reserialization.
fn xml(source: &str, indent: usize) -> Option<String> {
    fn element(
        node: roxmltree::Node<'_, '_>,
        source: &str,
        out: &mut String,
        indent: usize,
        depth: usize,
    ) -> Option<()> {
        if depth > 128 {
            return None;
        }
        let range = node.range();
        let original = &source[range.clone()];
        let mut children = node.children().filter(|n| !n.is_text()).peekable();
        if children.peek().is_none()
            || node.attribute(("http://www.w3.org/XML/1998/namespace", "space")) == Some("preserve")
            || node.children().any(|n| {
                n.is_text()
                    && !source[n.range()]
                        .trim_matches([' ', '\t', '\r', '\n'])
                        .is_empty()
            })
        {
            out.push_str(original);
            return Some(());
        }
        // Text ranges can omit adjacent CDATA delimiters. Keep each such
        // parent intact, even if the CDATA contains only spaces.
        let mut end = range.start;
        for child in children.clone() {
            if source[end..child.range().start].contains("<![CDATA[") {
                out.push_str(original);
                return Some(());
            }
            end = child.range().end;
        }
        if source[end..range.end].contains("<![CDATA[") {
            out.push_str(original);
            return Some(());
        }
        end = range.start;
        for child in children {
            if end == range.start {
                out.push_str(source[range.start..child.range().start].trim_end());
            }
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', indent * (depth + 1)));
            element(child, source, out, indent, depth + 1)?;
            end = child.range().end;
        }
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', indent * depth));
        out.push_str(source[end..range.end].trim_start());
        Some(())
    }
    let doc = roxmltree::Document::parse(source).ok()?;
    let root = doc.root_element();
    let mut out = String::new();
    let before = source[..root.range().start].trim_end();
    if !before.is_empty() {
        out.push_str(before);
        out.push('\n');
    }
    element(root, source, &mut out, indent, 0)?;
    out.push_str(source[root.range().end..].trim_end());
    out.push('\n');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(format: Format, source: &str, indent: usize) -> String {
        let bytes = Settings { format, indent }
            .render(source.as_bytes())
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn extensions_and_aliases_are_case_insensitive() {
        for (path, format) in [
            ("table.CSV", Format::Csv),
            ("table.tsv", Format::Tsv),
            ("Cargo.toml", Format::Toml),
            ("conf.YML", Format::Yaml),
            ("config.yaml", Format::Yaml),
            ("test.xml", Format::Xml),
            ("input.ndjson", Format::Jsonl),
            ("unknown", Format::Json),
        ] {
            assert_eq!(Format::detect(Some(Path::new(path))), format);
            assert!(!format.label().is_empty());
            if !format.table() {
                assert!(format.syntax().resolve(b"").is_some());
            }
        }
    }

    #[test]
    fn tables_align_terminal_cells_and_escape_embedded_line_breaks() {
        assert_eq!(
            render(
                Format::Csv,
                "x,y\r\n界,1\r\n\"a,b\",\"line\n\"\"2\"\"\"\r\n",
                2
            ),
            "x    y\n界   1\na,b  line\\n\"2\"\n"
        );
        assert_eq!(
            render(Format::Tsv, "id\tvalue\na\t123\n", 4),
            "id    value\na       123\n"
        );
        assert_eq!(render(Format::Csv, "a,,z\nb,2,\n", 2), "a     z\nb  2  \n");
    }

    #[test]
    fn config_files_keep_comments_and_structure() {
        let toml = "[package]\n# note\nnums=[\n1,2\n]\n";
        assert_eq!(
            render(Format::Toml, toml, 2),
            "[package]\n# note\nnums = [\n  1,\n  2,\n]\n"
        );
        assert!(render(Format::Toml, toml, 4).contains("\n    2,"));
        let yaml = "root:\n    # note\n    names:\n        - one\n        - two\n";
        assert_eq!(
            render(Format::Yaml, yaml, 2),
            "root:\n  # note\n  names:\n    - one\n    - two\n"
        );
        assert_eq!(render(Format::Yaml, yaml, 4), yaml);
    }

    #[test]
    fn xml_retains_mixed_text_entities_and_whitespace_signals() {
        let source = r#"<?xml version="1.0"?><r><!--hello--><p>Hello <b/> world &amp; more</p><n><leaf/></n></r>"#;
        assert_eq!(
            render(Format::Xml, source, 2),
            "<?xml version=\"1.0\"?>\n<r>\n  <!--hello-->\n  <p>Hello <b/> world &amp; more</p>\n  <n>\n    <leaf/>\n  </n>\n</r>\n"
        );
        for value in [
            r#"<p xml:space="preserve"> <a/>  <b/> </p>"#,
            "<p><a/> <![CDATA[ ]]><b/></p>",
            "<p><b/><![CDATA[ ]]></p>",
            "<p><b/> <![CDATA[ ]]></p>",
            "<p>\u{a0}<a/></p>",
        ] {
            assert_eq!(render(Format::Xml, value, 4), format!("{value}\n"));
        }
    }

    #[test]
    fn invalid_or_unsafe_expansion_falls_back_to_original() {
        for (format, input) in [
            (Format::Csv, "a,b\nx,y,z"),
            (Format::Csv, "a,b\nx,\"bad"),
            (Format::Tsv, "one"),
            (Format::Toml, "key = ["),
            (Format::Yaml, "key: [oops"),
            (Format::Xml, "<x></y>"),
        ] {
            assert!(
                Settings { format, indent: 2 }
                    .render(input.as_bytes())
                    .is_none(),
                "{format:?}"
            );
        }
        let deep = format!("{}{}", "<r>".repeat(130), "</r>".repeat(130));
        assert!(xml(&deep, 2).is_none());
        let wide = format!("{},b\n{}", "z".repeat(4096), "1,2\n".repeat(80));
        assert!(
            Settings {
                format: Format::Csv,
                indent: 2
            }
            .render(wide.as_bytes())
            .is_none()
        );
    }
}
