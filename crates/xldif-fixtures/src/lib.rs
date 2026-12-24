//! Synthetic workbooks for tests, written with `rust_xlsxwriter`.
//!
//! Every value is invented. Formulas go through [`formula`], which requires
//! the cached result: `rust_xlsxwriter` otherwise stores 0 for every formula,
//! and xldif compares stored values, so a fixture without real results would
//! make value comparisons meaningless.

pub mod raw;

pub use rust_xlsxwriter;
use rust_xlsxwriter::{ConditionalFormatFormula, DataValidation, Format, Formula, Note};
pub use rust_xlsxwriter::{Workbook, XlsxError};

/// A formula with its cached result, as Excel would have saved it.
pub fn formula(expression: &str, result: &str) -> Formula {
    Formula::new(expression).set_result(result)
}

/// A small two-sheet workbook: a labelled column of numbers with a total,
/// and a second sheet that refers to it.
pub fn basic() -> Result<Workbook, XlsxError> {
    let mut book = Workbook::new();
    let bs = book.add_worksheet().set_name("BS")?;
    bs.write_string(0, 0, "Account")?;
    bs.write_string(0, 1, "2025")?;
    for (row, (label, amount)) in [(1, ("Cash", 100.0)), (2, ("Receivables", 200.0))] {
        bs.write_string(row, 0, label)?;
        bs.write_number(row, 1, amount)?;
    }
    bs.write_string(3, 0, "Total")?;
    bs.write_formula(3, 1, formula("=SUM(B2:B3)", "300"))?;

    let notes = book.add_worksheet().set_name("Notes")?;
    notes.write_string(0, 0, "Total assets")?;
    notes.write_formula(0, 1, formula("=BS!B4", "300"))?;
    Ok(book)
}

/// Values of every type, Excel-style shared and array formulas, data tables,
/// rich text with phonetic runs, escapes, and a hidden sheet, assembled from
/// raw XML.
pub fn edge_cases() -> Vec<u8> {
    raw::RawBook::new()
        .shared_strings(
            "<si><t>plain</t></si>             <si><r><t>rich </t></r><r><rPr><b/></rPr><t>text</t></r><rPh sb=\"0\" eb=\"1\"><t>yomi</t></rPh></si>             <si><t xml:space=\"preserve\"> padded &amp; escaped_x000D_</t></si>",
        )
        .sheet(
            "Values",
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>
               <row r="2"><c r="A2"><v>1.25</v></c><c r="B2"><v>-3E-5</v></c><c r="C2" t="b"><v>0</v></c><c r="D2" t="e"><v>#N/A</v></c></row>
               <row r="3"><c r="A3" t="inlineStr"><is><t>inline</t></is></c><c r="B3" t="str"><f>A3&amp;"!"</f><v>inline!</v></c></row>"#,
        )
        .sheet_with_state(
            "Formulas",
            Some("hidden"),
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B3" si="0">A1*2</f><v>2</v></c></row>
               <row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/><v>4</v></c></row>
               <row r="3"><c r="A3"><v>3</v></c><c r="B3"><f t="shared" si="0"/><v>6</v></c></row>
               <row r="5"><c r="A5"><f>SUM(A1:A3)</f><v>6</v></c></row>
               <row r="7"><c r="A7"><f t="array" ref="A7:A8">A1:A2*10</f><v>10</v></c></row>
               <row r="8"><c r="A8"><v>20</v></c></row>
               <row r="10"><c r="B10"><f t="dataTable" ref="B10:C11" dt2D="1" dtr="1" r1="A1" r2="A2"/><v>1</v></c><c r="C10"><v>2</v></c></row>
               <row r="11"><c r="B11"><v>3</v></c><c r="C11"><v>4</v></c></row>
               <row r="13"><c r="B13"><f t="dataTable" ref="B13:B13" dt2D="0" dtr="1" r1="A1"/><v>5</v></c><c r="D13"><f t="dataTable" ref="D13:D13" dt2D="0" dtr="0" r1="A3"/><v>6</v></c></row>
               <row r="15"><c r="B15"><f t="dataTable" ref="B15:B15" dt2D="1" dtr="1" r1="A1" r2="A2" del2="1"/><v>7</v></c></row>"#,
        )
        .build()
}

/// A workbook from text grids, one per sheet: a cell that parses as a
/// number is written as one, `=FORMULA|result` is a formula with its cached
/// result, an empty string leaves the cell blank, and anything else is
/// text. Row 1 of the grid is sheet row 1.
pub fn grid_book(sheets: &[(&str, &[&[&str]])]) -> Vec<u8> {
    let mut book = Workbook::new();
    for (name, rows) in sheets {
        let sheet = book.add_worksheet().set_name(*name).expect("valid sheet name");
        for (r, row) in rows.iter().enumerate() {
            for (c, text) in row.iter().enumerate() {
                let (r, c) = (r as u32, c as u16);
                if text.is_empty() {
                    continue;
                }
                if text.starts_with('=') {
                    let (expression, result) = text.split_once('|').unwrap_or((text, "0"));
                    sheet.write_formula(r, c, formula(expression, result)).expect("cell in range");
                    continue;
                }
                match text.parse::<f64>() {
                    Ok(n) => sheet.write_number(r, c, n),
                    Err(_) => sheet.write_string(r, c, *text),
                }
                .expect("cell in range");
            }
        }
    }
    book.save_to_buffer().expect("workbook builds")
}

/// One version of an invented workpaper, for the checks of the report's own
/// script (`scripts/report_check.py`): the later one has each change whose card
/// the script words by itself. A line is deleted that a total, a rule, and a
/// name read, and the rule is widened besides; an array formula below it fills
/// one more row; a memo changes on an amount that does not, a text only by a
/// space at its end, an amount only by being typed as text, a rate only after
/// its fifteenth digit, and an allowance by its rate.
pub fn report_book(later: bool) -> Result<Workbook, XlsxError> {
    let mut book = Workbook::new();
    let money = Format::new().set_num_format("#,##0");
    let ws = book.add_worksheet().set_name("재무상태표")?;
    for (col, heading) in (0..).zip(["과목", "당기", "전기", "비고", "구분", "세액"]) {
        ws.write_string(0, col, heading)?;
    }
    let mut lines = vec![
        ("현금", 1_204_500_000.0, 980_300_000.0, ""),
        ("매출채권", if later { 3_298_382_400.0 } else { 3_310_882_400.0 }, 2_987_001_200.0, ""),
        ("선급금", 12_500_000.0, 11_900_000.0, ""),
        ("재고자산", 1_890_400_000.0, 1_720_300_000.0, if later { "실사 완료 " } else { "실사 완료" }),
    ];
    if later {
        lines.remove(2);
    }
    for (row, (name, now, before, remark)) in (1..).zip(&lines) {
        ws.write_string(row, 0, *name)?;
        ws.write_number_with_format(row, 1, *now, &money)?;
        if later && *name == "매출채권" {
            ws.write_string(row, 2, "2,987,001,200")?;
        } else {
            ws.write_number_with_format(row, 2, *before, &money)?;
        }
        if !remark.is_empty() {
            ws.write_string(row, 3, *remark)?;
        }
    }
    let total = 1 + lines.len() as u32;
    let sum = if later { "=B2+B3+#REF!+B4" } else { "=B2+B3+B4+B5" };
    let result = if later { "#REF!" } else { "6418282400" };
    ws.write_string(total, 0, "합계")?;
    ws.write_formula_with_format(total, 1, formula(sum, result), &money)?;
    ws.write_string(total + 1, 0, "평가충당금")?;
    let (rate, allowance) = if later { ("=B4*0.5", "945200000") } else { ("=B5*0.3", "567120000") };
    ws.write_formula_with_format(total + 1, 1, formula(rate, allowance), &money)?;
    ws.write_string(total + 2, 0, "실효세율")?;
    ws.write_number(total + 2, 1, if later { 0.1 + 0.2 } else { 0.3 })?;
    let (last, tax) = if later { (3, "=C2:C4*0.1") } else { (2, "=C2:C5*0.1") };
    ws.write_array_formula_with_format(1, 5, last, 5, formula(tax, "98030000"), &money)?;
    let note = if later { "은행조회서와 일치함" } else { "은행조회서 회신 대기 중" };
    ws.insert_note(1, 1, &Note::new(note).set_author("감사인"))?;
    let above = if later { "=B2>#REF!" } else { "=B2>$B$4" };
    let rule = ConditionalFormatFormula::new().set_rule(above).set_format(Format::new().set_bold());
    ws.add_conditional_format(1, 1, if later { 3 } else { 2 }, 1, &rule)?;
    let list: &[&str] = if later { &["정상", "담보", "소송"] } else { &["정상", "담보"] };
    ws.add_data_validation(1, 4, 2, 4, &DataValidation::new().allow_list_strings(list)?)?;
    book.define_name("중요성", if later { "=재무상태표!#REF!" } else { "=재무상태표!$B$4" })?;
    Ok(book)
}

/// Every fixture, by file name, for checks outside Rust.
pub fn all() -> Vec<(&'static str, Vec<u8>)> {
    let saved = |book: Result<Workbook, XlsxError>| book.and_then(|mut b| b.save_to_buffer()).expect("fixture builds");
    vec![
        ("basic.xlsx", saved(basic())),
        ("edge-cases.xlsx", edge_cases()),
        ("report-1.xlsx", saved(report_book(false))),
        ("report-2.xlsx", saved(report_book(true))),
    ]
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read as _};

    fn member(bytes: &[u8], name: &str) -> String {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        archive.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn basic_stores_formula_results() {
        let bytes = super::basic().unwrap().save_to_buffer().unwrap();
        let bs = member(&bytes, "xl/worksheets/sheet1.xml");
        assert!(bs.contains("<f>SUM(B2:B3)</f><v>300</v>"), "{bs}");
        let notes = member(&bytes, "xl/worksheets/sheet2.xml");
        assert!(notes.contains("<f>BS!B4</f><v>300</v>"), "{notes}");
    }
}
