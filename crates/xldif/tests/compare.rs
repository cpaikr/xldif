//! Content-aligned comparison against synthetic workbooks: each alignment
//! case in PLAN.md gives exactly the expected changes.
#![allow(clippy::format_collect, clippy::format_push_string)]

use xldif::cellref::col_name;
use xldif::diff::{
    AlignMode, Change, CompareOptions, Comparison, Filter, Kind, Listing, SheetComparison, Status, compare,
};
use xldif::read_bytes;
use xldif_fixtures::{Workbook, formula, grid_book};

type Grid<'a> = &'a [&'a [&'a str]];

const BS: Grid = &[
    &["Statement of financial position"],
    &["Account", "2025", "2024"],
    &["Cash", "100", "90"],
    &["Receivables", "200", "180"],
    &["Inventory", "300", "310"],
    &["Total", "600", "580"],
];

fn run(base: &[(&str, Grid)], other: &[(&str, Grid)], options: CompareOptions) -> Comparison {
    let (b, o) = (read_bytes(grid_book(base)).unwrap(), read_bytes(grid_book(other)).unwrap());
    compare("base.xlsx", &b, "other.xlsx", &o, options)
}

fn content(base: &[(&str, Grid)], other: &[(&str, Grid)]) -> Comparison {
    run(base, other, CompareOptions::default())
}

fn sheet<'a>(c: &'a Comparison, name: &str) -> &'a SheetComparison {
    c.sheets.iter().find(|s| s.base.as_deref() == Some(name) || s.other.as_deref() == Some(name)).unwrap()
}

/// `kind status base→other` for each change, in order.
fn brief(s: &SheetComparison) -> Vec<String> {
    s.changes.iter().map(describe).collect()
}

fn describe(c: &Change) -> String {
    let r = |l: &Option<xldif::diff::Location>| {
        l.as_ref()
            .and_then(|l| l.cell().or_else(|| l.row().map(|r| r.to_string())).or_else(|| l.column()))
            .unwrap_or_else(|| "-".into())
    };
    format!("{} {:?} {}→{}", c.kind.as_str(), c.status, r(&c.base), r(&c.other))
}

#[test]
fn a_workbook_compared_with_itself_has_no_changes() {
    let c = content(&[("BS", BS), ("Notes", BS)], &[("BS", BS), ("Notes", BS)]);
    assert!(c.sheets.iter().all(|s| s.status == Status::Same && s.changes.is_empty()));
    assert_eq!(c.summary, xldif::diff::Summary::default());
    assert_eq!(sheet(&c, "BS").alignment.as_ref().unwrap().rows, [[1, 1, 6]]);
}

#[test]
fn an_inserted_row_is_one_change() {
    let other: Grid = &[BS[0], BS[1], BS[2], BS[3], &["Prepaid", "50", "40"], BS[4], &["Total", "650", "620"]];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    let s = sheet(&c, "BS");
    assert_eq!(brief(s), ["row OnlyOther -→5", "value Changed B6→B7", "value Changed C6→C7"]);
    let total = &s.changes[1];
    assert_eq!(total.delta, Some(50.0));
    assert_eq!(s.alignment.as_ref().unwrap().rows, [[1, 1, 4], [5, 6, 2]]);
}

#[test]
fn a_deleted_row_mirrors_an_inserted_one() {
    let other: Grid = &[BS[0], BS[1], BS[2], BS[4], BS[5]];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    assert_eq!(brief(sheet(&c, "BS")), ["row OnlyBase 4→-"]);
    let back = content(&[("BS", other)], &[("BS", BS)]);
    assert_eq!(brief(sheet(&back, "BS")), ["row OnlyOther -→4"]);
}

#[test]
fn an_inserted_column_and_inserted_rows_together() {
    // A new 2026 column, and a row added at the top of the table.
    let other: Grid = &[
        &["Statement of financial position"],
        &["Unaudited draft"],
        &["Account", "2026", "2025", "2024"],
        &["Cash", "120", "100", "90"],
        &["Receivables", "210", "200", "180"],
        &["Inventory", "330", "300", "310"],
        &["Total", "660", "600", "580"],
    ];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    assert_eq!(brief(sheet(&c, "BS")), ["column OnlyOther -→B", "row OnlyOther -→2"]);
}

#[test]
fn a_moved_row_is_one_move() {
    let other: Grid = &[BS[0], BS[1], BS[3], BS[4], BS[2], BS[5]];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    let s = sheet(&c, "BS");
    assert_eq!(brief(s), ["row Moved 3→5"]);
    assert_eq!(s.alignment.as_ref().unwrap().row_moves, [[3, 5, 1]]);
    assert_eq!(c.summary.rows_moved, 1);
}

#[test]
fn a_row_that_moved_says_which_of_its_figures_changed() {
    let other: Grid = &[BS[0], BS[1], BS[3], BS[4], &["Cash", "110", "90"], BS[5]];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    assert_eq!(brief(sheet(&c, "BS")), ["row Moved 3→5", "value Changed B3→B5"]);
    let back = content(&[("BS", other)], &[("BS", BS)]);
    assert_eq!(brief(sheet(&back, "BS")), ["row Moved 5→3", "value Changed B5→B3"]);
    // A formula of the row that reads one that stayed changes its form.
    let share = |r: u32| format!("=B{r}/B$6|0.4");
    let (was, is) = (share(3), share(5));
    let (was, is): (&[&str], &[&str]) = (&["Cash", "100", &was], &["Cash", "100", &is]);
    let base: Grid = &[BS[0], BS[1], was, BS[3], BS[4], BS[5]];
    let other: Grid = &[BS[0], BS[1], BS[3], BS[4], is, BS[5]];
    let c = content(&[("BS", base)], &[("BS", other)]);
    assert_eq!(brief(sheet(&c, "BS")), ["row Moved 3→5"]);
}

#[test]
fn a_column_that_moved_with_a_figure_changed_keeps_the_rows_paired() {
    // 2023 went to the front, a line was added, and one figure of 2023 was
    // corrected. The rows have no labels: only their figures pair them.
    let base: Grid = &[
        &["2025", "2024", "2023"],
        &["100", "90", "80"],
        &["200", "180", "160"],
        &["300", "310", "320"],
        &["600", "580", "560"],
    ];
    let other: Grid = &[
        &["2023", "2025", "2024"],
        &["80", "100", "90"],
        &["165", "200", "180"],
        &["7", "8", "9"],
        &["320", "300", "310"],
        &["560", "600", "580"],
    ];
    let c = content(&[("S", base)], &[("S", other)]);
    assert_eq!(brief(sheet(&c, "S")), ["column Moved C→A", "value Changed C3→A3", "row OnlyOther -→4"]);
}

#[test]
fn a_remark_or_a_heading_put_elsewhere_moves_no_line() {
    let changes = |base: Grid, other: Grid| brief(sheet(&content(&[("S", base)], &[("S", other)]), "S"));
    // The leftmost text of a line is its name, as a rule. Here it is a remark.
    let first: Grid = &[&["45001", "120", "check"], &["45002", "340"], &["45003", "560"], &["45004", "780"]];
    let third: Grid = &[&["45001", "120"], &["45002", "340"], &["45003", "560", "check"], &["45004", "780"]];
    assert_eq!(changes(first, third), ["value OnlyBase C1→C1", "value OnlyOther C3→C3"]);
    // A category, which goes to the next line.
    let lines = |categories: [&'static str; 4]| {
        let figures = [["45001", "120"], ["45002", "340"], ["45003", "560"], ["45004", "780"]];
        std::array::from_fn::<_, 4, _>(|n| [figures[n][0], categories[n], figures[n][1]])
    };
    let (base, other) = (lines(["Meals", "Rent", "Meals", "Meals"]), lines(["Meals", "Meals", "Rent", "Meals"]));
    let (base, other) = (base.each_ref().map(|r| &r[..]), other.each_ref().map(|r| &r[..]));
    assert_eq!(changes(&base, &other), ["value Changed B2→B2", "value Changed B3→B3"]);
    // Two headings that were typed the wrong way round.
    let figures: [&[&str]; 3] = [&["Cash", "100", "90"], &["Loans", "200", "180"], &["Stock", "300", "310"]];
    let headed = |head| [&[head][..], &figures].concat();
    let (base, other) = (headed(&["Account", "Current", "Prior"]), headed(&["Account", "Prior", "Current"]));
    assert_eq!(changes(&base, &other), ["value Changed B1→B1", "value Changed C1→C1"]);
}

#[test]
fn what_lies_between_two_that_swap_places_has_not_moved() {
    let rows: Grid = &[BS[0], BS[1], BS[4], BS[3], BS[2], BS[5]];
    let c = content(&[("BS", BS)], &[("BS", rows)]);
    assert_eq!(brief(sheet(&c, "BS")), ["row Moved 5→3", "row Moved 3→5"]);
    let base: Grid = &[&["", "2025", "2024", "2023"], &["Cash", "100", "90", "80"], &["Loans", "200", "180", "160"]];
    let other: Grid = &[&["", "2023", "2024", "2025"], &["Cash", "80", "90", "100"], &["Loans", "160", "180", "200"]];
    let c = content(&[("S", base)], &[("S", other)]);
    assert_eq!(brief(sheet(&c, "S")), ["column Moved D→B", "column Moved B→D"]);
    let tax: Grid = &[&["due", "7"], &["paid", "6"]];
    let c = content(&[("BS", BS), ("Loans", base), ("Tax", tax)], &[("Tax", tax), ("Loans", base), ("BS", BS)]);
    let mut moved: Vec<&str> = c.sheets.iter().filter(|s| s.moved).filter_map(|s| s.base.as_deref()).collect();
    moved.sort_unstable();
    assert_eq!(moved, ["BS", "Tax"]);
}

#[test]
fn blank_spacer_rows_are_not_changes() {
    let other: Grid = &[BS[0], &[], BS[1], &[], BS[2], BS[3], BS[4], &[], &[], BS[5]];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    assert!(sheet(&c, "BS").changes.is_empty());
}

#[test]
fn renumbered_and_respaced_labels_still_pair() {
    let base: Grid = &[&["Account", "2025"], &["Ⅰ. 유동자산", "100"], &["(1) 당좌자산", "60"], &["자 산 총 계", "100"]];
    let other: Grid = &[&["Account", "2025"], &["1. 유동자산", "110"], &["당좌자산", "70"], &["자산총계", "110"]];
    let c = content(&[("S", base)], &[("S", other)]);
    // The rows pair, so each edited label is one value change next to its
    // amount, not a deleted and an inserted row.
    let expected: Vec<String> =
        (2..=4).flat_map(|r| [format!("value Changed A{r}→A{r}"), format!("value Changed B{r}→B{r}")]).collect();
    assert_eq!(brief(sheet(&c, "S")), expected);
    assert_eq!(sheet(&c, "S").alignment.as_ref().unwrap().rows, [[1, 1, 4]]);
}

#[test]
fn a_relabelled_row_with_the_same_layout_is_a_value_change() {
    let base: Grid = &[&["Account", "2025"], &["Cash", "1"], &["Net profit"], &["Total", "9"]];
    let other: Grid = &[&["Account", "2025"], &["Cash", "1"], &["Net loss"], &["Total", "9"]];
    let c = content(&[("S", base)], &[("S", other)]);
    assert_eq!(brief(sheet(&c, "S")), ["value Changed A3→A3"]);
}

#[test]
fn sheets_pair_by_name_then_by_content() {
    let notes: Grid = &[&["Note 1"], &["Policy", "text that stays the same"], &["Rate", "0.05"]];
    let c = content(
        &[("BS", BS), ("Notes", notes), ("Old", &[&["gone"]])],
        &[("Notes 2025", notes), ("BS", BS), ("New", &[&["fresh"]])],
    );
    let renamed = sheet(&c, "Notes");
    assert!(renamed.renamed && renamed.changes.is_empty());
    assert_eq!(renamed.other.as_deref(), Some("Notes 2025"));
    assert_eq!(sheet(&c, "Old").status, Status::OnlyBase);
    assert_eq!(sheet(&c, "New").status, Status::OnlyOther);
    // BS moved from first to second place relative to Notes.
    assert_eq!(c.sheets.iter().filter(|s| s.moved).count(), 1);
    assert_eq!((c.summary.sheets_renamed, c.summary.sheets_only_base, c.summary.sheets_only_other), (1, 1, 1));

    // The report lists them in the later workbook's order and numbers, a
    // removed sheet after the one it followed, and its stepper names what
    // happened to a sheet with nothing inside to step through.
    let b = read_bytes(grid_book(&[("BS", BS), ("Notes", notes), ("Old", &[&["gone"]])])).unwrap();
    let o = read_bytes(grid_book(&[("Notes 2025", notes), ("BS", BS), ("New", &[&["fresh"]])])).unwrap();
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], false);
    let nav = html.split_once("<nav").unwrap().1.split_once("</nav>").unwrap().0;
    let listed: Vec<&str> =
        nav.split("<span class=\"t\">").skip(1).map(|rest| rest.split_once('<').unwrap().0).collect();
    assert_eq!(listed, ["Notes → Notes 2025", "Old", "BS", "New"]);
    assert!(nav.contains("<span class=\"no\">이전 3</span><span class=\"t\">Old</span>"));
    let words: Vec<&str> = html.split(" data-w=\"").skip(1).map(|rest| rest.split_once('"').unwrap().0).collect();
    assert_eq!(words, ["이름 변경", "시트 삭제", "시트 이동", "시트 추가"]);
}

/// Half of what the two hold together has to be on both, so a sheet that was
/// renamed may have grown by as much again and no more.
#[test]
fn a_sheet_that_was_renamed_and_edited_is_still_that_sheet() {
    let lines: Vec<[String; 2]> = (0..18).map(|n| [format!("line {n}"), format!("{}", 100 + n)]).collect();
    let rows: Vec<Vec<&str>> = lines.iter().map(|line| line.iter().map(String::as_str).collect()).collect();
    let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
    for (longer, same) in [(12, true), (18, false)] {
        for swapped in [false, true] {
            let (short, long): (Grid, Grid) = (&rows[..8], &rows[..longer]);
            let (base, other) = if swapped { (long, short) } else { (short, long) };
            let s = content(&[("BS", BS), ("Loans", base)], &[("BS", BS), ("Borrowings", other)]).summary;
            let sheets = (s.sheets_renamed, s.sheets_only_base, s.sheets_only_other);
            assert_eq!(sheets, if same { (1, 0, 0) } else { (0, 1, 1) }, "{longer}");
            assert_eq!(s.rows_only_base + s.rows_only_other, if same { 4 } else { 0 });
        }
    }
}

#[test]
fn a_sheet_renamed_only_in_case_pairs_by_name() {
    // Nothing in it is as it was, so its content would not pair it.
    let book = |rates: &str, value: u32| {
        let cell = format!(r#"<row r="1"><c r="A1"><v>{value}</v></c></row>"#);
        let reads = format!(r#"<row r="1"><c r="A1"><f>{rates}!A1*0</f><v>0</v></c></row>"#);
        let book = xldif_fixtures::raw::RawBook::new().sheet(rates, &cell).sheet("Calc", &reads);
        read_bytes(book.build()).unwrap()
    };
    let c = compare("a", &book("Rates", 1), "b", &book("RATES", 2), CompareOptions::default());
    let rates = sheet(&c, "Rates");
    assert_eq!((rates.other.as_deref(), rates.renamed, rates.status), (Some("RATES"), true, Status::Changed));
    assert_eq!((c.summary.sheets_renamed, c.summary.sheets_only_base, c.summary.sheets_only_other), (1, 0, 0));
    // A formula follows it, as Excel's does.
    assert_eq!(sheet(&c, "Calc").status, Status::Same);
}

/// A `<sheet>` entry needs no part, so a small file can list any number.
#[test]
fn many_sheets_pair_without_a_look_at_each_pair() {
    let book = |name: &str| {
        let entries: String = (0..60_000).map(|i| format!(r#"<sheet name="{name}{i}" r:id="none"/>"#)).collect();
        let entries = format!("<sheets>{entries}</sheets>");
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet("First", "").workbook_after(&entries).build()).unwrap()
    };
    let (base, other) = (book("a"), book("b"));
    let c = compare("a", &base, "a", &base, CompareOptions::default());
    assert_eq!((c.sheets.len(), c.summary), (60_001, xldif::diff::Summary::default()));
    let c = compare("a", &base, "b", &other, CompareOptions::default());
    assert_eq!((c.summary.sheets_only_base, c.summary.sheets_only_other), (60_000, 60_000));
}

#[test]
fn renamed_sheets_are_looked_for_within_a_bound() {
    // `n` sheets of so many `values` under other names. They are the same on
    // both sides, but for `edited`: then the last value is another.
    let book = |n: usize, side: usize, values: usize, edited: bool| {
        let last = if edited { side + 2 } else { 2 };
        let row = format!("<row>{}<c><v>-{last}</v></c></row>", "<c><v>-1</v></c>".repeat(values - 1));
        let mut book = read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &row).build()).unwrap();
        let sheet = book.sheets.remove(0);
        book.sheets = (0..n)
            .map(|i| {
                let mut sheet = sheet.clone();
                sheet.name = format!("{side} {i}");
                sheet.rows[0].cells[0].value = xldif::model::Value::Number(i as f64);
                sheet
            })
            .collect();
        book
    };
    let run = |n: usize, values: [usize; 2], edited: bool| {
        let (base, other) = (book(n, 0, values[0], edited), book(n, 1, values[1], edited));
        let c = compare("a", &base, "b", &other, CompareOptions::default());
        let too_many = c.pair_warnings.iter().filter(|w| w.code == "alignment_fallback").count();
        (c.summary.sheets_renamed, c.summary.sheets_only_base, c.summary.sheets_only_other, too_many)
    };
    // Sheets with the same values pair however many there are.
    assert_eq!(run(2_500, [3, 3], false), (2_500, 0, 0, 0));
    assert_eq!(run(200, [3, 3], true), (200, 0, 0, 0));
    // Too many to compare each with each, for their number or their values.
    assert_eq!(run(2_500, [3, 3], true), (0, 2_500, 2_500, 1));
    assert_eq!(run(2_000, [101, 101], true), (0, 2_000, 2_000, 1));
    // No two of these are alike enough whatever they hold.
    assert_eq!(run(2_000, [101, 50], true), (0, 2_000, 2_000, 0));
}

#[test]
fn numbers_written_as_text_get_a_delta() {
    let base: Grid = &[&["Account", "Amount"], &["Cash", "1,000"]];
    let other: Grid = &[&["Account", "Amount"], &["Cash", "(1,500)"]];
    let c = content(&[("S", base)], &[("S", other)]);
    assert_eq!(sheet(&c, "S").changes[0].delta, Some(-2500.0));
}

#[test]
fn a_note_number_has_no_delta() {
    let base: Grid = &[&["Account", "Note"], &["Cash", "4,5"], &["Loans", "1. "]];
    let other: Grid = &[&["Account", "Note"], &["Cash", "4,6"], &["Loans", "2. "]];
    let c = content(&[("S", base)], &[("S", other)]);
    assert_eq!(sheet(&c, "S").changes.iter().map(|c| c.delta).collect::<Vec<_>>(), [None, None]);
}

#[test]
fn tolerance_and_position_mode() {
    let other: Grid = &[BS[0], BS[1], &["Cash", "100.004", "90"], BS[3], BS[4], BS[5]];
    let tolerant =
        run(&[("BS", BS)], &[("BS", other)], CompareOptions { tolerance: 0.01, ..CompareOptions::default() });
    assert!(sheet(&tolerant, "BS").changes.is_empty());

    let inserted: Grid = &[BS[0], BS[1], &["Prepaid", "1", "1"], BS[2], BS[3], BS[4], BS[5]];
    let positional = run(
        &[("BS", BS)],
        &[("BS", inserted)],
        CompareOptions { align: AlignMode::Position, ..CompareOptions::default() },
    );
    let s = sheet(&positional, "BS");
    assert_eq!(s.alignment.as_ref().unwrap().method, "position");
    assert!(s.changes.iter().all(|c| c.kind == Kind::Value) && s.changes.len() > 10);
}

#[test]
fn swapping_the_sides_mirrors_the_changes() {
    let other: Grid = &[BS[0], BS[1], BS[3], &["Prepaid", "50", "40"], BS[4], BS[2], &["Total", "650", "620"]];
    let ab = content(&[("BS", BS)], &[("BS", other)]);
    let ba = content(&[("BS", other)], &[("BS", BS)]);
    let flip = |s: &str| {
        let (kind_status, refs) = s.rsplit_once(' ').unwrap();
        let (b, o) = refs.split_once('→').unwrap();
        let kind_status =
            kind_status.replace("OnlyBase", "X").replace("OnlyOther", "OnlyBase").replace('X', "OnlyOther");
        format!("{kind_status} {o}→{b}")
    };
    let mut mirrored: Vec<String> = brief(sheet(&ba, "BS")).iter().map(|s| flip(s)).collect();
    let mut forward = brief(sheet(&ab, "BS"));
    mirrored.sort();
    forward.sort();
    assert_eq!(forward, mirrored);
}

/// Nothing on either sheet says which line is which: twelve labels in turn,
/// and every figure changed.
#[test]
fn a_sheet_too_large_to_align_fully_says_so() {
    let book = |lines: usize, shift: usize| {
        let ledger: Vec<[String; 2]> =
            (0..lines).map(|n| [format!("month {}", n % 12), (n + shift).to_string()]).collect();
        let ledger: Vec<Vec<&str>> = ledger.iter().map(|line| line.iter().map(String::as_str).collect()).collect();
        let mut ledger: Vec<&[&str]> = ledger.iter().map(Vec::as_slice).collect();
        if shift > 0 {
            ledger.insert(0, &["opening", "1"]);
        }
        read_bytes(grid_book(&[("Ledger", &ledger), ("BS", BS)])).unwrap()
    };
    let fell_back = |lines: usize| {
        let c = compare("a", &book(lines, 0), "b", &book(lines, 10_000), CompareOptions::default());
        let said = c.warnings.iter().filter(|w| w.code == "alignment_fallback");
        let said = said.map(|w| w.message.split(':').next().unwrap().to_owned()).collect::<Vec<_>>();
        let listed = serde_json::to_value(c.overview(&Filter { all: true, ..Filter::default() })).unwrap();
        (said, [0, 1].map(|n| listed["sheets"][n]["alignment"]["fellBack"].as_bool().unwrap()))
    };
    assert_eq!(fell_back(100), (vec![], [false, false]));
    assert_eq!(fell_back(1_200), (vec!["sheet \"Ledger\"".to_owned()], [true, false]));
}

#[test]
fn listing_filters_and_counts_what_it_leaves_out() {
    let other: Grid = &[BS[0], BS[1], &["Cash", "101", "91"], &["Receivables", "201", "181"], BS[4], BS[5]];
    let c = content(&[("BS", BS), ("Same", BS)], &[("BS", other), ("Same", BS)]);
    let listing = c.clone().list(&Filter { limit: Some(3), ..Filter::default() });
    assert_eq!(listing.listed, 3);
    assert_eq!(listing.omitted["BS"]["value"], 1);
    assert_eq!(listing.sheets.len(), 1, "same sheets are left out by default");
    let all = c.clone().list(&Filter { all: true, ..Filter::default() });
    assert_eq!(all.sheets.len(), 2);
    let rows_only = c.list(&Filter { kinds: vec![Kind::Row], ..Filter::default() });
    assert_eq!((rows_only.listed, rows_only.omitted["BS"]["value"]), (0, 4));
}

/// The figures a formula fills are more than those a person typed, and often
/// stand before them. They have a share of their own, after the typed ones.
#[test]
fn calculated_figures_do_not_crowd_typed_ones_out_of_a_limit() {
    let book = |shift: u32| {
        let line = |r: u32| {
            let qty = r + shift;
            format!(r#"<row r="{r}"><c r="A{r}"><f>B{r}*2</f><v>{}</v></c><c r="B{r}"><v>{qty}</v></c></row>"#, qty * 2)
        };
        let rows: String = (1..=6).map(line).collect();
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet("Sales", &rows).build()).unwrap()
    };
    let options = CompareOptions { align: AlignMode::Position, ..CompareOptions::default() };
    let c = compare("a", &book(0), "b", &book(100), options);
    let listed = |limit: usize| {
        let listing = c.clone().list(&Filter { limit: Some(limit), ..Filter::default() });
        listing.sheets[0].changes.iter().map(|c| c.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(listed(1), ["s0:value:B1:B1"]);
    assert_eq!(listed(4), ["s0:value:A1:A1", "s0:value:B1:B1", "s0:value:A2:A2", "s0:value:B2:B2"]);
}

#[test]
fn ids_are_stable_across_filters() {
    let other: Grid = &[BS[0], BS[1], &["Cash", "101", "90"], BS[3], BS[4], BS[5]];
    let c = content(&[("BS", BS)], &[("BS", other)]);
    assert_eq!(sheet(&c, "BS").changes[0].id, "s0:value:B3:B3");
}

#[test]
fn rows_without_values_still_match_themselves() {
    // A formula with no cached result, and a cell holding an empty string.
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Label</t></is></c></row>
        <row r="2"><c r="B2"><f>A1&amp;"x"</f></c></row>
        <row r="3"><c r="B3" t="inlineStr"><is><t></t></is></c></row>
        <row r="4"><c r="A4"><v>4</v></c></row>"#;
    let book = read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", rows).build()).unwrap();
    let c = compare("a", &book, "b", &book, CompareOptions::default());
    assert!(c.sheets[0].changes.is_empty(), "{:?}", c.sheets[0].changes);
}

#[test]
fn alignment_runs_stop_at_moved_rows() {
    let base: Grid =
        &[&["a", "1"], &["b", "2", "x"], &["c", "3"], &["d", "4"], &["e", "5"], &["f", "6", "", "y"], &["g", "7"]];
    let other: Grid =
        &[&["a", "1"], &["f", "6", "", "y"], &["c", "3"], &["d", "4"], &["e", "5"], &["b", "2", "x"], &["g", "7"]];
    let c = content(&[("S", base)], &[("S", other)]);
    let al = sheet(&c, "S").alignment.clone().unwrap();
    assert_eq!(al.row_moves, [[2, 6, 1], [6, 2, 1]]);
    // No run may cover rows 2 or 6, which moved elsewhere.
    for [b, o, len] in &al.rows {
        assert!(!(*b..b + len).any(|r| r == 2 || r == 6), "{:?}", al.rows);
        assert!(!(*o..o + len).any(|r| r == 2 || r == 6), "{:?}", al.rows);
    }
}

#[test]
fn sparse_sheets_compare_in_time_proportional_to_cells() {
    // A diagonal: every row and column populated, one cell each.
    let n = 3000;
    let rows: String = (1..=n)
        .map(|i| format!(r#"<row r="{i}"><c r="{}{i}"><v>{i}</v></c></row>"#, xldif::cellref::col_name(i)))
        .collect();
    let book = read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &rows).build()).unwrap();
    let start = std::time::Instant::now();
    let c = compare("a", &book, "b", &book, CompareOptions { align: AlignMode::Position, ..CompareOptions::default() });
    assert!(c.sheets[0].changes.is_empty());
    assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
}

#[test]
fn years_typed_as_text_are_headers() {
    let rows = |amount: &str| {
        format!(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Account</t></is></c><c r="B1" t="inlineStr"><is><t>2025</t></is></c></row>
               <row r="2"><c r="A2" t="inlineStr"><is><t>Cash</t></is></c><c r="B2"><v>{amount}</v></c></row>"#
        )
    };
    let (b, o) = (
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &rows("1")).build()).unwrap(),
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &rows("2")).build()).unwrap(),
    );
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    // The year heads the column, so the column pairs and the amount is one value change.
    assert_eq!(brief(&c.sheets[0]), ["value Changed B2→B2"]);
}

/// A sheet of numbers, numbers in a format ("46022 aaa"), text that is typed
/// like a number ("'2,025"), other text, and empty cells.
fn sheet_of(rows: &[Vec<String>]) -> xldif::model::Workbook {
    use xldif_fixtures::rust_xlsxwriter::{Format, Workbook};
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("S").unwrap();
    for (r, row) in (0u32..).zip(rows) {
        for (c, cell) in (0u16..).zip(row) {
            if let Some(text) = cell.strip_prefix('\'') {
                sheet.write_string(r, c, text).unwrap();
            } else if let Some((Ok(n), format)) = cell.split_once(' ').map(|(n, format)| (n.parse::<f64>(), format)) {
                sheet.write_number_with_format(r, c, n, &Format::new().set_num_format(format)).unwrap();
            } else if let Ok(n) = cell.parse::<f64>() {
                sheet.write_number(r, c, n).unwrap();
            } else if !cell.is_empty() {
                sheet.write_string(r, c, cell).unwrap();
            }
        }
    }
    read_bytes(book.save_to_buffer().unwrap()).unwrap()
}

/// Every figure of a schedule is another one in the other workbook, so only the
/// headings pair its columns: beside a remark that was put in before them, and
/// when one of them was deleted.
#[test]
fn headings_pair_the_columns_when_every_figure_changes() {
    let words = |text: &str| text.split('|').map(str::to_owned).collect::<Vec<String>>();
    let numbers = |from: u32, to: u32| (from..=to).map(|n| n.to_string()).collect::<Vec<String>>();
    let week = |format: &str| (46_022..46_029).map(|d| format!("{d} {format}")).collect::<Vec<String>>();
    let months = numbers(1, 12);
    let amounts = (1_000, 999_999, "");
    // Amounts from 1,900 to 2,100 look like years, typed as text also.
    let like_years = (1_900, 2_100, "");
    let like_years_as_text = (1_900, 2_100, "'");
    let cases = [
        // Years, also with a month, in any order and whatever is above.
        (vec![words("2025|2024|2023")], amounts),
        (vec![words("2023|2025|2024")], amounts),
        (vec![words("2023|2024|2025.06")], amounts),
        (vec![words("2025.03|2025.06|2025.09|2025.12")], amounts),
        (vec![numbers(202_501, 202_506)], amounts),
        (vec![words("500||"), words("2025|2024|2023")], amounts),
        (vec![words("46022 yyyy-mm-dd||"), words("46022 yyyy-mm-dd||"), words("2025|2024|2023")], amounts),
        (vec![words("당기|전기|전전기"), words("2025|2024|2023")], amounts),
        // The days of a week and their weekdays, which come back every week.
        (vec![week("yyyy-mm-dd"), week("aaa")], amounts),
        (vec![week("ddd"), week("yyyy-mm-dd")], amounts),
        (vec![words("1 aaa|2 aaa|3 aaa|4 aaa|5 aaa|6 aaa|7 aaa")], amounts),
        // Months and quarters.
        (vec![months.clone()], amounts),
        (vec![words("1|2|3|4")], amounts),
        (vec![words("2025|||||||||||"), months.clone()], amounts),
        (vec![words("1분기|||2분기|||3분기|||4분기||"), months.clone()], amounts),
        (vec![vec!["2025".to_owned(); 12], months.clone()], amounts),
        (vec![[words("2024"), months.clone()].concat()], amounts),
        (vec![[months.clone(), words("2025")].concat()], amounts),
        // Figures that look like years or months.
        (vec![months], like_years),
        (vec![words("당기|전기")], like_years),
        (vec![words("당기|전기")], like_years_as_text),
        (vec![words("2025|2024|2023")], like_years),
        (vec![words("취득|처분")], (2_015, 2_025, "")),
        (vec![words("수량|단가|재고")], (1, 10, "")),
    ];
    let mut state = 1u64;
    let mut random = |from: u64, to: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        from + (state >> 33) % (to - from + 1)
    };
    for (headings, (from, to, typed)) in cases {
        let columns = headings[0].len();
        let mut table = || {
            let mut rows: Vec<Vec<String>> = headings.iter().map(|row| [words(""), row.clone()].concat()).collect();
            for name in ["매출", "원가", "급여", "임차료", "감가상각비", "지급수수료", "복리후생비"]
            {
                let figures = (0..columns).map(|_| {
                    let n = random(from, to).to_string();
                    if typed.is_empty() { n } else { format!("{typed}{},{}", &n[..1], &n[1..]) }
                });
                rows.push([name.to_owned()].into_iter().chain(figures).collect());
            }
            rows
        };
        let pairs = |base: &[Vec<String>], other: &[Vec<String>]| -> Vec<(u32, u32)> {
            let c = compare("a", &sheet_of(base), "b", &sheet_of(other), CompareOptions::default());
            let runs = &c.sheets[0].alignment.as_ref().unwrap().cols;
            runs.iter().flat_map(|[b, o, n]| (0..*n).map(move |i| (b + i, o + i))).collect()
        };
        let last = u32::try_from(columns).unwrap() + 1;
        for deleted in [2, last.div_ceil(2) + 1, last] {
            let (base, mut remark, mut fewer) = (table(), table(), table());
            for (k, row) in (1..).zip(&mut remark) {
                let note = if k < headings.len() { "" } else { ["비고", "확인"][usize::from(k > headings.len())] };
                row.insert(1, note.to_owned());
            }
            let moved = (1..=last).map(|c| (c, c + u32::from(c > 1))).collect::<Vec<_>>();
            assert_eq!(pairs(&base, &remark), moved, "a remark before {headings:?}");
            for row in &mut fewer {
                row.remove(deleted as usize - 1);
            }
            let left =
                (1..=last).filter(|c| *c != deleted).map(|c| (c, c - u32::from(c > deleted))).collect::<Vec<_>>();
            assert_eq!(pairs(&base, &fewer), left, "without {deleted} of {headings:?}");
        }
    }
}

/// Headings pair the columns also where they are not the same in both workbooks,
/// or only one of them tells that its numbers are headings.
#[test]
fn headings_that_differ_between_the_workbooks_pair_the_columns() {
    /// What it shows, a row of cells in each line of both, and the columns that
    /// have a counterpart.
    type Case<'a> = (&'a str, &'a str, &'a str, &'a [(u32, u32)]);
    let cases: [Case; 15] = [
        (
            "numbers that count the columns, with one put in",
            "|1|2|3 / 과목|기초|증가|기말 / 매출|100|90|190 / 기말|70|60|130",
            "|1|2|3|4 / 과목|기초|증가|감소|기말 / 매출|110|95|5|200 / 기말|75|65|6|134",
            &[(1, 1), (2, 2), (3, 3), (4, 5)],
        ),
        (
            "a year later",
            "|당기|전기 / 과목|2025|2024 / 매출|100|90 / 원가|70|60",
            "||당기|전기 / 과목|비고|2026|2025 / 매출|확인|110|95 / 원가|확인|75|65",
            &[(1, 1), (2, 3), (3, 4)],
        ),
        (
            "last year's current period is now the prior one",
            "|당기|전기 / 과목|2025|2024 / 매출|9812|8120 / 원가|7011|6620 / 급여|812|790",
            "|당기|전기 / 과목|2026|2025 / 매출|9990|9812 / 원가|7205|7011 / 급여|840|812",
            &[(1, 1), (2, 3)],
        ),
        (
            "one word deleted and one put in under numbers that count",
            "|1|2|3 / 과목|기초|증가|기말 / 매출|100|90|190 / 원가|70|60|130",
            "|1|2|3 / 과목|증가|감소|기말 / 매출|95|5|200 / 원가|65|6|134",
            &[(1, 1), (3, 2), (4, 4)],
        ),
        (
            "a year under a word is a heading only beside another one",
            "|당기 / 과목|2025 / 매출|100 / 원가|70",
            "|당기|전기 / 과목|2025|2024 / 매출|110|95 / 원가|75|65",
            &[(1, 1), (2, 2)],
        ),
        (
            "years over nothing look like figures",
            "|당기|전기 / 과목|2025|2024 / 매출 / 원가",
            "||당기|전기 / 과목|비고|2025|2024 / 매출|확인|110|95 / 원가|확인|75|65",
            &[(1, 1), (2, 3), (3, 4)],
        ),
        (
            "a year over one amount that looks like another",
            "|실적|실적|실적 / 과목|2025|2024|2023 / 매출|700|1950|800 / 원가|610|640|590 / 급여|80|70|60",
            "|실적|실적 / 과목|2024|2023 / 매출|900|850 / 원가|620|570 / 급여|75|65",
            &[(1, 1), (3, 2), (4, 3)],
        ),
        (
            "months alone tell quantities apart",
            "과목|1|2|3|4|5|6 / 매출|6|16|16|6|2|9 / 원가|1|12|13|1|18|14 / 급여|12|13|19|1|15|2",
            "과목|1|2|3|4|5|6 / 매출|6|7|4|8|15|12 / 원가|17|12|17|9|15|4 / 급여|19|12|10|2|14|3",
            &[(1, 1), (2, 2), (3, 3), (4, 4), (5, 5), (6, 6), (7, 7)],
        ),
        (
            "the words come twice in one workbook",
            "|실적|계획 / 과목|2025|2026 / 매출|100|90 / 원가|70|60",
            "|실적|실적|계획 / 과목|2024|2025|2026 / 매출|80|110|95 / 원가|50|75|65",
            &[(1, 1), (2, 3), (3, 4)],
        ),
        (
            "years beside more figures than years",
            "과목|2025|2024||환율|1300|1200|1100 / 매출|100|90 / 원가|70|60",
            "과목|비고|2025|2024||환율|1310|1210|1110 / 매출|확인|110|95 / 원가|확인|75|65",
            &[(1, 1), (2, 3), (3, 4), (4, 5), (5, 6)],
        ),
        (
            "a dash for zero",
            "과목|당기|전기 / 매출|100|90 / 원가|-|60",
            "과목|비고|당기|전기 / 매출|확인|110|95 / 원가|확인|75|-",
            &[(1, 1), (2, 3), (3, 4)],
        ),
        (
            "dashes under months of two years",
            "|2024|||2025|| / 과목|1|2|3|1|2|3 / 매출|1|1|-|1|1|5 / 원가|2|2|9|2|2|8",
            "|2024|||2025|| / 과목|1|2|3|1|2|3 / 매출|3|3|6|3|3|- / 원가|4|4|7|4|4|5",
            &[(1, 1), (2, 2), (3, 3), (4, 4), (5, 5), (6, 6), (7, 7)],
        ),
        (
            "the unit over the last column",
            "||(단위: 원) / 과목|당기|전기 / 매출|100|90 / 원가|70|60",
            "|||(단위: 원) / 과목|당기|전기|증감 / 매출|110|95|15 / 원가|75|65|10",
            &[(1, 1), (2, 2), (3, 3)],
        ),
        (
            "one year under the unit",
            "|(단위: 원) / 과목|2025 / 매출|100 / 원가|70",
            "||(단위: 원) / 과목|비고|2025 / 매출|확인|110 / 원가|확인|75",
            &[(1, 1), (2, 3)],
        ),
        (
            "dates typed as numbers",
            "과목|20251231|20241231 / 매출|100|90 / 원가|70|60",
            "과목|비고|20251231|20241231 / 매출|확인|110|95 / 원가|확인|75|65",
            &[(1, 1), (2, 3), (3, 4)],
        ),
    ];
    for (what, base, other, expected) in cases {
        let [base, other] = [base, other].map(|rows| {
            let cells = |row: &str| row.split('|').map(|cell| cell.trim().to_owned()).collect();
            sheet_of(&rows.split('/').map(cells).collect::<Vec<Vec<String>>>())
        });
        for swapped in [false, true] {
            let (a, b) = if swapped { (&other, &base) } else { (&base, &other) };
            let c = compare("a", a, "b", b, CompareOptions::default());
            let columns = c.sheets[0].alignment.as_ref().unwrap();
            let runs = columns.cols.iter().chain(&columns.col_moves);
            let pairs: Vec<(u32, u32)> = runs.flat_map(|[b, o, n]| (0..*n).map(move |i| (b + i, o + i))).collect();
            let pairs: Vec<_> = pairs.iter().map(|&(b, o)| if swapped { (o, b) } else { (b, o) }).collect();
            // Nothing says which of the exchange rates is which.
            let headed: Vec<_> =
                pairs.into_iter().filter(|pair| !what.contains("more figures") || pair.0 < 6).collect();
            assert_eq!(headed, expected, "{what}, swapped: {swapped}");
        }
    }
}

/// Two amounts beside each other can be as near as two years, but no year is
/// written with a comma.
#[test]
fn an_amount_with_a_comma_is_no_year() {
    let book = |amounts: [&str; 4], remark: bool| {
        let row = |cells: [&str; 3]| {
            let mut row = cells.map(str::to_owned).to_vec();
            if remark {
                row.insert(1, "비고".to_owned());
            }
            row
        };
        let [a, b, c, d] = amounts;
        sheet_of(&[row(["", "당기", "전기"]), row(["매출", a, b]), row(["원가", c, d])])
    };
    for [a, b] in [["2025 #,##0", "2024 #,##0"], ["'2,025", "'2,024"]] {
        let c = compare(
            "a",
            &book([a, b, "700", "650"], false),
            "b",
            &book(["810", "790", "720", "710"], true),
            CompareOptions::default(),
        );
        let runs = &c.sheets[0].alignment.as_ref().unwrap().cols;
        assert_eq!(runs, &[[1, 1, 1], [2, 3, 2]], "{a}");
    }
}

#[test]
fn many_changes_and_repeated_labels_stay_fast() {
    // Every value changes, and labels
    // repeat every 12 rows (run search must stay linear).
    let n = 4000;
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let grid = |shift: u32, extra: bool| -> String {
        let mut rows = String::from(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Month</t></is></c></row>"#);
        let mut r = 2;
        if extra {
            rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>Opening</t></is></c></row>"#));
            r += 1;
        }
        for i in 0..n {
            let m = months[i as usize % 12];
            rows.push_str(&format!(
                r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{m}</t></is></c><c r="B{r}"><v>{}</v></c></row>"#,
                i + shift
            ));
            r += 1;
        }
        rows
    };
    let b = read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &grid(0, false)).build()).unwrap();
    let o = read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &grid(1, true)).build()).unwrap();
    let start = std::time::Instant::now();
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert!(start.elapsed().as_secs() < 10, "took {:?}", start.elapsed());
    assert_eq!(c.summary.rows_only_other, 1);
    assert_eq!(c.summary.value, n as usize);
}

#[test]
fn rows_under_one_label_pair_by_their_values() {
    // A ledger whose every row is labelled KRW. Each row's second figure was
    // edited and one row was inserted in the middle. Pairing rows by label
    // in file order would shift every row after the insertion.
    let rows = |edit: u32, extra: bool| -> Vec<Vec<String>> {
        let mut out = vec![vec!["Currency".to_owned(), "Opening".to_owned(), "Closing".to_owned()]];
        for i in 0..30 {
            if extra && i == 10 {
                out.push(vec!["KRW".to_owned(), "777777".to_owned(), "888888".to_owned()]);
            }
            out.push(vec!["KRW".to_owned(), (1000 + 7 * i).to_string(), (5000 + 13 * i + edit).to_string()]);
        }
        out
    };
    let grid = |rows: &[Vec<String>]| -> Vec<u8> {
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        grid_book(&[("Ledger", &rows)])
    };
    let (b, o) = (read_bytes(grid(&rows(0, false))).unwrap(), read_bytes(grid(&rows(1, true))).unwrap());
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((c.summary.rows_only_other, c.summary.rows_only_base, c.summary.value), (1, 0, 30));
    assert!(brief(sheet(&c, "Ledger")).contains(&"row OnlyOther -→12".to_owned()));
}

#[test]
fn a_tolerance_reaches_the_alignment() {
    // Unlabelled figures, each off by float noise, with a row inserted.
    // Without the tolerance in the alignment no row matches another.
    let rows = |noise: f64, extra: bool| -> String {
        let mut out = String::new();
        let mut r = 1;
        for i in 0..40 {
            if extra && i == 15 {
                out.push_str(&format!(
                    r#"<row r="{r}"><c r="A{r}"><v>4242.5</v></c><c r="B{r}"><v>17.25</v></c></row>"#
                ));
                r += 1;
            }
            let (x, y) = (f64::from(i) * 100.5 + noise, f64::from(i) * 3.25 + 1000.0 + noise);
            out.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><v>{x}</v></c><c r="B{r}"><v>{y}</v></c></row>"#));
            r += 1;
        }
        out
    };
    let book = |xml: &str| read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", xml).build()).unwrap();
    let (b, o) = (book(&rows(0.0, false)), book(&rows(1e-9, true)));
    let exact = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((exact.summary.rows_only_other, exact.summary.rows_only_base), (41, 40));
    let c = compare("a", &b, "b", &o, CompareOptions { tolerance: 1e-6, ..CompareOptions::default() });
    assert_eq!((c.summary.rows_only_other, c.summary.rows_only_base, c.summary.value), (1, 0, 0));
}

#[test]
fn a_tolerance_sized_for_amounts_leaves_rates_telling_rows_apart() {
    // Rows under one label, told apart only by two rates below 1, with a
    // row inserted. A tolerance of 0.5 must not make every rate one token.
    let rows = |extra: bool| -> Vec<Vec<String>> {
        let mut out = vec![vec!["Currency".to_owned(), "Spot".to_owned(), "Forward".to_owned()]];
        for i in 0..40u32 {
            if extra && i == 16 {
                out.push(vec!["KRW".to_owned(), "0.9731".to_owned(), "0.9642".to_owned()]);
            }
            out.push(vec!["KRW".to_owned(), format!("0.{:04}", 1000 + 137 * i), format!("0.{:04}", 2000 + 191 * i)]);
        }
        out
    };
    let book = |rows: &[Vec<String>]| {
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        read_bytes(grid_book(&[("Rates", &rows)])).unwrap()
    };
    let (b, o) = (book(&rows(false)), book(&rows(true)));
    let c = compare("a", &b, "b", &o, CompareOptions { tolerance: 0.5, ..CompareOptions::default() });
    assert_eq!((c.summary.rows_only_other, c.summary.rows_only_base, c.summary.value), (1, 0, 0));
    assert!(brief(sheet(&c, "Rates")).contains(&"row OnlyOther -→18".to_owned()));
}

#[test]
fn the_report_draws_the_rows_the_comparison_paired() {
    // Row 3 holds only an empty string: nothing to align on, so not a row
    // of the comparison. The report once worked its rows out again from the
    // workbooks and showed this one as removed and added.
    let xml = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Cash</t></is></c><c r="B1"><v>100</v></c></row>
                 <row r="2"><c r="A2" t="inlineStr"><is><t>Total</t></is></c><c r="B2"><v>100</v></c></row>
                 <row r="3"><c r="A3" t="str"><v></v></c></row>"#;
    let book = || read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", xml).build()).unwrap();
    let c = compare("a", &book(), "b", &book(), CompareOptions::default());
    assert_eq!(c.summary, xldif::diff::Summary::default());
    let axes = c.sheets[0].axes.clone().unwrap();
    assert_eq!((axes.rows.pairs, axes.rows.lone_base, axes.rows.lone_other), (vec![(1, 1), (2, 2)], vec![], vec![]));
    let listing = c.list(&Filter { all: true, ..Filter::default() });
    let html = xldif::html::render_html(&listing, &book(), &book(), &[], true);
    assert!(html.contains("이 시트는 바뀐 곳이 없습니다.") && !html.contains("<tr class=\"r"));
    // With a change on the sheet its grid is drawn, and the row is in neither.
    let changed = read_bytes(
        xldif_fixtures::raw::RawBook::new().sheet("S", &xml.replacen("<v>100</v>", "<v>101</v>", 1)).build(),
    )
    .unwrap();
    let c = compare("a", &book(), "b", &changed, CompareOptions::default());
    assert_eq!(c.summary.value, 1);
    let html =
        xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &book(), &changed, &[], true);
    assert_eq!(pane_rows(&html), [vec!["0", "1"], vec!["0", "1"]]);
    assert!(!html.contains("<tr class=\"r r"));
}

/// The `data-i` of each drawn row, for the base pane and the other pane.
fn pane_rows(html: &str) -> [Vec<&str>; 2] {
    let (_, rest) = html.split_once("<div class=\"pane b\">").expect("base pane");
    let (base, other) = rest.split_once("<div class=\"pane o\">").expect("other pane");
    [base, other].map(|pane| {
        pane.split("<tr class=\"r")
            .skip(1)
            .map(|row| row.split("data-i=\"").nth(1).unwrap().split('"').next().unwrap())
            .collect()
    })
}

/// The report's rows for one side of one sheet: a browser has to hold every
/// one of them.
fn drawn_rows(html: &str) -> usize {
    html.matches("<tr class=\"r").count()
}

#[test]
fn the_report_draws_only_what_changed_on_large_workbooks() {
    let line = |r: usize, amount: usize| -> Vec<String> {
        (0..40).map(|c| if c == 0 { format!("account {r}") } else { (r * 100 + c + amount).to_string() }).collect()
    };
    let grid = |rows: &[Vec<String>]| -> Vec<u8> {
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        grid_book(&[("Untouched", &rows[..600]), ("Ledger", &rows)])
    };
    let base: Vec<Vec<String>> = (0..1000).map(|r| line(r, 0)).collect();
    let mut other = base.clone();
    other[700] = line(700, 5);
    // 300 rows appended, as a ledger grows.
    other.extend((1000..1300).map(|r| line(r, 0)));
    let (b, o) = (read_bytes(grid(&base)).unwrap(), read_bytes(grid(&other)).unwrap());
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((c.summary.sheets_changed, c.summary.rows_only_other), (1, 300));
    let listing = c.list(&Filter { all: true, ..Filter::default() });
    let html = xldif::html::render_html(&listing, &b, &o, &[], true);
    // The unchanged sheet has no grid. The changed one shows the changed
    // row with two neighbours each way, and the appended run folded to
    // five rows at each end with one row standing for the rest, after the
    // two rows of context above it: 5 + 2 + 5 + 1 + 5, on each side.
    let [base_rows, other_rows] = pane_rows(&html);
    assert_eq!((base_rows.len(), &base_rows), (18, &other_rows), "the panes draw the same rows");
    assert!(html.contains("이 시트는 바뀐 곳이 없습니다."));
    // The row that stands for the hidden ones carries their change, and its
    // place on the other side is empty.
    // It is near a change in every view, so "changes only" keeps it.
    assert!(html.contains("<tr class=\"r ro chg x fold\" data-i=\"1005\""));
    let fold = html.split("fold\" data-i=\"1005\" data-c=\"").nth(1).expect("the fold carries changes");
    let (ids, rest) = fold.split_once('"').unwrap();
    let changes = &listing.sheets.iter().find(|s| !s.changes.is_empty()).unwrap().changes;
    let hidden: Vec<&Change> = ids.split(' ').map(|i| &changes[i.parse::<usize>().unwrap()]).collect();
    assert!(hidden.len() == 290 && hidden.iter().all(|c| c.kind == Kind::Row), "one change for each hidden row");
    assert!(
        rest.starts_with("><th class=\"rn\">⋮</th><td colspan=\"40\">1006 ~ 1295행 사이 290개 행은 그리지 않았습니다<"),
        "the fold says what it hides"
    );
    assert!(html.contains("fold\" data-i=\"1005\"><th class=\"rn\"></th><td class=\"void\" colspan=\"40\">"));
    assert!(html.contains("큰 시트라 바뀐 행과 그 앞뒤 행만 그렸습니다."));
    assert!(!html.contains("account 300<") && html.contains("account 700<"));
    assert!(html.len() < 200_000, "{} bytes", html.len());
    // Removed rows fold the same way.
    let c = compare("b", &o, "a", &b, CompareOptions::default());
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &o, &b, &[], true);
    let [base_rows, other_rows] = pane_rows(&html);
    assert_eq!((base_rows.len(), &base_rows), (18, &other_rows));
    assert!(html.contains("<td colspan=\"40\">1006 ~ 1295행 사이 290개 행은 그리지 않았습니다<"));
}

#[test]
fn the_report_folds_only_long_runs_of_added_rows() {
    let report = |added: usize| {
        let rows: Vec<Vec<String>> = (0..3 + added).map(|r| vec![format!("item {r}"), (r * 7).to_string()]).collect();
        let book = |n: usize| {
            let rows: Vec<Vec<&str>> = rows[..n].iter().map(|r| r.iter().map(String::as_str).collect()).collect();
            let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
            read_bytes(grid_book(&[("S", &rows)])).unwrap()
        };
        let (b, o) = (book(3), book(3 + added));
        let c = compare("a", &b, "b", &o, CompareOptions::default());
        assert_eq!(c.summary.rows_only_other, added);
        xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], true)
    };
    // A small sheet is drawn whole, and 20 added rows are all drawn.
    assert_eq!(pane_rows(&report(20))[1].len(), 23);
    // 21 fold to five at each end and one row for the other eleven.
    let html = report(21);
    assert_eq!(pane_rows(&html)[1].len(), 3 + 5 + 1 + 5);
    assert!(html.contains(">9 ~ 19행 사이 11개 행은 그리지 않았습니다<"));
}

#[test]
fn the_report_draws_a_small_changed_sheet_whole() {
    let rows = |amount: &'static str| -> Vec<Vec<&'static str>> {
        vec![
            vec!["Cash and cash equivalents held at banks and in hand", "100"],
            vec!["Debt", amount],
            vec!["Equity", "300"],
            vec!["Total", "600"],
        ]
    };
    let book = |amount| {
        let rows = rows(amount);
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let (b, o) = (book("200"), book("250"));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], true);
    assert_eq!(drawn_rows(&html), 2 * 4);
    // Every column has the same width, whatever its text, in both grids.
    let columns = "<colgroup><col width=\"60\"><col span=\"2\" width=\"92\"></colgroup>";
    assert_eq!(html.matches(columns).count(), 2);
    assert_eq!(html.matches("<table class=\"grid\" width=\"244\">").count(), 2);
    // Each sheet waits in a template until it is opened; its heading does
    // not.
    assert!(html.contains("<section class=\"sheet changed\" data-s=\"0\"><h2>"));
    assert_eq!(html.matches("</h2><template>").count(), 1);
}

#[test]
fn a_report_says_which_changes_it_has_no_room_for() {
    // Ten amounts, a formula, a row's height, and a name in the workbook.
    let book = |k: u32| {
        let mut book = Workbook::new();
        let sheet = book.add_worksheet();
        for row in 0..10 {
            sheet.write_string(row, 0, format!("line {row}")).unwrap();
            sheet.write_number(row, 1, row * 7 + k).unwrap();
        }
        sheet.write_formula(10, 1, formula(&format!("=SUM(B1:B10)*{k}"), &k.to_string())).unwrap();
        sheet.set_row_height(5, 20 + k).unwrap();
        book.define_name("Rate", &format!("=Sheet1!$B${k}")).unwrap();
        read_bytes(book.save_to_buffer().unwrap()).unwrap()
    };
    let (b, o) = (book(1), book(2));
    let compared = || compare("a", &b, "b", &o, CompareOptions::default());
    let list = |limit, kinds: &[Kind]| {
        compared().list(&Filter { limit, all: true, kinds: kinds.to_vec(), ..Filter::default() })
    };
    let whole = list(Some(100), &[]);
    let all = whole.listed;
    assert!(whole.over_limit.is_empty());
    // What another option leaves out is not for want of room.
    assert!(list(Some(100), &[Kind::Name]).over_limit.is_empty());
    let html = |listing: &Listing| xldif::html::render_html(listing, &b, &o, &[], true);
    assert!(!html(&whole).contains("건만 담았습니다"));

    let cut = list(Some(6), &[]);
    let left = &cut.over_limit[&cut.sheets[0].id];
    let missing: usize = left.values().sum();
    assert_eq!((cut.listed, missing), (6, all - 6));
    assert!(
        left["value"] == 10 - cut.sheets[0].changes.iter().filter(|c| c.kind == Kind::Value && !c.computed).count()
    );
    let html = html(&cut);
    assert!(html.contains(&format!("변경이 너무 많아 {all}건 가운데 6건만 담았습니다.")), "{html}");
    let listed = cut.sheets[0].changes.len();
    let on_sheet = listed + missing;
    let note = format!("이 시트의 변경 {on_sheet}건 가운데 {listed}건만 담았습니다. 표에도 목록에도 없는 변경: ");
    assert!(html.contains(&note) && html.contains(&format!("입력값 {}건", left["value"])), "{html}");
    // The sheet list counts them all, and so does the script.
    assert!(html.contains(&format!("<span class=\"k\">{on_sheet}</span>")), "{html}");
    assert!(html.contains(&format!("\"left\":{{\"4\":{}}}", left["value"])), "{html}");
    // An amount that changed would read as one that did not, so the grids show
    // only what is near a change they mark.
    assert!(html.contains("보고서가 커서 바뀐 행과 그 앞뒤 행만 그렸습니다."));

    // The workbook's own changes count too.
    let none = compared().list(&Filter { limit: Some(0), all: true, ..Filter::default() });
    assert_eq!(none.over_limit[""], [("name", 1)].into());
}

#[test]
fn a_long_amount_widens_its_column_in_both_grids() {
    // Eleven digits on one side only, and a text far longer than any amount.
    let book = |amount: &str| {
        let total = ["합계", amount, "7"];
        let rows: Vec<&[&str]> = vec![&["매출채권 및 기타 유동자산의 합계", "100", "300"], &total];
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let (b, o) = (book("12045000000"), book("7"));
    for (b, o) in [(&b, &o), (&o, &b)] {
        let c = compare("a", b, "b", o, CompareOptions::default());
        let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), b, o, &[], true);
        let columns = "<col width=\"60\"><col span=\"1\" width=\"92\"><col span=\"1\" width=\"100\"><col span=\"1\" width=\"92\">";
        assert_eq!(html.matches(columns).count(), 2);
        assert_eq!(html.matches("<table class=\"grid\" width=\"344\">").count(), 2);
    }
}

#[test]
fn every_row_the_report_draws_of_a_long_run_can_be_selected() {
    // More rows than the report once listed one by one.
    let book = |n: usize| {
        let rows: Vec<[String; 1]> = (0..n).map(|r| [format!("item {r}")]).collect();
        let rows: Vec<[&str; 1]> = rows.iter().map(|r| [r[0].as_str()]).collect();
        let rows: Vec<&[&str]> = rows.iter().map(<[&str; 1]>::as_slice).collect();
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let (b, o) = (book(3), book(20_100));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!(c.summary.rows_only_other, 20_097);
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], true);
    let added: Vec<&str> = html.split("<tr class=\"r ro").skip(1).collect();
    let of_the_later: Vec<&&str> = added.iter().filter(|row| !row.contains("<td class=\"void\"")).collect();
    assert_eq!(of_the_later.len(), 5 + 1 + 5);
    assert!(of_the_later.iter().all(|row| row.split('>').next().unwrap().contains("data-c=\"")), "{of_the_later:?}");
}

#[test]
fn the_report_holds_what_the_details_show_for_each_side() {
    // The card reads the selected cell from the two grids: the column
    // letter and row number from the headers, and a changed cell's formula
    // from its `data-f` (not a title, whose browser tooltip would cover the
    // report's card). The script that does it has no test here;
    // this pins what each grid gives it.
    let book = |total: &str| {
        let last = ["Total", total];
        let rows: Vec<&[&str]> = vec![&["Cash", "100"], &["Debt", "200"], &last];
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let (b, o) = (book("=B1+B2|300"), book("=SUM(B1:B2)|300"));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((c.summary.formula, c.summary.value), (1, 0));
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], true);
    let (_, rest) = html.split_once("<div class=\"pane b\">").unwrap();
    let (base, other) = rest.split_once("<div class=\"pane o\">").unwrap();
    for (pane, formula) in [(base, "=B1+B2"), (other, "=SUM(B1:B2)")] {
        assert!(pane.contains("<th class=\"ch\">A</th><th class=\"ch\">B</th>"), "column letters");
        let cell = format!(
            "<th class=\"rn tk tx\">3</th><td class=\"\">Total</td><td class=\"kf h g8 num\" data-c=\"0\" data-a=\"B3\" data-f=\"{formula}\">300</td>"
        );
        assert!(pane.contains(&cell), "{formula} is not in its own pane");
    }
    assert!(!base.contains("=SUM(B1:B2)") && !other.split("</table>").next().unwrap().contains("=B1+B2"));
}

/// The cells of an array formula and of a pivot table hold no formula.
#[test]
fn what_excel_fills_counts_as_computed() {
    // What stands in E3 and fills E4 too.
    const ARRAY: &str = r#"<f t="array" ref="E3:E4">A3:A4</f>"#;
    const DATA_TABLE: &str = r#"<f t="dataTable" ref="E3:E4" dt2D="0" dtr="0" r1="A1"/>"#;
    let main = xldif_fixtures::raw::MAIN_NS;
    // Two columns, with a filter in A1 above the pivot table.
    // Without a total its cells are empty, and there is a row more below.
    let book = |filter: u32, total: Option<u32>, typed: u32, pivot: Option<&str>, fills: &str| {
        let label = |at: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{at}</t></is></c>"#);
        let below = if total.is_none() { format!(r#"<row r="12">{}</row>"#, label("A12")) } else { String::new() };
        let total = total.map(|total| format!("<v>{total}</v>")).unwrap_or_default();
        let rows = format!(
            r#"<row r="1">{}<c r="B1"><v>{filter}</v></c></row><row r="3">{}<c r="B3">{total}</c><c r="E3">{fills}<v>1</v></c></row><row r="4">{}<c r="B4">{total}</c><c r="E4">{total}</c></row><row r="9">{}<c r="B9"><v>{typed}</v></c></row>{below}"#,
            label("A1"),
            label("A3"),
            label("A4"),
            label("A9")
        );
        let mut book = xldif_fixtures::raw::RawBook::new().sheet("S", &rows);
        if let Some(range) = pivot {
            let part = format!(
                r#"<pivotTableDefinition xmlns="{main}" name="Pivot"><location ref="{range}" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields/></pivotTableDefinition>"#
            );
            book = book.sheet_rel("pivotTable", "../pivotTables/pivotTable1.xml");
            book = book.part("xl/pivotTables/pivotTable1.xml", part.as_bytes());
        }
        read_bytes(book.build()).unwrap()
    };
    let typed = |base: &xldif::model::Workbook, other: &xldif::model::Workbook| {
        let c = compare("a", base, "b", other, CompareOptions::default());
        let typed = c.sheets[0].changes.iter().filter(|c| c.kind == Kind::Value && !c.computed);
        let typed: Vec<_> = typed.map(|c| c.other.as_ref().unwrap().cell().unwrap()).collect();
        assert_eq!((typed.len(), c.summary.value), (c.summary.value_input, 5));
        typed
    };
    let pivot = Some("A3:B7");
    let base = book(1, Some(10), 100, pivot, ARRAY);
    for fills in [ARRAY, DATA_TABLE] {
        let other = book(2, Some(20), 200, pivot, fills);
        assert_eq!(typed(&base, &other), ["B1", "B9"]);
        assert_eq!(typed(&other, &base), ["B1", "B9"]);
    }
    // A refresh fills cells that were empty, or empties them.
    let shorter = book(3, None, 300, Some("A3:A4"), ARRAY);
    assert_eq!(typed(&shorter, &base), ["B1", "B9"]);
    assert_eq!(typed(&base, &shorter), ["B1", "B9"]);
    // Pasted as values, elsewhere now, or narrower, so typed over there. Where
    // the array formula or data table went away, a formula change says so.
    for gone in [None, Some("G3:H7"), Some("A3:A7")] {
        let other = book(2, Some(20), 200, gone, "");
        for before in [&base, &shorter, &book(1, Some(10), 100, pivot, DATA_TABLE)] {
            assert_eq!(typed(before, &other), ["B1", "B3", "B4", "B9"], "{gone:?}");
            assert_eq!(typed(&other, before), ["B1", "B3", "B4", "B9"], "{gone:?}");
        }
    }
    let pasted = [book(1, Some(10), 100, None, ""), book(2, Some(20), 200, None, "")];
    assert_eq!(typed(&pasted[0], &pasted[1]), ["B1", "B3", "B4", "E4", "B9"]);
    // Only what the pivot table shows is compared.
    let named = &base.warnings[..];
    assert!(matches!(named, [w] if w.code == "not_compared" && w.message.ends_with(": pivot tables (1)")), "{named:?}");
}

#[test]
fn a_figure_that_a_merge_hides_is_compared() {
    let book = |hidden: u32| {
        let main = xldif_fixtures::raw::MAIN_NS;
        let sheet = format!(
            r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>{hidden}</v></c></row></sheetData><mergeCells><mergeCell ref="A1:B1"/></mergeCells></worksheet>"#
        );
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("S", &sheet).build()).unwrap()
    };
    let c = compare("a", &book(2), "b", &book(3), CompareOptions::default());
    assert_eq!(brief(&c.sheets[0]), ["value Changed B1→B1"]);
}

#[test]
fn a_theme_is_its_colors() {
    let book = |theme: Option<(&str, &str)>| {
        let book = xldif_fixtures::raw::RawBook::new().sheet("S", "");
        let Some((name, accent)) = theme else { return read_bytes(book.build()).unwrap() };
        let part = format!(
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="{name}"><a:themeElements><a:clrScheme name="{name}"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:accent1><a:srgbClr val="{accent}"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#
        );
        read_bytes(book.workbook_rel("theme", "theme/theme1.xml").part("xl/theme/theme1.xml", part.as_bytes()).build())
            .unwrap()
    };
    let usual = Some(("Office", "4472C4"));
    let changes = |base, other| {
        let c = compare("a", &book(base), "b", &book(other), CompareOptions::default());
        assert_eq!(c.summary.objects, c.objects.len());
        c.objects.iter().map(|c| format!("{} {:?}", c.id, c.status)).collect::<Vec<_>>()
    };
    for other in [Some(("Office", "156082")), None] {
        assert_eq!(changes(usual, other), ["theme Changed"], "{other:?}");
        assert_eq!(changes(other, usual), ["theme Changed"], "{other:?}");
    }
    assert_eq!(changes(usual, Some(("Another name", "4472C4"))), [""; 0]);
}

/// What every workbook has, or what changes nothing in its cells, would only
/// be in the way. comparing.md names all of it, since no warning does.
#[test]
fn what_changes_nothing_in_the_cells_is_left_out_without_a_word() {
    let main = xldif_fixtures::raw::MAIN_NS;
    let book = |before: &str, row: &str, after: &str, names: &str| {
        let line = |r: u32, more: &str| {
            format!(
                r#"<row r="{r}"{more}><c r="A{r}" t="inlineStr"><is><t>line {r}</t></is></c><c r="B{r}"><v>{r}5</v></c></row>"#
            )
        };
        let sheet = format!(
            r#"<worksheet xmlns="{main}">{before}<sheetData>{}{}{}</sheetData>{after}</worksheet>"#,
            line(1, ""),
            line(2, row),
            line(3, "")
        );
        let names = format!("<definedNames>{names}</definedNames>");
        read_bytes(xldif_fixtures::raw::RawBook::new().sheet_part("S", &sheet).workbook_after(&names).build()).unwrap()
    };
    let plain = book("", "", "", "");
    let changes = |other: &xldif::model::Workbook| {
        let c = compare("a", &plain, "b", other, CompareOptions::default());
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        let names = c.objects.iter().map(|c| c.id.clone());
        brief(&c.sheets[0]).into_iter().chain(names).collect::<Vec<_>>()
    };
    let outlined = r#" outlineLevel="1""#;
    for (before, row, after) in [
        (
            r#"<sheetPr><tabColor rgb="FFFF0000"/><outlinePr summaryBelow="0"/><pageSetUpPr fitToPage="1"/></sheetPr>"#,
            "",
            "",
        ),
        (
            r#"<sheetViews><sheetView showFormulas="1" showZeros="0" zoomScale="80" workbookViewId="0"><pane ySplit="1" topLeftCell="A2" state="frozen"/><selection pane="bottomLeft" activeCell="B3"/></sheetView></sheetViews>"#,
            "",
            "",
        ),
        (
            r#"<sheetFormatPr defaultRowHeight="15" outlineLevelRow="1" outlineLevelCol="1"/><cols><col min="2" max="2" width="9.140625" outlineLevel="1"/></cols>"#,
            outlined,
            "",
        ),
        (
            "",
            "",
            r#"<customSheetViews><customSheetView guid="{0B1C}" hiddenRows="1"><pane ySplit="1"/></customSheetView></customSheetViews>"#,
        ),
        (
            "",
            "",
            r#"<printOptions gridLines="1"/><pageMargins left="1" right="1" top="1" bottom="1" header="1" footer="1"/><pageSetup orientation="landscape"/><headerFooter><oddHeader>Draft</oddHeader></headerFooter><rowBreaks count="1"><brk id="2" man="1"/></rowBreaks>"#,
        ),
        (
            "",
            "",
            r#"<cellWatches><cellWatch r="B2"/></cellWatches><ignoredErrors><ignoredError sqref="B2" formula="1"/></ignoredErrors>"#,
        ),
        (
            "",
            "",
            r#"<dataConsolidate function="average"><dataRefs><dataRef ref="A1:B2" sheet="S"/></dataRefs></dataConsolidate>"#,
        ),
    ] {
        assert_eq!(changes(&book(before, row, after, "")), [""; 0], "{before}{after}");
    }
    // Of a filter the rows it hides are compared, and its range, which is a
    // defined name. So is a print area.
    let filter = r#"<autoFilter ref="A1:B3"><filterColumn colId="0"><filters><filter val="line 3"/></filters></filterColumn></autoFilter>"#;
    let name = |name: &str| format!(r#"<definedName name="_xlnm.{name}" localSheetId="0">S!$A$1:$B$3</definedName>"#);
    assert_eq!(changes(&book("", "", filter, "")), [""; 0]);
    assert_eq!(
        changes(&book("", r#" hidden="1""#, filter, &name("_FilterDatabase"))),
        ["row Changed 2→2", "name:S!_xlnm._FilterDatabase"]
    );
    assert_eq!(changes(&book("", "", "", &name("Print_Area"))), ["name:S!_xlnm.Print_Area"]);
}

#[test]
fn the_report_shows_inputs_and_formulas_and_hides_calculated_values_until_asked() {
    // Cash is typed; Total and the other sheet's copy of it only recalculate.
    let book = |cash: &str, total: &str| {
        let (cash, total) = (["Cash", cash], ["Total", total]);
        let copy = ["Copy", if cash[1] == "100" { "=S!B3|300" } else { "=S!B3|350" }];
        let s: Vec<&[&str]> = vec![&cash, &["Debt", "200"], &total];
        let t: Vec<&[&str]> = vec![&copy];
        read_bytes(grid_book(&[("S", &s), ("T", &t)])).unwrap()
    };
    let (b, o) = (book("100", "=B1+B2|300"), book("150", "=B1+B2|350"));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((c.summary.value_input, c.summary.value_computed), (1, 2));
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], false);
    assert!(html.contains("<body class=\"only inp frm\">"), "inputs and formulas start on");
    assert!(html.contains("id=\"inpck\" checked aria-keyshortcuts=\"V\">"));
    assert!(html.contains("id=\"resck\" aria-keyshortcuts=\"C\">"), "calculated values start off");
    // No formula or format changed, so those switches would do nothing.
    assert!(
        html.contains("id=\"frmck\" checked disabled aria-keyshortcuts=\"X\">")
            && html.contains("id=\"fmtck\" disabled aria-keyshortcuts=\"F\">")
    );
    // Each count sits behind its filter.
    assert!(html.contains(
        "<span class=\"count tone changed f4\">입력값 <b>1</b></span><span class=\"count tone changed f2\">계산값 <b>2</b></span>"
    ));
    assert!(html.contains("\"computed\":true"), "the script reads the flag from the changes");
    let (_, rest) = html.split_once("<div class=\"pane b\">").unwrap();
    let base = rest.split_once("<div class=\"pane o\">").unwrap().0;
    // Each row's mark and cell name the filter that shows them: the typed
    // value's Inputs (4), the result's Calculated (2).
    assert!(base.contains("<th class=\"rn tk tv\">1</th><td class=\"\">Cash</td><td class=\"kv h g4 num\" data-c="));
    assert!(base.contains("<th class=\"rn tk tc\">3</th>"));
    assert!(base.contains("<td class=\"kv kc h g2 num\" data-c="));
    // A sheet with only results is clean without them, and says so.
    assert!(html.contains("<a href=\"#\" class=\"changed c\" data-t=\"2\" title=\"T\"><span class=\"no\">2</span><span class=\"t\">T</span><span class=\"n\"><span class=\"k\"></span></span></a>"));
    assert!(html.contains(
        "<p class=\"lone g2\">이 시트의 변경은 모두 계산값 변경입니다. 계산값 변경 스위치를 켜면 보입니다.</p>"
    ));
    assert!(html.contains(
        "<span>시트</span><span class=\"count tone changed\" id=\"nsheets\" data-n=\"2\">변경 <b>1</b></span>"
    ));
}

#[test]
fn the_report_marks_the_changed_parts_of_long_texts() {
    // The card shows a changed value's two sides apart, coloured
    // whole, unless the report's data reads the two texts as one. The
    // script that draws that has no test here; this pins the parts it is
    // given (0 both, 1 only the base, 2 only the other), which index the
    // text its `val` shows: a text value as it is, a formula after its `=`.
    let book = |note: &str, rate: &str, total: &str| {
        let rows = [["Note", note], ["Rate", rate], ["Total", total]];
        let rows: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let b = book("전환권은 자본으로 분류하였습니다.", "low", "=B10+B11|3");
    let o = book("전환권은 자본으로 분류하였습니다. 부채요소는 별도로 평가하였습니다.", "high", "=B10+B12|3");
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((c.summary.value, c.summary.formula), (2, 1));
    let listing = c.list(&Filter { all: true, ..Filter::default() });
    let html = xldif::html::render_html(&listing, &b, &o, &[], true);
    let (_, rest) = html.split_once("<script type=\"application/json\" id=\"data\">").unwrap();
    let data: serde_json::Value = serde_json::from_str(rest.split_once("</script>").unwrap().0).unwrap();
    let at = |cell: &str| {
        let i = listing.sheets[0].changes.iter().position(|c| c.other.as_ref().unwrap().cell().unwrap() == cell);
        data["sheets"][0]["marks"][i.unwrap().to_string()].clone()
    };
    // The added sentence, with the space before it; nothing in the base.
    assert_eq!(at("B1"), serde_json::json!([[0, 0, 18], [2, 18, 37]]));
    // `low` and `high` share nothing: coloured whole, as before.
    assert_eq!(at("B2"), serde_json::Value::Null);
    // `=B10+B11` → `=B10+B12`: the second reference.
    assert_eq!(at("B3"), serde_json::json!([[0, 0, 5], [1, 5, 8], [2, 5, 8]]));
}

#[test]
fn a_moved_row_that_was_also_resized_has_two_ids() {
    let rows = |order: &[u32], tall: bool| -> String {
        let mut out = String::new();
        for (r, n) in (1..).zip(order) {
            let height = if tall && *n == 1 { r#" ht="40" customHeight="1""# } else { "" };
            out.push_str(&format!(
                r#"<row r="{r}"{height}><c r="A{r}" t="inlineStr"><is><t>Line {n}</t></is></c><c r="B{r}"><v>{}</v></c></row>"#,
                n * 100
            ));
        }
        out
    };
    let book = |xml: &str| read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", xml).build()).unwrap();
    let (b, o) = (book(&rows(&[0, 1, 2, 3, 4], false)), book(&rows(&[0, 2, 3, 4, 1], true)));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let ids: Vec<&str> = c.sheets[0].changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["s0:row:2:5", "s0:row:2:5:layout"]);
}

#[test]
fn rows_keyed_by_dates_pair_across_date_systems() {
    // A list with no labels: a date, an amount, a code, and a count per
    // row, every amount changed, and one row inserted. The same date has
    // another serial in each workbook; read as serials, each row shares only
    // two of its four cells with its partner, too few to pair.
    let main = xldif_fixtures::raw::MAIN_NS;
    let styles = format!(
        r#"<styleSheet xmlns="{main}"><numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="164" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let row = |r: u32, cells: [f64; 4]| {
        let [date, amount, code, count] = cells;
        format!(
            r#"<row r="{r}"><c r="A{r}" s="1"><v>{date}</v></c><c r="B{r}"><v>{amount}</v></c><c r="C{r}"><v>{code}</v></c><c r="D{r}"><v>{count}</v></c></row>"#
        )
    };
    let book = |date1904: bool, first: f64, bump: f64, extra: bool| {
        let mut xml = String::new();
        let mut r = 1;
        for i in 0..20u32 {
            if extra && i == 8 {
                xml.push_str(&row(r, [first + 400.0, 7.0, 9001.0, 1.0]));
                r += 1;
            }
            let i = f64::from(i);
            xml.push_str(&row(r, [first + i * 3.0, i * 11.0 + bump, 5000.0 + i * 3.0, 50.0 + i]));
            r += 1;
        }
        let book = xldif_fixtures::raw::RawBook::new()
            .workbook_rel("styles", "styles.xml")
            .part("xl/styles.xml", styles.as_bytes());
        let book = if date1904 { book.workbook_before(r#"<workbookPr date1904="1"/>"#) } else { book };
        read_bytes(book.sheet("List", &xml).build()).unwrap()
    };
    // 2024-01-01 is 43830 in the 1904 system and 45292 in the 1900 system.
    let (b, o) = (book(true, 43_830.0, 100.0, false), book(false, 45_292.0, 200.0, true));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    assert_eq!((c.summary.rows_only_other, c.summary.rows_only_base, c.summary.value), (1, 0, 20), "{:?}", c.summary);
}

#[test]
fn numbers_a_format_does_not_date_keep_their_tokens_across_date_systems() {
    // `[>=40000]yyyy-mm-dd;0` shows only large numbers as dates. The small
    // ones in this column are plain counts, the same in both workbooks, and
    // must go on pairing rows: shifted by the date offset on one side only,
    // they would not.
    let main = xldif_fixtures::raw::MAIN_NS;
    let styles = format!(
        r#"<styleSheet xmlns="{main}"><numFmts count="1"><numFmt numFmtId="164" formatCode="[&gt;=40000]yyyy-mm-dd;0"/></numFmts><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="164" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let book = |date1904: bool, extra: bool| {
        use std::fmt::Write as _;
        let mut xml = String::new();
        let mut r = 1;
        for i in 0..20u32 {
            if extra && i == 8 {
                let _ = write!(
                    xml,
                    r#"<row r="{r}"><c r="A{r}" s="1"><v>9001</v></c><c r="B{r}" s="1"><v>9002</v></c></row>"#
                );
                r += 1;
            }
            let (a, b) = (100 + i * 7, 500 + i * 3);
            let _ =
                write!(xml, r#"<row r="{r}"><c r="A{r}" s="1"><v>{a}</v></c><c r="B{r}" s="1"><v>{b}</v></c></row>"#);
            r += 1;
        }
        let book = xldif_fixtures::raw::RawBook::new()
            .workbook_rel("styles", "styles.xml")
            .part("xl/styles.xml", styles.as_bytes());
        let book = if date1904 { book.workbook_before(r#"<workbookPr date1904="1"/>"#) } else { book };
        read_bytes(book.sheet("Counts", &xml).build()).unwrap()
    };
    let c = compare("a", &book(true, false), "b", &book(false, true), CompareOptions::default());
    assert_eq!((c.summary.rows_only_other, c.summary.rows_only_base, c.summary.value), (1, 0, 0), "{:?}", c.summary);
}

/// Account rows under period columns headed by dates (serials, formatted).
fn period_book(periods: &[f64], rows: &[(&str, &[f64])]) -> Vec<u8> {
    use xldif_fixtures::rust_xlsxwriter::{Format, Workbook};
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("S").unwrap();
    let date = Format::new().set_num_format("yyyy-mm-dd");
    sheet.write_string(0, 0, "Account").unwrap();
    for (c, p) in (1u16..).zip(periods) {
        sheet.write_number_with_format(0, c, *p, &date).unwrap();
    }
    for (r, (label, values)) in (1u32..).zip(rows) {
        sheet.write_string(r, 0, *label).unwrap();
        for (c, v) in (1u16..).zip(*values) {
            sheet.write_number(r, c, *v).unwrap();
        }
    }
    book.save_to_buffer().unwrap()
}

#[test]
fn date_headers_label_and_pair_period_columns() {
    // Periods roll forward: 2025 is added in front, 2023 drops off, and the
    // 2024 figures are restated.
    let (d23, d24, d25) = (45_291.0, 45_657.0, 46_022.0);
    let base = period_book(&[d24, d23], &[("Cash", &[100.0, 90.0]), ("Receivables", &[200.0, 180.0])]);
    let other = period_book(&[d25, d24], &[("Cash", &[120.0, 105.0]), ("Receivables", &[230.0, 200.0])]);
    let (b, o) = (read_bytes(base).unwrap(), read_bytes(other).unwrap());
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let s = &c.sheets[0];
    let columns: Vec<String> = s.changes.iter().filter(|c| c.kind == Kind::Column).map(describe).collect();
    assert_eq!(columns.len(), 2, "one period added, one dropped: {:?}", brief(s));
    let restated: Vec<&Change> = s.changes.iter().filter(|c| c.kind == Kind::Value).collect();
    assert_eq!(restated.len(), 1, "{:?}", brief(s));
}

/// Invoices with a column of due dates (records, not headers), and
/// optionally an amount column inserted before them.
/// Entries without a date are `filler`: text, or a number when given.
fn invoice_book(due: &[Option<f64>], filler: Option<f64>, amounts: bool) -> Vec<u8> {
    use xldif_fixtures::rust_xlsxwriter::{Format, Workbook};
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("S").unwrap();
    let date = Format::new().set_num_format("yyyy-mm-dd");
    let due_col = if amounts { 2 } else { 1 };
    sheet.write_string(0, 0, "Invoice").unwrap();
    sheet.write_string(0, due_col, "Due").unwrap();
    if amounts {
        sheet.write_string(0, 1, "Amount").unwrap();
    }
    for (r, d) in (1u32..).zip(due) {
        sheet.write_string(r, 0, format!("INV-{r}")).unwrap();
        match d {
            Some(d) => sheet.write_number_with_format(r, due_col, *d, &date).unwrap(),
            None => match filler {
                Some(n) => sheet.write_number(r, due_col, n).unwrap(),
                None => sheet.write_string(r, due_col, "on request").unwrap(),
            },
        };
        if amounts {
            sheet.write_number(r, 1, f64::from(r) * 10.0).unwrap();
        }
    }
    book.save_to_buffer().unwrap()
}

#[test]
fn date_records_do_not_key_their_column() {
    // Every due date moves a year and an amount column is inserted: the
    // due column still pairs, so its cells compare as value changes. Also
    // when the dates sit among other entries ("on request"), and when the
    // column holds a single date among them.
    // A single date over numbers is shaped like a period column under a
    // caption; it pairs through the caption's label even when it keys the
    // column.
    // Which rows hold a date, and what the other rows hold.
    type Shape = (fn(u32) -> bool, Option<f64>);
    let shapes: [Shape; 4] = [(|_| true, None), (|k| k % 2 == 0, None), (|k| k == 0, None), (|k| k == 0, Some(42.0))];
    for (mixed, (shape, filler)) in shapes.into_iter().enumerate() {
        let base: Vec<Option<f64>> = (0..12).map(|k| shape(k).then_some(45_300.0 + f64::from(k))).collect();
        let other: Vec<Option<f64>> = base.iter().map(|d| d.map(|d| d + 366.0)).collect();
        let (b, o) = (
            read_bytes(invoice_book(&base, filler, false)).unwrap(),
            read_bytes(invoice_book(&other, filler, true)).unwrap(),
        );
        let c = compare("a", &b, "b", &o, CompareOptions::default());
        let s = &c.sheets[0];
        let columns: Vec<String> = s.changes.iter().filter(|c| c.kind == Kind::Column).map(describe).collect();
        assert_eq!(columns.len(), 1, "mixed {mixed}: only the amount column is new: {columns:?}");
        let values = s.changes.iter().filter(|c| c.kind == Kind::Value).count();
        assert_eq!(values, base.iter().flatten().count(), "mixed {mixed}: {:?}", brief(s));
    }
}

/// A list of deliveries: a date (style 1), a time of day (style 2), and a
/// count, in the 1900 or the 1904 date system.
fn delivery_book(date1904: bool, rows: &[(&str, f64, f64, f64)]) -> Vec<u8> {
    let main = xldif_fixtures::raw::MAIN_NS;
    let styles = format!(
        r#"<styleSheet xmlns="{main}"><numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="164" applyNumberFormat="1"/><xf numFmtId="20" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let mut xml = String::from(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Delivery</t></is></c><c r="B1" t="inlineStr"><is><t>Due</t></is></c><c r="C1" t="inlineStr"><is><t>At</t></is></c><c r="D1" t="inlineStr"><is><t>Boxes</t></is></c></row>"#,
    );
    for (r, (label, due, at, boxes)) in (2..).zip(rows) {
        xml.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{label}</t></is></c><c r="B{r}" s="1"><v>{due}</v></c><c r="C{r}" s="2"><v>{at}</v></c><c r="D{r}"><v>{boxes}</v></c></row>"#
        ));
    }
    let book = xldif_fixtures::raw::RawBook::new()
        .workbook_rel("styles", "styles.xml")
        .part("xl/styles.xml", styles.as_bytes());
    let book = if date1904 { book.workbook_before(r#"<workbookPr date1904="1"/>"#) } else { book };
    book.sheet("Deliveries", &xml).build()
}

#[test]
fn dates_in_different_date_systems_compare_by_the_date_they_show() {
    // 2024-01-01 is 45292 in the 1900 system and 43830 in the 1904 system.
    let base = delivery_book(
        true,
        &[
            ("North depot", 43_830.0, 0.25, 12.0),
            ("South depot", 43_831.0, 0.5, 43_830.0),
            ("East depot", 43_840.0, 0.5, 7.0),
            ("West depot", 43_841.3, 0.5, 7.0),
            ("Port", 43_842.0, 0.5, 7.0),
        ],
    );
    let other = delivery_book(
        false,
        &[
            ("North depot", 45_292.0, 0.25, 12.0),
            ("South depot", 45_294.0, 0.75, 45_292.0),
            ("East depot", 45_302.0, 0.5, 7.0),
            // The same moment, where adding the offset rounds; and a fifth
            // of a second later, which the date shown does not reveal.
            ("West depot", 45_303.3, 0.5, 7.0),
            ("Port", 45_304.0 + 0.2 / 86_400.0, 0.5, 7.0),
        ],
    );
    let (b, o) = (read_bytes(base).unwrap(), read_bytes(other).unwrap());
    let c = compare("base.xlsx", &b, "other.xlsx", &o, CompareOptions::default());
    assert!(c.warnings.iter().any(|w| w.code == "date_system_mismatch"), "{:?}", c.warnings);
    let s = &c.sheets[0];
    // The same dates are the same; the count that happens to equal a
    // serial is a plain number and still compares as one.
    assert_eq!(brief(s), ["value Changed B3→B3", "value Changed C3→C3", "value Changed D3→D3", "value Changed B6→B6"]);
    assert!(s.changes[3].delta.is_some_and(|d| (d * 86_400.0 - 0.2).abs() < 1e-3), "{:?}", s.changes[3].delta);
    let side = |c: &Change| (c.base.as_ref().unwrap().date.clone(), c.other.as_ref().unwrap().date.clone());
    let (due, at, boxes) = (&s.changes[0], &s.changes[1], &s.changes[2]);
    assert_eq!(side(due), (Some("2024-01-02".into()), Some("2024-01-03".into())));
    assert_eq!(due.delta, Some(1.0), "one day later, not the serials' difference");
    // A time of day is the same serial in both systems.
    assert_eq!(side(at), (Some("12:00:00".into()), Some("18:00:00".into())));
    assert_eq!(at.delta, Some(0.25));
    assert_eq!(boxes.delta, Some(1462.0));

    // Swapped, the same cells differ the other way.
    let back = compare("other.xlsx", &o, "base.xlsx", &b, CompareOptions::default());
    assert_eq!(brief(&back.sheets[0]), brief(s));
    assert_eq!(back.sheets[0].changes[0].delta, Some(-1.0));
    // In one date system the serials are compared as before.
    let same = compare("base.xlsx", &b, "base.xlsx", &b, CompareOptions::default());
    assert!(same.sheets[0].changes.is_empty() && same.warnings.iter().all(|w| w.code != "date_system_mismatch"));
}

#[test]
fn the_report_gives_a_difference_only_between_plain_numbers() {
    use xldif_fixtures::rust_xlsxwriter::{Format, Workbook};
    // Each row: its number format, then the base and other values.
    let rows: [(&str, f64, f64); 9] = [
        ("#,##0;(#,##0)", 1_234_567.0, 1_300_000.0),
        ("0.0%", 0.125, 0.14),
        ("yyyy-mm-dd", 45_292.0, 45_293.0),
        ("[h]:mm", 1.5, 2.0),
        ("General", 0.0, 10.0),
        ("#,##0", 100.0, 100.004),
        ("General", -200.0, -150.0),
        ("0%", 0.5, 0.500_04),
        ("+#,##0", 100.0, 150.0),
    ];
    let book = |side: usize| {
        let mut book = Workbook::new();
        let sheet = book.add_worksheet();
        // Labels in column A pair the rows; the numbers are in B.
        for (r, (code, b, o)) in (0u32..).zip(rows) {
            sheet.write_string(r, 0, format!("line {r}")).unwrap();
            sheet
                .write_number_with_format(r, 1, if side == 0 { b } else { o }, &Format::new().set_num_format(code))
                .unwrap();
        }
        // A number stored as text is not a plain number.
        sheet.write_string(9, 0, "code").unwrap();
        sheet.write_string(9, 1, if side == 0 { "0042" } else { "0043" }).unwrap();
        read_bytes(book.save_to_buffer().unwrap()).unwrap()
    };
    let (b, o) = (book(0), book(1));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], false);
    let json = html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0;
    let data: serde_json::Value = serde_json::from_str(json).unwrap();
    let sheet = &data["sheets"][0];
    // The difference of each change, by its cell.
    let difs: Vec<(String, String)> = sheet["changes"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, change)| {
            let dif = &sheet["dif"][i.to_string()];
            let text = if dif.is_null() { "none".to_owned() } else { format!("{} {}", dif["text"], dif["pct"]) };
            (change["other"]["cell"].as_str().unwrap().to_owned(), text)
        })
        .collect();
    let want = [
        ("B1", r#""+65,433" "+5.3%""#),
        // Between percentages, in percentage points.
        ("B2", r#""+1.5%p" "+12.0%""#),
        // Days and durations are not amounts.
        ("B3", "none"),
        ("B4", "none"),
        // No percentage of a base of 0.
        ("B5", r#""+10" null"#),
        // A difference the format would show as 0 is written in General.
        ("B6", r#""+0.004" "+0.0040%""#),
        // The percentage is over the base's magnitude: -200 to -150 rose.
        ("B7", r#""+50" "+25.0%""#),
        // Under a percentage format, in percentage points even then.
        ("B8", r#""+0.004%p" "+0.0080%""#),
        // A format's own plus sign is not doubled.
        ("B9", r#""+50" "+50.0%""#),
        ("B10", "none"),
    ];
    assert_eq!(difs, want.map(|(cell, text)| (cell.to_owned(), text.to_owned())));
}

#[test]
fn the_report_marks_every_cell_of_a_change_filled_over_a_table() {
    // One edit over 1,000 lines and 12 months, right of a column the later
    // workbook inserts: every formula in the grids is marked with it, and it
    // is not left to the list under them.
    let book = |factor: usize, inserted: Option<&str>| {
        let first = if inserted.is_some() { 3 } else { 2 };
        let line = |r: usize| -> Vec<String> {
            let formula = |c: u32| format!("={}$1*{factor}|{}", col_name(c), r * factor);
            let own = std::iter::once(format!("line {r}")).chain(inserted.map(str::to_owned));
            own.chain((first..first + 12).map(formula)).collect()
        };
        let head = std::iter::once("Line").chain(inserted.map(|_| "Unit")).map(str::to_owned);
        let head = head.chain((1..=12).map(|m| format!("month {m}"))).collect();
        let rows: Vec<Vec<String>> = std::iter::once(head).chain((1..=1000).map(line)).collect();
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let (b, o) = (book(2, None), book(3, Some("each")));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let list = c.list(&Filter { all: true, ..Filter::default() });
    let at = list.sheets[0].changes.iter().position(|c| c.kind == Kind::Formula).unwrap();
    let filled = &list.sheets[0].changes[at];
    assert_eq!((&*filled.id, list.summary.formula), ("s0:formula:B2:M1001:C2:N1001", 1));
    assert_eq!(filled.expected.as_deref(), Some("C$1*2"));
    let html = xldif::html::render_html(&list, &b, &o, &[], false);
    let at = at.to_string();
    let marked = html.split("<td ").filter_map(|td| td.split_once('>')?.0.split_once("data-c=\"")?.1.split_once('"'));
    assert_eq!(marked.filter(|(ids, _)| ids.split(' ').any(|id| id == at)).count(), 2 * 12_000);
    // Row by row, from the block's second cell on.
    let data = html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0;
    let data: serde_json::Value = serde_json::from_str(data).unwrap();
    let expected = data["sheets"][0]["cells"][&at]["expected"].as_array().unwrap();
    assert_eq!(expected.len(), 11_999);
    assert_eq!([&expected[0], &expected[10], &expected[11]], ["D$1*2", "N$1*2", "C$1*2"]);
}

#[test]
fn the_report_holds_each_cell_of_a_folded_formula_change() {
    // Rows 8 to 11 divide by another column, below a row the later workbook
    // inserts: one change, whose own `formula` and `expected` are its first
    // cell's. The card shows the selected cell's, so the grids carry each
    // formula, and the data each `expected` and the marks that differ.
    let rows = |later: bool| -> Vec<Vec<String>> {
        let mut rows: Vec<Vec<String>> = (1..=11).map(|r| vec![format!("label {r}")]).collect();
        if later {
            rows.insert(1, vec!["inserted".into()]);
        }
        for i in 7..11 {
            let (at, column) = if later { (i + 1, "D") } else { (i, "C") };
            let n = at + 1;
            rows[at].extend([
                format!("{}", 100 + i),
                "20".into(),
                "40".into(),
                format!("=ROUND(SUM(B{n})/SUM(${column}{n}),2)|{i}"),
            ]);
        }
        rows
    };
    let book = |later| {
        let rows = rows(later);
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        read_bytes(grid_book(&[("S", &rows)])).unwrap()
    };
    let (b, o) = (book(false), book(true));
    let c = compare("a", &b, "b", &o, CompareOptions::default());
    let formulas: Vec<&Change> = sheet(&c, "S").changes.iter().filter(|c| c.kind == Kind::Formula).collect();
    assert_eq!(formulas.len(), 1, "the grouping stays");
    assert_eq!(formulas[0].id, "s0:formula:E8:E11:E9:E12");
    let html = xldif::html::render_html(&c.list(&Filter { all: true, ..Filter::default() }), &b, &o, &[], false);
    for (at, column, rows) in [("base", "C", 8..=11), ("other", "D", 9..=12)] {
        for n in rows {
            let cell = format!("data-a=\"E{n}\" data-f=\"=ROUND(SUM(B{n})/SUM(${column}{n}),2)\"");
            assert!(html.contains(&cell), "{at} E{n}");
        }
    }
    let data = html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0;
    let data: serde_json::Value = serde_json::from_str(data).unwrap();
    let s = &data["sheets"][0];
    let at = s["changes"].as_array().unwrap().iter().position(|c| c["kind"] == "formula").unwrap().to_string();
    assert_eq!(s["changes"][at.parse::<usize>().unwrap()]["expected"], "ROUND(SUM(B9)/SUM($C9),2)");
    let cells = &s["cells"][&at];
    assert_eq!(
        cells["expected"],
        serde_json::json!([
            "ROUND(SUM(B10)/SUM($C10),2)",
            "ROUND(SUM(B11)/SUM($C11),2)",
            "ROUND(SUM(B12)/SUM($C12),2)"
        ])
    );
    // The marks part where a side's row number gains a digit (E9 → E10,
    // then E10 → E11) and are shared by the last two cells.
    let marks = cells["marks"].as_array().unwrap();
    assert_eq!(marks.iter().map(|m| m[0].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2]);
    let (old, new) = ("=ROUND(SUM(B11)/SUM($C11),2)", "=ROUND(SUM(B12)/SUM($D12),2)");
    let part = |kind: u64, text: &str| -> Vec<String> {
        let parts = marks[1][1].as_array().unwrap().iter().filter(|m| m[0] == kind);
        parts.map(|m| text[m[1].as_u64().unwrap() as usize..m[2].as_u64().unwrap() as usize].to_owned()).collect()
    };
    assert_eq!((part(1, old), part(2, new)), (vec!["B11".into(), "C11".into()], vec!["B12".into(), "D12".into()]));
}
