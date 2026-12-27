use paste3000_core::ocr_layout::{Recognition, Word, MAX_TEXT};
use paste3000_core::ocr_table::{ruled_table, Cell, Table};

fn word(text: &str, x: f32, y: f32, width: f32, height: f32) -> Word {
    Word { text: text.into(), x, y, width, height, tokens: Vec::new() }
}

fn draw_hline(gray: &mut [u8], w: usize, y: usize, x0: usize, x1: usize) {
    for x in x0..=x1 {
        gray[y * w + x] = 0;
    }
}

fn draw_vline(gray: &mut [u8], w: usize, x: usize, y0: usize, y1: usize) {
    for y in y0..=y1 {
        gray[y * w + x] = 0;
    }
}

fn ruled_fixture() -> (Recognition, Vec<u8>) {
    let (w, h) = (120usize, 100usize);
    let mut gray = vec![255u8; w * h];
    for y in [10, 40, 70, 90] {
        draw_hline(&mut gray, w, y, 10, 110);
    }
    for x in [10, 110] {
        draw_vline(&mut gray, w, x, 10, 90);
    }
    // The two inner rules stop below the title row: the title spans all three columns.
    for x in [40, 75] {
        draw_vline(&mut gray, w, x, 40, 90);
    }
    let words = vec![
        word("5.00", 80.0, 78.0, 20.0, 10.0),
        word("Subtotal", 43.0, 78.0, 25.0, 10.0),
        word("Invoice", 45.0, 20.0, 30.0, 12.0),
        word("5.00", 80.0, 48.0, 20.0, 10.0),
        word("Item A", 12.0, 48.0, 20.0, 10.0),
    ];
    let doc = Recognition {
        text: "Invoice Item A 5.00 Subtotal 5.00".into(),
        width: w as u32,
        height: h as u32,
        words,
    };
    (doc, gray)
}

#[test]
fn detects_three_columns_blank_cells_and_spanning_title_from_geometry() {
    let (doc, gray) = ruled_fixture();
    let table = ruled_table(&doc, &gray).expect("ruled table");
    assert_eq!((table.rows, table.columns), (3, 3));
    let cells: Vec<(usize, usize, usize, &str)> =
        table.cells.iter().map(|c| (c.row, c.column, c.colspan, c.text.as_str())).collect();
    assert_eq!(
        cells,
        vec![
            (0, 0, 3, "Invoice"),
            (1, 0, 1, "Item A"),
            (1, 1, 1, ""),
            (1, 2, 1, "5.00"),
            (2, 0, 1, ""),
            (2, 1, 1, "Subtotal"),
            (2, 2, 1, "5.00"),
        ]
    );
    assert_eq!(table.cells.iter().filter(|c| c.row == 0).count(), 1);
    assert_eq!(
        table.tsv(),
        "Invoice\t\t\nItem A\t\t5.00\n\tSubtotal\t5.00"
    );
    assert_eq!(
        table.html(),
        "<table><tr><td colspan=\"3\">Invoice</td></tr><tr><td>Item A</td><td></td><td>5.00</td></tr><tr><td></td><td>Subtotal</td><td>5.00</td></tr></table>"
    );
}

#[test]
fn serialization_escapes_html_and_neutralizes_formulas_and_line_breaks() {
    let table = Table {
        rows: 2,
        columns: 3,
        cells: vec![
            Cell { row: 0, column: 0, colspan: 3, text: "=1+2\t<ok> & \"q\"".into() },
            Cell { row: 1, column: 0, colspan: 1, text: "+cmd".into() },
            Cell { row: 1, column: 1, colspan: 1, text: "-2\nnext".into() },
            Cell { row: 1, column: 2, colspan: 1, text: "@SUM(A1)".into() },
        ],
    };
    assert_eq!(
        table.tsv(),
        "'=1+2 <ok> & \"q\"\t\t\n'+cmd\t'-2 next\t'@SUM(A1)"
    );
    assert_eq!(
        table.html(),
        "<table><tr><td colspan=\"3\">&#39;=1+2 &lt;ok&gt; &amp; &quot;q&quot;</td></tr><tr><td>&#39;+cmd</td><td>&#39;-2 next</td><td>&#39;@SUM(A1)</td></tr></table>"
    );
    let html = table.html();
    assert!(!html.contains("<ok>"));
    assert!(!html.contains("<script"));
}

#[test]
fn copies_negative_numbers_but_never_arithmetic_or_formula_prefixes() {
    for (input,expected) in [("-12","-12"),("-7.50","-7.50"),("-1+2","'-1+2"),
                             ("-3E+10","'-3E+10"),("-@A1","'-@A1"),("-1\t2","'-1 2")] {
        let t=Table { rows:1, columns:1, cells:vec![Cell { row:0,column:0,colspan:1,text:input.into() }] };
        assert_eq!(t.tsv(), expected);
        assert!(t.html().contains(&format!("<td>{}</td>",expected.replace("'", "&#39;"))));
    }
}

#[test]
fn rejects_missing_grid_invalid_bounds_privacy_size_and_ambiguity() {
    let (base_doc, base_gray) = ruled_fixture();
    assert!(ruled_table(&base_doc, &base_gray).is_some());

    let blank = vec![255u8; base_gray.len()];
    assert!(ruled_table(&base_doc, &blank).is_none());
    assert!(ruled_table(&base_doc, &base_gray[..base_gray.len() - 1]).is_none());

    let (mut outside, gray) = ruled_fixture();
    outside.words[3] = word("5.00", 110.0, 48.0, 20.0, 10.0);
    assert!(ruled_table(&outside, &gray).is_none());

    let (mut secret_word, gray) = ruled_fixture();
    secret_word.words[2] = word("password", 45.0, 20.0, 30.0, 12.0);
    assert!(ruled_table(&secret_word, &gray).is_none());

    let (mut secret_doc, gray) = ruled_fixture();
    secret_doc.text = "password".into();
    assert!(ruled_table(&secret_doc, &gray).is_none());

    let (mut huge, gray) = ruled_fixture();
    huge.words[2] = word(&"x".repeat(MAX_TEXT + 1), 45.0, 20.0, 30.0, 12.0);
    assert!(ruled_table(&huge, &gray).is_none());

    let (mut crossing, gray) = ruled_fixture();
    crossing.words[3] = word("5.00", 35.0, 48.0, 20.0, 10.0);
    assert!(ruled_table(&crossing, &gray).is_none());

    let (base_doc, mut ragged) = ruled_fixture();
    draw_hline(&mut ragged, 120, 25, 10, 50);
    assert!(ruled_table(&base_doc, &ragged).is_none());
}
