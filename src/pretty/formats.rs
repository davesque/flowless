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

/// How a format can be processed when the input exceeds the in-memory limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    Whole,
    Fragments,
    Records,
    Table,
}

impl Format {
    pub fn strategy(self) -> Strategy {
        match self {
            Self::Json => Strategy::Fragments,
            Self::Jsonl => Strategy::Records,
            Self::Csv | Self::Tsv => Strategy::Table,
            Self::Toml | Self::Yaml | Self::Xml => Strategy::Whole,
        }
    }

    pub fn paging(self, sample: &[u8]) -> Paging {
        match self.strategy() {
            Strategy::Table => Paging::Table,
            Strategy::Records => Paging::Records,
            Strategy::Fragments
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

    pub fn detect(path: &Path) -> Self {
        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(|ext| Self::from_str(ext, true).ok())
            .unwrap_or_default()
    }

    pub fn from_language(language: syntax::Language) -> Option<Self> {
        // The dedicated CSV grammar has no extensions in the syntax registry.
        if language.name == "Comma Separated Values" {
            return Some(Self::Csv);
        }
        language
            .file_extensions
            .iter()
            .find_map(|ext| Self::from_str(ext, true).ok())
    }

    // The table renderer already styles the header and cells. Only an
    // unrelated language override should recolor the space-aligned text.
    pub fn table_highlighter(syntax: Syntax) -> Option<syntax::Source> {
        match syntax {
            Syntax::Explicit(language)
                if !Self::from_language(language).is_some_and(Self::table) =>
            {
                Some(syntax::Source::new(language))
            }
            _ => None,
        }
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
        let token = if self.strategy() == Strategy::Records {
            "json"
        } else {
            self.label()
        };
        syntax::language(token).map_or(Syntax::Off, Syntax::File)
    }

    pub fn table(self) -> bool {
        self.strategy() == Strategy::Table
    }

    pub fn whole(self) -> bool {
        self.strategy() == Strategy::Whole
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub format: Format,
    pub indent: usize,
    pub detect_header: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Json,
            indent: usize::from(super::DEFAULT_INDENT),
            detect_header: true,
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

    pub fn supports_seek(self) -> bool {
        matches!(
            self.format.strategy(),
            Strategy::Table | Strategy::Fragments
        )
    }

    pub fn records(self, input: &[u8], strip: bool) -> Vec<u8> {
        super::json::records(input, strip, self.indent)
    }

    pub fn render_page(
        self,
        kind: Paging,
        input: &[u8],
        context: super::Context,
        strip: bool,
    ) -> Option<Vec<u8>> {
        match kind {
            Paging::Json => super::json::fragment(input, context, self.indent),
            Paging::Records => Some(self.records(input, strip)),
            // Tables produce mapped lines directly. Whole documents have no page renderer.
            Paging::Table | Paging::Text => None,
        }
    }

    pub fn redirect_large(self, input: impl Read + Seek, output: impl Write) -> io::Result<()> {
        match self.format.strategy() {
            Strategy::Table => self.write_table(input, output).map(|_| ()),
            Strategy::Fragments => super::json::redirect(input, output, self.indent),
            Strategy::Whole | Strategy::Records => Err(io::Error::other(
                "format does not support seek-based output",
            )),
        }
    }

    pub fn render(self, input: &[u8]) -> Option<Vec<u8>> {
        match self.format.strategy() {
            Strategy::Fragments => super::json::json(input, self.indent),
            Strategy::Records => Some(self.records(input, false)),
            Strategy::Table => self.table(input),
            Strategy::Whole => self.whole(input),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_output_is_reserved_for_tables_and_json_fragments() {
        for format in [Format::Yaml, Format::Toml, Format::Xml, Format::Jsonl] {
            let settings = Settings {
                format,
                ..Default::default()
            };
            assert!(!settings.supports_seek());
            let mut output = Vec::new();
            assert!(
                settings
                    .redirect_large(io::Cursor::new(b"[]"), &mut output)
                    .is_err()
            );
            assert!(output.is_empty());
        }
    }

    fn render(format: Format, source: &str, indent: usize) -> String {
        let bytes = Settings {
            format,
            indent,
            ..Default::default()
        }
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
            assert_eq!(Format::detect(Path::new(path)), format);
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
                Settings {
                    format,
                    ..Default::default()
                }
                .render(input.as_bytes())
                .is_none(),
                "{format:?}"
            );
        }
        let deep = format!("{}{}", "<r>".repeat(130), "</r>".repeat(130));
        assert!(
            Settings {
                format: Format::Xml,
                ..Default::default()
            }
            .render(deep.as_bytes())
            .is_none()
        );
        let wide = format!("{},b\n{}", "z".repeat(4096), "1,2\n".repeat(80));
        assert!(
            Settings {
                format: Format::Csv,
                ..Default::default()
            }
            .render(wide.as_bytes())
            .is_none()
        );
    }
}
