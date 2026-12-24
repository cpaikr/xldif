//! Formats, layout, and workbook objects compared through the alignment.
// The test variant is a set of independent switches.
#![allow(clippy::struct_excessive_bools)]

use xldif::diff::{Change, CompareOptions, Comparison, Filter, Kind, Location, Status, compare};
use xldif::read_bytes;
use xldif_fixtures::rust_xlsxwriter::{
    Color, ConditionalFormatCell, ConditionalFormatCellRule, DataValidation, Format, Note, Workbook,
};

/// What differs between the two generated workbooks.
#[derive(Default, Clone, Copy)]
struct Variant {
    /// Insert a row above the table, shifting everything down by one.
    insert_row: bool,
    bold_total: bool,
    merge_title_wider: bool,
    edit_note: bool,
    widen_validation_list: bool,
    retarget_link: bool,
    hide_row: bool,
    hide_column: bool,
    widen_column: bool,
    hide_sheet: bool,
    move_name: bool,
    change_conditional: bool,
    /// Retype the text on the Notes sheet: a typed value change.
    edit_policy: bool,
}

fn book(v: Variant) -> Vec<u8> {
    let mut wb = Workbook::new();
    let o = u32::from(v.insert_row);
    let ws = wb.add_worksheet().set_name("BS").unwrap();
    ws.write_string(0, 0, "Balance sheet").unwrap();
    ws.merge_range(0, 0, 0, if v.merge_title_wider { 2 } else { 1 }, "Balance sheet", &Format::new()).unwrap();
    if v.insert_row {
        ws.write_string(1, 0, "Draft").unwrap();
    }
    ws.write_string(1 + o, 0, "Account").unwrap();
    ws.write_string(1 + o, 1, "2025").unwrap();
    for (i, (label, n)) in [("Cash", 100.0), ("Receivables", 200.0), ("Inventory", 300.0)].iter().enumerate() {
        let r = 2 + o + i as u32;
        ws.write_string(r, 0, *label).unwrap();
        ws.write_number(r, 1, *n).unwrap();
    }
    let total = Format::new().set_num_format("#,##0");
    let total = if v.bold_total { total.set_bold() } else { total };
    ws.write_string(5 + o, 0, "Total").unwrap();
    ws.write_number_with_format(5 + o, 1, 600.0, &total).unwrap();
    let note = Note::new(if v.edit_note { "checked twice" } else { "checked" }).set_author("Auditor");
    ws.insert_note(5 + o, 1, &note).unwrap();
    let list: &[&str] = if v.widen_validation_list { &["yes", "no", "n/a"] } else { &["yes", "no"] };
    ws.add_data_validation(2 + o, 2, 4 + o, 2, &DataValidation::new().allow_list_strings(list).unwrap()).unwrap();
    ws.write_url(6 + o, 0, if v.retarget_link { "https://example.com/new" } else { "https://example.com/old" })
        .unwrap();
    if v.hide_row {
        ws.set_row_hidden(3 + o).unwrap();
    }
    if v.hide_column {
        ws.set_column_hidden(1).unwrap();
    }
    ws.set_column_width(0, if v.widen_column { 30 } else { 20 }).unwrap();
    let rule = if v.change_conditional {
        ConditionalFormatCellRule::GreaterThan(250)
    } else {
        ConditionalFormatCellRule::GreaterThan(150)
    };
    let cf = ConditionalFormatCell::new().set_rule(rule).set_format(Format::new().set_background_color(Color::Yellow));
    ws.add_conditional_format(2 + o, 1, 4 + o, 1, &cf).unwrap();

    let notes = wb.add_worksheet().set_name("Notes").unwrap();
    notes.write_string(0, 0, if v.edit_policy { "Policy 2025" } else { "Policy" }).unwrap();
    if v.hide_sheet {
        notes.set_hidden(true);
    }
    let rate = if v.move_name { "=Notes!$A$2" } else { "=Notes!$A$1" };
    wb.define_name("Policy", rate).unwrap();
    wb.save_to_buffer().unwrap()
}

fn run(base: Variant, other: Variant) -> Comparison {
    let (b, o) = (read_bytes(book(base)).unwrap(), read_bytes(book(other)).unwrap());
    compare("base.xlsx", &b, "other.xlsx", &o, CompareOptions::default())
}

fn of_kind(c: &Comparison, kind: Kind) -> Vec<&Change> {
    c.sheets.iter().flat_map(|s| &s.changes).chain(&c.objects).filter(|x| x.kind == kind).collect()
}

#[test]
fn identical_workbooks_have_no_object_changes() {
    let c = run(Variant::default(), Variant::default());
    assert!(c.sheets.iter().all(|s| s.changes.is_empty()), "{:?}", c.sheets);
    assert!(c.objects.is_empty());
}

#[test]
fn an_inserted_row_moves_every_object_with_it() {
    let c = run(Variant::default(), Variant { insert_row: true, ..Variant::default() });
    let kinds: Vec<Kind> = c.sheets.iter().flat_map(|s| &s.changes).map(|x| x.kind).collect();
    // Only the inserted row itself: merges, notes, validation, links,
    // conditional formats, and formats all followed the alignment.
    assert_eq!(kinds, [Kind::Row], "{:?}", c.sheets[0].changes);
}

#[test]
fn a_format_change_names_its_properties() {
    let c = run(Variant::default(), Variant { bold_total: true, ..Variant::default() });
    let f = of_kind(&c, Kind::Format);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].other.as_ref().unwrap().cell().as_deref(), Some("B6"));
    assert_eq!(f[0].properties.iter().map(|p| &*p.name).collect::<Vec<_>>(), ["font.bold"]);
    assert_eq!(c.summary.format, 1);
}

#[test]
fn a_listing_without_formatting_drops_it_from_the_counts_and_sheets() {
    let formatting = Variant { bold_total: true, widen_column: true, ..Variant::default() };
    let c = run(Variant::default(), formatting);
    assert!(c.sheets[0].changes.iter().all(Change::is_formatting) && c.sheets[0].changes.len() == 2);
    let plain = c.clone().list(&Filter { without_formatting: true, all: true, ..Filter::default() });
    assert!(!plain.formats_compared);
    assert_eq!(plain.sheets[0].status, Status::Same, "{:?}", plain.sheets[0].changes);
    assert!(plain.sheets[0].changes.is_empty() && plain.omitted.is_empty());
    assert_eq!((plain.summary.format, plain.summary.columns_changed, plain.summary.sheets_changed), (0, 0, 0));
    assert!(c.list(&Filter::default()).formats_compared);

    // Hiding a row or a column hides content, so it stays a change; so does
    // the rest.
    let hidden = run(Variant::default(), Variant { hide_row: true, hide_column: true, edit_note: true, ..formatting });
    let plain = hidden.list(&Filter { without_formatting: true, ..Filter::default() });
    let kinds: Vec<Kind> = plain.sheets[0].changes.iter().map(|x| x.kind).collect();
    assert_eq!(kinds, [Kind::Column, Kind::Row, Kind::Comment], "{:?}", plain.sheets[0].changes);
    let s = &plain.summary;
    assert_eq!((s.rows_changed, s.columns_changed, s.objects), (1, 1, 1));
}

#[test]
fn the_report_hides_formatting_until_asked() {
    let report = |other: Variant, show: bool| {
        let (b, o) = (read_bytes(book(Variant::default())).unwrap(), read_bytes(book(other)).unwrap());
        let c = compare("base.xlsx", &b, "other.xlsx", &o, CompareOptions::default());
        xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], show)
    };
    let formatting = Variant { bold_total: true, widen_column: true, ..Variant::default() };
    // Formatting alone: the report opens on it rather than looking unchanged.
    let alone = report(formatting, false);
    assert!(alone.contains("<body class=\"only inp frm fmt\">"));
    assert!(alone.contains("id=\"fmtck\" checked aria-keyshortcuts=\"F\">"));

    // Beside a typed edit (on Notes), it waits for its switch.
    let formatting = Variant { edit_policy: true, ..formatting };
    let html = report(formatting, false);
    assert!(html.contains("<body class=\"only inp frm\">"));
    assert!(html.contains("id=\"fmtck\" aria-keyshortcuts=\"F\">"));
    let bs = html.split_once("data-s=\"0\"").unwrap().1.split_once("</section>").unwrap().0;
    // The sheet is clean without formats; its cell and column are marked
    // as formatting only (filter 1), and its rows are near a change only
    // with formats on.
    assert!(html.contains(
        "<a href=\"#\" class=\"changed c\" data-t=\"2\" title=\"BS\"><span class=\"no\">1</span><span class=\"t\">BS</span><span class=\"n\"><span class=\"k\"></span></span></a>"
    ));
    assert!(bs.contains("km h g1") && bs.contains("class=\"ch h g1\""));
    // Its count takes the formatting tone, not changed's.
    assert!(html.contains("<span class=\"count tone fmt f1\">서식 <b>"));
    assert!(bs.contains(" y1\"") && !bs.contains(" x\""), "rows near formatting only");
    assert!(
        bs.contains(
            "<p class=\"lone g1\">이 시트의 변경은 모두 서식 변경입니다. 서식 변경 스위치를 켜면 보입니다.</p>"
        )
    );
    let shown = report(formatting, true);
    assert!(shown.contains("<body class=\"only inp frm fmt\">"));
    assert!(shown.contains(
        "<a href=\"#\" class=\"changed\" data-t=\"2\" title=\"BS\"><span class=\"no\">1</span><span class=\"t\">BS</span><span class=\"n\"><span class=\"k\">2</span></span></a>"
    ));

    // A note edited too: that row stays near a change either way.
    let html = report(Variant { edit_note: true, ..formatting }, false);
    let bs = html.split_once("data-s=\"0\"").unwrap().1.split_once("</section>").unwrap().0;
    assert!(bs.contains(" x\"") && !bs.contains("모두 서식 변경입니다"));
    assert!(html.contains("<a href=\"#\" class=\"changed\" data-t=\"2\" title=\"BS\"><span class=\"no\">1</span><span class=\"t\">BS</span>"));
}

/// Any number of rules can cover one table, and a cell lists every change that
/// marks it.
#[test]
fn many_rules_on_one_table_mark_a_bounded_number_of_cells() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let each = |n: u32, f: &dyn Fn(u32) -> String| (1..=n).map(f).collect::<Vec<_>>().concat();
    let rows = each(100, &|r| format!(r#"<row r="{r}">{}</row>"#, "<c><v>1</v></c>".repeat(100)));
    let book = |limit: u32, link: &str| {
        let rules = each(30, &|i| {
            let least = i * 100 + limit;
            format!(r#"<dataValidation type="whole" sqref="A1:CV100"><formula1>{least}</formula1></dataValidation>"#)
        });
        let sheet = format!(
            r#"<worksheet xmlns="{main}"><sheetData>{rows}</sheetData><dataValidations>{rules}</dataValidations><hyperlinks><hyperlink ref="A1" location="S!{link}"/></hyperlinks></worksheet>"#
        );
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("S", &sheet).build()).unwrap()
    };
    let (b, o) = (book(0, "B1"), book(1, "B2"));
    let c = compare("base.xlsx", &b, "other.xlsx", &o, CompareOptions::default());
    let changes = &c.sheets[0].changes;
    assert_eq!((changes.len(), changes[30].kind), (31, Kind::Hyperlink));
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], false);
    let marks: Vec<Vec<&str>> = html
        .split("<td ")
        .filter_map(|td| Some(td.split_once('>')?.0.split_once("data-c=\"")?.1.split_once('"')?.0.split(' ').collect()))
        .collect();
    // Twelve rules mark 10,000 cells in each grid. The link in A1 is the
    // last change, and marks its cell all the same.
    let marked: usize = marks.iter().map(Vec::len).sum();
    assert_eq!(marked, 12 * 20_000 + 2);
    assert_eq!(marks.iter().filter(|ids| ids.contains(&"30")).count(), 2);
    assert!(!marks[0].contains(&"12"), "{:?}", marks[0]);
}

#[test]
fn objects_report_what_changed() {
    let all = Variant {
        merge_title_wider: true,
        edit_note: true,
        widen_validation_list: true,
        retarget_link: true,
        hide_row: true,
        widen_column: true,
        hide_sheet: true,
        move_name: true,
        change_conditional: true,
        ..Variant::default()
    };
    let c = run(Variant::default(), all);
    let merges = of_kind(&c, Kind::Merge);
    assert_eq!(merges.iter().map(|m| m.status).collect::<Vec<_>>(), [Status::OnlyBase, Status::OnlyOther]);
    let note = &of_kind(&c, Kind::Comment)[0];
    // Excel (and rust_xlsxwriter) start a note's text with its author.
    assert_eq!(
        (&*note.properties[0].base, &*note.properties[0].other),
        (
            "Auditor:
checked",
            "Auditor:
checked twice"
        )
    );
    assert_eq!(of_kind(&c, Kind::Validation)[0].status, Status::Changed);
    assert_eq!(&*of_kind(&c, Kind::Hyperlink)[0].properties[0].other, "https://example.com/new");
    assert_eq!(of_kind(&c, Kind::ConditionalFormat).len(), 1);
    let rows = of_kind(&c, Kind::Row);
    assert!(rows.iter().any(|r| r.properties.iter().any(|p| p.name == "hidden")), "{rows:?}");
    let cols = of_kind(&c, Kind::Column);
    assert!(cols.iter().any(|r| r.properties.iter().any(|p| p.name == "width")), "{cols:?}");
    assert_eq!(&*of_kind(&c, Kind::Sheet)[0].properties[0].other, "hidden");
    let name = &of_kind(&c, Kind::Name)[0];
    assert_eq!(&*name.properties[0].other, "Notes!$A$2");
}

fn pair(make: impl Fn(&mut Workbook, bool)) -> Comparison {
    let build = |later: bool| {
        let mut wb = Workbook::new();
        make(&mut wb, later);
        read_bytes(wb.save_to_buffer().unwrap()).unwrap()
    };
    compare("a", &build(false), "b", &build(true), CompareOptions::default())
}

#[test]
fn conditional_formats_compare_their_style_not_its_index() {
    // The fill a rule applies changes: one rule change.
    let c = pair(|wb, later| {
        let ws = wb.add_worksheet();
        ws.write_number(0, 0, 1).unwrap();
        let color = if later { Color::Green } else { Color::Yellow };
        let cf = ConditionalFormatCell::new()
            .set_rule(ConditionalFormatCellRule::GreaterThan(0))
            .set_format(Format::new().set_background_color(color));
        ws.add_conditional_format(0, 0, 4, 0, &cf).unwrap();
    });
    assert_eq!(of_kind(&c, Kind::ConditionalFormat).len(), 1);
    // A rule added on the first sheet renumbers the second sheet's style
    // index; the second sheet's unchanged rule is not a change.
    let c = pair(|wb, later| {
        let red = || {
            ConditionalFormatCell::new()
                .set_rule(ConditionalFormatCellRule::LessThan(0))
                .set_format(Format::new().set_font_color(Color::Red))
        };
        let first = wb.add_worksheet();
        first.write_number(0, 0, 1).unwrap();
        if later {
            first.add_conditional_format(0, 0, 0, 0, &red().set_format(Format::new().set_bold())).unwrap();
        }
        let second = wb.add_worksheet();
        second.write_number(0, 0, 1).unwrap();
        second.add_conditional_format(0, 0, 0, 0, &red()).unwrap();
    });
    let cf = of_kind(&c, Kind::ConditionalFormat);
    assert_eq!(cf.len(), 1, "{cf:?}");
    assert_eq!(cf[0].status, Status::OnlyOther);
}

#[test]
fn row_and_column_styles_and_sizes_are_compared_and_counted() {
    let c = pair(|wb, later| {
        let ws = wb.add_worksheet();
        ws.write_number(0, 0, 1).unwrap();
        let fill = Format::new().set_background_color(if later { Color::Green } else { Color::Yellow });
        ws.set_column_format(3, &fill).unwrap();
        ws.set_row_format(5, &fill).unwrap();
        ws.set_row_height(8, if later { 30 } else { 20 }).unwrap();
    });
    let rows = of_kind(&c, Kind::Row);
    let cols = of_kind(&c, Kind::Column);
    assert!(cols.iter().any(|x| x.properties.iter().any(|p| p.name == "style.fill.fg")), "{cols:?}");
    assert!(rows.iter().any(|x| x.properties.iter().any(|p| p.name == "style.fill.fg")), "{rows:?}");
    assert!(rows.iter().any(|x| x.properties.iter().any(|p| p.name == "height")), "{rows:?}");
    assert_eq!((c.summary.rows_changed, c.summary.columns_changed), (rows.len(), cols.len()));
    let places = |changes: &[&Change]| -> Vec<(Option<u32>, Option<String>)> {
        changes.iter().filter_map(|c| c.other.as_ref()).map(|at| (at.row(), at.column())).collect()
    };
    assert_eq!(places(&rows), [(Some(6), None), (Some(9), None)]);
    assert_eq!(places(&cols), [(None, Some("D".to_owned()))]);
}

#[test]
fn a_size_written_another_way_is_no_change() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let book = |width: &str, height: &str| {
        let sheet = format!(
            r#"<worksheet xmlns="{main}"><cols><col min="1" max="1" customWidth="1"{width}/></cols><sheetData><row r="1" customHeight="1"{height}><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#
        );
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("S", &sheet).build()).unwrap()
    };
    let sizes = |base: &xldif::model::Workbook, other: &xldif::model::Workbook| -> Vec<String> {
        let c = compare("a", base, "b", other, CompareOptions::default());
        let properties = c.sheets[0].changes.iter().flat_map(|c| &c.properties);
        properties.map(|p| format!("{} {}→{}", p.name, p.base, p.other)).collect()
    };
    let base = book(r#" width="10.03125""#, r#" ht="15""#);
    assert_eq!(sizes(&base, &book(r#" width="10.031249999""#, r#" ht="15.0""#)), [""; 0]);
    let resized = book(r#" width="12.5703125""#, r#" ht="15.75""#);
    assert_eq!(sizes(&base, &resized), ["width 10.0313→12.5703", "height 15→15.75"]);
    // One said to be set by hand, but not to what.
    assert_eq!(sizes(&base, &book("", "")), ["width 10.0313→default", "height 15→default"]);
}

#[test]
fn rules_on_one_range_keep_unique_ids_and_edits_are_edits() {
    let c = pair(|wb, later| {
        let ws = wb.add_worksheet();
        ws.write_number(0, 0, 1).unwrap();
        if !later {
            for n in [1, 2] {
                let cf = ConditionalFormatCell::new()
                    .set_rule(ConditionalFormatCellRule::GreaterThan(n))
                    .set_format(Format::new().set_bold());
                ws.add_conditional_format(0, 0, 4, 0, &cf).unwrap();
            }
        }
        // Two links whose targets each move on by one.
        let (a, b) = if later { ("https://x/2", "https://x/3") } else { ("https://x/1", "https://x/2") };
        ws.write_string(1, 0, "first").unwrap();
        ws.write_string(2, 0, "second").unwrap();
        ws.write_url_with_text(1, 1, a, "link").unwrap();
        ws.write_url_with_text(2, 1, b, "link").unwrap();
    });
    let ids: Vec<&str> = c.sheets[0].changes.iter().map(|x| x.id.as_str()).collect();
    let unique: std::collections::HashSet<&&str> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    let links = of_kind(&c, Kind::Hyperlink);
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(links.iter().all(|l| l.status == Status::Changed && l.properties[0].name == "rule"), "{links:?}");
}

#[test]
fn many_custom_row_heights_compare_quickly() {
    let build = || {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        for r in 0..20_000 {
            ws.set_row_height(r, 18).unwrap();
        }
        ws.write_number(0, 0, 1).unwrap();
        read_bytes(wb.save_to_buffer().unwrap()).unwrap()
    };
    let (a, b) = (build(), build());
    let start = std::time::Instant::now();
    let c = compare("a", &a, "b", &b, CompareOptions::default());
    assert!(c.sheets[0].changes.is_empty());
    assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
}

#[test]
fn rule_formulas_follow_inserted_rows() {
    let c = pair(|wb, later| {
        let ws = wb.add_worksheet();
        let o = u32::from(later);
        if later {
            ws.write_string(0, 0, "inserted").unwrap();
        }
        for (i, item) in ["apple", "pear", "plum"].iter().enumerate() {
            ws.write_string(1 + o + i as u32, 3, *item).unwrap();
            ws.write_string(1 + o + i as u32, 0, format!("row {i}")).unwrap();
        }
        let list = if later { "=$D$3:$D$5" } else { "=$D$2:$D$4" };
        let dv = DataValidation::new().allow_list_formula(list.into());
        ws.add_data_validation(1 + o, 1, 3 + o, 1, &dv).unwrap();
    });
    assert!(of_kind(&c, Kind::Validation).is_empty(), "{:?}", of_kind(&c, Kind::Validation));
}

/// Rows of a label and two figures, all different: one row for each label, and
/// a blank one for an empty label.
fn labelled(labels: &[&str]) -> String {
    use std::fmt::Write as _;
    let mut xml = String::new();
    for (r, label) in (1..).zip(labels).filter(|(_, label)| !label.is_empty()) {
        let n = label.bytes().fold(7u32, |h, b| h * 31 % 99_991 + u32::from(b));
        let _ = write!(
            xml,
            r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{label}</t></is></c><c r="B{r}"><v>{n}</v></c><c r="C{r}"><v>{}</v></c></row>"#,
            n * 3
        );
    }
    xml
}

const LINES: [&str; 10] = ["heading", "cash", "stock", "land", "plant", "loans", "tax", "bonds", "capital", "reserves"];

/// A worksheet of these rows with rules of `kind`, each a range and a
/// formula.
fn ruled_sheet(kind: Kind, rows: &str, rules: &[(&str, &str)]) -> String {
    let rules: Vec<String> = rules
        .iter()
        .map(|(sqref, f)| match kind {
            Kind::Validation => {
                let ty = if f.contains("&gt;") { "custom" } else { "list" };
                format!(r#"<dataValidation type="{ty}" sqref="{sqref}"><formula1>{f}</formula1></dataValidation>"#)
            }
            _ => format!(
                r#"<conditionalFormatting sqref="{sqref}"><cfRule type="expression" priority="1"><formula>{f}</formula></cfRule></conditionalFormatting>"#
            ),
        })
        .collect();
    let rules = match kind {
        Kind::Validation => format!("<dataValidations>{}</dataValidations>", rules.concat()),
        _ => rules.concat(),
    };
    let main = xldif_fixtures::raw::MAIN_NS;
    format!(r#"<worksheet xmlns="{main}"><sheetData>{rows}</sheetData>{rules}</worksheet>"#)
}

/// A workbook of `Entry`, with these labels and rules, and a sheet called
/// `lists.0` with the labels `lists.1`.
fn ruled(kind: Kind, lines: &[&str], rules: &[(&str, &str)], lists: (&str, &[&str])) -> xldif::model::Workbook {
    let entry = ruled_sheet(kind, &labelled(lines), rules);
    let book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &entry).sheet(lists.0, &labelled(lists.1));
    read_bytes(book.build()).unwrap()
}

const RULE_KINDS: [Kind; 2] = [Kind::Validation, Kind::ConditionalFormat];
const LISTS: (&str, &[&str]) = ("Lists", &["codes", "red", "green", "blue"]);

/// The rule changes between two workbooks with these lines and rules on
/// `Entry`, as `status property base→other`, or the range for a lone rule.
fn rule_changes(kind: Kind, base: (&[&str], &[(&str, &str)]), other: (&[&str], &[(&str, &str)])) -> Vec<String> {
    let c = compare(
        "a",
        &ruled(kind, base.0, base.1, LISTS),
        "b",
        &ruled(kind, other.0, other.1, LISTS),
        CompareOptions::default(),
    );
    shown(&c, kind)
}

fn shown(c: &Comparison, kind: Kind) -> Vec<String> {
    of_kind(c, kind)
        .iter()
        .map(|c| match c.properties.first() {
            Some(p) => format!("{:?} {} {}→{}", c.status, p.name, p.base, p.other),
            None => format!("{:?} {}", c.status, c.base.as_ref().or(c.other.as_ref()).unwrap().range().unwrap()),
        })
        .collect()
}

#[test]
fn a_rules_text_is_shown_as_written_and_its_literals_compare_exactly() {
    let c = compare(
        "a",
        &ruled(Kind::Validation, &LINES, &[("B2:B10", "&quot;Yes,No&quot;")], LISTS),
        "b",
        &ruled(Kind::Validation, &LINES, &[("B2:B10", "&quot;yes,no&quot;")], LISTS),
        CompareOptions::default(),
    );
    let (yes, no) = (r#"type=list; formula="Yes,No""#, r#"type=list; formula="yes,no""#);
    assert_eq!(shown(&c, Kind::Validation), [format!("Changed rule {yes}→{no}")]);
    let change = of_kind(&c, Kind::Validation)[0];
    assert_eq!(change.base.as_ref().unwrap().text.as_deref(), Some(yes));
    assert_eq!(change.other.as_ref().unwrap().text.as_deref(), Some(no));

    // Names without case and spacing do not count, as in a cell's formula,
    // and a rule that did change shows them as they are in the file.
    for kind in RULE_KINDS {
        let base: &[(&str, &str)] = &[("B2:B10", "sum( b2 , Fee )&gt;0")];
        assert!(rule_changes(kind, (&LINES, base), (&LINES, &[("B2:B10", "SUM(B2,FEE)&gt;0")])).is_empty());
        let found = rule_changes(kind, (&LINES, base), (&LINES, &[("B2:B10", "SUM(B2,FEE)&gt;1")]));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("formula=sum( b2 , Fee )>0→") && found[0].ends_with("SUM(B2,FEE)>1"), "{found:?}");
        // Two names apart are not one name.
        let names = |f: &'static str| -> [(&'static str, &'static str); 1] { [("B2:B10", f)] };
        assert_eq!(rule_changes(kind, (&LINES, &names("Red Tax")), (&LINES, &names("RedTax"))).len(), 1);
    }
}

#[test]
fn a_rules_text_tells_its_properties_apart() {
    let rules = |xml: &str| {
        let sheet = format!(
            r#"<worksheet xmlns="{}"><sheetData>{}</sheetData>{xml}</worksheet>"#,
            xldif_fixtures::raw::MAIN_NS,
            labelled(&LINES)
        );
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &sheet).build()).unwrap()
    };
    let changed = |kind: Kind, base: &str, other: &str| {
        shown(&compare("a", &rules(base), "b", &rules(other), CompareOptions::default()), kind)
    };
    // A message that reads like a property is not one.
    let validation = |attrs: &str| {
        format!(r#"<dataValidations><dataValidation sqref="B2:B10" type="whole" {attrs}/></dataValidations>"#)
    };
    assert_eq!(
        changed(
            Kind::Validation,
            &validation(r#"error="Above 0; operator=equal""#),
            &validation(r#"error="Above 0" operator="equal""#)
        ),
        [r#"Changed rule error="Above 0; operator=equal"; type=whole→error="Above 0"; operator=equal; type=whole"#]
    );
    let bar = |lowest: &str| {
        format!(
            r#"<conditionalFormatting sqref="B2:B10"><cfRule type="dataBar" priority="1"><dataBar><cfvo {lowest}/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar></cfRule></conditionalFormatting>"#
        )
    };
    assert_eq!(
        changed(Kind::ConditionalFormat, &bar(r#"type="min""#), &bar(r#"val="Lists!$A$1" type="formula""#)),
        [concat!(
            "Changed rule type=dataBar; dataBar{cfvo(type=min){}cfvo(type=max){}color(rgb=FF638EC6){}}",
            "→type=dataBar; dataBar{cfvo(type=formula,val=formula){}cfvo(type=max){}color(rgb=FF638EC6){}}",
            "; formula=Lists!$A$1"
        )]
    );
}

/// A threshold can read a cell, which is a formula whatever its type is called.
#[test]
fn a_threshold_follows_the_cell_it_reads() {
    let inserted: Vec<&str> = std::iter::once("note").chain(LINES).collect();
    // The middle of a scale, and both halves of a data bar.
    let scale = |kind: &str, value: &str| {
        format!(
            r#"<cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="{kind}" val="{value}"/><cfvo type="percent" val="90"/><color rgb="FFFF0000"/><color rgb="FFFFFF00"/><color rgb="FF00FF00"/></colorScale></cfRule>"#
        )
    };
    let on =
        |range: &str, rule: &str| format!(r#"<conditionalFormatting sqref="{range}">{rule}</conditionalFormatting>"#);
    let bar = |range: &str, value: &str| {
        let main = format!(
            r#"<cfRule type="dataBar" priority="1"><dataBar><cfvo type="num" val="{value}"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar><extLst><ext uri="u"><x14:id xmlns:x14="x">A</x14:id></ext></extLst></cfRule>"#
        );
        let half = format!(
            r#"<x14:cfRule type="dataBar" id="A"><x14:dataBar><x14:cfvo type="num"><xm:f>{value}</xm:f></x14:cfvo><x14:cfvo type="autoMax"/></x14:dataBar></x14:cfRule>"#
        );
        on(range, &main) + &extended_formats(&[(range, &half)])
    };
    let changes = |base: &str, other: &str| {
        let [there, back] = both_ways(&sheet(&LINES, base, &[]), &sheet(&inserted, other, &[]));
        assert_eq!(there.len(), back.len());
        there
    };
    for kind in ["num", "formula", "percentile"] {
        let base = on("B2:B8", &scale(kind, "$C$5*2"));
        assert_eq!(changes(&base, &on("B3:B9", &scale(kind, "$C$6*2"))), [""; 0], "{kind}");
        // It reads another cell where Excel did not adjust it.
        let stale = sheet(&inserted, &on("B3:B9", &scale(kind, "$C$5*2")), &[]);
        let c = compare("a", &sheet(&LINES, &base, &[]), "b", &stale, CompareOptions::default());
        let rules = of_kind(&c, Kind::ConditionalFormat);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].expected.as_ref().unwrap().ends_with("; formula=$C$6*2"), "{rules:?}");
    }
    assert_eq!(changes(&bar("B2:B8", "$C$5"), &bar("B3:B9", "$C$6")), [""; 0]);
    assert_eq!(changes(&bar("B2:B8", "$C$5"), &bar("B3:B9", "$C$7")).len(), 1);
    // On a sheet that was renamed.
    let named = |name: &str, value: &str| {
        let (main, rows) = (xldif_fixtures::raw::MAIN_NS, labelled(&LINES));
        let rules = bar("B2:B8", value);
        let entry = format!(r#"<worksheet xmlns="{main}"><sheetData>{rows}</sheetData>{rules}</worksheet>"#);
        let book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &entry);
        read_bytes(book.sheet(name, &labelled(LISTS.1)).build()).unwrap()
    };
    let renamed = both_ways(&named("Lists", "Lists!$B$2"), &named("Codes", "Codes!$B$2"));
    assert_eq!(renamed, [[""; 0]; 2]);
    // Which threshold reads the cell is said, and a number is one.
    let number = changes(&on("B2:B8", &scale("num", "$C$5")), &on("B3:B9", &scale("num", "5.5")));
    assert_eq!(number.len(), 1);
    assert!(
        number[0].contains("cfvo(type=min){}cfvo(type=num,val=formula){}cfvo(type=percent,val=90){}"),
        "{number:?}"
    );
    assert!(number[0].contains("; formula=$C$5→") && number[0].contains("cfvo(type=num,val=5.5){}"), "{number:?}");
}

#[test]
fn a_rule_follows_the_other_sheets_its_formula_reads() {
    let inserted = ("Lists", &["codes", "amber", "red", "green", "blue"][..]);
    let renamed = ("Colour codes", LISTS.1);
    for kind in RULE_KINDS {
        let base = ruled(kind, &LINES, &[("B2:B10", "Lists!$A$2:$A$4")], LISTS);
        for (lists, formula) in [(inserted, "Lists!$A$3:$A$5"), (renamed, "'Colour codes'!$A$2:$A$4")] {
            let other = ruled(kind, &LINES, &[("B2:B10", formula)], lists);
            let c = compare("a", &base, "b", &other, CompareOptions::default());
            assert!(of_kind(&c, kind).is_empty(), "{formula}: {:?}", of_kind(&c, kind));
        }
        // Another column of the sheet is a change to the rule.
        let other = ruled(kind, &LINES, &[("B2:B10", "'Colour codes'!$B$2:$B$4")], renamed);
        assert_eq!(shown(&compare("a", &base, "b", &other, CompareOptions::default()), kind).len(), 1);
    }
}

#[test]
fn a_rule_is_read_at_the_first_cell_left_of_its_range() {
    let without = |gone: &[usize]| -> Vec<&str> {
        LINES.iter().enumerate().filter(|(i, _)| !gone.contains(&(i + 1))).map(|(_, l)| *l).collect()
    };
    for kind in RULE_KINDS {
        for (gone, base, other) in [
            // The first row of the range, and the first two.
            (&[2][..], ("B2:B10", "B2&gt;C2"), ("B2:B9", "B2&gt;C2")),
            (&[2, 3], ("B2:B10", "B2&gt;$C$1"), ("B2:B8", "B2&gt;$C$1")),
            // A row in the middle, and one above.
            (&[5], ("B2:B10", "B2&gt;0"), ("B2:B9", "B2&gt;0")),
            (&[2], ("B4:B10", "B4&gt;0"), ("B3:B9", "B3&gt;0")),
            // Two ranges: the formula is written for B2, where the box
            // around them starts, and then for C3, where what is left does.
            (&[2], ("B5:B6 C2:C3", "B2&gt;0"), ("B4:B5 C2", "B2&gt;0")),
            (&[2, 3], ("B2:B3 C5:C6", "B2&gt;0"), ("C3:C4", "C3&gt;0")),
        ] {
            let found = rule_changes(kind, (&LINES, &[base]), (&without(gone), &[other]));
            assert!(found.is_empty(), "{gone:?} {base:?}: {found:?}");
        }
        // The whole range went with its rows, which those rows say.
        assert!(rule_changes(kind, (&LINES, &[("B2:B3", "B2&gt;0")]), (&without(&[2, 3]), &[])).is_empty());
    }
}

/// Columns of figures under their names, on the lines `lines`, with one rule.
fn table(kind: Kind, columns: &[(&str, u32)], lines: &[u32], rule: (&str, &str)) -> xldif::model::Workbook {
    use std::fmt::Write as _;
    let mut rows = String::new();
    for (r, line) in (1..).zip([0].iter().chain(lines)) {
        let _ = write!(rows, r#"<row r="{r}">"#);
        for ((name, n), col) in columns.iter().zip('A'..) {
            let _ = if r == 1 {
                write!(rows, r#"<c r="{col}1" t="inlineStr"><is><t>{name}</t></is></c>"#)
            } else {
                write!(rows, r#"<c r="{col}{r}"><v>{}</v></c>"#, n * line * line)
            };
        }
        rows.push_str("</row>");
    }
    let sheet = ruled_sheet(kind, &rows, &[rule]);
    read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &sheet).build()).unwrap()
}

#[test]
fn a_rule_is_read_at_the_first_column_left_of_its_range() {
    // The second column, the first of the rule's, was deleted.
    let columns = [("name", 11), ("low", 23), ("mid", 37), ("high", 53)];
    let without = [columns[0], columns[2], columns[3]];
    let lines = [2, 3, 4, 5, 6, 7, 8];
    for kind in RULE_KINDS {
        let base = table(kind, &columns, &lines, ("B2:D8", "B2&gt;$A2"));
        let other = table(kind, &without, &lines, ("B2:C8", "B2&gt;$A2"));
        let c = compare("a", &base, "b", &other, CompareOptions::default());
        assert_eq!(c.summary.columns_only_base, 1);
        assert!(of_kind(&c, kind).is_empty(), "{:?}", of_kind(&c, kind));
        // A whole column that moved is whole still, a row less or not.
        let base = table(kind, &columns, &lines, ("C1:C1048576", "C1&gt;$A1"));
        let other = table(kind, &without, &lines[1..], ("B1:B1048576", "B1&gt;$A1"));
        let c = compare("a", &base, "b", &other, CompareOptions::default());
        assert_eq!((c.summary.columns_only_base, c.summary.rows_only_base), (1, 1));
        assert!(of_kind(&c, kind).is_empty(), "{:?}", of_kind(&c, kind));
    }
}

#[test]
fn a_rule_on_rows_that_moved_together_goes_with_them() {
    // "Stock" and "land", rows 3 and 4, moved below "tax".
    let mut lines = LINES;
    lines[2..7].rotate_left(2);
    for kind in RULE_KINDS {
        let base: &[(&str, &str)] = &[("B3:C4", "B3&gt;$C$4"), ("A2:A10", "A2&lt;&gt;\"\"")];
        let other: &[(&str, &str)] = &[("B6:C7", "B6&gt;$C$7"), base[1]];
        let found = rule_changes(kind, (&LINES, base), (&lines, other));
        assert!(found.is_empty(), "{found:?}");
        let found = rule_changes(kind, (&LINES, base), (&lines, &other[1..]));
        assert_eq!(found, ["OnlyBase B3:C4"]);
    }
}

#[test]
fn a_rule_moved_or_extended_is_one_change_of_its_ranges() {
    for kind in RULE_KINDS {
        for (range, formula) in [("C2:C10", "C2&gt;0"), ("B3:B10", "B3&gt;0"), ("B2:C10", "B2&gt;0")] {
            let found = rule_changes(kind, (&LINES, &[("B2:B10", "B2&gt;0")]), (&LINES, &[(range, formula)]));
            assert_eq!(found, [format!("Changed ranges B2:B10→{range}")]);
        }
        // The same text on another range reads another cell for each of its
        // own, so it is another rule.
        let found = rule_changes(kind, (&LINES, &[("B2:B10", "B2&gt;0")]), (&LINES, &[("C2:C10", "B2&gt;0")]));
        assert_eq!(found, ["OnlyBase B2:B10", "OnlyOther C2:C10"]);
    }
}

#[test]
fn whole_columns_and_rows_are_ranges() {
    // Excel writes a whole column with its first and last cell, other tools
    // by its letter alone.
    let shorter: Vec<&str> = LINES.iter().copied().filter(|l| *l != "land").collect();
    for kind in RULE_KINDS {
        let column: &[(&str, &str)] = &[("B:B", "B1&gt;0")];
        let written: &[(&str, &str)] = &[("B1:B1048576", "B1&gt;0")];
        // It is the whole column still when a row of it is deleted or added.
        for (base, other) in [(&LINES[..], &LINES[..]), (&LINES, &shorter), (&shorter, &LINES)] {
            assert!(rule_changes(kind, (base, column), (other, column)).is_empty());
            assert!(rule_changes(kind, (base, column), (other, written)).is_empty());
        }
        let found = rule_changes(kind, (&LINES, column), (&LINES, &[("C:C", "C1&gt;0")]));
        assert_eq!(found, ["Changed ranges B1:B1048576→C1:C1048576"]);
        let found = rule_changes(kind, (&LINES, &[("3:5", "A3&gt;0")]), (&LINES, &[("3:6", "A3&gt;0")]));
        assert_eq!(found, ["Changed ranges A3:XFD5→A3:XFD6"]);
        // One range of several.
        let several = |s: &'static str| -> [(&'static str, &'static str); 1] { [(s, "B2&gt;0")] };
        let found = rule_changes(kind, (&LINES, &several("B2:B10 D:D")), (&LINES, &several("B2:B10 E:E")));
        assert_eq!(found, ["Changed ranges D1:D1048576 B2:B10→E1:E1048576 B2:B10"]);
        // A range nothing can be made of is no change against itself.
        let rules: &[(&str, &str)] = &[("B2:", "B2&gt;0")];
        assert!(rule_changes(kind, (&LINES, rules), (&LINES, rules)).is_empty());
    }
}

/// `LINES` with one line typed over by another.
fn typed_over(line: &str) -> Vec<&'static str> {
    LINES.iter().map(|l| if *l == line { "unrelated" } else { *l }).collect()
}

#[test]
fn a_rule_that_was_not_touched_is_no_change_where_a_row_was_typed_over() {
    let with_a_row_above = |lines: &[&'static str]| -> Vec<&'static str> {
        lines[..1].iter().copied().chain(["added"]).chain(lines[1..].iter().copied()).collect()
    };
    for kind in RULE_KINDS {
        // The first or the last row of the list it reads on another sheet,
        // also when the rule moved down a row itself.
        let rule = |range: &'static str| [(range, "Lists!$A$2:$A$4")];
        let base = ruled(kind, &LINES, &rule("B2:B10"), LISTS);
        for list in [&["codes", "red", "green", "violet"], &["codes", "violet", "green", "blue"]] {
            let other = ruled(kind, &LINES, &rule("B2:B10"), ("Lists", list));
            let c = compare("a", &base, "b", &other, CompareOptions::default());
            assert!(of_kind(&c, kind).is_empty(), "{:?}", of_kind(&c, kind));
            let other = ruled(kind, &with_a_row_above(&LINES), &rule("B3:B11"), ("Lists", list));
            let c = compare("a", &base, "b", &other, CompareOptions::default());
            assert!(of_kind(&c, kind).is_empty(), "{:?}", of_kind(&c, kind));
        }
        // A rule on that row alone, which moved down a row with it.
        let other = ruled(kind, &with_a_row_above(&typed_over("land")), &[("B5:C5", "B5&gt;$C$5")], LISTS);
        let c = compare(
            "a",
            &ruled(kind, &LINES, &[("B4:C4", "B4&gt;$C$4")], LISTS),
            "b",
            &other,
            CompareOptions::default(),
        );
        assert!(of_kind(&c, kind).is_empty(), "{:?}", of_kind(&c, kind));
        // The first or the last row of its own ranges, and all of them, on
        // which its formula reads the row above too.
        let rules: &[(&str, &str)] = &[("B2:B10", "B2&gt;0"), ("C4:C6", "C4&gt;C3"), ("B5", "$C$5&gt;0")];
        for line in ["cash", "stock", "land", "plant", "loans", "reserves"] {
            let found = rule_changes(kind, (&LINES, rules), (&typed_over(line), rules));
            assert!(found.is_empty(), "{line}: {found:?}");
        }
    }
}

#[test]
fn a_rule_left_as_it_was_over_a_deleted_row_says_what_was_expected() {
    // A line of the list was deleted, and the rule in C still names the row
    // after the last one. The rule in B was adjusted, so the row was not
    // typed over but deleted.
    for kind in RULE_KINDS {
        let base = ruled(kind, &LINES, &[("B2:B10", "Lists!$A$2:$A$4"), ("C2:C10", "Lists!$A$2:$A$4")], LISTS);
        for list in [["codes", "red", "blue"], ["codes", "red", "green"]] {
            let rules = [("B2:B10", "Lists!$A$2:$A$3"), ("C2:C10", "Lists!$A$2:$A$4")];
            let c = compare("a", &base, "b", &ruled(kind, &LINES, &rules, ("Lists", &list)), CompareOptions::default());
            let found = of_kind(&c, kind);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].base.as_ref().unwrap().range().as_deref(), Some("C2:C10"));
            let expected = found[0].expected.as_deref().unwrap();
            assert!(expected.ends_with("; formula=Lists!$A$2:$A$3"), "{expected}");
        }
        // The same for the rows a rule covers: a row between was deleted, and
        // one rule goes on to the row after the last.
        let without: Vec<&str> = LINES.iter().copied().filter(|l| *l != "tax").collect();
        let found = rule_changes(
            kind,
            (&LINES, &[("B2:B10", "$B$2&gt;0"), ("B2:B10", "$C$2&gt;0")]),
            (&without, &[("B2:B9", "$B$2&gt;0"), ("B2:B10", "$C$2&gt;0")]),
        );
        assert_eq!(found, ["Changed ranges B2:B9→B2:B10"]);
    }
}

/// A workbook of these lines, with this after the rows of its sheet, and with
/// notes.
fn sheet(lines: &[&str], after: &str, notes: &[(&str, &str)]) -> xldif::model::Workbook {
    let main = xldif_fixtures::raw::MAIN_NS;
    let sheet = format!(r#"<worksheet xmlns="{main}"><sheetData>{}</sheetData>{after}</worksheet>"#, labelled(lines));
    let mut book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &sheet);
    if !notes.is_empty() {
        let note = |(at, text): &(&str, &str)| {
            format!(r#"<comment ref="{at}" authorId="0"><text><t>{text}</t></text></comment>"#)
        };
        let notes: String = notes.iter().map(note).collect();
        let xml =
            format!("<comments><authors><author>Kim</author></authors><commentList>{notes}</commentList></comments>");
        book = book.sheet_rel("comments", "notes.xml").part("xl/worksheets/notes.xml", xml.as_bytes());
    }
    read_bytes(book.build()).unwrap()
}

/// The object changes between two workbooks as `kind status`, with where a
/// lone one is, and with the properties of a changed one.
fn objects(base: &xldif::model::Workbook, other: &xldif::model::Workbook) -> Vec<String> {
    let c = compare("a", base, "b", other, CompareOptions::default());
    let mut out = Vec::new();
    for c in c.sheets[0].changes.iter().filter(|c| !matches!(c.kind, Kind::Row | Kind::Column)) {
        let mut line = format!("{} {:?}", c.kind.as_str(), c.status);
        if c.properties.is_empty() {
            let place = c.base.as_ref().or(c.other.as_ref()).unwrap();
            line = format!("{line} {}", place.range().or(place.cell()).unwrap());
        }
        for p in &c.properties {
            line = format!("{line} {} {}→{}", p.name, p.base, p.other);
        }
        out.push(line);
    }
    out
}

/// The same with the files swapped, which must say the same of the same
/// objects.
fn both_ways(base: &xldif::model::Workbook, other: &xldif::model::Workbook) -> [Vec<String>; 2] {
    [objects(base, other), objects(other, base)]
}

fn rules_xml(rules: &[(&str, &str)]) -> String {
    let rule = |(n, (sqref, formula)): (usize, &(&str, &str))| {
        format!(
            r#"<conditionalFormatting sqref="{sqref}"><cfRule type="expression" priority="{n}"><formula>{formula}</formula></cfRule></conditionalFormatting>"#
        )
    };
    (1..).zip(rules).map(rule).collect()
}

fn merges_xml(merges: &[&str]) -> String {
    let merge = |r: &&str| format!(r#"<mergeCell ref="{r}"/>"#);
    let merges: String = merges.iter().map(merge).collect();
    format!("<mergeCells>{merges}</mergeCells>")
}

/// `LINES` with one more after the fifth.
fn inserted() -> Vec<&'static str> {
    LINES[..5].iter().chain(&["added"]).chain(&LINES[5..]).copied().collect()
}

#[test]
fn a_rule_covers_the_same_however_its_cells_are_written() {
    let more = inserted();
    for kind in RULE_KINDS {
        let whole: &[(&str, &str)] = &[("B2:C10", "B2&gt;0")];
        for pieces in [
            &[("B2:C4 B5:C10", "B2&gt;0")][..],
            // Two rules, each written for its own first cell.
            &[("B2:C4", "B2&gt;0"), ("B5:C10", "B5&gt;0")],
            // By columns, with an overlap, and out of order.
            &[("C2:C10 B4:B10 B2:B6", "B2&gt;0")],
        ] {
            assert!(rule_changes(kind, (&LINES, whole), (&LINES, pieces)).is_empty(), "{pieces:?}");
            assert!(rule_changes(kind, (&LINES, pieces), (&LINES, whole)).is_empty(), "{pieces:?}");
        }
        // Whether an inserted row was given the rule is not a change of it.
        for after in [
            &[("B2:C11", "B2&gt;0")][..],
            &[("B2:C5 B7:C11", "B2&gt;0")],
            &[("B2:C5", "B2&gt;0"), ("B7:C11", "B7&gt;0")],
            &[("B6:C6", "B6&gt;0"), ("B2:C5 B7:C11", "B2&gt;0")],
        ] {
            assert!(rule_changes(kind, (&LINES, whole), (&more, after)).is_empty(), "{after:?}");
            assert!(rule_changes(kind, (&more, after), (&LINES, whole)).is_empty(), "{after:?}");
        }
        // One cell less is, and so is another limit for a part.
        let found = rule_changes(kind, (&LINES, whole), (&LINES, &[("B2:C9 B10", "B2&gt;0")]));
        assert_eq!(found, ["Changed ranges B2:C10→B2:C9 B10"]);
        let found = rule_changes(kind, (&LINES, whole), (&LINES, &[("B2:C4", "B2&gt;0"), ("B5:C10", "B5&gt;9")]));
        assert_eq!(found, ["Changed ranges B2:C10→B2:C4", "OnlyOther B5:C10"]);
        // Where a rule should be now is said with the rows inserted in it.
        let found = rule_changes(kind, (&LINES, whole), (&more, &[("B2:C10", "B2&gt;0")]));
        assert_eq!(found, ["Changed ranges B2:C11→B2:C10"]);
    }
}

/// Of a rule in many pieces, the report names the piece that was changed.
#[test]
fn a_change_of_one_piece_of_a_rule_is_said_of_that_piece() {
    let pieces: &[(&str, &str)] =
        &[("B2:B4", "B2&gt;0"), ("B5:B7", "B5&gt;0"), ("C2:C10", "C2&gt;0"), ("B8:B9", "B8&gt;0")];
    let with = |i: usize, piece: Option<(&'static str, &'static str)>| {
        let mut pieces = pieces.to_vec();
        pieces.splice(i..=i, piece);
        pieces
    };
    for kind in RULE_KINDS {
        for (other, changed) in
            [(with(1, None), "OnlyBase B5:B7"), (with(1, Some(("B5:B6", "B5&gt;0"))), "Changed ranges B5:B7→B5:B6")]
        {
            assert_eq!(rule_changes(kind, (&LINES, pieces), (&LINES, &other)), [changed]);
        }
        let found = rule_changes(kind, (&LINES, pieces), (&LINES, &with(3, Some(("B8:B9", "B8&gt;5")))));
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("Changed rule ") && found[0].ends_with("formula=B8>5"), "{found:?}");
    }
}

/// The colors of a scale go from the lowest cell of its ranges to the highest,
/// so two scales are not one on the cells of both.
#[test]
fn a_rule_that_compares_its_cells_with_each_other_is_not_joined() {
    let scales = |ranges: &[&str], rule: &str| {
        let xml = |sqref: &&str| format!(r#"<conditionalFormatting sqref="{sqref}">{rule}</conditionalFormatting>"#);
        sheet(&LINES, &ranges.iter().map(xml).collect::<String>(), &[])
    };
    let scale = r#"<cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/></colorScale></cfRule>"#;
    let kinds = ["top10", "aboveAverage", "duplicateValues", "uniqueValues", "dataBar", "iconSet"];
    let others = kinds.map(|kind| format!(r#"<cfRule type="{kind}" priority="1"/>"#));
    for rule in others.iter().map(String::as_str).chain([scale]) {
        let [one, two] = [scales(&["B2:B10"], rule), scales(&["B2:B5", "B6:B10"], rule)];
        let found = both_ways(&one, &two);
        assert_eq!(found[0], ["conditionalFormat Changed ranges B2:B10→B2:B5", "conditionalFormat OnlyOther B6:B10"]);
        assert_eq!(found[1], ["conditionalFormat Changed ranges B2:B5→B2:B10", "conditionalFormat OnlyBase B6:B10"]);
        assert!(objects(&one, &scales(&["B2:B5 B6:B10"], rule)).is_empty());
    }
}

/// Whoever types under a table fills blank rows that its rules cover already.
#[test]
fn typing_into_blank_rows_moves_no_object() {
    let blank = ["heading", "cash", "stock", "", "", "", "bonds", "capital"];
    let below: Vec<&str> = LINES.iter().copied().chain(["pensions", "leases"]).collect();
    let rule = rules_xml(&[("B2:B100", "B2&gt;0")]);
    let [table, longer] = [sheet(&LINES, &rule, &[]), sheet(&below, &rule, &[])];
    assert_eq!(both_ways(&table, &longer), [vec![], vec![]] as [Vec<String>; 2]);
    // Into the middle one of three merged ones, and with a note on the last.
    let mut typed = blank;
    typed[4] = "loans";
    let after = merges_xml(&["B4:C4", "B5:C5", "B6:C6"]);
    let [with_blank, with_typed] = [blank, typed].map(|lines| sheet(&lines, &after, &[("A6", "to do")]));
    assert_eq!(both_ways(&with_blank, &with_typed), [vec![], vec![]] as [Vec<String>; 2]);
    // Into the only one. A merge that is gone from it was taken off.
    let one = |line: &'static str, after: &str| sheet(&["heading", "cash", line, "bonds", "capital"], after, &[]);
    let merge = merges_xml(&["B3:C3"]);
    assert_eq!(both_ways(&one("", &merge), &one("loans", &merge)), [vec![], vec![]] as [Vec<String>; 2]);
    let found = both_ways(&one("", &merge), &one("loans", ""));
    assert_eq!(found, [["merge OnlyBase B3:C3"], ["merge OnlyOther B3:C3"]]);
    // A row deleted right above a blank one is not that one.
    let above = sheet(&["heading", "cash", "stock", "", "bonds", "capital"], &merges_xml(&["B4:C4"]), &[]);
    assert_eq!(both_ways(&above, &one("", &merge)), [vec![], vec![]] as [Vec<String>; 2]);
    // An inserted row does move them.
    let more = inserted();
    let moved = sheet(&more, &rules_xml(&[("B2:B101", "B2&gt;0")]), &[]);
    assert_eq!(both_ways(&table, &moved), [vec![], vec![]] as [Vec<String>; 2]);
    // One inserted below the table moves a note further down.
    let [table, moved] = [(&LINES[..], "A14"), (&below[..11], "A15")].map(|(l, at)| sheet(l, "", &[(at, "to do")]));
    assert_eq!(both_ways(&table, &moved), [vec![], vec![]] as [Vec<String>; 2]);
}

/// Rows that neither side's table has, each on a side of its own.
#[test]
fn rules_on_blank_rows_the_other_sheet_lacks_are_not_the_same() {
    let rule = rules_xml(&[("B5", "B5&gt;0")]);
    let base = sheet(&["heading", "cash", "", "", "", "bonds", "capital"], &rule, &[]);
    let other = sheet(&["heading", "cash", "", "bonds", "", "", "capital"], &rule, &[]);
    for found in both_ways(&base, &other) {
        assert_eq!(found.len(), 1, "{found:?}");
    }
}

/// A rule that covers more than it did is that rule, whatever covers its old
/// cells now.
#[test]
fn a_rule_is_known_by_what_it_says_before_its_cells() {
    let base = sheet(&LINES, &rules_xml(&[("B2:B5", "B2&gt;1")]), &[]);
    let other = sheet(&LINES, &rules_xml(&[("B2:B5", "B2&gt;2"), ("B2:B8", "B2&gt;1")]), &[]);
    let found = both_ways(&base, &other);
    let expected =
        |there, only| [format!("conditionalFormat Changed ranges {there}"), format!("conditionalFormat {only} B2:B5")];
    assert_eq!(found, [expected("B2:B5→B2:B8", "OnlyOther"), expected("B2:B8→B2:B5", "OnlyBase")]);
}

#[test]
fn an_object_on_a_listed_row_is_said_by_the_row() {
    let link = |cell: &str| format!(r#"<hyperlinks><hyperlink ref="{cell}" location="Entry!A1"/></hyperlinks>"#);
    let validation = |sqref: &str| {
        format!(
            r#"<dataValidations><dataValidation type="whole" sqref="{sqref}"><formula1>5</formula1></dataValidation></dataValidations>"#
        )
    };
    let plain = sheet(&LINES, "", &[]);
    let more = inserted();
    for object in [merges_xml(&["B6:C6"]), rules_xml(&[("B6:C6", "B6&gt;0")]), validation("B6:C6"), link("B6")] {
        assert_eq!(both_ways(&plain, &sheet(&more, &object, &[])), [vec![], vec![]] as [Vec<String>; 2], "{object}");
        // On a row that was there it is a change.
        let [added, removed] = both_ways(&plain, &sheet(&LINES, &object, &[]));
        assert!(added.len() == 1 && added[0].contains("OnlyOther B6"), "{added:?}");
        assert!(removed.len() == 1 && removed[0].contains("OnlyBase B6"), "{removed:?}");
    }
    // Excel keeps no merge on the one cell that is left of it, and makes none
    // of a cell and a new one.
    let merged = sheet(&more, &merges_xml(&["B5:B6"]), &[]);
    assert_eq!(both_ways(&plain, &merged), [vec!["merge OnlyOther B5:B6"], vec![]]);
    let merged = sheet(&more, &merges_xml(&["B5:C6"]), &[]);
    assert_eq!(both_ways(&plain, &merged)[0], ["merge OnlyOther B5:C6"]);
    // Nothing lists the blank rows of an inserted block.
    let mut block = LINES.to_vec();
    block.splice(5..5, ["added", "", "", ""]);
    for (object, what) in [(merges_xml(&["B6:B9"]), "merge"), (rules_xml(&[("B6:B9", "B6&gt;0")]), "conditionalFormat")]
    {
        let found = both_ways(&plain, &sheet(&block, &object, &[]));
        assert_eq!(found, [[format!("{what} OnlyOther B6:B9")], [format!("{what} OnlyBase B6:B9")]]);
    }
    // No row says that a blank one is gone.
    let [three, two] = [["cash", "", "", "stock"], ["cash", "", "stock", "land"]];
    let blank = sheet(&three, &merges_xml(&["A2:C2", "A3:C3"]), &[]);
    let found = both_ways(&blank, &sheet(&two[..3], &merges_xml(&["A2:C2"]), &[]));
    assert_eq!(found, [["merge OnlyBase A3:C3"], ["merge OnlyOther A3:C3"]]);
}

/// A row that someone typed into, or over, is listed as inserted, but its
/// rules, links, and merges were there. What was done to those it doesn't say.
#[test]
fn what_was_done_to_the_objects_of_a_row_typed_into_is_listed() {
    let link = |to: &str| format!(r#"<hyperlinks><hyperlink ref="B4" location="{to}"/></hyperlinks>"#);
    let limit = |cells: &str, n: u32| rules_xml(&[(cells, &format!("$C$1&gt;{n}"))]);
    let there = ["heading", "cash", "stock", "", "bonds", "capital"];
    let mut typed = there;
    typed[3] = "loans";
    // Into a blank row between two others or below them all, over a row, and
    // over every row.
    let more: Vec<&str> = there[..3].iter().copied().chain(["loans"]).collect();
    let mut over = typed;
    over[3] = "tax";
    let all = ["title", "money", "goods", "debt", "notes", "equity"];
    for (before, after) in [(&there[..], &typed[..]), (&there[..3], &more[..]), (&typed, &over), (&typed, &all)] {
        let found = |base: &str, other: &str| both_ways(&sheet(before, base, &[]), &sheet(after, other, &[]));
        // Its formula reads the row itself, the one above, or one cell.
        let read =
            [("B4", "B4"), ("B4", "B3"), ("B2:C9", "B2"), ("B3:C9", "$A2"), ("B4:C4 B12", "$C$4"), ("B4", "$C$1")];
        for (cells, reads) in read {
            let limit = |n: u32| rules_xml(&[(cells, &format!("{reads}&gt;{n}"))]);
            assert_eq!(found(&limit(1), &limit(1)), [vec![], vec![]] as [Vec<String>; 2], "{cells} {reads}");
            let changed = |a, b| {
                let says = |n: u32| format!("type=expression; formula={reads}>{n}");
                [format!("conditionalFormat Changed rule {}→{}", says(a), says(b))]
            };
            assert_eq!(found(&limit(1), &limit(5)), [changed(1, 5), changed(5, 1)]);
        }
        let [there, back] = found(&link("Entry!A1"), &link("Entry!A9"));
        assert_eq!(there, ["hyperlink Changed rule #Entry!A1→#Entry!A9"]);
        assert_eq!(back, ["hyperlink Changed rule #Entry!A9→#Entry!A1"]);
        // A merge of the row and the one above it, which stayed or not.
        let merge = merges_xml(&["B3:B4"]);
        assert_eq!(found(&merge, &merge), [vec![], vec![]] as [Vec<String>; 2]);
        let taken_off = [["merge OnlyBase B3:B4"], ["merge OnlyOther B3:B4"]];
        assert!(before == typed && after == all || found(&merge, "") == taken_off, "{:?}", found(&merge, ""));
    }
    // A blank row had what is gone from it now, and one that was deleted takes
    // it along.
    let found =
        |before: &[&str], base: &str, other: &str| both_ways(&sheet(before, base, &[]), &sheet(&typed, other, &[]));
    let gone = [["conditionalFormat OnlyBase B4"], ["conditionalFormat OnlyOther B4"]];
    assert_eq!(found(&there, &limit("B4", 1), ""), gone);
    assert_eq!(found(&over, &limit("B4", 1), ""), [vec![], vec![]] as [Vec<String>; 2]);
    let merges = |cells: &str| merges_xml(&[cells]);
    let cut = |b, o| [format!("merge OnlyBase {b}"), format!("merge OnlyOther {o}")];
    let shorter = found(&there, &merges("B3:C4"), &merges("B3:C3"));
    assert_eq!(shorter, [cut("B3:C4", "B3:C3"), cut("B3:C3", "B3:C4")]);
    assert_eq!(found(&there, &merges("B3:C3"), &merges("B3:C4")), [vec![], vec![]] as [Vec<String>; 2]);
    let cut = |b, o| format!("conditionalFormat Changed ranges {b}→{o}");
    assert_eq!(
        found(&there, &limit("B2:B4", 1), &limit("B2:B3", 1)),
        [[cut("B2:B4", "B2:B3")], [cut("B2:B3", "B2:B4")]]
    );
    let (whole, less) = (limit("B2:B9", 1), limit("B2:B3 B5:B9", 1));
    assert_eq!(found(&there, &whole, &less), [[cut("B2:B9", "B2:B3 B5:B9")], [cut("B2:B3 B5:B9", "B2:B9")]]);
    // What it did not have came with what was typed.
    assert_eq!(found(&there, &less, &whole), [vec![], vec![]] as [Vec<String>; 2]);
    assert_eq!(found(&over, &whole, &less), [vec![], vec![]] as [Vec<String>; 2]);
    // One that was both extended and changed is one change.
    let found = found(&there, &limit("B2:B3", 1), &limit("B2:B4", 5));
    assert_eq!((found[0].len(), found[1].len()), (1, 1), "{found:?}");
    assert!(found[0][0].starts_with("conditionalFormat Changed rule "), "{found:?}");
    // Two that say the same, neither part of the other, each go with their own
    // cells.
    let duplicates = |cells: [&str; 2]| {
        let rule = r#"<cfRule type="duplicateValues" priority="1"/>"#;
        let rule = |cells: &str| format!(r#"<conditionalFormatting sqref="{cells}">{rule}</conditionalFormatting>"#);
        cells.map(rule).concat()
    };
    let (two, extended) = (duplicates(["B2:B3", "C2:C3"]), duplicates(["C2:C4", "B2:B4"]));
    assert_eq!(
        both_ways(&sheet(&there, &two, &[]), &sheet(&typed, &extended, &[])),
        [vec![], vec![]] as [Vec<String>; 2]
    );
    // A sheet with nothing but its rules, filled in.
    let [there, back] = both_ways(&sheet(&[], &limit("B2:B9", 1), &[]), &sheet(&LINES, &limit("B2:B9", 5), &[]));
    assert_eq!((there.len(), back.len()), (1, 1), "{there:?} {back:?}");
}

#[test]
fn what_was_done_to_the_rule_of_a_column_typed_into_is_listed() {
    let columns = [("name", 11), ("low", 23), ("high", 53)];
    let lines = [2, 3, 4, 5, 6];
    for kind in RULE_KINDS {
        let with = |columns: &[(&str, u32)], cells, formula| table(kind, columns, &lines, (cells, formula));
        let changes = |base: &xldif::model::Workbook, other: &xldif::model::Workbook| {
            let c = compare("a", base, "b", other, CompareOptions::default());
            assert_eq!(c.summary.columns_only_other, 1);
            shown(&c, kind)
        };
        let base = with(&columns[..2], "C2:C6", "$A$2&gt;1");
        assert!(changes(&base, &with(&columns, "C2:C6", "$A$2&gt;1")).is_empty());
        let found = changes(&base, &with(&columns, "C2:C6", "$A$2&gt;5"));
        assert!(found.len() == 1 && found[0].starts_with("Changed rule "), "{found:?}");
        let found = changes(&base, &with(&columns, "B2:B6", "$A$2&gt;1"));
        assert_eq!(found, ["Changed ranges C2:C6→B2:B6"]);
    }
}

#[test]
fn a_note_is_listed_on_an_inserted_or_a_deleted_row() {
    let more = sheet(&inserted(), "", &[("A6", "why this is here"), ("A7", "checked")]);
    let base = sheet(&LINES, "", &[("A6", "checked")]);
    assert_eq!(both_ways(&base, &more), [["comment OnlyOther A6"], ["comment OnlyBase A6"]]);
    let c = compare("a", &base, "b", &more, CompareOptions::default());
    let said = of_kind(&c, Kind::Comment)[0].other.as_ref().and_then(|there| there.text.as_deref());
    assert_eq!(said, Some("why this is here"));
    // One that is typed over keeps its note, and of two next to each other
    // each keeps its own.
    let lines = |a, b| ["heading", "cash", a, b, "land", "plant"];
    let base = sheet(&lines("stock", "loans"), "", &[("A3", "one"), ("A4", "two")]);
    assert!(objects(&base, &sheet(&lines("amber", "violet"), "", &[("A3", "one"), ("A4", "two")])).is_empty());
    let one_row = sheet(&["heading", "cash", "amber", "land", "plant"], "", &[("A3", "two")]);
    assert_eq!(both_ways(&base, &one_row), [["comment OnlyBase A3"], ["comment OnlyOther A3"]]);
}

/// `B3<>B2` marks where a list goes on to something else. Its first cell reads
/// a row outside the rule.
#[test]
fn a_rule_that_reads_the_row_above_is_not_changed_by_a_deleted_row() {
    let without = |gone: &str| -> Vec<&str> { LINES.iter().copied().filter(|l| *l != gone).collect() };
    for kind in RULE_KINDS {
        // Excel writes the formula for the first cell of the range.
        let above: &[(&str, &str)] = &[("B3:B10", "AND(B3&lt;&gt;B2,B3&gt;0)")];
        let after: &[(&str, &str)] = &[("B3:B9", "AND(B3&lt;&gt;B2,B3&gt;0)")];
        for gone in ["cash", "stock", "land", "reserves"] {
            let after = if gone == "cash" { &[("B2:B9", "AND(B2&lt;&gt;B1,B2&gt;0)")] } else { after };
            for (base, other) in
                [((&LINES[..], above), (&*without(gone), after)), ((&*without(gone), after), (&LINES[..], above))]
            {
                let found = rule_changes(kind, base, other);
                assert!(found.is_empty(), "{gone}: {found:?}");
            }
        }
        // On a whole column the first cell reads the last one of the sheet.
        let column: &[(&str, &str)] = &[("B1:B1048576", "B1&lt;&gt;B1048576")];
        for gone in ["heading", "cash", "land", "reserves"] {
            let gone = without(gone);
            for (base, other) in [(&LINES[..], &gone[..]), (&gone, &LINES)] {
                let found = rule_changes(kind, (base, column), (other, column));
                assert!(found.is_empty(), "{found:?}");
            }
        }
        // Another row is a change, with what it should have been.
        let base = ruled(kind, &LINES, above, LISTS);
        let other = ruled(kind, &without("stock"), &[("B3:B9", "AND(B3&lt;&gt;B1,B3&gt;0)")], LISTS);
        let c = compare("a", &base, "b", &other, CompareOptions::default());
        let found = of_kind(&c, kind);
        assert_eq!(found.len(), 1);
        assert!(found[0].properties[0].other.ends_with("formula=AND(B3<>B1,B3>0)"), "{found:?}");
        // What is another rule altogether was not to be adjusted: the cell
        // that reads round the edge of the sheet says nothing about the rest.
        let [base, other] = [(&LINES[..], "B1&lt;&gt;B1048576"), (&without("stock"), "B1&gt;5")]
            .map(|(lines, f)| ruled(kind, lines, &[("B1:B1048576", f)], LISTS));
        let c = compare("a", &base, "b", &other, CompareOptions::default());
        let found = of_kind(&c, kind);
        assert_eq!((found.len(), found[0].expected.as_deref()), (1, None), "{found:?}");
        // Excel adjusts the formula for the rule's first cell, though some
        // further down read what they did, and another rule still reads so.
        let far: &[(&str, &str)] = &[("B6:B10", "B6&gt;B2"), ("C13:C15", "C13&gt;C9")];
        let adjusted: &[(&str, &str)] = &[("B5:B9", "B5&gt;B2"), ("C12:C14", "C12&gt;C8")];
        assert!(rule_changes(kind, (&LINES, far), (&without("land"), adjusted)).is_empty());
        // Of a running total only one end goes with the row.
        let running: &[(&str, &str)] = &[("B6:B10", "SUM(B$2:B5)&gt;0")];
        let found = rule_changes(kind, (&LINES, running), (&inserted(), &[("B7:B11", "SUM(B$2:B6)&gt;0")]));
        assert!(found.is_empty(), "{found:?}");
    }
}

/// The rule of a total read at the total, not at one of the blank rows above
/// it, of which one sheet has more.
#[test]
fn a_rule_below_blank_rows_is_read_at_its_own_row() {
    for kind in RULE_KINDS {
        let more: (&[&str], &[(&str, &str)]) = (&["heading", "cash", "", "", "", "land"], &[("B6", "B6&gt;0")]);
        let less: (&[&str], &[(&str, &str)]) = (&["heading", "cash", "", "land"], &[("B4", "B4&gt;0")]);
        assert_eq!(rule_changes(kind, more, less), [""; 0]);
        assert_eq!(rule_changes(kind, less, more), [""; 0]);
    }
}

#[test]
fn a_rule_that_lost_a_reference_is_a_change() {
    let shorter: Vec<&str> = LINES.iter().copied().filter(|l| *l != "capital").collect();
    for kind in RULE_KINDS {
        let changes = |base: &xldif::model::Workbook, other: &xldif::model::Workbook| -> Vec<[Option<String>; 3]> {
            let c = compare("a", base, "b", other, CompareOptions::default());
            let text = |l: &Option<Location>| l.as_ref().and_then(|l| l.text.clone());
            of_kind(&c, kind)
                .iter()
                .inspect(|c| assert_eq!((c.status, &*c.properties[0].name), (Status::Changed, "rule")))
                .map(|c| [text(&c.base), text(&c.other), c.expected.clone()])
                .collect()
        };
        // Its row was deleted.
        let base = ruled(kind, &LINES, &[("B2:B4", "B2&gt;$C$9")], LISTS);
        let found = changes(&base, &ruled(kind, &shorter, &[("B2:B4", "B2&gt;#REF!")], LISTS));
        assert_eq!(found.len(), 1);
        assert!(found[0][0].as_ref().unwrap().ends_with("; formula=B2>$C$9"), "{found:?}");
        assert!(found[0][1].as_ref().unwrap().ends_with("; formula=B2>#REF!"), "{found:?}");
        assert_eq!(found[0][1], found[0][2]);
        // The rule was changed too, or repaired since.
        let ends = |other: &str, base: &str| {
            let lost = ruled(kind, &shorter, &[("B2:B4", "B2&gt;#REF!")], LISTS);
            let base = if base.is_empty() { lost } else { ruled(kind, &LINES, &[("B2:B4", base)], LISTS) };
            let found = changes(&base, &ruled(kind, &shorter, &[("B2:B4", other)], LISTS));
            assert_eq!(found.len(), 1);
            found[0][2].as_ref().map(|text| text.rsplit_once("; formula=").unwrap().1.to_owned())
        };
        assert_eq!(ends("B2&gt;#REF!+1", "B2&gt;$C$9").as_deref(), Some("B2>#REF!"));
        assert_eq!(ends("B2&gt;$C$8", "B2&gt;$C$9").as_deref(), Some("B2>#REF!"));
        assert_eq!(ends("B2&gt;$C$8", ""), None);
        // Its sheet was deleted. Two rules that read two places of it say the
        // same now, and each is listed with what it said.
        let rules = [("B2:B4", "B2&gt;Lists!$A$2"), ("B6:B9", "B6&gt;Lists!$A$3")];
        let base = ruled(kind, &LINES, &rules, LISTS);
        for lost in ["#REF!", "#REF!$A$2"] {
            let formulas = [format!("B2&gt;{lost}"), format!("B6&gt;{lost}")];
            let rules = [("B2:B4", &*formulas[0]), ("B6:B9", &*formulas[1])];
            let entry = ruled_sheet(kind, &labelled(&LINES), &rules);
            let entry = read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &entry).build()).unwrap();
            let mut found = changes(&base, &entry);
            found.sort();
            assert_eq!(found.len(), 2, "{found:?}");
            for (found, (was, is)) in found.iter().zip([("B2>Lists!$A$2", "B2>"), ("B6>Lists!$A$3", "B6>")]) {
                assert!(found[0].as_ref().unwrap().ends_with(was), "{found:?}");
                assert!(found[1].as_ref().unwrap().ends_with(&format!("{is}{lost}")), "{found:?}");
                assert_eq!(found[1], found[2]);
            }
            // It was lost before.
            assert!(changes(&entry, &entry).is_empty());
        }
        // Another program leaves the name of the sheet, and Excel an error.
        let entry = ruled_sheet(kind, &labelled(&LINES), &rules);
        let entry = read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &entry).build()).unwrap();
        assert!(changes(&base, &entry).is_empty());
        // Also where a rule had lost another reference before.
        let lost = [rules[0], ("C2:C4", "C2&gt;#REF!")];
        let entry = ruled_sheet(kind, &labelled(&LINES), &lost);
        let entry = read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &entry).build()).unwrap();
        assert!(changes(&ruled(kind, &LINES, &lost, LISTS), &entry).is_empty());
    }
}

/// Of two conditional formats on one cell the first one wins.
#[test]
fn the_order_of_conditional_formats_counts_where_they_share_a_cell() {
    let [a, b, c] = [("B2:B10", "B2&gt;1"), ("B2:B10", "B2&gt;2"), ("C2:C10", "C2&gt;3")];
    let ordered = |rules: &[(&str, &str)]| sheet(&LINES, &rules_xml(rules), &[]);
    let base = ordered(&[a, b, c]);
    let passed = both_ways(&base, &ordered(&[b, a, c]));
    assert_eq!(passed[0].len(), 1, "{passed:?}");
    let numbers = |line: &str| line.rsplit(' ').next().unwrap().to_owned();
    let (there, back) = (numbers(&passed[0][0]), numbers(&passed[1][0]));
    assert!(passed.iter().all(|found| found.len() == 1 && found[0].contains(" priority ")), "{passed:?}");
    assert_eq!(there.split('→').rev().collect::<Vec<_>>().join("→"), back);
    // One that shares no cell with those it passed.
    assert!(objects(&base, &ordered(&[c, a, b])).is_empty());
    // Nor does it when it shares one with a rule it did not pass.
    let last = ("B2:C10", "B2&gt;4");
    assert!(objects(&ordered(&[a, c, last]), &ordered(&[c, a, last])).is_empty());
    // One row is enough, and so are the cells it covers now.
    let below = ("B10:B11", "B10&gt;4");
    assert_eq!(objects(&ordered(&[a, below]), &ordered(&[below, a])).len(), 1);
    let found = objects(&ordered(&[a, c]), &ordered(&[c, ("B2:C10", a.1)]));
    assert_eq!(found, ["conditionalFormat Changed ranges B2:B10→B2:C10 priority 1→2"]);
    // The number says the order, not where it is in the file.
    let numbered = |numbers: [u32; 2]| {
        let rule = |((sqref, f), n): ((&str, &str), u32)| {
            format!(
                r#"<conditionalFormatting sqref="{sqref}"><cfRule type="expression" priority="{n}"><formula>{f}</formula></cfRule></conditionalFormatting>"#
            )
        };
        sheet(&LINES, &[a, b].into_iter().zip(numbers).map(rule).collect::<String>(), &[])
    };
    assert!(objects(&numbered([1, 2]), &numbered([4, 7])).is_empty());
    assert_eq!(objects(&numbered([1, 2]), &numbered([7, 4])).len(), 1);
    // A part of the first one that is below the second now is not the same
    // rule on all its cells.
    let found = objects(&ordered(&[a, b]), &ordered(&[("B2:B5", "B2&gt;1"), b, ("B6:B10", "B6&gt;1")]));
    assert_eq!(found, ["conditionalFormat Changed ranges B2:B10→B2:B5", "conditionalFormat OnlyOther B6:B10"]);
    // With nothing between them it is.
    let found = objects(&ordered(&[a, b]), &ordered(&[("B2:B5", "B2&gt;1"), ("B6:B10", "B6&gt;1"), b]));
    assert!(found.is_empty(), "{found:?}");
}

/// One program writes what another leaves out, and each has its own ids.
#[test]
fn a_rule_written_another_way_is_no_change() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let book = |rules: &str, dxf: &str| {
        let sheet =
            format!(r#"<worksheet xmlns="{main}"><sheetData>{}</sheetData>{rules}</worksheet>"#, labelled(&LINES));
        let styles = format!(r#"<styleSheet xmlns="{main}"><dxfs><dxf>{dxf}</dxf></dxfs></styleSheet>"#);
        let book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &sheet);
        read_bytes(book.workbook_rel("styles", "styles.xml").part("xl/styles.xml", styles.as_bytes()).build()).unwrap()
    };
    let validation = |attrs: &str| {
        book(
            &format!(
                r#"<dataValidations><dataValidation sqref="B2:B10" {attrs}><formula1>5</formula1></dataValidation></dataValidations>"#
            ),
            "",
        )
    };
    let format =
        |rule: &str| book(&format!(r#"<conditionalFormatting sqref="B2:B10">{rule}</conditionalFormatting>"#), "");
    let bar = |bar: &str, rest: &str| {
        format(&format!(
            r#"<cfRule type="dataBar" priority="1"><dataBar{bar}><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar>{rest}</cfRule>"#
        ))
    };
    let id = |id: &str| format!(r#"<extLst><ext uri="u"><x14:id xmlns:x14="x">{{{id}}}</x14:id></ext></extLst>"#);
    let icons = |set: &str, first: &str| {
        format(&format!(
            r#"<cfRule type="iconSet" priority="1"><iconSet{set}><cfvo type="percent" val="0"{first}/><cfvo type="percent" val="50"/></iconSet></cfRule>"#
        ))
    };
    let scale = |low: &str, high: &str| {
        format(&format!(
            r#"<cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="max"/><color {low}/><color {high}/></colorScale></cfRule>"#
        ))
    };
    for (one, same, another) in [
        (
            validation(r#"type="whole" allowBlank="true" prompt="true""#),
            validation(
                r#"type="whole" allowBlank="1" prompt="true" operator="between" errorStyle="stop" imeMode="noControl" showDropDown="0" showInputMessage="false" showErrorMessage="0""#,
            ),
            // What someone reads is a text, not a switch.
            validation(r#"type="whole" allowBlank="1" prompt="1""#),
        ),
        // A line break in a message, escaped as XML or as Excel does.
        (
            validation(r#"prompt="one&#10;two""#),
            validation(r#"prompt="one_x000a_two""#),
            validation(r#"prompt="one two""#),
        ),
        // The operator says nothing of a type that compares nothing.
        (
            validation(r#"operator="equal""#),
            validation(r#"type="none" operator="lessThan""#),
            validation(r#"showErrorMessage="1""#),
        ),
        (
            validation(r#"type="list""#),
            validation(r#"type="list" operator="equal""#),
            validation(r#"type="custom" operator="equal""#),
        ),
        (
            validation(r#"type="custom""#),
            validation(r#"type="custom" operator="equal""#),
            validation(r#"type="whole" operator="equal""#),
        ),
        (
            format(r#"<cfRule type="aboveAverage" priority="1"/>"#),
            format(
                r#"<cfRule type="aboveAverage" priority="1" aboveAverage="1" equalAverage="0" stopIfTrue="false" percent="0" bottom="0"/>"#,
            ),
            format(r#"<cfRule type="aboveAverage" priority="1" aboveAverage="0"/>"#),
        ),
        (
            bar("", &id("A")),
            bar(r#" minLength="10" maxLength="90" showValue="true""#, &id("B")),
            bar(r#" minLength="0""#, ""),
        ),
        (
            icons("", ""),
            icons(r#" iconSet="3TrafficLights1" showValue="1" percent="1" reverse="0""#, r#" gte="1""#),
            icons("", r#" gte="0""#),
        ),
        (
            scale(r#"theme="4" tint="0.79998168889431442""#, r#"theme="5""#),
            scale(r#"theme="4" tint="0.79998168889431""#, r#"theme="5" tint="0""#),
            scale(r#"theme="4" tint="0.59999389629810485""#, r#"theme="5""#),
        ),
    ] {
        assert!(both_ways(&one, &same).iter().all(Vec::is_empty), "{:?}", objects(&one, &same));
        let found = objects(&one, &another);
        assert!(found.len() == 1 && found[0].contains(" Changed rule "), "{found:?}");
    }

    // The format a rule applies.
    let styled = |dxf: &str| {
        book(
            r#"<conditionalFormatting sqref="B2:B10"><cfRule type="expression" dxfId="0" priority="1"><formula>B2&gt;0</formula></cfRule></conditionalFormatting>"#,
            dxf,
        )
    };
    let one = styled(r#"<font><b/></font><numFmt numFmtId="164" formatCode="0.00"/>"#);
    let same = styled(r#"<font><b val="1"/></font><numFmt numFmtId="170" formatCode="0.00"/>"#);
    assert!(objects(&one, &same).is_empty(), "{:?}", objects(&one, &same));
    let found = objects(
        &one,
        &styled(r#"<font><b val="0"/></font><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill>"#),
    );
    assert_eq!(
        found,
        [concat!(
            "conditionalFormat Changed rule style=numberFormat 0.00, font.bold yes; type=expression; formula=B2>0",
            "→style=font.bold no, fill.bg rgb:FFFFC7CE; type=expression; formula=B2>0"
        )]
    );
}

/// What newer Excel keeps in a worksheet's extension list, as it writes it: each
/// list in an `<ext>` of its own.
fn extended(lists: &[&str]) -> String {
    let list = |list: &&str| {
        format!(
            r#"<ext uri="{{u}}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main">{list}</ext>"#
        )
    };
    format!("<extLst>{}</extLst>", lists.iter().map(list).collect::<String>())
}

/// Conditional formats in the extension list, each rule with its cells.
fn extended_formats(rules: &[(&str, &str)]) -> String {
    let rule = |(sqref, rule): &(&str, &str)| {
        let sqref = if sqref.is_empty() { String::new() } else { format!("<xm:sqref>{sqref}</xm:sqref>") };
        format!("<x14:conditionalFormatting>{rule}{sqref}</x14:conditionalFormatting>")
    };
    let rules: String = rules.iter().map(rule).collect();
    extended(&[&format!("<x14:conditionalFormattings>{rules}</x14:conditionalFormattings>")])
}

/// One version of Excel writes a rule in the worksheet's main list, and
/// another in its extension list.
#[test]
fn a_rule_says_the_same_in_either_list() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let book = |rules: &str| {
        let sheet =
            format!(r#"<worksheet xmlns="{main}"><sheetData>{}</sheetData>{rules}</worksheet>"#, labelled(&LINES));
        let styles = format!(
            r#"<styleSheet xmlns="{main}"><dxfs><dxf><font><b/></font><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf></dxfs></styleSheet>"#
        );
        let book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &sheet).sheet("Lists", &labelled(LISTS.1));
        read_bytes(book.workbook_rel("styles", "styles.xml").part("xl/styles.xml", styles.as_bytes()).build()).unwrap()
    };
    let validation = |attrs: &str, sqref: &str, formulas: [&str; 2]| {
        let [one, two] = formulas;
        let numbered = |inside: fn(&str) -> String| {
            let formula = |(n, f): (u32, &str)| format!("<formula{n}>{}</formula{n}>", inside(f));
            [(1, one), (2, two)].into_iter().filter(|(_, f)| !f.is_empty()).map(formula).collect::<String>()
        };
        let in_main = numbered(str::to_owned);
        let in_other = numbered(|f| format!("\n  <xm:f>{f}</xm:f>\n"))
            .replace("<formula", "<x14:formula")
            .replace("</formula", "</x14:formula");
        [
            book(&format!(
                r#"<dataValidations count="1"><dataValidation {attrs} sqref="{sqref}">{in_main}</dataValidation></dataValidations>"#
            )),
            book(&extended(&[&format!(
                r#"<x14:dataValidations count="1"><x14:dataValidation {attrs} xr:uid="{{A}}">{in_other}<xm:sqref>{sqref}</xm:sqref></x14:dataValidation></x14:dataValidations>"#
            )])),
        ]
    };
    let format = |rule: &str, extended: &str| {
        [
            book(&format!(r#"<conditionalFormatting sqref="B2:B5 C2">{rule}</conditionalFormatting>"#)),
            book(&extended_formats(&[("B2:B5 C2", extended)])),
        ]
    };
    let icons = |low: &str| {
        format(
            &format!(
                r#"<cfRule type="iconSet" priority="4"><iconSet iconSet="3Flags"><cfvo type="percent" val="0"/><cfvo type="num" val="{low}"/><cfvo type="formula" val="$B$2" gte="0"/></iconSet></cfRule>"#
            ),
            &format!(
                r#"<x14:cfRule type="iconSet" priority="4" id="{{B}}"><x14:iconSet iconSet="3Flags" custom="0"><x14:cfvo type="percent"><xm:f>0</xm:f></x14:cfvo><x14:cfvo type="num"><xm:f>{low}</xm:f></x14:cfvo><x14:cfvo type="formula" gte="0"><xm:f>$B$2</xm:f></x14:cfvo></x14:iconSet></x14:cfRule>"#
            ),
        )
    };
    let bold = |f: &str, color: &str| {
        format(
            &format!(r#"<cfRule type="expression" dxfId="0" priority="2"><formula>{f}</formula></cfRule>"#),
            &format!(
                r#"<x14:cfRule type="expression" priority="7" id="{{C}}" stopIfTrue="0"><xm:f>{f}</xm:f><x14:dxf><font><b/></font><fill><patternFill><bgColor rgb="{color}"/></patternFill></fill></x14:dxf></x14:cfRule>"#
            ),
        )
    };
    let scale = |high: &str| {
        format(
            &format!(
                r#"<cfRule type="colorScale" priority="1"><colorScale><cfvo type="min" val="0"/><cfvo type="max"/><color rgb="FFFF0000"/><color {high}/></colorScale></cfRule>"#
            ),
            &format!(
                r#"<x14:cfRule type="colorScale" priority="1" id="{{D}}"><x14:colorScale><x14:cfvo type="min"/><x14:cfvo type="max"/><x14:color rgb="FFFF0000"/><x14:color {high} tint="0"/></x14:colorScale></x14:cfRule>"#
            ),
        )
    };
    let list = r#"type="list" allowBlank="1" showErrorMessage="1""#;
    for (written, changed) in [
        (validation(list, "B2:B5 C2", ["Lists!$A$2:$A$4", ""]), validation(list, "B2:B5 C2", ["Lists!$A$2:$A$3", ""])),
        (
            validation(r#"type="whole" operator="notBetween""#, "B2:B5", ["1", "B2+1"]),
            validation(r#"type="whole" operator="between""#, "B2:B5", ["1", "B2+1"]),
        ),
        (bold("B2&gt;Lists!$B$2", "FFFFC7CE"), bold("B2&gt;Lists!$B$2", "FFC6EFCE")),
        (icons("33"), icons("50")),
        (scale(r#"theme="5""#), scale(r#"theme="6""#)),
    ] {
        let [in_main, in_other] = &written;
        assert!(both_ways(in_main, in_other).iter().all(Vec::is_empty), "{:?}", objects(in_main, in_other));
        assert!(in_other.warnings.is_empty(), "{:?}", in_other.warnings);
        // A change is one whichever list the rule was in.
        for base in &written {
            let found = objects(base, &changed[1]);
            assert!(found.len() == 1 && found[0].contains(" Changed rule "), "{found:?}");
        }
    }
    // One without its cells reads as one of the main list does.
    let nowhere = |rule: &str| {
        let priority = rule.replace(" id=", r#" priority="1" id="#);
        book(&extended_formats(&[("", &priority)]))
    };
    let in_main =
        book(r#"<conditionalFormatting><cfRule type="top10" priority="1" rank="3"/></conditionalFormatting>"#);
    let in_other = nowhere(r#"<x14:cfRule type="top10" id="{E}" rank="3"/>"#);
    assert_eq!(in_main.sheets[0].conditional_formats, in_other.sheets[0].conditional_formats);
    assert_eq!(in_main.sheets[0].conditional_formats.len(), 1);
}

/// Excel keeps a drop-down whose items hold commas as it was typed, and for
/// older programs a copy that divides them.
#[test]
fn a_drop_down_is_its_items_not_the_copy_that_divides_them() {
    let book = |items: &str| {
        sheet(
            &LINES,
            &format!(
                r#"<dataValidations><dataValidation type="list" sqref="B2:B10"><mc:AlternateContent xmlns:mc="m" xmlns:x12ac="x"><mc:Choice Requires="x12ac"><x12ac:list>{items}</x12ac:list></mc:Choice><mc:Fallback><formula1>"1,000,2"</formula1></mc:Fallback></mc:AlternateContent></dataValidation></dataValidations>"#
            ),
            &[],
        )
    };
    let one = book(r#""1,000",2"#);
    assert_eq!(one.sheets[0].validations[0].formulas, [r#""""1,000"",2""#]);
    assert_eq!(both_ways(&one, &one), [[""; 0]; 2]);
    assert_eq!(
        objects(&one, &book(r#"1,"000,2""#)),
        [r#"validation Changed rule type=list; formula="""1,000"",2"→type=list; formula="1,""000,2""""#]
    );
    // Excel writes what an item has of its own escapes in another one.
    let escaped = book(r#""1,000",_x005F_x0031_"#);
    assert_eq!(escaped.sheets[0].validations[0].formulas, [r#""""1,000"",_x0031_""#]);
    // An item that reads like a cell's name does not follow its row.
    let items = r#""1,000",A9"#;
    let rows = |lines: &[&str], sqref: &str| {
        let rule = format!(r#"<dataValidation type="list" sqref="{sqref}"><list>{items}</list></dataValidation>"#);
        sheet(lines, &format!("<dataValidations>{rule}</dataValidations>"), &[])
    };
    assert_eq!(both_ways(&rows(&LINES, "B2:B10"), &rows(&inserted(), "B2:B11")), [[""; 0]; 2]);
    // A choice that says nothing xldif reads leaves the copy.
    let unknown = r#"<dataValidations><dataValidation type="list" sqref="B2:B10"><mc:AlternateContent xmlns:mc="m"><mc:Choice Requires="new"><entries/></mc:Choice><mc:Fallback><formula1>"1,2"</formula1></mc:Fallback></mc:AlternateContent></dataValidation></dataValidations>"#;
    assert_eq!(sheet(&LINES, unknown, &[]).sheets[0].validations[0].formulas, [r#""1,2""#]);
}

/// A drop-down that takes its entries from another sheet is a rule like any
/// other: it follows its rows and the rows of the sheet it reads.
#[test]
fn a_rule_of_the_extension_list_follows_the_rows() {
    let book = |lines: &[&str], lists: &[&str], sqref: &str, entries: &str, limit: &str| {
        let rules = extended(&[
            &format!(
                r#"<x14:dataValidations><x14:dataValidation type="list"><x14:formula1><xm:f>Lists!{entries}</xm:f></x14:formula1><xm:sqref>{sqref}</xm:sqref></x14:dataValidation></x14:dataValidations>"#
            ),
            &format!(
                r#"<x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule type="expression" priority="1"><xm:f>B2&gt;Lists!{limit}</xm:f><x14:dxf><font><b/></font></x14:dxf></x14:cfRule><xm:sqref>{sqref}</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings>"#
            ),
        ]);
        let sheet = format!(
            r#"<worksheet xmlns="{}"><sheetData>{}</sheetData>{rules}</worksheet>"#,
            xldif_fixtures::raw::MAIN_NS,
            labelled(lines)
        );
        let book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &sheet).sheet("Lists", &labelled(lists));
        read_bytes(book.build()).unwrap()
    };
    let base = book(&LINES, LISTS.1, "B2:B10", "$A$2:$A$4", "$B$4");
    let amber: &[&str] = &["codes", "amber", "red", "green", "blue"];
    let more = inserted();
    assert_eq!(objects(&base, &book(&more, amber, "B2:B11", "$A$3:$A$5", "$B$5")), [""; 0]);
    assert_eq!(
        objects(&base, &book(&more, amber, "B2:B10", "$A$3:$A$5", "$B$5")),
        ["validation Changed ranges B2:B11→B2:B10", "conditionalFormat Changed ranges B2:B11→B2:B10"]
    );
    assert_eq!(
        objects(&base, &book(&more, amber, "B2:B11", "$A$2:$A$4", "$B$5")),
        ["validation Changed rule type=list; formula=Lists!$A$2:$A$4→type=list; formula=Lists!$A$2:$A$4"]
    );
    // The report marks its cells.
    let other = book(&LINES, LISTS.1, "B2:B10", "$A$2:$A$3", "$B$4");
    let c = compare("a", &base, "b", &other, CompareOptions::default());
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &base, &other, &[], false);
    assert_eq!(html.matches("data-c=\"0\"").count(), 2 * 9);
}

/// Newer Excel writes a data bar in two halves: what Excel 2007 knows of it,
/// and its border, axis, and thresholds with the same id in the extension list.
#[test]
fn a_data_bar_is_both_its_halves() {
    let bar = |id: &str| {
        let ext = format!(r#"<extLst><ext uri="u"><x14:id xmlns:x14="x">{id}</x14:id></ext></extLst>"#);
        format!(
            r#"<cfRule type="dataBar" priority="1"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar>{ext}</cfRule>"#
        )
    };
    let half = |id: &str, bar: &str| {
        format!(
            r#"<x14:cfRule type="dataBar"{id}><x14:dataBar minLength="0" maxLength="100"{bar}><x14:cfvo type="autoMin"/><x14:cfvo type="autoMax"/><x14:axisColor rgb="FF000000"/></x14:dataBar></x14:cfRule>"#
        )
    };
    let main = |rules: &[(&str, &str)]| -> String {
        let rule = |(sqref, id): &(&str, &str)| {
            format!(r#"<conditionalFormatting sqref="{sqref}">{}</conditionalFormatting>"#, bar(id))
        };
        rules.iter().map(rule).collect()
    };
    let book = |rules: &[(&str, &str)], halves: &[(&str, &str)]| {
        sheet(&LINES, &(main(rules) + &extended_formats(halves)), &[])
    };
    let one = book(&[("B2:B5", "{A}")], &[("B2:B5", &half(r#" id="{A}""#, ""))]);
    let rules = &one.sheets[0].conditional_formats;
    assert_eq!(rules.len(), 1);
    let whole = concat!(
        "type=dataBar; dataBar{cfvo(type=min){}cfvo(type=max){}color(rgb=FF638EC6){}}; ",
        "dataBar(maxLength=100,minLength=0){cfvo(type=autoMin){}cfvo(type=autoMax){}axisColor(rgb=FF000000){}}"
    );
    assert_eq!(rules[0].rule.to_string(), whole);

    // Its id is another one with each save, and what is left out is said by
    // some programs.
    let unsaid = r#" gradient="1" border="0" direction="context" axisPosition="automatic" showValue="true" negativeBarColorSameAsPositive="0" negativeBarBorderColorSameAsPositive="1""#;
    let saved = book(&[("B2:B5", "{B}")], &[("B2:B5", &half(r#" id="{B}" activePresent="0""#, unsaid))]);
    assert_eq!(both_ways(&one, &saved), [[""; 0]; 2]);
    let solid = book(&[("B2:B5", "{A}")], &[("B2:B5", &half(r#" id="{A}""#, r#" gradient="0""#))]);
    let found = objects(&one, &solid);
    assert_eq!(found, [format!("conditionalFormat Changed rule {whole}→{}", whole.replace("(max", "(gradient=0,max"))]);

    // Each half is of the rule with its id, wherever the two are.
    let two = |ids: [&str; 2], halves: [&str; 2]| {
        let [a, b] = [half(r#" id="{A}""#, ""), half(r#" id="{B}""#, r#" gradient="0""#)];
        let halves = halves.map(|id| if id == "{A}" { ("B2:B5", a.as_str()) } else { ("C2:C5", b.as_str()) });
        book(&[("B2:B5", ids[0]), ("C2:C5", ids[1])], &halves)
    };
    let pair = two(["{A}", "{B}"], ["{A}", "{B}"]);
    assert_eq!(objects(&pair, &two(["{A}", "{B}"], ["{B}", "{A}"])), [""; 0]);
    assert_eq!(objects(&pair, &two(["{B}", "{A}"], ["{A}", "{B}"])).len(), 2);
    // An id may be written in letters of either case, and on a line of its own.
    assert_eq!(objects(&pair, &two(["\n{a}\n", "{b}"], ["{A}", "{B}"])), [""; 0]);
    assert_eq!(objects(&pair, &two(["{b}", "{a}"], ["{A}", "{B}"])).len(), 2);
    // Two rules with one id have a half each.
    let (plain, solid) = (half(r#" id="{A}""#, ""), half(r#" id="{A}""#, r#" gradient="0""#));
    let shared =
        |halves: [&str; 2]| book(&[("B2:B5", "{A}"), ("C2:C5", "{A}")], &[("B2:B5", halves[0]), ("C2:C5", halves[1])]);
    assert_eq!(objects(&pair, &shared([&plain, &solid])), [""; 0]);
    assert_eq!(objects(&pair, &shared([&solid, &plain])).len(), 2);

    // The formula of the second half says when the bar is shown.
    let shown = |when: &str| {
        let half = half(r#" id="{A}""#, "").replace("</x14:cfRule>", &format!("<xm:f>{when}</xm:f></x14:cfRule>"));
        book(&[("B2:B5", "{A}")], &[("B2:B5", &half)])
    };
    assert_eq!(shown("B2&gt;1").sheets[0].conditional_formats[0].formulas, ["B2>1"]);
    assert_eq!(objects(&shown("B2&gt;1"), &shown("B2&gt;2")).len(), 1);

    // One with no id, or whose rule is not there, says nothing.
    let alone = book(&[("B2:B5", "{A}")], &[]);
    for id in ["", r#" id="{Z}""#] {
        assert_eq!(objects(&alone, &book(&[("B2:B5", "{A}")], &[("B2:B5", &half(id, ""))])), [""; 0]);
    }
    assert_eq!(objects(&alone, &one).len(), 1);
    // Nor does it keep the halves after it from their rules.
    let beside =
        book(&[("B2:B5", "{A}")], &[("C2:C5", &half(r#" id="{0}""#, "")), ("B2:B5", &half(r#" id="{A}""#, ""))]);
    assert_eq!(objects(&one, &beside), [""; 0]);
    // With a priority it is a rule of its own, whatever its id.
    let own = book(&[("B2:B5", "{A}")], &[("C2:C5", &half(r#" priority="2" id="{A}""#, ""))]);
    assert_eq!(objects(&alone, &own), ["conditionalFormat OnlyOther C2:C5"]);
}

/// The same as a library writes it, which copies what Excel does.
#[test]
fn newer_conditional_formats_of_a_library_are_read() {
    use xldif_fixtures::rust_xlsxwriter::{
        ConditionalFormatCustomIcon, ConditionalFormatDataBar, ConditionalFormatIconSet, ConditionalFormatIconType,
        ConditionalFormatType,
    };
    let book = |axis: u32, low: u32| {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        for row in 0..9 {
            ws.write_number(row, 0, f64::from(row)).unwrap();
            ws.write_number(row, 1, f64::from(row * 7)).unwrap();
        }
        let bar = ConditionalFormatDataBar::new().set_axis_color(Color::RGB(axis));
        ws.add_conditional_format(0, 0, 8, 0, &bar).unwrap();
        let icon = |icon, value: u32| {
            ConditionalFormatCustomIcon::new().set_rule(ConditionalFormatType::Number, value).set_icon_type(icon, 0)
        };
        let icons = [
            icon(ConditionalFormatIconType::ThreeStars, 0),
            icon(ConditionalFormatIconType::ThreeStars, low),
            icon(ConditionalFormatIconType::ThreeStars, 50),
        ];
        let icons =
            ConditionalFormatIconSet::new().set_icon_type(ConditionalFormatIconType::ThreeStars).set_icons(&icons);
        ws.add_conditional_format(0, 1, 8, 1, &icons).unwrap();
        read_bytes(wb.save_to_buffer().unwrap()).unwrap()
    };
    let one = book(0x00_0000, 20);
    assert_eq!(one.sheets[0].conditional_formats.len(), 2);
    assert!(one.warnings.iter().all(|w| w.code != "not_compared"), "{:?}", one.warnings);
    assert_eq!(objects(&one, &one), [""; 0]);
    for (other, cells) in [(book(0xFF_0000, 20), "axisColor(rgb=FFFF0000)"), (book(0x00_0000, 30), "val=30")] {
        let found = objects(&one, &other);
        assert!(found.len() == 1 && found[0].contains(cells), "{found:?}");
    }
}

/// A sheet that is no longer protected, or allows more than it did, is a
/// change of the sheet. Another password is not.
#[test]
fn the_protection_of_a_sheet_is_compared() {
    let book = |lock: &str| sheet(&LINES, lock, &[]);
    let protected = |attrs: &str| book(&format!(r"<sheetProtection {attrs}/>"));
    // As Excel writes it, by default and with sorting and filtering allowed.
    let usual = r#"algorithmName="SHA-512" hashValue="aGFzaA==" saltValue="c2FsdA==" spinCount="100000" sheet="1" objects="1" scenarios="1""#;
    let sorted = format!(r#"{usual} sort="0" autoFilter="0""#);
    let changes = |base: &xldif::model::Workbook, other: &xldif::model::Workbook| {
        let c = compare("a", base, "b", other, CompareOptions::default());
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        let sheets = of_kind(&c, Kind::Sheet);
        assert!(sheets.iter().all(|c| c.id == "s0:sheet:protection"), "{sheets:?}");
        sheets
            .iter()
            .map(|c| format!("{} {}→{}", c.properties[0].name, c.properties[0].base, c.properties[0].other))
            .collect::<Vec<_>>()
    };
    let select = "selectLockedCells, selectUnlockedCells";
    for (base, other, change) in [
        (book(""), protected(usual), format!("none→on, allowing {select}")),
        (
            protected(usual),
            protected(&sorted),
            format!("on, allowing {select}→on, allowing selectLockedCells, sort, autoFilter, selectUnlockedCells"),
        ),
        (
            protected(r#"sheet="true" objects="1" scenarios="1" selectLockedCells="1" selectUnlockedCells="1""#),
            protected(r#"sheet="1""#),
            format!("on→on, allowing objects, scenarios, {select}"),
        ),
    ] {
        assert_eq!(changes(&base, &other), [format!("protection {change}")]);
    }
    let again = r#"password="CC1A" sheet="1" objects="1" scenarios="1" formatCells="1" selectLockedCells="0" pivotTables="true""#;
    assert_eq!(changes(&protected(usual), &protected(again)), [""; 0]);
    // One that is off protects nothing, whatever else it says.
    assert_eq!(changes(&book(""), &protected(r#"sheet="0" objects="1" sort="0""#)), [""; 0]);
}

/// The sheet's own change says that its names went, or came, with it.
#[test]
fn names_of_a_sheet_only_one_workbook_has_are_not_listed() {
    let book = |own: bool| {
        let rows = labelled(&LINES);
        let mut book = xldif_fixtures::raw::RawBook::new().sheet("Entry", &rows);
        let mut names = r#"<definedName name="Total">Entry!$B$10</definedName><definedName name="Rate" localSheetId="0">Entry!$B$2</definedName>"#.to_owned();
        if own {
            book = book.sheet("Calc", &labelled(&["a", "b", "c"]));
            names += r#"<definedName name="Rate" localSheetId="1">Calc!$B$2</definedName><definedName name="Area" localSheetId="1">Calc!$A$1:$C$3</definedName>"#;
        }
        read_bytes(book.workbook_after(&format!("<definedNames>{names}</definedNames>")).build()).unwrap()
    };
    for (base, other, status) in [(true, false, Status::OnlyBase), (false, true, Status::OnlyOther)] {
        let c = compare("a", &book(base), "b", &book(other), CompareOptions::default());
        assert!(c.objects.is_empty(), "{:?}", c.objects);
        assert_eq!(c.sheets.iter().filter(|s| s.status == status).count(), 1);
    }
}

/// Excel leaves a rule in thousands of pieces on a sheet that rows are pasted
/// into for years.
#[test]
fn a_rule_in_thousands_of_pieces_compares_quickly() {
    let pieces = |n: u32, step: u32| {
        let ranges: Vec<String> = (0..n).map(|i| format!("B{}:F{}", i * 10 + 2, i * 10 + 1 + step)).collect();
        sheet(&LINES, &rules_xml(&[(&ranges.join(" "), "B2&gt;0")]), &[])
    };
    let whole = sheet(&LINES, &rules_xml(&[("B2:F50001", "B2&gt;0")]), &[]);
    let start = std::time::Instant::now();
    assert!(objects(&pieces(5_000, 10), &whole).is_empty());
    assert!(objects(&whole, &pieces(5_000, 10)).is_empty());
    assert_eq!(objects(&pieces(5_000, 10), &pieces(5_000, 9)).len(), 1);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Each range of this rule is within the next one's columns, so that to tell
/// what it covers takes as much work as it has ranges, squared.
#[test]
fn a_rule_too_much_work_to_compare_hides_no_change() {
    let nested = |first: u32| {
        let range = |n: u32| {
            let [from, to] = [n, 16_385 - n].map(xldif::cellref::col_name);
            format!("{from}{}:{to}{}", first + 2 * n, first + 2 * n)
        };
        (1..=3_000).map(range).collect::<Vec<_>>().join(" ")
    };
    let [there, below] = [100, 101].map(nested);
    let book = |lines: &[&str], nested: &str, last: &str| {
        sheet(lines, &rules_xml(&[(nested, "$A$1&gt;1"), (last, "$A$1&gt;2")]), &[])
    };
    let (base, more) = (book(&LINES, &there, "B8"), inserted());
    assert!(objects(&base, &base).is_empty());
    assert!(objects(&base, &book(&more, &below, "B9")).is_empty());
    // One that stayed where it was, though its row went down by one.
    assert_eq!(objects(&base, &book(&more, &below, "B8")), ["conditionalFormat Changed ranges B9→B8"]);
}

/// A sheet of these lines with a merge and a note on row 5.
fn marked(lines: &[&str], merge: &str, note: &str) -> xldif::model::Workbook {
    let main = xldif_fixtures::raw::MAIN_NS;
    let sheet = format!(
        r#"<worksheet xmlns="{main}"><sheetData>{}</sheetData><mergeCells count="1"><mergeCell ref="{merge}"/></mergeCells></worksheet>"#,
        labelled(lines)
    );
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/comments" Target="../comments1.xml"/></Relationships>"#
    );
    let comments = format!(
        r#"<comments xmlns="{main}"><authors><author>Kim</author></authors><commentList><comment ref="C5" authorId="0"><text><t>{note}</t></text></comment></commentList></comments>"#
    );
    let book = xldif_fixtures::raw::RawBook::new()
        .sheet_part("Entry", &sheet)
        .part("xl/worksheets/_rels/sheet1.xml.rels", rels.as_bytes())
        .part("xl/comments1.xml", comments.as_bytes());
    read_bytes(book.build()).unwrap()
}

#[test]
fn merges_and_notes_stay_on_a_row_that_was_typed_over() {
    let base = marked(&LINES, "D3:E5", "checked");
    let c = compare("a", &base, "b", &marked(&typed_over("plant"), "D3:E5", "checked"), CompareOptions::default());
    let kinds: Vec<Kind> = c.sheets[0].changes.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [Kind::Row, Kind::Row], "{:?}", c.sheets[0].changes);
    // What was changed on it is still found.
    let c = compare("a", &base, "b", &marked(&typed_over("plant"), "D3:E6", "agreed"), CompareOptions::default());
    let merges: Vec<Status> = of_kind(&c, Kind::Merge).iter().map(|m| m.status).collect();
    assert_eq!(merges, [Status::OnlyBase, Status::OnlyOther]);
    let notes = of_kind(&c, Kind::Comment);
    assert_eq!((notes.len(), notes[0].status), (1, Status::Changed), "{notes:?}");
    assert_eq!((&*notes[0].properties[0].base, &*notes[0].properties[0].other), ("checked", "agreed"));
}

#[test]
fn resolving_a_thread_changes_its_comment() {
    let book = |entries: &[(&str, &str)]| {
        let entry = |(done, text): &(&str, &str)| {
            format!(r#"<threadedComment ref="A2" personId="p"{done}><text>{text}</text></threadedComment>"#)
        };
        let threads: String = entries.iter().map(entry).collect();
        let bytes = xldif_fixtures::raw::RawBook::new()
            .sheet("S", &labelled(&["cash", "loans"]))
            .sheet_rel("threadedComment", "threads.xml")
            .part("xl/worksheets/threads.xml", format!("<ThreadedComments>{threads}</ThreadedComments>").as_bytes())
            .build();
        read_bytes(bytes).unwrap()
    };
    let open = book(&[("", "why?"), ("", "a timing difference")]);
    let resolved = book(&[(r#" done="1""#, "why?"), ("", "a timing difference")]);
    assert_eq!(both_ways(&open, &resolved), [["comment Changed resolved no→yes"], ["comment Changed resolved yes→no"]]);
    let said = book(&[(r#" done="0""#, "why?"), (r#" done="false""#, "a timing difference")]);
    assert_eq!(objects(&open, &said), [""; 0]);
    // The entry that the others answer says it for all of them.
    let answered = |done: &str| book(&[(done, "why?"), (r#" parentId="1" done="1""#, "a timing difference")]);
    assert_eq!(objects(&open, &answered("")), [""; 0]);
    assert_eq!(objects(&answered(r#" done="1""#), &answered("")), ["comment Changed resolved yes→no"]);
}

#[test]
fn formatting_of_part_of_a_text_is_a_format_change() {
    use xldif_fixtures::raw::RawBook;
    let run = |font: &str, text: &str| {
        let font = if font.is_empty() { String::new() } else { format!("<rPr>{font}</rPr>") };
        format!(r#"<r>{font}<t xml:space="preserve">{text}</t></r>"#)
    };
    let changes = |base: &str, other: &str| -> Vec<String> {
        let shared = |item: &str| {
            let cells = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>1</v></c></row>"#;
            RawBook::new().sheet("S", cells).shared_strings(&format!("<si>{item}</si>")).build()
        };
        let inline = |item: &str| {
            let cells =
                format!(r#"<row r="1"><c r="A1" t="inlineStr"><is>{item}</is></c><c r="B1"><v>1</v></c></row>"#);
            RawBook::new().sheet("S", &cells).build()
        };
        let said = |base: Vec<u8>, other: Vec<u8>| -> Vec<String> {
            let diff =
                compare("a", &read_bytes(base).unwrap(), "b", &read_bytes(other).unwrap(), CompareOptions::default());
            let properties =
                of_kind(&diff, Kind::Format).into_iter().flat_map(|c| c.properties.iter().map(move |p| (c, p)));
            properties.map(|(c, p)| format!("{} {}: {} → {}", c.id, p.name, p.base, p.other)).collect()
        };
        let one = said(shared(base), shared(other));
        assert_eq!(said(inline(base), inline(other)), one);
        assert_eq!(said(shared(base), inline(other)), one);
        one
    };
    let red = r#"<color rgb="FFFF0000"/>"#;
    let plain = "<t>Cash and deposits</t>";
    let marked = run("", "Cash ") + &run(red, "and") + &run("", " deposits");
    assert_eq!(changes(plain, &marked), ["s0:format:A1:A1 text.runs: none → 6-8 font.color rgb:FFFF0000"]);
    assert_eq!(changes(&marked, plain), ["s0:format:A1:A1 text.runs: 6-8 font.color rgb:FFFF0000 → none"]);
    let blue = run("", "Cash ") + &run(r#"<color rgb="FF0000FF"/>"#, "and") + &run("", " deposits");
    assert_eq!(
        changes(&marked, &blue),
        ["s0:format:A1:A1 text.runs: 6-8 font.color rgb:FFFF0000 → 6-8 font.color rgb:FF0000FF"]
    );

    // The same, in more pieces, with what the cell's font has written out, or
    // with a reading beside it.
    let cut = run("", "Cash ") + &run(red, "a") + &run(red, "nd") + &run("<b val=\"0\"/>", " deposits");
    assert_eq!(changes(&marked, &cut), [""; 0]);
    assert_eq!(changes(&marked, &format!(r#"{marked}<rPh sb="0" eb="1"><t>x</t></rPh>"#)), [""; 0]);
    assert_eq!(changes(plain, &(run("", "Cash and ") + &run("<u val=\"none\"/>", "deposits"))), [""; 0]);

    let struck = run("", "Cash ") + &run(&format!("<strike/>{red}"), "and") + &run("<b/><sz val=\"8\"/>", " deposits");
    assert_eq!(
        changes(&marked, &struck),
        ["s0:format:A1:A1 text.runs: 6-8 font.color rgb:FFFF0000 → \
          6-8 font.strike yes, font.color rgb:FFFF0000; 9-17 font.size 8, font.bold yes"]
    );

    // In a text that was edited, a piece that moved with its words or was
    // edited where it is has not changed; one on other words has.
    let moved = run("", "All cash ") + &run(red, "and") + &run("", " deposits");
    assert_eq!(changes(&marked, &moved), [""; 0]);
    let edited = run("", "Cash ") + &run(red, "or") + &run("", " deposits");
    assert_eq!(changes(&marked, &edited), [""; 0]);
    let elsewhere = run(red, "All") + &run("", " cash and deposits");
    assert_eq!(
        changes(&marked, &elsewhere),
        ["s0:format:A1:A1 text.runs: 6-8 font.color rgb:FFFF0000 → 1-3 font.color rgb:FFFF0000"]
    );
}

#[test]
fn a_cell_has_one_format_change_and_like_ones_fold() {
    use xldif_fixtures::raw::RawBook;
    let book = |first: &str, second: &str| {
        let cell = |r: u32, at: usize| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>{at}</v></c></row>"#);
        let cells: String = [(1, 0), (2, 0), (3, 1), (4, 0)].map(|(r, at)| cell(r, at)).concat();
        let shared = format!("<si>{first}</si><si>{second}</si>");
        read_bytes(RawBook::new().sheet("S", &cells).shared_strings(&shared).build()).unwrap()
    };
    let marked = |text: &str, font: &str| format!("<r><t>* </t></r><r><rPr>{font}</rPr><t>{text}</t></r>");
    let base = book("<t>* note</t>", "<t>* other</t>");
    let other = book(&marked("note", "<b/>"), &marked("other", "<i/>"));
    let diff = compare("a", &base, "b", &other, CompareOptions::default());
    let ids: Vec<&str> = diff.sheets[0].changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["s0:format:A1:A2:A1:A2", "s0:format:A3:A3", "s0:format:A4:A4"]);
    assert!(diff.sheets[0].changes.iter().all(|c| c.kind == Kind::Format && c.properties.len() == 1));

    // A block of cells made bold, beside one that was made italic.
    let book = |later: bool| {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        for (row, col) in (0..4u32).flat_map(|row| (0..4u16).map(move |col| (row, col))) {
            let format = match (row, col) {
                (1..=2, 1..=2) if later => Format::new().set_bold(),
                (1..=2, 3) if later => Format::new().set_italic(),
                _ => Format::new(),
            };
            ws.write_number_with_format(row, col, f64::from(row * 10 + u32::from(col) + 7), &format).unwrap();
        }
        read_bytes(wb.save_to_buffer().unwrap()).unwrap()
    };
    let diff = compare("a", &book(false), "b", &book(true), CompareOptions::default());
    let ids: Vec<&str> = diff.sheets[0].changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["s0:format:B2:C3:B2:C3", "s0:format:D2:D3:D2:D3"]);
}

/// One text in a cell with black letters and in one with red ones: a red word
/// is unlike the others only in the first.
#[test]
fn a_part_of_a_text_is_compared_with_the_font_of_its_own_cell() {
    let red = r#"<color rgb="FFFF0000"/>"#;
    let styles = format!(
        r#"<styleSheet><fonts><font/><font>{red}</font></fonts><cellXfs><xf fontId="0"/><xf fontId="1"/></cellXfs></styleSheet>"#
    );
    let book = |text: &str| {
        let rows =
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c></row><row r="2"><c r="A2" s="1" t="s"><v>0</v></c></row>"#;
        let book = xldif_fixtures::raw::RawBook::new().sheet("S", rows).shared_strings(&format!("<si>{text}</si>"));
        read_bytes(book.workbook_rel("styles", "styles.xml").part("xl/styles.xml", styles.as_bytes()).build()).unwrap()
    };
    let marked = book(&format!("<r><t>not </t></r><r><rPr>{red}</rPr><t>paid</t></r>"));
    let changes = objects(&book("<t>not paid</t>"), &marked);
    assert_eq!(changes, ["format Changed text.runs none→5-8 font.color rgb:FFFF0000"]);
}

/// A table's part. A column is its name, and after bars its formula (`=…`) and
/// the function of its total.
fn table_part(name: &str, range: &str, columns: &[&str], attrs: &str, style: &str) -> String {
    let column = |text: &&str| {
        let mut parts = text.split('|');
        let name = parts.next().unwrap();
        let (formulas, totals): (Vec<_>, Vec<_>) = parts.partition(|part| part.starts_with('='));
        let total = totals.first().map(|t| format!(r#" totalsRowFunction="{t}""#)).unwrap_or_default();
        let formula =
            formulas.first().map(|f| format!("<calculatedColumnFormula>{}</calculatedColumnFormula>", &f[1..]));
        format!(r#"<tableColumn id="1" name="{name}"{total}>{}</tableColumn>"#, formula.unwrap_or_default())
    };
    let columns: String = columns.iter().map(column).collect();
    let main = xldif_fixtures::raw::MAIN_NS;
    format!(
        r#"<table xmlns="{main}" id="1" name="{name}" displayName="{name}" ref="{range}" {attrs}><autoFilter ref="{range}"/><tableColumns>{columns}</tableColumns>{style}</table>"#
    )
}

const STRIPED: &str = r#"<tableStyleInfo name="Medium2" showFirstColumn="0" showLastColumn="0" showRowStripes="1" showColumnStripes="0"/>"#;
const TABLE_LINES: [&str; 8] = ["Item", "cash", "stock", "land", "plant", "", "loans", "tax"];
const COLUMNS: [&str; 3] = ["Item", "Qty", "Amount|=B2*3"];

/// A workbook of `Data`, with these labels and tables, and `Sums`, where a
/// formula reads them.
fn tabled(lines: &[&str], tables: &[String], formula: &str) -> xldif::model::Workbook {
    let mut book = xldif_fixtures::raw::RawBook::new().sheet("Data", &labelled(lines));
    for (n, table) in (1..).zip(tables) {
        let part = format!("tables/table{n}.xml");
        book = book.sheet_rel("table", &format!("../{part}")).part(&format!("xl/{part}"), table.as_bytes());
    }
    let sums = format!(r#"<row r="1"><c r="A1"><f>{formula}</f><v>1</v></c></row>"#);
    let names = r#"<definedNames><definedName name="Total">Sales[Amount]</definedName></definedNames>"#;
    let names = if formula.is_empty() { String::new() } else { names.replace("Sales[Amount]", formula) };
    read_bytes(book.sheet("Sums", &sums).workbook_after(&names).build()).unwrap()
}

/// The changes of tables, as `status base→other`, what differs of each, and
/// what was expected.
fn table_changes(base: &xldif::model::Workbook, other: &xldif::model::Workbook) -> Vec<String> {
    let c = compare("a", base, "b", other, CompareOptions::default());
    let text = |c: &Change| {
        let place = |l: &Option<Location>| l.as_ref().and_then(Location::range).unwrap_or("-".to_owned());
        let properties = c.properties.iter().map(|p| format!(" {}: {} → {}", p.name, p.base, p.other));
        let expected = c.expected.iter().map(|text| format!(" (expected {text})"));
        let said: String = properties.chain(expected).collect();
        format!("{} {}→{}{said}", c.status.as_str(), place(&c.base), place(&c.other))
    };
    of_kind(&c, Kind::Table).into_iter().map(text).collect()
}

#[test]
fn a_table_says_what_changed_of_it() {
    let usual = || table_part("Sales", "A1:C5", &COLUMNS, "", STRIPED);
    let book = |table: String| tabled(&TABLE_LINES, &[table], "");
    let changed = |table: String| {
        let (base, other) = (book(usual()), book(table));
        assert!(table_changes(&other, &other).is_empty());
        let there = table_changes(&base, &other);
        assert_eq!(table_changes(&other, &base).len(), there.len());
        there
    };
    assert_eq!(changed(usual()), [""; 0]);
    let cases = [
        (table_part("Costs", "A1:C5", &COLUMNS, "", STRIPED), "A1:C5→A1:C5 name: Sales → Costs"),
        (table_part("Sales", "A1:C4", &COLUMNS, "", STRIPED), "A1:C5→A1:C4 range: A1:C5 → A1:C4"),
        (table_part("Sales", "A1:B5", &COLUMNS[..2], "", STRIPED), "A1:C5→A1:B5 range: A1:C5 → A1:B5"),
        (
            table_part("Sales", "A1:C5", &["Item", "Count", "Amount|=B2*4"], "", STRIPED),
            "A1:C5→A1:C5 columns: Qty; Amount = B2*3 → Count; Amount = B2*4",
        ),
        (
            table_part("Sales", "A2:C5", &COLUMNS, r#"headerRowCount="0""#, STRIPED),
            "A1:C5→A2:C5 range: A1:C5 → A2:C5 headerRow: yes → no",
        ),
        (
            table_part("Sales", "A1:C5", &["Item", "Qty|sum", "Amount|=B2*3|none"], r#"totalsRowCount="1""#, STRIPED),
            "A1:C5→A1:C5 columns: Qty → Qty (total: sum) totalsRow: no → yes",
        ),
        (table_part("Sales", "A1:C5", &COLUMNS, "", ""), "A1:C5→A1:C5 style: Medium2, row stripes → none"),
        (
            table_part("Sales", "A1:C5", &COLUMNS, "", &STRIPED.replace("Column=\"0\"", "Column=\"1\"")),
            "A1:C5→A1:C5 style: Medium2, row stripes → Medium2, first column, last column, row stripes",
        ),
    ];
    for (table, expected) in cases {
        assert_eq!(changed(table), [format!("changed {expected}")]);
    }
    // What a table's totals would be says nothing while it has no such row.
    assert_eq!(changed(table_part("Sales", "A1:C5", &["Item", "Qty|sum", "Amount|=B2*3"], "", STRIPED)), [""; 0]);
    let without = tabled(&TABLE_LINES, &[], "");
    assert_eq!(table_changes(&book(usual()), &without), ["onlyBase A1:C5→-"]);
    let c = compare("a", &without, "b", &book(usual()), CompareOptions::default());
    let added = of_kind(&c, Kind::Table);
    assert_eq!(added[0].other.as_ref().unwrap().text.as_deref(), Some("Sales: Item, Qty, Amount = B2*3"));
}

#[test]
fn a_tables_style_is_formatting() {
    let book = |range: &str, style: &str| tabled(&TABLE_LINES, &[table_part("Sales", range, &COLUMNS, "", style)], "");
    let listed = |other: xldif::model::Workbook, without_formatting: bool| {
        let c = compare("a", &book("A1:C5", STRIPED), "b", &other, CompareOptions::default());
        let listed = c.list(&Filter { without_formatting, ..Filter::default() });
        (listed.summary.objects, listed.sheets.iter().map(|sheet| sheet.changes.len()).sum::<usize>())
    };
    assert_eq!((listed(book("A1:C5", ""), true), listed(book("A1:C5", ""), false)), ((0, 0), (1, 1)));
    // Beside another change of the table it is said.
    assert_eq!(listed(book("A1:C4", ""), true), (1, 1));
}

#[test]
fn a_table_follows_the_rows_and_columns() {
    let table = |range: &str, columns: &[&str]| table_part("Sales", range, columns, "", STRIPED);
    let base = tabled(&TABLE_LINES, &[table("A1:C5", &COLUMNS)], "");
    for (lines, range, formula) in [
        (&["note", "Item", "cash", "stock", "land", "plant", "", "loans", "tax"][..], "A2:C6", "B3*3"),
        (&["Item", "cash", "stock", "land", "till", "plant", "", "loans", "tax"], "A1:C6", "B2*3"),
        // Without its first line, for which its formula was written.
        (&["Item", "stock", "land", "plant", "", "loans", "tax"], "A1:C4", "B2*3"),
        // A line typed under it, which it took in, or not.
        (&["Item", "cash", "stock", "land", "plant", "till", "loans", "tax"], "A1:C6", "B2*3"),
        (&["Item", "cash", "stock", "land", "plant", "till", "loans", "tax"], "A1:C5", "B2*3"),
    ] {
        let amount = format!("Amount|={formula}");
        let other = tabled(lines, &[table(range, &["Item", "Qty", &amount])], "");
        assert_eq!(table_changes(&base, &other), [""; 0], "{lines:?}");
        assert_eq!(table_changes(&other, &base), [""; 0], "{lines:?}");
    }
    // The property has the cells it had where they are now.
    let lines = ["note", "Item", "cash", "stock", "land", "plant", "", "loans", "tax"];
    let other = tabled(&lines, &[table("A2:C5", &["Item", "Qty", "Amount|=B3*3"])], "");
    assert_eq!(table_changes(&base, &other), ["changed A1:C5→A2:C5 range: A2:C6 → A2:C5"]);
    // What the formula should be is said where that is not what it was: it was
    // not adjusted, so it reads the row above, or something else changed too.
    for (amount, said) in [
        ("Amount|=B2*3", "Amount = B2*3"),
        ("Amount|=B3*4", "Amount = B3*4"),
        ("Total|=B3*3", "Total = B3*3"),
        ("Amount", "Amount"),
    ] {
        let other = tabled(&lines, &[table("A2:C6", &["Item", "Qty", amount])], "");
        let expected = if amount == "Amount" { "" } else { " (expected Amount = B3*3)" };
        assert_eq!(
            table_changes(&base, &other),
            [format!("changed A1:C5→A2:C6 columns: Amount = B2*3 → {said}{expected}")]
        );
        assert_eq!(table_changes(&other, &base).len(), 1, "{amount}");
    }
    // A table is listed on rows that are new or gone too: formulas may name it.
    let other = tabled(&["note"], &[], "");
    assert_eq!(table_changes(&base, &other), ["onlyBase A1:C5→-"]);
}

/// A row typed over at a table's end is still its row. When the table leaves it
/// out, its totals do too, which the row doesn't say.
#[test]
fn a_table_that_leaves_out_a_line_it_had_is_listed() {
    let book = |lines: &[&str], range: &str| {
        tabled(lines, &[table_part("Sales", range, &["Item", "Qty", "Amount"], "", STRIPED)], "")
    };
    let with = |end: &[&str]| -> Vec<&'static str> {
        let end = end.iter().map(|&line| *["till", "bank", "stock"].iter().find(|&&known| known == line).unwrap());
        TABLE_LINES[..4].iter().copied().chain(end).chain(TABLE_LINES[5..].iter().copied()).collect()
    };
    let base = book(&TABLE_LINES, "A1:C5");
    for (end, range, there, back) in [
        (&["till"][..], "A1:C5", "", ""),
        (&["till"], "A1:C4", "A1:C5 → A1:C4", "A1:C4 → A1:C5"),
        // The row was deleted.
        (&[], "A1:C4", "", ""),
        // Either of two may be the one typed over it.
        (&["till", "bank"], "A1:C6", "", ""),
        (&["till", "bank"], "A1:C5", "", ""),
        (&["till", "bank"], "A1:C4", "A1:C6 → A1:C4", "A1:C4 → A1:C5"),
    ] {
        let other = book(&with(end), range);
        for (from, to, said) in [(&base, &other, there), (&other, &base, back)] {
            let found = table_changes(from, to);
            assert_eq!(found.len(), usize::from(!said.is_empty()), "{end:?} {range} {found:?}");
            assert!(found.iter().all(|text| text.ends_with(&format!(" range: {said}"))), "{end:?} {range} {found:?}");
        }
    }
    // The same for its last column, in whose place two others are now.
    let columns = |last: &[(&str, u32)], range: &str| {
        let text = |at: String, text: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#);
        let row = |r: u32| {
            let named = |(col, (name, n)): (char, &(&str, u32))| match r {
                1 => text(format!("{col}1"), name),
                _ => format!(r#"<c r="{col}{r}"><v>{}</v></c>"#, r * n),
            };
            let figures: String = ('B'..).zip([("Qty", 17)].iter().chain(last)).map(named).collect();
            format!(r#"<row r="{r}">{}{figures}</row>"#, text(format!("A{r}"), &format!("line {r}")))
        };
        let part = table_part("Sales", range, &["line 1", "Qty"], "", STRIPED);
        let book = xldif_fixtures::raw::RawBook::new().sheet("Data", &(1..9).map(row).collect::<String>());
        let book = book.sheet_rel("table", "../tables/table1.xml").part("xl/tables/table1.xml", part.as_bytes());
        read_bytes(book.build()).unwrap()
    };
    let base = columns(&[("Amount", 1_000)], "A1:C8");
    let two = [("Weight", 77), ("Price", 9)];
    assert_eq!(table_changes(&base, &columns(&two, "A1:C8")), [""; 0]);
    let other = columns(&two, "A1:B8");
    assert_eq!(table_changes(&base, &other), ["changed A1:C8→A1:B8 range: A1:C8 → A1:B8"]);
    assert_eq!(table_changes(&other, &base), ["changed A1:B8→A1:C8 range: A1:B8 → A1:C8"]);
    // None of its rows is left, and one of its name covers the next ones.
    let base = book(&["Item", "cash", "stock", "Name", "land", "plant"], "A1:C3");
    let other = book(&["Name", "land", "plant"], "A1:C3");
    assert_eq!(table_changes(&base, &other), ["changed A1:C3→A1:C3 range: A1:C3 (gone) → A1:C3"]);
    assert_eq!(table_changes(&other, &base), ["changed A1:C3→A1:C3 range: A4:C6 → A1:C3"]);
    // On blank rows that only its side has.
    let base = book(&["one", "", "", "two", "three"], "A2:C3");
    let other = book(&["one", "two", "", "", "three"], "A3:C4");
    assert_eq!(table_changes(&base, &other), ["changed A2:C3→A3:C4 range: A2:C3 (gone) → A3:C4"]);
    // On blank rows only.
    let [small, large] = ["A5:C7", "A5:C8"].map(|range| book(&["note"], range));
    assert_eq!(table_changes(&small, &large), ["changed A5:C7→A5:C8 range: A5:C7 → A5:C8"]);
    assert_eq!(table_changes(&large, &small), ["changed A5:C8→A5:C7 range: A5:C8 → A5:C7"]);
}

/// A column's formula that was left as it was reads another table's cells, and
/// one that lost a reference to a deleted row was not edited.
#[test]
fn a_columns_formula_that_reads_something_else_is_listed() {
    let table = |name: &str, formula: &str| {
        table_part(name, "A1:C5", &["Item", "Qty", &format!("Amount|={formula}")], "", STRIPED)
    };
    let book = |lines: &[&str], name: &str, formula: &str| tabled(lines, &[table(name, formula)], "");
    let base = book(&TABLE_LINES, "Sales", "Sales[[#This Row],[Qty]]*3");
    let renamed = book(&TABLE_LINES, "Costs", "Costs[[#This Row],[Qty]]*3");
    assert_eq!(table_changes(&base, &renamed), ["changed A1:C5→A1:C5 name: Sales → Costs"]);
    let left = book(&TABLE_LINES, "Costs", "Sales[[#This Row],[Qty]]*3");
    let said = "columns: Amount = Sales[[#This Row],[Qty]]*3 → Amount = Sales[[#This Row],[Qty]]*3";
    let expected = "(expected Amount = Costs[[#This Row],[Qty]]*3)";
    assert_eq!(table_changes(&base, &left), [format!("changed A1:C5→A1:C5 name: Sales → Costs {said} {expected}")]);
    // A program other than Excel may write it otherwise, which says nothing.
    let [base, other] = ["Amount|=b2*3", "Total|=b2*3"]
        .map(|amount| tabled(&TABLE_LINES, &[table_part("Sales", "A1:C5", &["Item", "Qty", amount], "", STRIPED)], ""));
    assert_eq!(table_changes(&base, &other), ["changed A1:C5→A1:C5 columns: Amount = b2*3 → Total = b2*3"]);
    // The last line had the rate.
    let base = book(&TABLE_LINES, "Sales", "B2*$B$8");
    let lost = book(&TABLE_LINES[..7], "Sales", "B2*#REF!");
    let said = "columns: Amount = B2*$B$8 → Amount = B2*#REF! (expected Amount = B2*#REF!)";
    assert_eq!(table_changes(&base, &lost), [format!("changed A1:C5→A1:C5 {said}")]);
    assert_eq!(table_changes(&lost, &base), ["changed A1:C5→A1:C5 columns: Amount = B2*#REF! → Amount = B2*$B$8"]);
    // It is still there, a row further down.
    let lines: Vec<&str> = ["note"].into_iter().chain(TABLE_LINES).collect();
    let part = table_part("Sales", "A2:C6", &["Item", "Qty", "Amount|=B3*#REF!"], "", STRIPED);
    let said = "columns: Amount = B2*$B$8 → Amount = B3*#REF! (expected Amount = B3*$B$9)";
    assert_eq!(table_changes(&base, &tabled(&lines, &[part], "")), [format!("changed A1:C5→A2:C6 {said}")]);
    // Another sheet's first row had it, and that sheet is still named.
    let on_sheet = |rates: &str, formula: &str| {
        let book = xldif_fixtures::raw::RawBook::new().sheet("Data", &labelled(&TABLE_LINES));
        let part = table("Sales", formula);
        let book = book.sheet_rel("table", "../tables/table1.xml").part("xl/tables/table1.xml", part.as_bytes());
        read_bytes(book.sheet("Rates", &labelled(&rates.split(' ').collect::<Vec<_>>())).build()).unwrap()
    };
    let base = on_sheet("low mid high top", "B2*Rates!$B$1");
    let lost = on_sheet("mid high top", "B2*Rates!#REF!");
    let said = "columns: Amount = B2*Rates!$B$1 → Amount = B2*Rates!#REF! (expected Amount = B2*Rates!#REF!)";
    assert_eq!(table_changes(&base, &lost), [format!("changed A1:C5→A1:C5 {said}")]);
    let said = "columns: Amount = B2*Rates!#REF! → Amount = B2*Rates!$B$1";
    assert_eq!(table_changes(&lost, &base), [format!("changed A1:C5→A1:C5 {said}")]);
}

#[test]
fn formulas_read_a_renamed_table_under_its_new_name() {
    let table = |name: &str, range: &str| table_part(name, range, &["Item", "Qty", "Amount"], "", STRIPED);
    let base = tabled(&TABLE_LINES, &[table("Sales", "A1:C5")], "SUM(Sales[Amount])");
    let summary = |other: &xldif::model::Workbook| {
        let s = compare("a", &base, "b", other, CompareOptions::default()).summary;
        (s.formula, s.formulas_adjusted, s.objects)
    };
    // A row was inserted above, and it goes on two rows less.
    let lines = ["note", "Item", "cash", "stock", "land", "plant", "", "loans", "tax"];
    for range in ["A2:C6", "A2:C4"] {
        let other = tabled(&lines, &[table("Costs", range)], "SUM(Costs[Amount])");
        assert_eq!(summary(&other), (0, 1, 1), "{range}");
        assert!(table_changes(&base, &other)[0].contains(" name: Sales → Costs"));
    }
    // However it names the table; a text, a function, and the table of another
    // workbook keep their names.
    for formula in [
        "SUM(Sales)",
        "SUM(sales[Amount])",
        "SUM(Sales[[#Totals],[Amount]])",
        "SUM(Sales[[#This Row],[Qty]:[Amount]])",
        "SUM(Sales[It'[em]*2)",
        "COUNT(Sales[],\"Sales\",Sales(1))",
        "SUM(Sales[Amount])+[1]!Sales[Amount]+[1]!Sales",
        "SUM([0]!Sales[Amount])+[0]!Sales(1)",
    ] {
        let base = tabled(&TABLE_LINES, &[table("Sales", "A1:C5")], formula);
        let renamed = formula.replacen("Sales", "Costs", 1).replacen("sales", "Costs", 1);
        let other = tabled(&TABLE_LINES, &[table("Costs", "A1:C5")], &renamed);
        let s = compare("a", &base, "b", &other, CompareOptions::default()).summary;
        assert_eq!((s.formula, s.formulas_adjusted, s.objects), (0, 1, 1), "{formula}");
    }
    // The formula was not adjusted, or names another column.
    for formula in ["SUM(Sales[Amount])", "SUM(Costs[Qty])"] {
        let other = tabled(&TABLE_LINES, &[table("Costs", "A1:C5")], formula);
        assert_eq!(summary(&other), (1, 0, 2), "{formula}");
    }
    // It is still there on another place, and the one on its cells is new.
    let other = tabled(&TABLE_LINES, &[table("Costs", "A1:C5"), table("SALES", "E1:G5")], "SUM(Costs[Amount])");
    assert_eq!(summary(&other), (1, 0, 3));
    // A table elsewhere on the sheet is another one.
    let other = tabled(&TABLE_LINES, &[table("Costs", "A7:C8")], "SUM(Costs[Amount])");
    assert_eq!(table_changes(&base, &other), ["onlyBase A1:C5→-", "onlyOther -→A7:C8"]);
    // So is one on fewer than half its cells.
    let other = tabled(&TABLE_LINES, &[table("Costs", "A4:C8")], "SUM(Costs[Amount])");
    assert_eq!(table_changes(&base, &other), ["onlyBase A1:C5→-", "onlyOther -→A4:C8"]);
    let other = tabled(&TABLE_LINES, &[table("Costs", "A3:C7")], "SUM(Costs[Amount])");
    assert_eq!(table_changes(&base, &other), ["changed A1:C5→A3:C7 name: Sales → Costs range: A1:C5 → A3:C7"]);
    let other = tabled(&TABLE_LINES, &[table("Costs", "C1:E5")], "SUM(Costs[Amount])");
    assert_eq!(table_changes(&base, &other), ["onlyBase A1:C5→-", "onlyOther -→C1:E5"]);
    let other = tabled(&TABLE_LINES, &[table("Costs", "C1:D5")], "SUM(Costs[Amount])");
    assert!(table_changes(&base, &other)[0].starts_with("changed A1:C5→C1:D5 name: Sales → Costs"));
    // Of two on cells it had, the one with more of them. What is no table's
    // name is left as it is.
    let both = [table("Rest", "A1:C2"), table("Costs", "A3:C5")];
    let other = tabled(&TABLE_LINES, &both, "SUM(Costs[Amount])");
    assert_eq!(summary(&other), (0, 1, 2));
}

/// Rows that say nothing but which table they add up are told apart by its name.
#[test]
fn rows_that_read_renamed_tables_stay_paired() {
    let book = |year: &str, first: u32| {
        let mut book = xldif_fixtures::raw::RawBook::new().sheet("Data", &labelled(&TABLE_LINES));
        let mut sums = String::new();
        for (n, (month, range)) in (1..).zip([("Jan", "A1:C2"), ("Feb", "A3:C4"), ("Mar", "A7:C8")]) {
            let part = table_part(&format!("{month}{year}"), range, &["Item", "Qty", "Amount"], "", STRIPED);
            let path = format!("tables/table{n}.xml");
            book = book.sheet_rel("table", &format!("../{path}")).part(&format!("xl/{path}"), part.as_bytes());
            let value = first + n;
            let cell = format!(r#"<c r="A{n}"><f>SUM({month}{year}[Amount])</f><v>{value}</v></c>"#);
            sums.extend([format!(r#"<row r="{n}">"#), cell, "</row>".into()]);
        }
        read_bytes(book.sheet("Sums", &sums).build()).unwrap()
    };
    let s = compare("a", &book("", 0), "b", &book("24", 10), CompareOptions::default()).summary;
    assert_eq!((s.rows_only_base, s.rows_only_other, s.formula, s.formulas_adjusted, s.objects), (0, 0, 0, 3, 3));
}

/// Excel lets no two tables share a cell. A file with many that do would take
/// memory for each two of them.
#[test]
fn tables_that_all_share_their_cells_are_not_looked_at_by_twos() {
    let changes = |count: usize| {
        let book = |name: &str| {
            let names = (0..count).map(|n| table_part(&format!("{name}{n}"), "A1:C5", &["Item"], "", ""));
            tabled(&TABLE_LINES, &names.collect::<Vec<_>>(), "")
        };
        let found = table_changes(&book("Sales"), &book("Costs"));
        (found.len(), found.iter().filter(|text| text.contains("name: ")).count())
    };
    assert_eq!(changes(20), (20, 20));
    assert_eq!(changes(260), (520, 0));
}

#[test]
fn a_formula_that_names_a_renamed_column_is_listed() {
    // What a column was called before is not looked for, so xldif cannot tell
    // that Excel adjusted the formula.
    let book = |amount: &str| {
        let table = table_part("Sales", "A1:C5", &["Item", "Qty", amount], "", STRIPED);
        tabled(&TABLE_LINES, &[table], &format!("SUM(Sales[{amount}])"))
    };
    let c = compare("a", &book("Amount"), "b", &book("Total"), CompareOptions::default());
    assert_eq!((c.summary.formula, c.summary.formulas_adjusted), (1, 0));
    assert_eq!(table_changes(&book("Amount"), &book("Total")).len(), 1);
}

#[test]
fn rows_of_formulas_into_a_renamed_table_pair() {
    // Rows without labels, each a formula into the table, and a row inserted.
    // If the table's new name made each formula another one, the figure alone
    // would be too little to pair a row.
    let book = |name: &str, inserted: bool| {
        let row = |(r, k): (u32, u32)| {
            let formula = format!("SUM({name}[Amount])*{k}+{k}");
            format!(r#"<row r="{r}"><c r="A{r}"><f>{formula}</f><v>{}</v></c></row>"#, k * 10)
        };
        let mut lines: Vec<u32> = (1..=12).collect();
        if inserted {
            lines.insert(4, 99);
        }
        let rows: String = (1..).zip(lines).map(row).collect();
        let table = table_part(name, "A1:C5", &["Item", "Qty", "Amount"], "", STRIPED);
        let book = xldif_fixtures::raw::RawBook::new().sheet("Data", &labelled(&TABLE_LINES));
        let book = book.sheet_rel("table", "../tables/table1.xml").part("xl/tables/table1.xml", table.as_bytes());
        read_bytes(book.sheet("Pull", &rows).build()).unwrap()
    };
    let c = compare("a", &book("Sales", false), "b", &book("Costs", true), CompareOptions::default());
    assert_eq!((c.summary.rows_only_base, c.summary.rows_only_other), (0, 1), "{:?}", c.summary);
    assert_eq!((c.summary.formula, c.summary.formulas_adjusted, c.summary.value), (0, 12, 0));
}

#[test]
fn a_table_that_moved_to_another_sheet_is_one_removed_and_one_added() {
    let book = |on: usize| {
        let table = table_part("Sales", "A1:C5", &["Item", "Qty", "Amount"], "", STRIPED);
        let sheets = ["First", "Second"].into_iter().enumerate();
        let book = sheets.fold(xldif_fixtures::raw::RawBook::new(), |book, (n, name)| {
            let book = book.sheet(name, &labelled(&TABLE_LINES));
            if n == on { book.sheet_rel("table", "../tables/table1.xml") } else { book }
        });
        let sum = r#"<row r="1"><c r="A1"><f>SUM(Sales[Amount])</f><v>1</v></c></row>"#;
        read_bytes(book.part("xl/tables/table1.xml", table.as_bytes()).sheet("Sums", sum).build()).unwrap()
    };
    let c = compare("a", &book(0), "b", &book(1), CompareOptions::default());
    let found: Vec<_> = of_kind(&c, Kind::Table).iter().map(|c| (c.id.as_str(), c.status)).collect();
    assert_eq!(found, [("s0:table:A1:C5:-", Status::OnlyBase), ("s1:table:-:A1:C5", Status::OnlyOther)]);
    // The formula names a table that is still there.
    assert_eq!((c.summary.formula, c.summary.objects), (0, 2));
}

#[test]
fn tables_are_read_from_parts_that_say_less() {
    let read = |table: &str| {
        let book = xldif_fixtures::raw::RawBook::new().sheet("Data", &labelled(&TABLE_LINES));
        let book = book.sheet_rel("table", "../tables/table1.xml").part("xl/tables/table1.xml", table.as_bytes());
        read_bytes(book.build())
    };
    let main = xldif_fixtures::raw::MAIN_NS;
    let book = read(&format!(r#"<table xmlns="{main}" name="T" ref="A1:B3"/>"#)).unwrap();
    let table = &book.sheets[0].tables[0];
    assert_eq!((table.name.as_str(), table.header_row, table.totals_row), ("T", true, false));
    assert_eq!((table.columns.len(), table.style.as_str()), (0, "none"));
    assert!(book.warnings.is_empty(), "{:?}", book.warnings);
    // One without a name or a range is left out, and that is said.
    for said in [r#"name="T""#, r#"ref="A1:B3""#, r#"name="" ref="A1:B3""#, r#"name="T" ref="A1:""#] {
        let book = read(&format!(r#"<table xmlns="{main}" {said}/>"#)).unwrap();
        assert!(book.sheets[0].tables.is_empty(), "{said}");
        let named: Vec<_> = book.warnings.iter().map(|w| (w.code, w.message.as_str())).collect();
        assert!(matches!(&named[..], [("not_compared", message)] if message.ends_with(": tables (1)")), "{named:?}");
    }
    // Of two with one name the first is read.
    let table = |name: &str, range: &str| table_part(name, range, &["Item"], "", "");
    let twice = tabled(&TABLE_LINES, &[table("Sales", "A1:A3"), table("sales", "A5:A8")], "");
    assert_eq!(twice.sheets[0].tables.len(), 1);
    let warnings: Vec<_> = twice.warnings.iter().map(|w| (w.code, w.message.as_str())).collect();
    assert!(
        matches!(&warnings[..], [("duplicate_entry", message)] if message.ends_with(": tables (1)")),
        "{warnings:?}"
    );
    assert!(table_changes(&twice, &twice).is_empty());
}
