//! Hostile and unusual input: every bound fails with `invalid_archive`, and
//! shapes outside a normal workbook fail or warn instead of reading wrong.
#![allow(clippy::format_collect, clippy::format_push_string)]

use std::sync::Arc;

use xldif::diff::{Change, CompareOptions, Summary, compare};
use xldif::model::{SheetKind, Value, Workbook};
use xldif::{ErrorCode, Limits, read_bytes, read_bytes_with};
use xldif_fixtures::raw::{RawBook, zip_parts};

fn cells_xml(n: usize) -> String {
    (1..=n).map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#)).collect()
}

fn code(result: Result<Workbook, xldif::Error>) -> ErrorCode {
    result.expect_err("should fail").code
}

#[test]
fn record_budget_counts_cells_rows_and_strings() {
    let book = RawBook::new().sheet("S", &cells_xml(10)).build();
    let tight = Limits { max_records: 15, ..Limits::default() };
    // 1 sheet + 10 rows + 10 cells = 21 records.
    assert_eq!(code(read_bytes_with(book.clone(), &tight)), ErrorCode::InvalidArchive);
    assert!(read_bytes_with(book, &Limits { max_records: 21, ..Limits::default() }).is_ok());

    let empty_rows: String = (1..=50).map(|r| format!(r#"<row r="{r}"/>"#)).collect();
    let rows_only = RawBook::new().sheet("S", &empty_rows).build();
    assert_eq!(code(read_bytes_with(rows_only, &tight)), ErrorCode::InvalidArchive);

    let strings = RawBook::new().shared_strings(&"<si/>".repeat(50)).sheet("S", "").build();
    assert_eq!(code(read_bytes_with(strings, &tight)), ErrorCode::InvalidArchive);
}

#[test]
fn size_bounds_are_enforced() {
    let book = RawBook::new().sheet("S", &cells_xml(200)).build();
    let (mut file, mut member, mut total, mut members) = <(Limits, Limits, Limits, Limits)>::default();
    file.package.max_file_bytes = book.len() as u64 - 1;
    member.package.max_member_bytes = 2_000;
    total.package.max_total_bytes = 3_000;
    members.package.max_members = 3;
    for limits in [file, member, total, members] {
        assert_eq!(code(read_bytes_with(book.clone(), &limits)), ErrorCode::InvalidArchive, "{limits:?}");
    }
}

/// A pivot table's part is read once, however many sheets name it: read for
/// each of them, a small file could ask for any amount of work.
#[test]
fn a_pivot_table_that_many_sheets_name_is_read_once() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let fields = "<pivotField/>".repeat(1_000);
    let part = format!(
        r#"<pivotTableDefinition xmlns="{main}" name="Pivot"><location ref="A3:B7"/><pivotFields>{fields}</pivotFields></pivotTableDefinition>"#
    );
    let mut book = RawBook::new().part("xl/pivotTables/pivotTable1.xml", part.as_bytes());
    for n in 0..50 {
        book = book.sheet(&format!("S{n}"), "").sheet_rel("pivotTable", "../pivotTables/pivotTable1.xml");
    }
    let mut limits = Limits::default();
    limits.package.max_total_bytes = 20 * part.len() as u64;
    let book = read_bytes_with(book.build(), &limits).unwrap();
    assert!(book.sheets.iter().all(|sheet| sheet.pivots.len() == 1));
}

#[test]
fn a_workbook_without_sheets_or_with_two_of_one_name_is_refused() {
    let message = |book: RawBook| {
        let error = read_bytes(book.build()).expect_err("should fail");
        assert_eq!(error.code, ErrorCode::InvalidXml);
        error.message
    };
    assert_eq!(message(RawBook::new()), "xl/workbook.xml lists no sheets");
    for (one, two) in [("Data", "Data"), ("Data", "DATA"), ("Été", "ÉTÉ")] {
        let twice = message(RawBook::new().sheet(one, "").sheet("Between", "").sheet(two, ""));
        assert_eq!(twice, format!("xl/workbook.xml lists two sheets named {two:?}"));
    }
}

/// An empty part, or one with another root element, has none of the elements
/// its reader looks for. Reading it as a part with nothing in it would show
/// a damaged file as one with its cells, formats, or comments deleted.
#[test]
fn a_part_that_is_not_what_it_should_be_is_refused() {
    type Build<'a> = &'a dyn Fn(&str, &str) -> Vec<u8>;
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rows = r#"<row r="1"><c r="A1"><v>1</v></c></row>"#;
    let on_workbook = |kind: &str, xml: &str| {
        RawBook::new().sheet("S", rows).workbook_rel(kind, "part.xml").part("xl/part.xml", xml.as_bytes()).build()
    };
    let on_sheet = |kind: &str, xml: &str| {
        let rels =
            format!(r#"<Relationships><Relationship Id="r1" Type="{rel}/{kind}" Target="part.xml"/></Relationships>"#);
        RawBook::new()
            .sheet("S", rows)
            .part("xl/worksheets/_rels/sheet1.xml.rels", rels.as_bytes())
            .part("xl/worksheets/part.xml", xml.as_bytes())
            .build()
    };
    let link = |_: &str, xml: &str| {
        RawBook::new()
            .sheet("S", rows)
            .workbook_rel("externalLink", "part.xml")
            .workbook_after(r#"<externalReferences><externalReference r:id="rIdX1"/></externalReferences>"#)
            .part("xl/part.xml", xml.as_bytes())
            .build()
    };
    let sheet = |_: &str, xml: &str| RawBook::new().sheet_part("S", xml).build();
    let workbook = |kind: &str, xml: &str| {
        let xml = &xml.replace("<workbook/>", r#"<workbook><sheets><sheet name="S" r:id="r1"/></sheets></workbook>"#);
        let rels =
            format!(r#"<Relationships><Relationship Id="r1" Type="{rel}/{kind}" Target="w.xml"/></Relationships>"#);
        let parts = [("[Content_Types].xml", "<Types/>"), ("_rels/.rels", &rels), ("w.xml", xml)];
        zip_parts(&parts.map(|(name, text)| (name.to_owned(), text.as_bytes().to_vec())))
    };
    let parts: [(&str, &str, Build); 12] = [
        ("officeDocument", "workbook", &workbook),
        ("worksheet", "worksheet", &sheet),
        ("sharedStrings", "sst", &on_workbook),
        ("styles", "styleSheet", &on_workbook),
        ("theme", "theme", &on_workbook),
        ("person", "personList", &on_workbook),
        ("externalLink", "externalLink", &link),
        ("comments", "comments", &on_sheet),
        ("threadedComment", "ThreadedComments", &on_sheet),
        ("table", "table", &on_sheet),
        ("pivotTable", "pivotTableDefinition", &on_sheet),
        ("worksheet", "macrosheet", &sheet),
    ];
    for (kind, root, build) in parts {
        assert!(read_bytes(build(kind, &format!("<{root}/>"))).is_ok(), "{root}");
        let nested = format!("<html><{root}/></html>");
        let twice = format!("<{root}/><{root}/>");
        for bad in ["", "\n", &nested, &twice] {
            assert_eq!(code(read_bytes(build(kind, bad))), ErrorCode::InvalidXml, "{root}: {bad:?}");
        }
    }
}

#[test]
fn repeated_shared_strings_are_not_copied() {
    let rows: String = (1..=100).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#)).collect();
    let book =
        read_bytes(RawBook::new().shared_strings("<si><t>a long string</t></si>").sheet("S", &rows).build()).unwrap();
    let texts: Vec<&Arc<str>> = book.sheets[0]
        .cells()
        .map(|(_, c)| match &c.value {
            Value::Text(t) => t,
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(texts.windows(2).all(|w| Arc::ptr_eq(w[0], w[1])));
}

#[test]
fn indented_string_parts_drop_layout_whitespace() {
    let sst = "\n  <si>\n    <t>abc</t>\n  </si>\n  <si>\n    <r><t>rich </t></r>\n    <r><t>text</t></r>\n  </si>\n";
    let rows = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is>
        <t xml:space="preserve"> kept </t>
    </is></c></row>"#;
    let book = read_bytes(RawBook::new().shared_strings(sst).sheet("S", rows).build()).unwrap();
    let values: Vec<Value> = book.sheets[0].cells().map(|(_, c)| c.value.clone()).collect();
    assert_eq!(values, [Value::Text("abc".into()), Value::Text("rich text".into()), Value::Text(" kept ".into())]);
}

#[test]
fn office_documents_that_are_not_workbooks_are_unsupported() {
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let docx = zip_parts(&[
        ("_rels/.rels".into(), rels.as_bytes().to_vec()),
        ("word/document.xml".into(), br#"<w:document xmlns:w="urn:w"><w:body/></w:document>"#.to_vec()),
    ]);
    assert_eq!(code(read_bytes(docx)), ErrorCode::UnsupportedFormat);
}

/// A small file could ask for any number of warnings if each entry gave one.
#[test]
fn a_warning_is_given_once_and_counts_what_it_is_about() {
    let bad = r#"<row r="1"><c r="A1" t="b"><v>x</v></c><c r="B1" t="b"><v>x</v></c></row>"#;
    let entries: String = (0..50).map(|i| format!(r#"<sheet name="Lost {i}" r:id="none"/>"#)).collect();
    let names: String =
        (0..50).map(|i| format!(r#"<definedName name="n{i}" localSheetId="99">S!A1</definedName>"#)).collect();
    let book = RawBook::new()
        .sheet("S", bad)
        .sheet("T", bad)
        .workbook_after(&format!("<sheets>{entries}</sheets><definedNames>{names}</definedNames>"));
    let warnings: Vec<(&str, String)> =
        read_bytes(book.build()).unwrap().warnings.into_iter().map(|w| (w.code, w.message)).collect();
    let says = |text: &str| text.to_owned();
    assert_eq!(
        warnings,
        [
            (
                "defined_name_scope_invalid",
                says(r#"defined names of a sheet that does not exist are left out: "n0" and 49 more"#)
            ),
            ("sheet_part_missing", says(r#"sheets without a readable part are read as empty: "Lost 0" and 49 more"#)),
            ("unreadable_value", says(r#"cell values could not be read as their type: A1 on sheet "S" and 3 more"#)),
        ]
    );
}

#[test]
fn a_name_scoped_to_a_missing_sheet_is_dropped_with_a_warning() {
    let book = RawBook::new()
        .sheet("S", "")
        .workbook_after(r#"<definedNames><definedName name="Rate">S!$A$1</definedName><definedName name="Rate" localSheetId="7">S!$B$1</definedName></definedNames>"#)
        .build();
    let book = read_bytes(book).unwrap();
    assert_eq!(book.defined_names.len(), 1);
    assert_eq!(book.defined_names[0].refers_to, "S!$A$1");
    assert!(book.warnings.iter().any(|w| w.code == "defined_name_scope_invalid"));
}

/// `(code, message)` of each warning about a workbook.
fn warnings(book: &Workbook) -> Vec<(&str, &str)> {
    book.warnings.iter().map(|w| (w.code, w.message.as_str())).collect()
}

fn summary(base: &Workbook, other: &Workbook) -> Summary {
    compare("a", base, "b", other, CompareOptions::default()).summary
}

/// The changes a workbook has against itself.
fn against_itself(book: &Workbook) -> Summary {
    summary(book, book)
}

fn notes_xml(notes: &[(&str, &str)]) -> String {
    let notes: String = notes
        .iter()
        .map(|(cell, text)| format!(r#"<comment ref="{cell}" authorId="0"><text><t>{text}</t></text></comment>"#))
        .collect();
    format!("<comments><authors><author>Kim</author></authors><commentList>{notes}</commentList></comments>")
}

#[test]
fn the_first_of_two_names_or_notes_is_read() {
    let names = r#"<definedNames><definedName name="Rate">S!$A$1</definedName><definedName name="RATE">S!$B$1</definedName><definedName name="Rate" localSheetId="0">S!$C$1</definedName><definedName name="rate" localSheetId="0">S!$D$1</definedName></definedNames>"#;
    let book = RawBook::new()
        .sheet("S", &cells_xml(3))
        .sheet_rel("comments", "one.xml")
        .sheet_rel("comments", "two.xml")
        // A part named twice repeats nothing.
        .sheet_rel("comments", "two.xml")
        .part("xl/worksheets/one.xml", notes_xml(&[("B2", "first"), ("A1", "other"), ("B2", "second")]).as_bytes())
        .part("xl/worksheets/two.xml", notes_xml(&[("B2", "third"), ("C3", "last")]).as_bytes())
        .workbook_after(names);
    let book = read_bytes(book.build()).unwrap();
    let names: Vec<(Option<usize>, &str)> =
        book.defined_names.iter().map(|n| (n.scope, n.refers_to.as_str())).collect();
    assert_eq!(names, [(None, "S!$A$1"), (Some(0), "S!$C$1")]);
    let notes: Vec<&str> = book.sheets[0].comments.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(notes, ["other", "first", "last"]);
    let says = "of entries that repeat where there can be one, only the first is read: defined names (2), notes (2)";
    assert_eq!(warnings(&book), [("duplicate_entry", says)]);
    assert_eq!(against_itself(&book), Summary::default());
}

type Naming<'a> = &'a dyn Fn(&str) -> RawBook;

/// A name or a word of a format is said again in each change to what has it,
/// so one of 200 KB used by 2,000 formulas or formats made 400 MB of changes.
#[test]
fn a_text_longer_than_any_program_writes_is_refused() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let styles = |inside: &str| {
        let xml = format!(r#"<styleSheet xmlns="{main}">{inside}</styleSheet>"#);
        RawBook::new().sheet("S", "").workbook_rel("styles", "styles.xml").part("xl/styles.xml", xml.as_bytes())
    };
    let beside = |kind: &str, xml: &str| {
        RawBook::new().sheet("S", "").sheet_rel(kind, "beside.xml").part("xl/worksheets/beside.xml", xml.as_bytes())
    };
    let places: &[(&str, usize, Naming<'_>)] = &[
        ("sheet", 256, &|name| RawBook::new().sheet(name, "")),
        ("defined name", 256, &|name| {
            let names = format!(r#"<definedNames><definedName name="{name}">S!$A$1</definedName></definedNames>"#);
            RawBook::new().sheet("S", "").workbook_after(&names)
        }),
        ("font", 256, &|name| styles(&format!(r#"<fonts><font><name val="{name}"/></font></fonts>"#))),
        ("size", 64, &|size| styles(&format!(r#"<fonts><font><sz val="{size}"/></font></fonts>"#))),
        ("underline", 64, &|word| styles(&format!(r#"<fonts><font><u val="{word}"/></font></fonts>"#))),
        ("baseline", 64, &|word| styles(&format!(r#"<fonts><font><vertAlign val="{word}"/></font></fonts>"#))),
        ("color", 64, &|word| styles(&format!(r#"<fonts><font><color rgb="{word}"/></font></fonts>"#))),
        ("tint", 64, &|word| styles(&format!(r#"<fonts><font><color theme="1" tint="{word}"/></font></fonts>"#))),
        ("fill", 64, &|word| styles(&format!(r#"<fills><fill><patternFill patternType="{word}"/></fill></fills>"#))),
        ("edge", 64, &|word| styles(&format!(r#"<borders><border><left style="{word}"/></border></borders>"#))),
        ("differential font", 256, &|name| {
            styles(&format!(r#"<dxfs><dxf><font><name val="{name}"/></font></dxf></dxfs>"#))
        }),
        ("alignment", 64, &|word| styles(&format!(r#"<cellXfs><xf><alignment vertical="{word}"/></xf></cellXfs>"#))),
        ("number format", 1_024, &|code| {
            styles(&format!(r#"<numFmts><numFmt numFmtId="170" formatCode="{code}"/></numFmts>"#))
        }),
        ("cell style", 256, &|name| {
            styles(&format!(r#"<cellStyles><cellStyle name="{name}" xfId="0"/></cellStyles>"#))
        }),
        ("row", 64, &|size| RawBook::new().sheet("S", &format!(r#"<row r="1" ht="{size}" customHeight="1"/>"#))),
        ("column", 64, &|size| {
            let column = format!(r#"<cols><col min="1" max="1" width="{size}" customWidth="1"/></cols>"#);
            RawBook::new().sheet_part("S", &worksheet(&column))
        }),
        ("author", 256, &|name| {
            beside("comments", &format!("<comments><authors><author>{name}</author></authors></comments>"))
        }),
        ("person", 256, &|name| {
            let people = format!(r#"<personList><person id="1" displayName="{name}"/></personList>"#);
            RawBook::new().sheet("S", "").workbook_rel("person", "people.xml").part("xl/people.xml", people.as_bytes())
        }),
    ];
    for &(what, most, book) in places {
        assert!(read_bytes(book(&"가".repeat(most)).build()).is_ok(), "{what}");
        assert_eq!(code(read_bytes(book(&"가".repeat(most + 1)).build())), ErrorCode::InvalidArchive, "{what}");
    }
}

fn worksheet(inside: &str) -> String {
    let main = xldif_fixtures::raw::MAIN_NS;
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    format!(r#"<worksheet xmlns="{main}" xmlns:r="{rel}"><sheetData/>{inside}</worksheet>"#)
}

/// The longest differential format there can be, in about 2,400 characters:
/// each name and code in it has a limit, and a gradient is cut.
fn longest_style() -> String {
    let [name, code, color] = [256, 1_024, 64].map(|most| "가".repeat(most));
    let stops = format!(r#"<stop position="1"><color rgb="{color}"/></stop>"#).repeat(20);
    format!(
        r#"<font><name val="{name}"/></font><numFmt numFmtId="170" formatCode="{code}"/><fill><gradientFill>{stops}</gradientFill></fill>"#
    )
}

/// `n` links to one `address`, and `n` conditional formats of one `style`.
fn sharing(n: u32, address: &str, style: &str) -> RawBook {
    let main = xldif_fixtures::raw::MAIN_NS;
    let each = |f: &dyn Fn(u32) -> String| -> String { (1..=n).map(f).collect() };
    let rules = each(&|r| {
        format!(
            r#"<conditionalFormatting sqref="B{r}"><cfRule type="cellIs" dxfId="0" operator="equal"><formula>{r}</formula></cfRule></conditionalFormatting>"#
        )
    });
    let links = each(&|r| format!(r#"<hyperlink ref="A{r}" r:id="rId1" location="S!C{r}"/>"#));
    let styles = format!(r#"<styleSheet xmlns="{main}"><dxfs><dxf>{style}</dxf></dxfs></styleSheet>"#);
    RawBook::new()
        .sheet_part("S", &worksheet(&format!("{rules}<hyperlinks>{links}</hyperlinks>")))
        .sheet_rel("hyperlink", address)
        .workbook_rel("styles", "styles.xml")
        .part("xl/styles.xml", styles.as_bytes())
}

#[test]
fn what_many_links_rules_or_notes_name_is_stored_once() {
    let people = r#"<personList><person id="p" displayName="Lee"/></personList>"#;
    let threads: String = (1..=3)
        .map(|r| format!(r#"<threadedComment ref="E{r}" personId="p"><text>t</text></threadedComment>"#))
        .collect();
    let book = sharing(3, "https://example.com/a", r#"<font><name val="Arial"/></font>"#)
        .sheet_rel("comments", "notes.xml")
        .part("xl/worksheets/notes.xml", notes_xml(&[("D1", "a"), ("D2", "b"), ("D3", "c")]).as_bytes())
        .sheet_rel("threadedComment", "threads.xml")
        .part("xl/worksheets/threads.xml", format!("<ThreadedComments>{threads}</ThreadedComments>").as_bytes())
        .workbook_rel("person", "people.xml")
        .part("xl/people.xml", people.as_bytes());
    let book = read_bytes(book.build()).unwrap();
    let sheet = &book.sheets[0];
    assert_eq!(sheet.hyperlinks[1].rule.to_string(), "https://example.com/a#S!C2");
    let rule = "operator=equal; style=font.name Arial; type=cellIs";
    assert_eq!(sheet.conditional_formats[1].rule.to_string(), rule);
    let by = |author: &str| sheet.comments.iter().map(|c| &c.author).filter(|a| &***a == author).collect::<Vec<_>>();
    for shared in [
        sheet.hyperlinks.iter().map(|h| &h.rule.0[0]).collect(),
        sheet.conditional_formats.iter().map(|r| &r.rule.0[1]).collect(),
        by("Kim"),
        by("Lee"),
    ] {
        assert_eq!(shared.len(), 3);
        assert!(shared.iter().all(|text| Arc::ptr_eq(text, shared[0])), "{}", shared[0]);
    }
}

/// Excel divides an address at its first `#`, other programs leave it whole or
/// divide it elsewhere.
#[test]
fn a_link_is_the_same_however_its_address_is_divided() {
    let link = |address: &str, location: &str| {
        let link = format!(r#"<hyperlinks><hyperlink ref="A1" r:id="rId1"{location}/></hyperlinks>"#);
        read_bytes(RawBook::new().sheet_part("S", &worksheet(&link)).sheet_rel("hyperlink", address).build()).unwrap()
    };
    for (whole, divided) in [
        (link("a.xlsx#S!B2", ""), link("a.xlsx", r#" location="S!B2""#)),
        (link("a.htm#one#two", ""), link("a.htm#one", r#" location="two""#)),
        (link("a.htm#", r#" location="one""#), link("a.htm", r##" location="#one""##)),
    ] {
        assert_eq!(summary(&whole, &divided), Summary::default());
        assert_eq!(summary(&whole, &link("a.xlsx", r#" location="S!B3""#)).objects, 1);
    }
}

/// A few KB of links, rules, notes, or threads can ask for a long text any
/// number of times, so each time counts.
#[test]
fn each_use_of_a_shared_text_counts_toward_the_limit() {
    let read = |book: &[u8], max_records: usize| {
        let limits = Limits { max_records, ..Limits::default() };
        read_bytes_with(book.to_vec(), &limits).map(|_| ()).map_err(|e| e.code)
    };
    // The first of 100 links is free, and the others are charged 750 records
    // each for the address, and 850 for the longest style there can be. A
    // place in the address that the link's own location follows is copied for
    // each link, the first too.
    let long = "가".repeat(2_000);
    let place = format!("a#{long}");
    let style = longest_style();
    let cases = [(&*long, "", 76_000), ("a", &*style, 86_000), (&*long, &*style, 160_000), (&place, "", 76_500)];
    for (address, style, enough) in cases {
        let book = sharing(100, address, style).build();
        assert_eq!(read(&book, enough), Ok(()));
        assert_eq!(read(&book, enough - 2_000), Err(ErrorCode::InvalidArchive));
    }
    // Comments count too, and so do the people who write them.
    let beside = |kind: &str, root: &str, entry: &str| {
        let xml = format!("<{root}>{}</{root}>", entry.repeat(1_000));
        RawBook::new()
            .sheet("S", "")
            .sheet_rel(kind, "x.xml")
            .part("xl/worksheets/x.xml", xml.as_bytes())
            .workbook_rel(kind, "worksheets/x.xml")
            .build()
    };
    for book in [
        beside("comments", "comments", r#"<comment ref="A1"/>"#),
        beside("comments", "comments", "<author>a</author>"),
        beside("threadedComment", "ThreadedComments", r#"<threadedComment ref="A1"/>"#),
        beside("person", "personList", r#"<person id="1" displayName="a"/>"#),
    ] {
        assert_eq!((read(&book, 1_010), read(&book, 900)), (Ok(()), Err(ErrorCode::InvalidArchive)));
    }
}

/// `cells` cells with one text of `parts` parts, each with a font of its own
/// and every other one in this color.
fn formatted_parts(parts: usize, cells: usize, color: &str) -> Vec<u8> {
    let part = |k: usize| {
        let color = if k.is_multiple_of(2) { color } else { "FF00FF00" };
        format!(r#"<r><rPr><color rgb="{color}"/></rPr><t>ab</t></r>"#)
    };
    let text: String = (0..parts).map(part).collect();
    let rows: String = (1..=cells).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#)).collect();
    RawBook::new().sheet("S", &rows).shared_strings(&format!("<si>{text}</si>")).build()
}

#[test]
fn each_part_of_a_text_and_each_use_of_it_counts_toward_the_limit() {
    let read = |cells: usize, max_records: usize| {
        let limits = Limits { max_records, ..Limits::default() };
        read_bytes_with(formatted_parts(100, cells, "FFFF0000"), &limits).map(|_| ()).map_err(|e| e.code)
    };
    // The sheet, the text, and three records for the font of each part. A cell
    // is one, its row another, and it has all of the parts.
    for (cells, records) in [(0, 302), (50, 302 + 50 * 102)] {
        assert_eq!(read(cells, records), Ok(()));
        assert_eq!(read(cells, records - 1), Err(ErrorCode::InvalidArchive));
    }
}

/// What differs in one text is worked out once: a file of 5 KB has 2,000,000
/// parts here, which took minutes as tests are built.
#[test]
fn many_cells_with_one_text_of_many_parts_compare_at_once() {
    let [red, blue] = ["FFFF0000", "FF0000FF"].map(|color| formatted_parts(1_000, 2_000, color));
    let [red, blue] = [red, blue].map(|book| read_bytes(book).unwrap());
    let start = std::time::Instant::now();
    let changed = compare("a", &red, "b", &blue, CompareOptions::default());
    assert_eq!(against_itself(&red), Summary::default());
    assert!(start.elapsed().as_secs() < 30, "took {:?}", start.elapsed());
    assert_eq!((changed.summary.format, changed.sheets[0].changes.len()), (1, 1));
}

/// Each rule and each range is small, but a list of ranges for each rule is
/// not: 100,000,000 ranges here, of which 1.6 GB were kept.
#[test]
fn rules_on_one_list_of_ranges_place_it_once() {
    let listed = |n: u32, rule: &dyn Fn(u32) -> String| {
        let ranges: Vec<String> = (1..=n).map(|r| format!("A{}", r * 2)).collect();
        (ranges.join(" "), (1..=n).map(rule).collect::<String>())
    };
    let build = |rules: &str| RawBook::new().sheet_part("S", &worksheet(rules)).build();
    let ruled = |n: u32, add: u32| {
        let rule = |i| format!(r#"<cfRule type="expression"><formula>B2&gt;{i}+{add}</formula></cfRule>"#);
        let (ranges, rules) = listed(n, &rule);
        build(&format!(r#"<conditionalFormatting sqref="{ranges}">{rules}</conditionalFormatting>"#))
    };
    // The extension list writes the ranges after the rules.
    let extended = |n: u32| {
        let rule = |i| format!(r#"<cfRule type="expression" priority="{i}"><f>B2&gt;{i}</f></cfRule>"#);
        let (ranges, rules) = listed(n, &rule);
        let rules = format!("<conditionalFormatting>{rules}<sqref>{ranges}</sqref></conditionalFormatting>");
        build(&format!("<extLst><ext><conditionalFormattings>{rules}</conditionalFormattings></ext></extLst>"))
    };
    let unlimited = Limits { max_records: usize::MAX, ..Limits::default() };
    for book in [ruled(10_000, 1), extended(10_000)] {
        let book = read_bytes_with(book, &unlimited).unwrap();
        assert_eq!(book.sheets[0].conditional_formats.len(), 10_000);
        assert_eq!(against_itself(&book), Summary::default());
    }
    // A change to a rule lists its ranges, so what every rule could write is
    // limited: this is a 15 KB file.
    for book in [ruled(2_000, 1), extended(2_000)] {
        assert_eq!(code(read_bytes(book)), ErrorCode::InvalidArchive);
    }
    assert!(read_bytes(extended(1_000)).is_ok());
    let (base, other) = (read_bytes(ruled(1_000, 1)).unwrap(), read_bytes(ruled(1_000, 2)).unwrap());
    let changed = xldif::diff::compare("a", &base, "b", &other, xldif::diff::CompareOptions::default());
    assert_eq!(changed.summary.objects, 1_000);
}

/// An address may be long in a file that is sound, so it is read, but a
/// change that says it says only its start.
#[test]
fn a_change_shows_the_start_of_a_long_text_and_that_the_rest_differs() {
    let start = "k".repeat(2_083);
    let read = |end: &str| {
        let address = format!("{start}{end}");
        let linked = r#"<row r="1"><c r="A1"><f>[1]S!A1</f><v>1</v></c></row></sheetData><hyperlinks><hyperlink ref="A1" r:id="rId1"/></hyperlinks>"#;
        let sheet = worksheet("").replace("<sheetData/>", &format!("<sheetData>{linked}"));
        let book = RawBook::new().sheet_part("S", &sheet).sheet_rel("hyperlink", &address).external_link(&address);
        read_bytes(book.build()).unwrap()
    };
    let (base, other) = (read("base"), read("else"));
    let changed = compare("a", &base, "b", &other, CompareOptions::default());
    let shown = format!("{start}… (cut here, 2087 bytes in all)");
    let differs = format!("{shown} (the two differ further on)");
    for (change, name) in [(&changed.sheets[0].changes[0], "rule"), (&changed.objects[0], "target")] {
        let p = &change.properties[0];
        assert_eq!((&*p.name, &*p.base, &*p.other), (name, &*shown, &*differs));
    }
    assert_eq!(xldif::views::inspect("a", &base).0.external_links, [shown]);
    // Each formula through a link the other workbook lacks says its file.
    let unlinked = RawBook::new().sheet("S", r#"<row r="1"><c r="A1"><f>S!A1</f><v>1</v></c></row>"#);
    let changed = compare("a", &base, "b", &read_bytes(unlinked.build()).unwrap(), CompareOptions::default());
    let expected = changed.sheets[0].changes.iter().find_map(|c| c.expected.as_deref()).unwrap();
    assert!(expected.contains(&format!("{}… (cut here", &start[..256])), "{expected}");
}

/// What a change says of a part left out is said of the text that has it.
#[test]
fn a_difference_past_the_cut_is_said_of_the_text_it_is_in() {
    let long = "k".repeat(5_000);
    let changed = |base: Vec<u8>, other: Vec<u8>| -> Vec<Change> {
        let (base, other) = (read_bytes(base).unwrap(), read_bytes(other).unwrap());
        let c = compare("a", &base, "b", &other, CompareOptions::default());
        c.sheets[0].changes.iter().filter(|c| c.kind.is_object()).cloned().collect()
    };
    // The addresses differ further on, and the locations where all can see.
    let link = |end: &str, location: &str| {
        let link = format!(r#"<hyperlinks><hyperlink ref="A1" r:id="rId1" location="{location}"/></hyperlinks>"#);
        RawBook::new().sheet_part("S", &worksheet(&link)).sheet_rel("hyperlink", &format!("{long}{end}")).build()
    };
    let links = changed(link("a", "one"), link("b", "two"));
    let p = &links[0].properties[0];
    assert!(p.base.ends_with("5001 bytes in all)#one"));
    assert!(p.other.ends_with("5001 bytes in all) (the two differ further on)#two"));
    // Two rules of one style whose formulas alone differ, or read the same
    // where Excel would have adjusted one for the inserted row.
    let rule = |rows: &[&str], formula: &str| {
        let rows: String = (1..)
            .zip(rows)
            .map(|(r, name)| format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{name}</t></is></c></row>"#))
            .collect();
        let rule = format!(
            r#"<conditionalFormatting sqref="A1"><cfRule type="expression" dxfId="0"><formula>{formula}</formula></cfRule></conditionalFormatting>"#
        );
        let main = xldif_fixtures::raw::MAIN_NS;
        let style = longest_style();
        let styles = format!(r#"<styleSheet xmlns="{main}"><dxfs><dxf>{style}</dxf></dxfs></styleSheet>"#);
        let sheet = worksheet(&rule).replace("<sheetData/>", &format!("<sheetData>{rows}</sheetData>"));
        RawBook::new()
            .sheet_part("S", &sheet)
            .workbook_rel("styles", "styles.xml")
            .part("xl/styles.xml", styles.as_bytes())
            .build()
    };
    let base = rule(&["Cash", "Debt"], "$A$2=1");
    for (other, expected) in [
        (rule(&["Cash", "Debt"], "$A$2=2"), None),
        (rule(&["Cash", "Loans", "Debt"], "$A$2=1"), Some("; formula=$A$3=1")),
    ] {
        let rules = changed(base.clone(), other);
        let (p, should) = (&rules[0].properties[0], rules[0].expected.as_deref());
        assert_eq!(rules.len(), 1);
        assert!(p.base.contains("(cut here, ") && !p.other.contains("differ further on"));
        assert_eq!(should.is_some(), expected.is_some());
        assert!(should.zip(expected).is_none_or(|(all, end)| all.ends_with(end)));
    }
}

/// A 20 KB file can have one long text in 2,000 cells, and 360 MB of copies
/// were kept to compare them.
#[test]
fn changed_cells_share_the_text_they_have_in_common() {
    let book = |which: u32| {
        let cells: String = (1..=2)
            .map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}" t="s"><v>{which}</v></c></row>"#))
            .collect();
        let long = "k".repeat(3_000);
        let strings = format!("<sst><si><t>{long}</t></si><si><t>{long}l</t></si></sst>");
        let styles = r#"<styleSheet><numFmts><numFmt numFmtId="170" formatCode="&quot;x&quot;@"/></numFmts><cellXfs><xf numFmtId="170"/></cellXfs></styleSheet>"#;
        RawBook::new()
            .sheet("S", &cells)
            .workbook_rel("sharedStrings", "strings.xml")
            .part("xl/strings.xml", strings.as_bytes())
            .workbook_rel("styles", "styles.xml")
            .part("xl/styles.xml", styles.as_bytes())
            .build()
    };
    let (base, other) = (read_bytes(book(0)).unwrap(), read_bytes(book(1)).unwrap());
    let c = compare("a", &base, "b", &other, CompareOptions::default());
    let changed: Vec<_> = c.sheets[0].changes.iter().map(|c| c.base.as_ref().unwrap()).collect();
    let texts: Vec<&Arc<str>> = changed
        .iter()
        .map(|l| match &l.value {
            Some(xldif::views::JsonValue::Text(text)) => text,
            value => panic!("{value:?}"),
        })
        .collect();
    assert!(texts.len() == 2 && texts[0].len() == 3_000 && Arc::ptr_eq(texts[0], texts[1]));
    // What a format adds to it is each cell's own, so that shows the start.
    let shown = format!("x{}… (cut here, 3001 bytes in all)", "k".repeat(2_082));
    assert_eq!(changed[0].display.as_ref(), Some(&shown));
}

/// Each reads as absent, which a comparison would show as deleted.
#[test]
fn what_the_file_refers_to_but_lacks_is_counted() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let sheet = format!(
        r#"<worksheet xmlns="{main}" xmlns:r="{rel}"><sheetData/><hyperlinks><hyperlink ref="A1" r:id="rId8"/><hyperlink ref="A2" r:id="rId9"/><hyperlink ref="A3" location="S!B1"/><hyperlink ref="A4" r:id="" location="S!B2"/></hyperlinks><drawing r:id="rId8"/><legacyDrawing r:id="rId8"/><legacyDrawing r:id=""/><tableParts count="2"><tablePart r:id="rId8"/><tablePart r:id="rId9"/></tableParts></worksheet>"#
    );
    let mut book = RawBook::new()
        .sheet_part("S", &sheet)
        .sheet_rel("comments", "gone1.xml")
        .sheet_rel("comments", "gone2.xml")
        .sheet_rel("threadedComment", "gone.xml")
        .workbook_after(&format!(
            "<externalReferences>{}</externalReferences>",
            // Each is listed twice, and formulas may use either number.
            ["rIdX5", "gone", "rIdX6", "rIdX7"]
                .map(|id| format!(r#"<externalReference r:id="{id}"/>"#).repeat(2))
                .concat()
        ));
    // A link's own part may be there without the address it refers to. The last
    // names no workbook.
    for (kind, target) in [
        ("sharedStrings", "gone1.xml"),
        ("styles", "gone2.xml"),
        ("theme", "gone3.xml"),
        ("person", "gone4.xml"),
        ("externalLink", "gone5.xml"),
        ("externalLink", "link.xml"),
        ("externalLink", "dde.xml"),
    ] {
        book = book.workbook_rel(kind, target);
    }
    let link = format!(r#"<externalLink xmlns="{main}"><externalBook xmlns:r="{rel}" r:id="rId1"/></externalLink>"#);
    let dde = format!(r#"<externalLink xmlns="{main}"><ddeLink/></externalLink>"#);
    let book = book.part("xl/link.xml", link.as_bytes()).part("xl/dde.xml", dde.as_bytes());
    let book = read_bytes(book.build()).unwrap();
    let says = "the workbook refers to parts that its file does not hold, so what they held reads as absent: \
        cell styles (1), comment authors (1), comment boxes and form controls (1), comments (2), \
        drawings (charts, pictures, shapes) (1), external links (6), hyperlink addresses (2), shared strings (1), \
        tables (2), theme (1), threaded comments (1)";
    let unread = "the workbook has content xldif does not read, so changes to it are never reported: \
        external links that name no workbook file (2)";
    assert_eq!(warnings(&book), [("not_compared", unread), ("part_missing", says)]);
    assert_eq!(against_itself(&book), Summary::default());
}

#[test]
fn a_formula_shared_with_a_missing_cell_is_counted() {
    let rows = r#"<row r="1"><c r="A1"><f t="shared" si="0" ref="A1:B1">C1*2</f><v>2</v></c><c r="B1"><f t="shared" si="0"/><v>2</v></c></row><row r="2"><c r="B2"><f t="shared" si="7"/><v>3</v></c><c r="C2"><f t="shared"/><v>3</v></c></row>"#;
    // The second sheet has no shared formula that can be read at all.
    let alone = r#"<row r="1"><c r="A1"><f t="shared" si="0"/><v>1</v></c></row>"#;
    let book = read_bytes(RawBook::new().sheet("S", rows).sheet("T", alone).build()).unwrap();
    let says = r#"cells share a formula with a cell that is not there, so their formula is unknown: B2 on sheet "S" and 2 more"#;
    assert_eq!(warnings(&book), [("formula_missing", says)]);
}

#[test]
fn a_cell_has_one_thread_and_no_note_beside_it() {
    let thread = |cells: &[(&str, &str)]| {
        let entries: String = cells
            .iter()
            .map(|(cell, text)| format!(r#"<threadedComment ref="{cell}"><text>{text}</text></threadedComment>"#))
            .collect();
        format!("<ThreadedComments>{entries}</ThreadedComments>")
    };
    let book = RawBook::new()
        .sheet("S", &cells_xml(3))
        .sheet_rel("threadedComment", "t1.xml")
        .sheet_rel("threadedComment", "t2.xml")
        .sheet_rel("comments", "notes.xml")
        .part("xl/worksheets/t1.xml", thread(&[("B2", "asked"), ("B2", "answered")]).as_bytes())
        .part("xl/worksheets/t2.xml", thread(&[("B2", "closed")]).as_bytes())
        .part("xl/worksheets/notes.xml", notes_xml(&[("B2", "[Threaded comment]"), ("A1", "note")]).as_bytes());
    let book = read_bytes(book.build()).unwrap();
    let comments: Vec<&str> = book.sheets[0].comments.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(comments, ["note", ": asked\n: answered\n: closed"]);
    assert!(book.warnings.is_empty(), "{:?}", book.warnings);
}

#[test]
fn threads_are_not_gone_through_for_each_part_with_notes() {
    let entries: String = (1..=50_000).map(|r| format!(r#"<threadedComment ref="A{r}"/>"#)).collect();
    let threads = format!("<ThreadedComments>{entries}</ThreadedComments>");
    let mut book = RawBook::new()
        .sheet("S", "")
        .sheet_rel("threadedComment", "threads.xml")
        .part("xl/worksheets/threads.xml", threads.as_bytes());
    for i in 0..3_000 {
        book = book.sheet_rel("comments", &format!("{i}.xml")).part(&format!("xl/worksheets/{i}.xml"), b"<comments/>");
    }
    assert_eq!(read_bytes(book.build()).unwrap().sheets[0].comments.len(), 50_000);
}

#[test]
fn rows_past_the_grid_are_rejected() {
    let rows = r#"<row r="1048576"><c><v>1</v></c></row><row><c><v>2</v></c></row>"#;
    assert_eq!(code(read_bytes(RawBook::new().sheet("S", rows).build())), ErrorCode::InvalidXml);
}

#[test]
fn a_cell_naming_another_row_moves_to_that_row() {
    let rows =
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B3"><v>3</v></c></row><row r="3"><c r="A3"><v>2</v></c></row>"#;
    let book = read_bytes(RawBook::new().sheet("S", rows).build()).unwrap();
    let sheet = &book.sheets[0];
    assert_eq!(sheet.rows.iter().map(|r| r.index).collect::<Vec<_>>(), [1, 3]);
    assert_eq!(sheet.rows[1].cells.iter().map(|c| c.col).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn macro_sheets_are_read() {
    let ns = xldif_fixtures::raw::MAIN_NS;
    let part = format!(
        r#"<xm:macrosheet xmlns="{ns}" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><sheetData><row r="1"><c r="A1"><f>RETURN()</f></c></row></sheetData></xm:macrosheet>"#
    );
    let book = read_bytes(RawBook::new().sheet_part("M", &part).build()).unwrap();
    // The fixture links the part as a worksheet; the root element is what matters.
    assert_eq!(book.sheets[0].kind, SheetKind::Worksheet);
    assert_eq!(book.sheets[0].cells().count(), 1);
}

#[test]
fn expanded_shared_formula_text_is_bounded() {
    let long = "1".repeat(200);
    let mut rows = format!(r#"<row r="1"><c r="A1"><f t="shared" ref="A1:A50" si="0">{long}+B1</f><v>1</v></c></row>"#);
    for r in 2..=50 {
        rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><f t="shared" si="0"/><v>1</v></c></row>"#));
    }
    let book = RawBook::new().sheet("S", &rows).build();
    let tight = Limits { max_formula_bytes: 5_000, ..Limits::default() };
    assert_eq!(code(read_bytes_with(book.clone(), &tight)), ErrorCode::InvalidArchive);
    assert!(read_bytes(book).is_ok());
}

#[test]
fn column_records_outside_the_grid_are_ignored() {
    let part = format!(
        r#"<worksheet xmlns="{}"><cols><col min="4294967295" max="4294967295" hidden="1"/><col min="3" max="99999" width="5" customWidth="1"/></cols><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
        xldif_fixtures::raw::MAIN_NS
    );
    let book = read_bytes(RawBook::new().sheet_part("S", &part).build()).unwrap();
    let cols = &book.sheets[0].layout.cols;
    assert_eq!((cols.len(), cols[0].index, cols[0].last), (1, 3, xldif::cellref::MAX_COL));
    let c = xldif::diff::compare("a", &book, "b", &book, xldif::diff::CompareOptions::default());
    assert!(c.sheets[0].changes.is_empty());
}

#[test]
fn overlapping_column_records_keep_the_first() {
    let sheet = |cols: &str| {
        let part = format!(
            r#"<worksheet xmlns="{}"><cols>{cols}</cols><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
            xldif_fixtures::raw::MAIN_NS
        );
        read_bytes(RawBook::new().sheet_part("S", &part).build()).unwrap()
    };
    let wide = r#"<col min="1" max="10" width="5" customWidth="1"/>"#;
    let base = sheet(wide);
    let other =
        sheet(&format!(r#"{wide}<col min="2" max="2" width="9" customWidth="1"/><col min="3" max="3" hidden="1"/>"#));
    assert_eq!(other.sheets[0].layout.cols.len(), 1);
    let c = xldif::diff::compare("a", &base, "b", &other, xldif::diff::CompareOptions::default());
    assert!(c.sheets[0].changes.is_empty());
}

#[test]
fn repeated_full_width_column_records_are_read_once() {
    let cols: String = (0..20_000).map(|_| r#"<col min="1" max="16384" hidden="1"/>"#).collect();
    let part = format!(
        r#"<worksheet xmlns="{}"><cols>{cols}</cols><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
        xldif_fixtures::raw::MAIN_NS
    );
    let book = read_bytes(RawBook::new().sheet_part("S", &part).build()).unwrap();
    assert_eq!(book.sheets[0].layout.cols.len(), 1);
    let c = xldif::diff::compare("a", &book, "b", &book, xldif::diff::CompareOptions::default());
    assert!(c.sheets[0].changes.is_empty());
}

#[test]
fn a_single_follower_over_the_formula_bound_fails() {
    // One follower alone needs more than the bound allows.
    let long = "1".repeat(300);
    let rows = format!(
        r#"<row r="1"><c r="A1"><f t="shared" ref="A1:A2" si="0">{long}+B1</f><v>1</v></c></row><row r="2"><c r="A2"><f t="shared" si="0"/><v>1</v></c></row>"#
    );
    let book = RawBook::new().sheet("S", &rows).build();
    let tight = Limits { max_formula_bytes: 300, ..Limits::default() };
    assert_eq!(code(read_bytes_with(book.clone(), &tight)), ErrorCode::InvalidArchive);
    assert!(read_bytes_with(book, &Limits { max_formula_bytes: 400, ..Limits::default() }).is_ok());
}
