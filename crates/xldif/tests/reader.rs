//! The reader against synthetic workbooks: `rust_xlsxwriter` output and
//! hand-assembled parts in shapes Excel and other generators write.

use xldif::model::{BookFormat, CalcMode, FormulaKind, SheetKind, Value, Visibility, Workbook};
use xldif::{ErrorCode, read_bytes};
use xldif_fixtures::raw::{RawBook, zip_parts};

fn cell<'a>(book: &'a Workbook, sheet: &str, row: u32, col: u32) -> &'a xldif::model::Cell {
    let sheet = book.sheet(sheet).unwrap();
    let r = sheet.rows.iter().find(|r| r.index == row).unwrap_or_else(|| panic!("row {row}"));
    r.cells.iter().find(|c| c.col == col).unwrap_or_else(|| panic!("col {col}"))
}

#[test]
fn rust_xlsxwriter_fixture_reads_values_and_formulas() {
    let bytes = xldif_fixtures::basic().unwrap().save_to_buffer().unwrap();
    let book = read_bytes(bytes).unwrap();
    assert_eq!(book.format, BookFormat::Xlsx);
    assert_eq!(book.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["BS", "Notes"]);
    assert_eq!(cell(&book, "BS", 2, 1).value, Value::Text("Cash".into()));
    assert_eq!(cell(&book, "BS", 3, 2).value, Value::Number(200.0));
    let total = cell(&book, "BS", 4, 2);
    assert_eq!(total.value, Value::Number(300.0));
    let f = total.formula.as_ref().unwrap();
    assert_eq!((f.kind, f.text.as_str()), (FormulaKind::Normal, "SUM(B2:B3)"));
    assert_eq!(book.sheet("BS").unwrap().used_range().unwrap().name(), "A1:B4");
    // rust_xlsxwriter asks Excel to recalculate on open.
    assert!(book.calculation.full_calc_on_load);
}

#[test]
fn shared_strings_drop_phonetic_runs_and_decode_escapes() {
    let bytes = RawBook::new()
        .shared_strings(
            "<si><t>plain</t></si>\
             <si><r><t>rich </t></r><r><rPr><b/></rPr><t>text</t></r><rPh sb=\"0\" eb=\"1\"><t>ふりがな</t></rPh></si>\
             <si><t xml:space=\"preserve\">line_x000D_\nnext</t></si>",
        )
        .sheet(
            "S",
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>"#,
        )
        .build();
    let book = read_bytes(bytes).unwrap();
    assert_eq!(cell(&book, "S", 1, 1).value, Value::Text("plain".into()));
    assert_eq!(cell(&book, "S", 1, 2).value, Value::Text("rich text".into()));
    assert_eq!(cell(&book, "S", 1, 3).value, Value::Text("line\r\nnext".into()));
}

#[test]
fn every_value_type_is_typed() {
    let rows = r#"<row r="1">
        <c r="A1"><v>1.5</v></c>
        <c r="B1" t="b"><v>1</v></c>
        <c r="C1" t="e"><v>#DIV/0!</v></c>
        <c r="D1" t="str"><f>"a"&amp;"b"</f><v>ab</v></c>
        <c r="E1" t="inlineStr"><is><t>inline</t></is></c>
        <c r="F1" s="3"/>
        <c r="G1"><f>1/0</f></c>
        <c r="H1" t="s"><v>99</v></c>
    </row>"#;
    let book = read_bytes(RawBook::new().sheet("S", rows).build()).unwrap();
    assert_eq!(cell(&book, "S", 1, 1).value, Value::Number(1.5));
    assert_eq!(cell(&book, "S", 1, 2).value, Value::Bool(true));
    assert_eq!(cell(&book, "S", 1, 3).value, Value::Error("#DIV/0!".into()));
    let d = cell(&book, "S", 1, 4);
    assert_eq!(d.value, Value::Text("ab".into()));
    assert_eq!(d.formula.as_ref().unwrap().text, r#""a"&"b""#);
    assert_eq!(cell(&book, "S", 1, 5).value, Value::Text("inline".into()));
    let styled = cell(&book, "S", 1, 6);
    assert_eq!((styled.style, styled.has_content()), (3, false));
    assert_eq!(cell(&book, "S", 1, 7).value, Value::Empty);
    // A shared-string index past the table is kept as raw text and reported.
    assert_eq!(cell(&book, "S", 1, 8).value, Value::Text("99".into()));
    assert!(book.warnings.iter().any(|w| w.code == "unreadable_value"));
}

#[test]
fn shared_and_array_formulas_keep_their_anchor_data() {
    let rows = r#"<row r="1"><c r="A1"><f t="shared" ref="A1:A3" si="0">B1*2</f><v>2</v></c></row>
        <row r="2"><c r="A2"><f t="shared" si="0"/><v>4</v></c></row>
        <row r="5"><c r="C5"><f t="array" ref="C5:C6">B1:B2*10</f><v>10</v></c></row>
        <row r="6"><c r="C6"><v>20</v></c></row>"#;
    let book = read_bytes(RawBook::new().sheet("S", rows).build()).unwrap();
    let anchor = cell(&book, "S", 1, 1).formula.clone().unwrap();
    assert_eq!(
        (anchor.kind, anchor.shared_index, anchor.range.as_deref()),
        (FormulaKind::Shared, Some(0), Some("A1:A3"))
    );
    let follower = cell(&book, "S", 2, 1).formula.clone().unwrap();
    // Cells after the anchor read as the anchor's formula shifted to them.
    assert_eq!((follower.kind, follower.text.as_str(), follower.shared_index), (FormulaKind::Shared, "B2*2", Some(0)));
    let array = cell(&book, "S", 5, 3).formula.clone().unwrap();
    assert_eq!((array.kind, array.range.as_deref()), (FormulaKind::Array, Some("C5:C6")));
    // Cells inside an array range hold values only.
    assert!(cell(&book, "S", 6, 3).formula.is_none());
}

#[test]
fn omitted_references_and_prefixes_are_inferred() {
    let part = format!(
        r#"<x:worksheet xmlns:x="{}"><x:sheetData><x:row><x:c><x:v>1</x:v></x:c><x:c><x:v>2</x:v></x:c></x:row><x:row r="4"><x:c r="C4"><x:v>3</x:v></x:c><x:c><x:v>4</x:v></x:c></x:row></x:sheetData></x:worksheet>"#,
        xldif_fixtures::raw::MAIN_NS
    );
    let book = read_bytes(RawBook::new().sheet_part("S", &part).build()).unwrap();
    assert_eq!(cell(&book, "S", 1, 1).value, Value::Number(1.0));
    assert_eq!(cell(&book, "S", 1, 2).value, Value::Number(2.0));
    assert_eq!(cell(&book, "S", 4, 3).value, Value::Number(3.0));
    assert_eq!(cell(&book, "S", 4, 4).value, Value::Number(4.0));
}

#[test]
fn out_of_order_rows_and_duplicate_cells_normalize() {
    let rows = r#"<row r="3"><c r="B3"><v>3</v></c><c r="A3"><v>1</v></c></row>
        <row r="1"><c r="A1"><v>0</v></c><c r="A1"><v>9</v></c></row>"#;
    let book = read_bytes(RawBook::new().sheet("S", rows).build()).unwrap();
    let sheet = book.sheet("S").unwrap();
    assert_eq!(sheet.rows.iter().map(|r| r.index).collect::<Vec<_>>(), [1, 3]);
    assert_eq!(sheet.rows[1].cells.iter().map(|c| c.col).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(cell(&book, "S", 1, 1).value, Value::Number(9.0));
}

#[test]
fn workbook_settings_names_and_visibility_are_read() {
    let bytes = RawBook::new()
        .workbook_before(r#"<workbookPr date1904="1"/>"#)
        .sheet("Visible", "")
        .sheet_with_state("Hidden", Some("hidden"), "")
        .sheet_with_state("Secret", Some("veryHidden"), "")
        .workbook_after(
            r#"<definedNames><definedName name="Rate">Visible!$B$2</definedName><definedName name="Local" localSheetId="1" hidden="1">Hidden!$A$1:$A$3</definedName></definedNames><calcPr calcMode="manual"/>"#,
        )
        .macro_enabled()
        .build();
    let book = read_bytes(bytes).unwrap();
    assert!(book.date1904);
    assert_eq!(book.format, BookFormat::Xlsm);
    assert_eq!(book.calculation.mode, CalcMode::Manual);
    assert!(!book.calculation.full_calc_on_load);
    let vis: Vec<Visibility> = book.sheets.iter().map(|s| s.visibility).collect();
    assert_eq!(vis, [Visibility::Visible, Visibility::Hidden, Visibility::VeryHidden]);
    assert!(book.sheets.iter().all(|s| s.kind == SheetKind::Worksheet));
    assert_eq!(book.defined_names[0].scope, None);
    assert_eq!(book.defined_names[0].refers_to, "Visible!$B$2");
    assert_eq!(book.defined_names[1].scope, Some(1));
    assert!(book.defined_names[1].hidden);
}

#[test]
fn binary_workbooks_are_unsupported() {
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.bin" ContentType="application/vnd.ms-excel.sheet.binary.macroEnabled.main"/></Types>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.bin"/></Relationships>"#;
    let bytes = zip_parts(&[
        ("[Content_Types].xml".into(), types.as_bytes().to_vec()),
        ("_rels/.rels".into(), rels.as_bytes().to_vec()),
        ("xl/workbook.bin".into(), vec![0, 1, 2]),
    ]);
    assert_eq!(read_bytes(bytes).unwrap_err().code, ErrorCode::UnsupportedFormat);
}

#[test]
fn malformed_parts_fail_with_stable_codes() {
    let not_xml = RawBook::new().sheet_part("S", "<worksheet><sheetData><row></worksheet>").build();
    assert_eq!(read_bytes(not_xml).unwrap_err().code, ErrorCode::InvalidXml);
    let bad_ref = RawBook::new().sheet("S", r#"<row r="1"><c r="1A"><v>1</v></c></row>"#).build();
    assert_eq!(read_bytes(bad_ref).unwrap_err().code, ErrorCode::InvalidXml);
    let no_workbook = zip_parts(&[("hello.txt".into(), b"hi".to_vec())]);
    assert_eq!(read_bytes(no_workbook).unwrap_err().code, ErrorCode::InvalidXml);
}

/// A workbook holding one of everything the model has no place for.
fn book_with_unread_content() -> Vec<u8> {
    let main = xldif_fixtures::raw::MAIN_NS;
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    // Two pictures, two errors as they are, and an error of a formula, which
    // Excel may tell more of.
    let pictures = r#"<c r="B1" t="e" vm="1"><v>#VALUE!</v></c><c r="C1" t="e" vm="2"><v>#VALUE!</v></c><c r="D1" t="e"><v>#VALUE!</v></c><c r="E1" t="e" vm="3"><f>F1:F9</f><v>#VALUE!</v></c><c r="F1" t="e" vm="0"><v>#VALUE!</v></c>"#;
    // A query that fills a table is related to the table, named here by two
    // sheets, by one of them twice.
    let query = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/queryTable" Target="../queryTables/queryTable1.xml"/></Relationships>"#
    );
    let table = query.replace("queryTable1", "table1").replace("queryTable", "table");
    RawBook::new()
        .workbook_before(r#"<workbookProtection lockStructure="1"/>"#)
        .part("xl/tables/_rels/table1.xml.rels", query.as_bytes())
        .part("xl/worksheets/_rels/sheet2.xml.rels", table.as_bytes())
        // A link to a program's data, not to a workbook: it names no file.
        .workbook_rel("externalLink", "externalLinks/externalLink1.xml")
        .workbook_after(r#"<externalReferences><externalReference r:id="rIdX1"/></externalReferences>"#)
        .part(
            "xl/externalLinks/externalLink1.xml",
            format!(r#"<externalLink xmlns="{main}"><ddeLink ddeService="feed" ddeTopic="quotes"/></externalLink>"#)
                .as_bytes(),
        )
        .workbook_rel("vbaProject", "vbaProject.bin")
        .workbook_rel("connections", "connections.xml")
        .workbook_rel("powerPivotData", "model/item.data")
        .workbook_rel("slicerCache", "slicerCaches/slicerCache1.xml")
        .workbook_rel("TimelineCache", "timelineCaches/timelineCache1.xml")
        .workbook_rel("Python", "python.xml")
        .sheet_part(
            "Data",
            &format!(
                r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c>{pictures}</row></sheetData><sheetProtection sheet="1"/><protectedRanges><protectedRange sqref="A1" name="r"/></protectedRanges><scenarios current="0"><scenario name="low"/></scenarios><autoFilter ref="A1:A1"/><ignoredErrors><ignoredError sqref="A1" numberStoredAsText="1"/></ignoredErrors><extLst><ext uri="x"/><ext uri="x"><x14:slicerList xmlns:x14="x"><x14:slicer r:id="rId9" xmlns:r="r"/></x14:slicerList></ext><ext><x14:sparklineGroups xmlns:x14="x"><x14:sparklineGroup/></x14:sparklineGroups></ext><ext><x15:timelineRefs xmlns:x15="x"/></ext><ext><x14:protectedRanges xmlns:x14="x"/></ext><ext><x14:ignoredErrors xmlns:x14="x"/></ext><ext><new xmlns="x"><conditionalFormatting/></new></ext></extLst></worksheet>"#
            ),
        )
        .sheet("Plain", r#"<row r="1"><c r="A1"><v>2</v></c></row>"#)
        .chartsheet("Chart")
        .part(
            "xl/worksheets/_rels/sheet1.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/drawing" Target="../drawings/drawing1.xml"/><Relationship Id="rId2" Type="{rel}/table" Target="../tables/table1.xml"/><Relationship Id="rId3" Type="{rel}/table" Target="../tables/table2.xml"/><Relationship Id="rId4" Type="{rel}/pivotTable" Target="../pivotTables/pivotTable1.xml"/><Relationship Id="rId5" Type="{rel}/oleObject" Target="../embeddings/oleObject1.bin"/><Relationship Id="rId6" Type="{rel}/ctrlProp" Target="../ctrlProps/ctrlProp1.xml"/><Relationship Id="rId7" Type="{rel}/package" Target="../embeddings/doc1.docx"/><Relationship Id="rId8" Type="{rel}/control" Target="../activeX/activeX1.xml"/><Relationship Id="rId9" Type="{rel}/queryTable" Target="../queryTables/queryTable2.xml"/><Relationship Id="rId10" Type="{rel}/table" Target="../tables/table1.xml"/></Relationships>"#
            )
            .as_bytes(),
        )
        .build()
}

/// What each `not_compared` warning names.
fn not_compared(book: &Workbook) -> Vec<&str> {
    let named = book.warnings.iter().filter(|w| w.code == "not_compared");
    named.map(|w| w.message.split_once(": ").unwrap().1).collect()
}

#[test]
fn content_the_model_does_not_hold_is_named_in_one_warning() {
    let book = read_bytes(book_with_unread_content()).unwrap();
    // Neither the filter, whose range and hidden rows are compared, nor an
    // ignored error is named.
    let named = [
        "Python code (1)",
        "VBA macros (1)",
        "chart sheets (1)",
        "data connections (1)",
        "data model (1)",
        "drawings (charts, pictures, shapes) (1)",
        "embedded objects and form controls (4)",
        "external links that name no workbook file (1)",
        "other extensions (1)",
        "pictures in cells and linked data types (2)",
        "pivot tables (1)",
        "protected ranges (2)",
        "query tables (2)",
        "scenarios (1)",
        "slicer caches (1)",
        "slicers (1)",
        "sparklines (1)",
        "tables (4)",
        "timeline caches (1)",
        "timelines (1)",
        "workbook protection (1)",
    ];
    assert_eq!(not_compared(&book), [named.join(", ")]);
    // The cells beside that content are still read.
    assert_eq!(cell(&book, "Data", 1, 1).value, Value::Number(1.0));
    assert_eq!(book.external_links, [""]);
}

/// openpyxl writes a protection that locks nothing into every workbook, and
/// other programs ask for a calculation where there is none. But precision as
/// displayed rounds typed numbers too, and for good.
#[test]
fn a_setting_that_does_nothing_is_not_warned_of() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let codes = |formula: &str, book_lock: &str, sheet_lock: &str| {
        let sheet = format!(
            r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1">{formula}<v>1</v></c></row></sheetData><sheetProtection {sheet_lock}/></worksheet>"#
        );
        let book = RawBook::new()
            .workbook_before(&format!("<workbookProtection {book_lock}/>"))
            .sheet_part("S", &sheet)
            .workbook_after(r#"<calcPr calcMode="manual" fullCalcOnLoad="1" iterate="1" fullPrecision="0"/>"#);
        let book = read_bytes(book.build()).unwrap();
        let (_, warnings) = xldif::views::inspect("book.xlsx", &book);
        (warnings.iter().map(|w| w.code).collect::<Vec<_>>(), not_compared(&book).join(""))
    };
    let nothing = (vec!["precision_as_displayed"], String::new());
    for (book_lock, sheet_lock) in
        [("", ""), (r#"lockStructure="0" workbookPassword="CC1A""#, r#"sheet="0" objects="1""#)]
    {
        assert_eq!(codes("", book_lock, sheet_lock), nothing);
    }
    for lock in ["lockStructure", "lockWindows", "lockRevision"] {
        assert_eq!(codes("", &format!(r#"{lock}="true""#), "").1, "workbook protection (1)");
    }
    let all = ["manual_calculation", "full_calc_on_load", "iterative_calculation", "precision_as_displayed"];
    assert_eq!(codes("<f>B1</f>", "", ""), (all.to_vec(), String::new()));
}

#[test]
fn external_links_are_read_in_the_order_formulas_number_them() {
    // The link parts are numbered in the order they were added; the
    // workbook lists them in another, and that list is what `[1]` counts.
    let main = xldif_fixtures::raw::MAIN_NS;
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let link = |n: u32, target: &str| {
        let part =
            format!(r#"<externalLink xmlns="{main}"><externalBook xmlns:r="{rel}" r:id="rId1"/></externalLink>"#);
        let rels = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="{rel}/externalLinkPath" Target="file:///C:\elsewhere\{target}" TargetMode="External"/><Relationship Id="rId1" Type="{rel}/externalLinkPath" Target="{target}" TargetMode="External"/></Relationships>"#
        );
        [
            (format!("xl/externalLinks/externalLink{n}.xml"), part.into_bytes()),
            (format!("xl/externalLinks/_rels/externalLink{n}.xml.rels"), rels.into_bytes()),
        ]
    };
    let mut book = RawBook::new()
        .sheet("S", r#"<row r="1"><c r="A1"><f>[1]Rates!A1</f><v>2</v></c></row>"#)
        .workbook_rel("externalLink", "externalLinks/externalLink1.xml")
        .workbook_rel("externalLink", "externalLinks/externalLink2.xml")
        .workbook_after(
            r#"<externalReferences><externalReference r:id="rIdX2"/><externalReference r:id="rIdX1"/><externalReference r:id="rIdMissing"/></externalReferences>"#,
        );
    for (name, bytes) in link(1, "Price%20list%20%EA%B0%80.xlsx").into_iter().chain(link(2, "rates/Rates.xlsx")) {
        book = book.part(&name, &bytes);
    }
    let book = read_bytes(book.build()).unwrap();
    // Escapes are decoded; the absolute alternative Excel also writes is
    // not the link's target; a reference to no part names no file.
    assert_eq!(book.external_links, ["rates/Rates.xlsx", "Price list 가.xlsx", ""]);
    let codes: Vec<&str> = book.warnings.iter().map(|w| w.code).collect();
    assert_eq!(codes, ["part_missing"], "{:?}", book.warnings);

    // Links that all name a workbook leave nothing unread.
    let linked = RawBook::new().sheet("S", "").external_link("Prices.xlsx").external_link("Rates.xlsx").build();
    let linked = read_bytes(linked).unwrap();
    assert_eq!(linked.external_links, ["Prices.xlsx", "Rates.xlsx"]);
    assert!(linked.warnings.is_empty(), "{:?}", linked.warnings);
}

#[test]
fn a_workbook_the_model_holds_entirely_has_no_such_warning() {
    for bytes in [xldif_fixtures::basic().unwrap().save_to_buffer().unwrap(), xldif_fixtures::edge_cases()] {
        let book = read_bytes(bytes).unwrap();
        assert!(book.warnings.iter().all(|w| w.code != "not_compared"), "{:?}", book.warnings);
    }
}

#[test]
fn a_data_table_reads_as_excel_shows_it() {
    let formula = |attributes: &str| {
        let cell = format!(r#"<row r="5"><c r="C5"><f t="dataTable" ref="C5:D9" {attributes}/><v>1</v></c></row>"#);
        let book = read_bytes(RawBook::new().sheet("S", &cell).build()).unwrap();
        xldif::views::cells(&book, &book.sheets[0], None, None).cells[0].formula.clone().unwrap()
    };
    assert_eq!(formula(r#"dt2D="1" dtr="1" r1="B1" r2="B2""#), "TABLE(B1,B2)");
    assert_eq!(formula(r#"dt2D="0" dtr="1" r1="B1""#), "TABLE(B1,)");
    assert_eq!(formula(r#"dt2D="0" dtr="0" r1="B1" ca="1""#), "TABLE(,B1)");
    assert_eq!(formula(r#"r1="B1""#), "TABLE(,B1)");
    assert_eq!(formula(r#"dt2D="1" dtr="1" r1="B1" r2="B2" del1="1""#), "TABLE(#REF!,B2)");
    assert_eq!(formula(r#"dt2D="1" dtr="1" r1="B1" del2="1""#), "TABLE(B1,#REF!)");
    assert_eq!(formula(r#"r1="B1" del1="1""#), "TABLE(,#REF!)");
}

/// A writer other than Excel can name a currency built-in by id alone.
/// Display then uses the code Korean Excel supplies, while the format
/// property keeps the id, which is all the file says.
#[test]
fn a_built_in_currency_format_without_a_code_shows_as_currency() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let styles = format!(
        r#"<styleSheet xmlns="{main}"><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="5" applyNumberFormat="1"/><xf numFmtId="43" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let bytes = RawBook::new()
        .workbook_rel("styles", "styles.xml")
        .part("xl/styles.xml", styles.as_bytes())
        .sheet("S", r#"<row r="1"><c r="A1" s="1"><v>-1234.5</v></c><c r="B1" s="2"><v>1234.5</v></c></row>"#)
        .build();
    let book = read_bytes(bytes).unwrap();
    let cells = xldif::views::cells(&book, book.sheet("S").unwrap(), None, None).cells;
    assert_eq!(cells[0].display.as_deref(), Some("-₩1,235"));
    assert_eq!(cells[1].display.as_deref(), Some("1,234.50"));
    assert_eq!(book.styles.format(1).number_format, "builtin:5");
}
