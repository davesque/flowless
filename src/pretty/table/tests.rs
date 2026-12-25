use super::schema::number;
use super::*;
use ratatui::style::Style;
use ratatui::style::{
    Color,
    Modifier,
};

fn csv() -> Settings {
    Settings {
        format: Format::Csv,
        ..Default::default()
    }
}

#[test]
fn table_layout_ignores_empty_values_and_rejects_incompatible_pages() {
    let mut layout = TableLayout::default();
    let settings = csv();
    let rows = settings
        .table_view(b"qty,id\n,x\n", true, false, &mut layout)
        .unwrap();
    let next = settings
        .table_view(b"3,x\n", false, false, &mut layout)
        .unwrap();
    assert_eq!(next.as_text().to_string(), "  3  x");
    assert_eq!(
        rows.lines[1].source.relocate(&next.lines[0].source, 100),
        100
    );
    let revision = layout.revision;
    for bad in ["a,b,c\n".to_string(), format!("{},x\n", "z".repeat(1024))] {
        assert!(
            settings
                .table_view(bad.as_bytes(), false, false, &mut layout)
                .is_none()
        );
        assert_eq!(layout.revision, revision);
    }
    let text = settings
        .table_view(b"4,x\n", false, false, &mut layout)
        .unwrap();
    assert_eq!(text.as_text().to_string(), "  4  x");
}

#[test]
fn numeric_alignment_preserves_spelling_and_excludes_identifiers_and_mixed_columns() {
    for value in ["0", "-0.25", "+1.20", "12", "1e-4"] {
        assert!(number(value));
    }
    for value in ["", "001", "-09", "0x2", "NaN", "inf", "1,234", "5%", "a"] {
        assert!(!number(value));
    }
    let data = b"id,qty,mix,total\n0001,4,4,1e-4\n2,-123,abc,\n3,,9,+0.25\n";
    let out = csv().render(data).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "id     qty  mix  total\n0001     4  4     1e-4\n2     -123  abc       \n3           9    +0.25\n"
    );
    assert_eq!(csv().render(b"2,x\n100,yy").unwrap(), b"  2  x\n100  yy\n");
}

#[test]
fn csv_and_tsv_share_styles_and_do_not_color_the_first_row_of_every_page() {
    let data = "name,qty,ready\na,1,true\nb,100,FALSE\n";
    let mut expected = None;
    for format in [Format::Csv, Format::Tsv] {
        let data = if format == Format::Tsv {
            data.replace(',', "\t")
        } else {
            data.to_string()
        };
        let settings = Settings {
            format,
            ..Default::default()
        };
        let text = settings
            .table_view(data.as_bytes(), true, true, &mut TableLayout::default())
            .unwrap();
        assert_eq!(text.lines[0].spans[0].style.fg, Some(Color::Cyan));
        assert!(
            text.lines[0].spans[0]
                .style
                .add_modifier
                .contains(Modifier::BOLD)
        );
        for row in &text.lines[1..] {
            assert_eq!(row.spans[0].style, Style::default());
            assert_eq!(row.spans[1].style, Style::default());
            assert_eq!(row.spans[2].style.fg, Some(Color::Blue));
        }
        assert_eq!(
            text.as_text(),
            *expected.get_or_insert_with(|| text.as_text())
        );
        let later = settings
            .table_view(data.as_bytes(), false, true, &mut TableLayout::default())
            .unwrap();
        assert_eq!(later.lines[0].spans[0].style, Style::default());
    }
}

#[test]
fn selection_maps_full_fields_partial_glyphs_and_escapes_to_source() {
    let data = "\u{feff}key,value,flag\r\n界,\"a\"\"b\r\nc\td\",\r\n,plain,x";
    let text = csv()
        .table_view(data.as_bytes(), true, false, &mut TableLayout::default())
        .unwrap();
    let rows: Vec<_> = text
        .lines
        .iter()
        .map(|line| match &line.source {
            SourceMap::Table(row) => row,
            _ => panic!(),
        })
        .collect();
    assert_eq!(rows[0].selected(0..usize::MAX), "key,value,flag");
    assert_eq!(rows[1].ending(), "\r\n");
    assert_eq!(rows[1].selected(0..2), "界");
    assert_eq!(rows[1].selected(2..5), "");
    assert_eq!(rows[1].selected(5..16), "\"a\"\"b\r\nc\td\"");
    assert_eq!(rows[1].selected(6..8), "\"\"b");
    assert_eq!(rows[1].selected(8..12), "\r\n");
    assert_eq!(rows[1].selected(13..14), "\t");
    assert_eq!(
        rows[1].selected(0..text.lines[1].width()),
        "界,\"a\"\"b\r\nc\td\","
    );
    assert_eq!(rows[2].selected(6..9), "lai");
    assert_eq!(rows[2].selected(0..usize::MAX), ",plain,x");
    assert_eq!(rows[2].ending(), "");
    for invalid in ["a,\"bad", "a,b\n1,2,3", "a,\"a\"x", "a,b\"x\"\nc,d,e"] {
        assert!(
            csv()
                .table_view(invalid.as_bytes(), true, true, &mut TableLayout::default())
                .is_none()
        );
    }
}
