use super::{
    Format,
    Settings,
};

impl Settings {
    pub(super) fn whole(self, input: &[u8]) -> Option<Vec<u8>> {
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
            Format::Xml => xml(source, self.indent)?,
            _ => return None,
        };
        Some(text.into_bytes())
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
