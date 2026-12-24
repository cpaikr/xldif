//! Formula comparison through the alignment: Excel's own adjustments for
//! inserted and deleted rows are not changes; real rewrites are, with the
//! formula Excel would have produced as `expected`.

use xldif::diff::{Change, CompareOptions, Comparison, Kind, Status, compare};
use xldif::read_bytes;
use xldif_fixtures::grid_book;

type Grid<'a> = &'a [&'a [&'a str]];

fn run(base: &[(&str, Grid)], other: &[(&str, Grid)]) -> Comparison {
    let (b, o) = (read_bytes(grid_book(base)).unwrap(), read_bytes(grid_book(other)).unwrap());
    compare("base.xlsx", &b, "other.xlsx", &o, CompareOptions::default())
}

fn formulas(c: &Comparison) -> Vec<&Change> {
    c.sheets.iter().flat_map(|s| &s.changes).filter(|c| c.kind == Kind::Formula).collect()
}

const BS: Grid = &[
    &["Account", "2025"],
    &["Cash", "100"],
    &["Receivables", "200"],
    &["Total", "=SUM(B2:B3)|300"],
    &["Double", "=B4*2|600"],
];

#[test]
fn an_inserted_row_adjusts_formulas_without_changing_them() {
    let other: Grid = &[
        &["Account", "2025"],
        &["Cash", "100"],
        &["Prepaid", "50"],
        &["Receivables", "200"],
        &["Total", "=SUM(B2:B4)|350"],
        &["Double", "=B5*2|700"],
    ];
    let c = run(&[("BS", BS)], &[("BS", other)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!(c.summary.formulas_adjusted, 2);
}

#[test]
fn a_rewritten_formula_is_a_change() {
    let other: Grid = &[BS[0], BS[1], BS[2], &["Total", "=SUM(B2:B2)|100"], &["Double", "=B4*2|200"]];
    let c = run(&[("BS", BS)], &[("BS", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].id, "s0:formula:B4:B4");
    assert_eq!(f[0].base.as_ref().unwrap().formula.as_deref(), Some("SUM(B2:B3)"));
    assert_eq!(f[0].other.as_ref().unwrap().formula.as_deref(), Some("SUM(B2:B2)"));
    assert_eq!(f[0].expected, None, "nothing moved, so the base formula is what Excel would keep");
}

#[test]
fn a_rewrite_after_its_sheet_lost_the_first_row_shows_that_it_lost_it() {
    let rates: [&[&str]; 4] = [&["low", "1"], &["mid", "2"], &["high", "3"], &["top", "4"]];
    let base: Grid = &[&["Total", "=Rates!$B$1*2|2"]];
    let other: Grid = &[&["Total", "=Rates!$B$2*3|9"]];
    let c = run(&[("Sum", base), ("Rates", &rates)], &[("Sum", other), ("Rates", &rates[1..])]);
    assert_eq!(formulas(&c)[0].expected.as_deref(), Some("Rates!#REF!*2"));
}

#[test]
fn a_rewrite_after_an_insertion_shows_the_expected_formula() {
    let other: Grid = &[
        &["Account", "2025"],
        &["Prepaid", "50"],
        &["Cash", "100"],
        &["Receivables", "200"],
        &["Total", "=SUM(B3:B3)|100"],
        &["Double", "=B5*2|200"],
    ];
    let c = run(&[("BS", BS)], &[("BS", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("SUM(B3:B4)"));
}

#[test]
fn a_formula_put_in_place_of_a_value_or_replaced_by_one_is_reported() {
    let other: Grid = &[BS[0], BS[1], BS[2], &["Total", "300"], BS[4]];
    let c = run(&[("BS", BS)], &[("BS", other)]);
    let f = formulas(&c);
    assert_eq!((f.len(), f[0].status), (1, Status::OnlyBase));
    // The value is unchanged, so only the formula is listed.
    assert_eq!(c.summary.value, 0);
    let back = run(&[("BS", other)], &[("BS", BS)]);
    let f = formulas(&back);
    assert_eq!((f.len(), f[0].status, back.summary.value), (1, Status::OnlyOther, 0));
    assert_eq!(f[0].other.as_ref().unwrap().formula.as_deref(), Some("SUM(B2:B3)"));
}

#[test]
fn the_same_change_filled_down_folds_into_one() {
    let base: Grid = &[
        &["Item", "Qty", "Price", "Amount"],
        &["a", "1", "10", "=B2*C2|10"],
        &["b", "2", "10", "=B3*C3|20"],
        &["c", "3", "10", "=B4*C4|30"],
        &["d", "4", "10", "=B5*C5|40"],
    ];
    let other: Grid = &[
        &["Item", "Qty", "Price", "Amount"],
        &["a", "1", "10", "=B2*C2*1.1|11"],
        &["b", "2", "10", "=B3*C3*1.1|22"],
        &["c", "3", "10", "=B4*C4*1.1|33"],
        &["d", "4", "10", "=B5*C5|40"],
    ];
    let c = run(&[("S", base)], &[("S", other)]);
    let f = formulas(&c);
    // D2:D4 changed the same way; D5 kept its formula.
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].id, "s0:formula:D2:D4:D2:D4");
    assert_eq!(f[0].base.as_ref().unwrap().range().as_deref(), Some("D2:D4"));
    assert_eq!(c.summary.formula, 1);
}

#[test]
fn references_to_other_sheets_follow_their_alignment_and_renames() {
    let notes: Grid = &[&["Total assets", "=BS!B4|300"]];
    let bs_inserted: Grid = &[
        &["Account", "2025"],
        &["Cash", "100"],
        &["Prepaid", "50"],
        &["Receivables", "200"],
        &["Total", "=SUM(B2:B4)|350"],
        &["Double", "=B5*2|700"],
    ];
    let moved_notes: Grid = &[&["Total assets", "=BS!B5|350"]];
    let c = run(&[("BS", BS), ("Notes", notes)], &[("BS", bs_inserted), ("Notes", moved_notes)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!(c.summary.formulas_adjusted, 3);

    // A renamed sheet: references to it are renamed too, as Excel does.
    let renamed_ref: Grid = &[&["Total assets", "='Balance sheet'!B4|300"]];
    let c = run(&[("BS", BS), ("Notes", notes)], &[("Balance sheet", BS), ("Notes", renamed_ref)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!((c.summary.sheets_renamed, c.summary.formulas_adjusted), (1, 1));
}

fn as_grid(v: &[Vec<String>]) -> Vec<Vec<&str>> {
    v.iter().map(|r| r.iter().map(String::as_str).collect()).collect()
}

#[test]
fn unlabelled_formula_rows_align_after_an_insertion() {
    let rows = |offset: usize| -> Vec<Vec<String>> {
        let mut out: Vec<Vec<String>> = Vec::new();
        if offset == 1 {
            out.push(vec!["999".into(), "=A1*2|1998".into()]);
        }
        for i in 1..=30 {
            let r = i + offset;
            out.push(vec![format!("{}", i * 10), format!("=A{r}*2|{}", i * 20)]);
        }
        out
    };
    let (b, o) = (rows(0), rows(1));
    let (gb, go) = (as_grid(&b), as_grid(&o));
    let rb: Vec<&[&str]> = gb.iter().map(Vec::as_slice).collect();
    let ro: Vec<&[&str]> = go.iter().map(Vec::as_slice).collect();
    let c = run(&[("S", &rb)], &[("S", &ro)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!((c.summary.rows_only_other, c.summary.value, c.summary.formulas_adjusted), (1, 0, 30));
}

#[test]
fn a_reference_lost_with_a_deleted_row_is_a_change() {
    // Row 3 (C) deleted: Excel turns references to it into #REF!. Nobody
    // typed that, and what Excel would have made of the formula says so.
    let base: Grid = &[
        &["A", "1"],
        &["B", "2", "=#REF!*2|0"],
        &["C", "3"],
        &["D", "4", "=B2+B3+B2|7"],
        &["E", "5", "=SUM(B3:C3)|3"],
        &["F", "6", "=B4|4"],
        &["G", "7", "=SUM(B2:B3)|5"],
    ];
    let other: Grid = &[
        &["A", "1"],
        &["B", "2", "=#REF!*2|0"],
        &["D", "4", "=B2+#REF!+B2|0"],
        &["E", "5", "=SUM( #REF! )|0"],
        &["F", "6", "=B3|4"],
        &["G", "7", "=SUM(B2:B2)|2"],
    ];
    let notes: Grid = &[&["x", "=BS!B3|3"]];
    let notes_after: Grid = &[&["x", "=BS!#REF!|0"]];
    let c = run(&[("BS", base), ("Notes", notes)], &[("BS", other), ("Notes", notes_after)]);
    let f = formulas(&c);
    let found: Vec<_> = f.iter().map(|c| (c.id.as_str(), c.expected.as_deref())).collect();
    let lost = [
        ("s0:formula:C4:C3", Some("B2+#REF!+B2")),
        ("s0:formula:C5:C4", Some("SUM( #REF! )")),
        ("s1:formula:B1:B1", Some("BS!#REF!")),
    ];
    assert_eq!(found, lost);
    assert!(f.iter().all(|c| c.expected == c.other.as_ref().unwrap().formula));
    // One that was lost before, one that moved, and a range with a row left
    // are none.
    assert_eq!(c.summary.formulas_adjusted, 2);
}

#[test]
fn blank_spacer_rows_next_to_an_insertion_map_with_it() {
    let base: Grid = &[&["Item", "Amount"], &["a", "1"], &["b", "2"], &["c", "3"], &[], &["Total", "=SUM(B2:B5)|6"]];
    // A line item added above the spacer row.
    let inserted: Grid =
        &[&["Item", "Amount"], &["a", "1"], &["b", "2"], &["c", "3"], &["d", "4"], &[], &["Total", "=SUM(B2:B6)|10"]];
    let c = run(&[("S", base)], &[("S", inserted)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    // A line item deleted above the spacer row.
    let deleted: Grid = &[&["Item", "Amount"], &["a", "1"], &["b", "2"], &[], &["Total", "=SUM(B2:B4)|3"]];
    let c = run(&[("S", base)], &[("S", deleted)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
}

#[test]
fn a_total_left_unchanged_over_an_inserted_row_is_a_change() {
    let other: Grid =
        &[BS[0], BS[1], &["Prepaid", "50"], BS[2], &["Total", "=SUM(B2:B3)|150"], &["Double", "=B5*2|300"]];
    let c = run(&[("BS", BS)], &[("BS", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("SUM(B2:B4)"));
}

/// Excel doesn't extend a total for a row put right above or below its lines,
/// and takes a line that moved away out of it. Nobody touched the formula then.
#[test]
fn a_total_without_a_line_put_beside_it_or_moved_out_of_it_is_not_a_change() {
    let sections = |current: &[[&'static str; 2]], long: &[[&'static str; 2]], totals: [&str; 2]| {
        let line = |line: &[&str; 2]| line.map(str::to_owned).to_vec();
        let mut lines = vec![vec!["Current".to_owned()]];
        lines.extend(current.iter().map(line));
        lines.push(line(&["Total current", totals[0]]));
        lines.push(vec!["Long term".to_owned()]);
        lines.extend(long.iter().map(line));
        lines.push(line(&["Total long term", totals[1]]));
        lines
    };
    let [cash, stock, loan, bank] = [["Cash", "10"], ["Stock", "20"], ["Loan", "30"], ["Bank", "40"]];
    let [bonds, lease, land] = [["Bonds", "50"], ["Lease", "60"], ["Land", "70"]];
    let new = ["New", "7"];
    let (current, long) = ([cash, stock, loan, bank], [bonds, lease, land]);
    let base = sections(&current, &long, ["=SUM(B2:B5)|100", "=SUM(B8:B10)|180"]);
    let found = |other: &[Vec<String>]| {
        let (b, o) = (as_grid(&base), as_grid(other));
        let (b, o): (Vec<&[&str]>, Vec<&[&str]>) =
            (b.iter().map(Vec::as_slice).collect(), o.iter().map(Vec::as_slice).collect());
        let c = run(&[("S", &b)], &[("S", &o)]);
        assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
        let computed = c.sheets[0].changes.iter().filter(|c| c.computed).map(|c| c.delta.unwrap()).collect::<Vec<_>>();
        (c.summary.rows_only_other, c.summary.rows_moved, computed)
    };
    // Above the first line of a total, and below its last.
    let above = sections(&[new, cash, stock, loan, bank], &long, ["=SUM(B3:B6)|100", "=SUM(B9:B11)|180"]);
    assert_eq!(found(&above), (1, 0, vec![]));
    let below = sections(&[cash, stock, loan, bank, new], &long, ["=SUM(B2:B5)|100", "=SUM(B9:B11)|180"]);
    assert_eq!(found(&below), (1, 0, vec![]));
    // From one section to the other: both totals changed.
    let moved = sections(&[cash, stock, bank], &[bonds, loan, lease, land], ["=SUM(B2:B4)|70", "=SUM(B7:B10)|210"]);
    assert_eq!(found(&moved), (0, 1, vec![-30.0, 30.0]));
}

#[test]
fn a_total_down_to_a_blank_row_left_unchanged_over_inserted_rows_is_a_change() {
    // The total covers the spacer row as well, which no row pairs with. Two
    // lines were added above it and the total no longer reaches the second.
    let base: Grid = &[&["Item", "Amount"], &["a", "1"], &["b", "2"], &[], &["Total", "=SUM(B2:B4)|3"]];
    let other: Grid =
        &[&["Item", "Amount"], &["a", "1"], &["b", "2"], &["c", "4"], &["d", "8"], &[], &["Total", "=SUM(B2:B4)|7"]];
    let c = run(&[("S", base)], &[("S", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("SUM(B2:B6)"));
}

#[test]
fn folded_ranges_cover_only_changed_cells() {
    // The same edit on both sides of an inserted row: a folded range would
    // cover the inserted row too, so the edits stay separate, each with the
    // same adjusted formula.
    let base: Grid = &[&["k", "v", "r"], &["a", "1", "=B2*2|2"], &["b", "2", "=B3*2|4"]];
    let other: Grid = &[&["k", "v", "r"], &["a", "1", "=B2*3|3"], &["new", "9"], &["b", "2", "=B4*3|6"]];
    let c = run(&[("S", base)], &[("S", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(f.iter().all(|c| c.base.as_ref().unwrap().range().is_none()));
}

/// The formula changes, by id without the sheet's part, between two tables of
/// lines by month whose formulas are `=B$1*<factor>`: one table's lines,
/// months, and factors, then the other's.
fn filled(base: (&[&str], &[&str], Factor), other: (&[&str], &[&str], Factor)) -> Vec<(String, Option<String>)> {
    let table = |(lines, months, factor): (&[&str], &[&str], Factor)| -> Vec<Vec<String>> {
        let head = std::iter::once("Line").chain(months.iter().copied()).map(str::to_owned).collect();
        let line = |line: &&str| {
            let formula =
                |(month, col): (&&str, u32)| format!("={}$1*{}|1", xldif::cellref::col_name(col), factor(line, month));
            std::iter::once(format!("line {line}")).chain(months.iter().zip(2..).map(formula)).collect()
        };
        std::iter::once(head).chain(lines.iter().map(line)).collect()
    };
    let (b, o) = (table(base), table(other));
    let (gb, go) = (as_grid(&b), as_grid(&o));
    let rb: Vec<&[&str]> = gb.iter().map(Vec::as_slice).collect();
    let ro: Vec<&[&str]> = go.iter().map(Vec::as_slice).collect();
    let c = run(&[("S", &rb)], &[("S", &ro)]);
    let f = formulas(&c);
    assert_eq!(c.summary.formula, f.len());
    f.iter().map(|c| (c.id.replacen("s0:formula:", "", 1), c.expected.clone())).collect()
}

type Factor<'a> = &'a dyn Fn(&str, &str) -> u32;

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

#[test]
fn the_same_change_filled_over_a_table_folds_into_one() {
    let lines = ["a", "b", "c", "d"];
    let ids = |other: Factor| -> Vec<String> {
        let found = filled((&lines, &MONTHS, &|_, _| 2), (&lines, &MONTHS, other));
        found.into_iter().map(|(id, _)| id).collect()
    };
    // Three lines over twelve months.
    assert_eq!(ids(&|line, _| if line == "d" { 2 } else { 3 }), ["B2:M4:B2:M4"]);
    // One line across.
    assert_eq!(ids(&|line, _| if line == "b" { 3 } else { 2 }), ["B3:M3:B3:M3"]);
    // March kept its formula in line c, so its fill is shorter, and May has
    // an edit of its own: a fold covers only cells with its change.
    let uneven = |line: &str, month: &str| match (line, month) {
        ("d", _) | ("c", "mar") => 2,
        (_, "may") => 4,
        _ => 3,
    };
    assert_eq!(ids(&uneven), ["B2:C4:B2:C4", "D2:D3:D2:D3", "E2:E4:E2:E4", "F2:F4:F2:F4", "G2:M4:G2:M4"]);
    // The first month alone stops a line short of the others.
    let shorter = |line: &str, month: &str| if line == "d" || (line, month) == ("c", "jan") { 2 } else { 3 };
    assert_eq!(ids(&shorter), ["B2:B3:B2:B3", "C2:M4:C2:M4"]);
}

#[test]
fn a_change_filled_over_a_table_stops_at_inserted_rows_and_columns() {
    // A line inserted above c and a month above April: a fold across either
    // would cover it too.
    let mut months = MONTHS.to_vec();
    months.insert(3, "extra");
    let found = filled((&["a", "b", "c"], &MONTHS, &|_, _| 2), (&["a", "b", "new", "c"], &months, &|_, _| 3));
    let april = Some("F$1*2".to_owned());
    let want = [("B2:D3:B2:D3", None), ("E2:M3:F2:N3", april.clone()), ("B4:D4:B5:D5", None), ("E4:M4:F5:N5", april)];
    assert_eq!(found, want.map(|(id, expected)| (id.to_owned(), expected)));
}

#[test]
fn a_change_on_a_moved_row_folds_with_nothing() {
    let months = &MONTHS[..2];
    let found = filled(
        (&["a", "b", "c", "d", "e", "f", "g"], months, &|_, _| 2),
        (&["a", "d", "e", "f", "g", "b", "c"], months, &|line, _| if "abc".contains(line) { 3 } else { 2 }),
    );
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["B2:C2:B2:C2", "B3:B7", "C3:C7", "B4:B8", "C4:C8"]);
}

#[test]
fn unchanged_text_that_now_reads_a_moved_cell_is_a_change() {
    let base: Grid = &[&["a", "1"], &["b", "2"], &["ref", "=B2|2"]];
    // A row inserted above "b": B2's content moved to B3, but the formula still reads B2.
    let other: Grid = &[&["a", "1"], &["new", "5"], &["b", "2"], &["ref", "=B2|5"]];
    let c = run(&[("S", base)], &[("S", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("B3"));
}

const CHECKS: Grid =
    &[&["Item", "Amount"], &["Revenue", "100"], &["Cost", "100"], &["Tax", "5"], &["Check", "=B2|100"]];

#[test]
fn unchanged_text_over_a_deleted_row_reads_the_row_that_took_its_place() {
    // Revenue was deleted and Cost moved up into row 2: `=B2` reads Cost now,
    // and its cached value hides that.
    let other: Grid = &[CHECKS[0], CHECKS[2], CHECKS[3], &["Check", "=B2|100"]];
    let c = run(&[("PL", CHECKS)], &[("PL", other)]);
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].id, "s0:formula:B5:B4");
    assert_eq!(f[0].expected.as_deref(), Some("#REF!"));
    assert_eq!(c.summary.value, 0);
}

#[test]
fn unchanged_text_over_a_row_replaced_in_place_is_not_a_change() {
    // Row 2 holds an unrelated line on each side: nothing else moved, so the
    // formula still reads row 2 and was not touched.
    let other: Grid = &[CHECKS[0], &["Grants", "7"], CHECKS[2], CHECKS[3], &["Check", "=B2|7"]];
    let c = run(&[("PL", CHECKS)], &[("PL", other)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
}

#[test]
fn a_malformed_formula_compares_as_written() {
    let base: Grid = &[&["x", "1"], &["y", "=A1+1|2"]];
    for broken in ["=A1+[|2", "=A1+[é|2", "='|2", "=\"|2", "=A1+#|2"] {
        let other: Grid = &[&["x", "1"], &["y", broken]];
        let c = run(&[("S", base)], &[("S", other)]);
        assert_eq!(formulas(&c).len(), 1, "{broken}");
        let same = run(&[("S", other)], &[("S", other)]);
        assert!(formulas(&same).is_empty(), "{broken}");
    }
}

#[test]
fn unchanged_text_over_a_removed_blank_row_is_a_change() {
    // The spacer in row 5 was removed and D moved up into it: `=B5` read
    // nothing and now reads D; the total now covers D as well.
    let base: Grid = &[
        &["Item", "Amount", "", "=B5|0"],
        &["A", "1"],
        &["B", "2"],
        &["C", "3", "", "=SUM(B2:B5)|6"],
        &[],
        &["D", "4"],
    ];
    let other: Grid =
        &[&["Item", "Amount", "", "=B5|4"], &["A", "1"], &["B", "2"], &["C", "3", "", "=SUM(B2:B5)|10"], &["D", "4"]];
    let c = run(&[("S", base)], &[("S", other)]);
    let f = formulas(&c);
    assert_eq!(f.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["s0:formula:D1:D1", "s0:formula:D4:D4"]);
    // The removed row is a deleted row to the formulas over it, as to Excel.
    assert_eq!(f[0].expected.as_deref(), Some("#REF!"));
    assert_eq!(f[1].expected.as_deref(), Some("SUM(B2:B4)"));
}

#[test]
fn unchanged_text_reading_another_sheet_follows_that_sheets_deleted_row() {
    let notes: Grid = &[&["Revenue per PL", "=PL!B2|100"]];
    let other: Grid = &[CHECKS[0], CHECKS[2], CHECKS[3], &["Check", "=B3|5"]];
    let c = run(&[("PL", CHECKS), ("Notes", notes)], &[("PL", other), ("Notes", notes)]);
    let f: Vec<&Change> = formulas(&c).into_iter().filter(|c| c.id.starts_with("s1:")).collect();
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("PL!#REF!"));
}

#[test]
fn unchanged_range_over_rows_reordered_inside_it_is_not_a_change() {
    // A moved from row 2 to row 4. The total still covers the same four
    // rows; the single reference to B2 now reads B's amount.
    let base: Grid = &[
        &["Item", "Amount", "", "=SUM(B2:B5)|10", "=B2|1"],
        &["Alpha", "1"],
        &["Bravo", "2"],
        &["Charlie", "3"],
        &["Delta", "4"],
    ];
    let other: Grid = &[
        &["Item", "Amount", "", "=SUM(B2:B5)|10", "=B2|2"],
        &["Bravo", "2"],
        &["Charlie", "3"],
        &["Alpha", "1"],
        &["Delta", "4"],
    ];
    let c = run(&[("S", base)], &[("S", other)]);
    let f = formulas(&c);
    assert_eq!(f.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["s0:formula:E1:E1"], "{f:?}");
}

#[test]
fn a_reference_to_a_row_typed_over_follows_its_place() {
    // A line was added at the top and the last line typed over: Excel moved
    // the total and the reference down a row, and the total still ends on
    // that line.
    let sheet = |lines: &[[&'static str; 2]], total: &'static str, last: &'static str| -> Vec<[&'static str; 2]> {
        [&[["Item", "Amount"]], lines, &[["Total", total], ["Last", last]]].concat()
    };
    let grids = |rows: &[[&'static str; 2]]| -> Vec<Vec<&'static str>> { rows.iter().map(|r| r.to_vec()).collect() };
    let compare = |base: Vec<[&'static str; 2]>, other: Vec<[&'static str; 2]>| {
        let (base, other) = (grids(&base), grids(&other));
        let (base, other): (Vec<&[&str]>, Vec<&[&str]>) =
            (base.iter().map(Vec::as_slice).collect(), other.iter().map(Vec::as_slice).collect());
        run(&[("S", &base)], &[("S", &other)])
    };
    let lines = [["Rent", "10"], ["Wages", "20"], ["Fuel", "30"]];
    let base = sheet(&lines, "=SUM(B2:B4)|60", "=B4|30");
    let new = ["Audit", "5"];
    let edited = [new, lines[0], lines[1], ["Unrelated", "777"]];
    let c = compare(base.clone(), sheet(&edited, "=SUM(B3:B5)|807", "=B5|777"));
    assert_eq!((c.summary.rows_only_base, c.summary.rows_only_other), (1, 2));
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    // One that takes in the line added above is a change.
    let c = compare(base, sheet(&edited, "=SUM(B2:B5)|812", "=B5|777"));
    let f = formulas(&c);
    assert_eq!(f.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["s0:formula:B5:B6"], "{f:?}");
}

#[test]
fn a_total_that_leaves_out_a_line_it_had_is_a_change() {
    // Excel's own adjustment leaves out a line that was moved past the
    // others, and one inserted where the last one was deleted. The rows alone
    // would not say that the total no longer has it.
    const LINES: [[&str; 2]; 6] =
        [["Rent", "10"], ["Wages", "20"], ["Fuel", "30"], ["Paper", "40"], ["Unrelated", "777"], ["Another", "555"]];
    let sheet = |lines: &[usize], total: &'static str| -> Vec<Vec<&'static str>> {
        let lines = lines.iter().map(|&i| LINES[i]);
        [["Item", "Amount"]].into_iter().chain(lines).chain([["Total", total]]).map(Vec::from).collect()
    };
    let listed = |base: &[usize], other: &[usize], total: &'static str| {
        let (base, other) = (sheet(base, "=SUM(B2:B5)|100"), sheet(other, total));
        let (base, other): (Vec<&[&str]>, Vec<&[&str]>) =
            (base.iter().map(Vec::as_slice).collect(), other.iter().map(Vec::as_slice).collect());
        let c = run(&[("S", &base)], &[("S", &other)]);
        formulas(&c).iter().map(|f| f.expected.clone().unwrap_or_default()).collect::<Vec<_>>()
    };
    let lines = [0, 1, 2, 3];
    // The first line goes last, the last one first, and one between them last.
    assert_eq!(listed(&lines, &[1, 2, 3, 0], "=SUM(B2:B4)|90"), [""]);
    assert_eq!(listed(&lines, &[3, 0, 1, 2], "=SUM(B3:B5)|60"), [""]);
    assert_eq!(listed(&lines, &[0, 2, 3, 1], "=SUM(B2:B4)|80"), [""]);
    for order in [[1, 2, 3, 0], [3, 0, 1, 2], [0, 2, 3, 1]] {
        assert!(listed(&lines, &order, "=SUM(B2:B5)|100").is_empty(), "{order:?}");
    }
    // The same with a line inserted below, which the total may have or not.
    let below = [1, 2, 3, 0, 5];
    assert_eq!(listed(&lines, &below, "=SUM(B2:B4)|90"), ["SUM(B2:B6)"]);
    assert!(listed(&lines, &below, "=SUM(B2:B5)|100").is_empty());
    assert!(listed(&lines, &below, "=SUM(B2:B6)|655").is_empty());
    // The last line was typed over, also below a line inserted among them.
    assert!(listed(&lines, &[0, 1, 2, 4], "=SUM(B2:B5)|837").is_empty());
    assert_eq!(listed(&lines, &[0, 1, 2, 4], "=SUM(B2:B4)|60"), [""]);
    assert_eq!(listed(&lines, &[0, 5, 1, 2, 4], "=SUM(B2:B5)|615"), ["SUM(B2:B6)"]);
    // Either of two lines may be the one typed over it, and a line inserted
    // below the last one was never in the total.
    assert!(listed(&lines, &[0, 1, 2, 4, 5], "=SUM(B2:B5)|837").is_empty());
    assert!(listed(&lines, &[0, 1, 2, 4, 5], "=SUM(B2:B6)|1392").is_empty());
    assert!(listed(&lines, &[0, 1, 2, 3, 5], "=SUM(B2:B5)|100").is_empty());
    // Every line was replaced: the total covers those there are now, or has
    // lost its cells.
    assert!(listed(&[0, 1, 2, 3], &[4, 5], "=SUM(B2:B3)|1332").is_empty());
    assert_eq!(listed(&[0, 1, 2, 3], &[4, 5], "=SUM(B2:B2)|777"), ["SUM(B2:B3)"]);
    assert_eq!(listed(&[0, 1, 2, 3], &[4, 5], "=SUM(#REF!)|0"), ["SUM(#REF!)"]);
}

#[test]
fn a_range_on_rows_that_moved_together_goes_with_them() {
    // Loans, with a line of its own total, moved above the assets, and one
    // loan was repaid. What reads only those rows reads them there.
    let base: Grid = &[
        &["Item", "Opening", "Change", "Closing"],
        &["Cash", "1", "2", "=SUM(B2:C2)|3"],
        &["Land", "3", "4", "=SUM(B3:C3)|7"],
        &["Stock", "5", "6", "=SUM(B4:C4)|11"],
        &["Assets", "9", "12", "=SUM(D2:D4)|21"],
        &["Bank loan", "7", "8", "=SUM(B6:C6)|15"],
        &["Bridge loan", "9", "1", "=SUM(B7:C7)|10"],
        &["Bond", "2", "2", "=SUM(B8:C8)|4"],
        &["Loans", "18", "11", "=SUM(D6:D8)|29"],
        &["Net", "", "", "=D5-SUM(D6:D8)|-8"],
    ];
    let other: Grid = &[
        base[0],
        &["Bank loan", "7", "8", "=SUM(B2:C2)|15"],
        &["Bond", "2", "2", "=SUM(B3:C3)|4"],
        &["Loans", "9", "10", "=SUM(D2:D3)|19"],
        &["Cash", "1", "2", "=SUM(B5:C5)|3"],
        &["Land", "3", "4", "=SUM(B6:C6)|7"],
        &["Stock", "5", "6", "=SUM(B7:C7)|11"],
        &["Assets", "9", "12", "=SUM(D5:D7)|21"],
        &["Net", "", "", "=D8-SUM(D2:D3)|2"],
    ];
    // Its lines may have been put in another order, too.
    let mut sorted = other.to_vec();
    sorted.swap(1, 2);
    sorted[1] = &["Bond", "2", "2", "=SUM(B2:C2)|4"];
    sorted[2] = &["Bank loan", "7", "8", "=SUM(B3:C3)|15"];
    for (base, other) in [(base, other), (other, base), (base, &sorted[..]), (&sorted[..], base)] {
        let c = run(&[("S", base)], &[("S", other)]);
        assert_eq!(c.summary.rows_moved, 3);
        assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    }
    // Then a total without the line that was put first has lost it.
    sorted[3] = &["Loans", "9", "10", "=SUM(D3:D3)|15"];
    let c = run(&[("S", base)], &[("S", &sorted)]);
    let f = formulas(&c);
    let listed: Vec<_> = f.iter().map(|c| (c.id.as_str(), c.expected.as_deref())).collect();
    assert_eq!(listed, [("s0:formula:D9:D4", Some("SUM(D2:D3)"))]);
}

/// A sheet of labelled formulas (`label`, `formula`, cached result) in a
/// workbook that links to `links`, in that order, with one defined name.
fn linked_book(links: &[&str], rows: &[(&str, &str, f64)], rate: &str) -> xldif::model::Workbook {
    use std::fmt::Write as _;
    let mut xml = String::new();
    for (r, (label, formula, result)) in (1..).zip(rows) {
        let _ = write!(
            xml,
            r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{label}</t></is></c><c r="B{r}"><f>{formula}</f><v>{result}</v></c></row>"#
        );
    }
    let mut book = xldif_fixtures::raw::RawBook::new()
        .sheet("Summary", &xml)
        .workbook_after(&format!(r#"<definedNames><definedName name="Rate">{rate}</definedName></definedNames>"#));
    for target in links {
        book = book.external_link(target);
    }
    read_bytes(book.build()).unwrap()
}

fn compare_books(base: &xldif::model::Workbook, other: &xldif::model::Workbook) -> Comparison {
    compare("base.xlsx", base, "other.xlsx", other, CompareOptions::default())
}

/// `id status base→other` for each workbook-level change.
fn objects(c: &Comparison) -> Vec<String> {
    let text = |l: &Option<xldif::diff::Location>| l.as_ref().and_then(|l| l.text.clone()).unwrap_or_default();
    c.objects.iter().map(|o| format!("{} {:?} {}→{}", o.id, o.status, text(&o.base), text(&o.other))).collect()
}

#[test]
fn a_renumbered_external_link_is_not_a_formula_change() {
    // The other workbook gained a link to Budget.xlsx as its first, so
    // Prices.xlsx is [2] there and Rates.xlsx is [3].
    let base = linked_book(
        &["Prices.xlsx", "Rates.xlsx"],
        &[
            ("Widgets", "[1]Sheet1!A1*2", 20.0),
            ("Rate", "'[2]Year end'!$B$2+[2]!Margin", 3.0),
            ("Total", "SUM(B1:B2)", 23.0),
        ],
        "[2]Sheet1!$A$1",
    );
    let other = linked_book(
        &["Budget.xlsx", "prices.xlsx", "Rates.xlsx"],
        &[
            ("Widgets", "[2]Sheet1!A1*2", 20.0),
            ("Rate", "'[3]Year end'!$B$2+[3]!Margin", 3.0),
            ("Total", "SUM(B1:B2)", 23.0),
        ],
        "[3]Sheet1!$A$1",
    );
    for (c, added) in [
        (compare_books(&base, &other), "externalLink:-:1 OnlyOther →Budget.xlsx"),
        (compare_books(&other, &base), "externalLink:1:- OnlyBase Budget.xlsx→"),
    ] {
        assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
        assert_eq!(c.summary.formulas_adjusted, 0);
        // The defined name follows its link too; only the new link is listed.
        assert_eq!(objects(&c), [added]);
        assert_eq!(c.objects[0].kind, Kind::ExternalLink);
        assert_eq!(c.summary.objects, 1);
    }
}

#[test]
fn a_link_pointed_at_another_file_is_one_change() {
    // The same formula text on both sides, reading another file: the link
    // is the change, not each formula through it.
    let rows: &[(&str, &str, f64)] = &[("Opening", "[1]Sheet1!A1", 10.0), ("Closing", "[1]Sheet1!A2+1", 12.0)];
    let base = linked_book(&["FY2024.xlsx"], rows, "Summary!$B$1");
    let other = linked_book(&["FY2025.xlsx"], rows, "Summary!$B$1");
    let c = compare_books(&base, &other);
    assert_eq!(objects(&c), ["externalLink:1:1 Changed FY2024.xlsx→FY2025.xlsx"]);
    assert_eq!(c.objects[0].properties[0].name, "target");
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    // A link removed outright leaves its formulas reading a file the other
    // workbook has no number for: those are listed, with the file named.
    let removed = linked_book(&[], &[("Opening", "A5", 10.0), ("Closing", "A6+1", 12.0)], "Summary!$B$1");
    let c = compare_books(&base, &removed);
    assert_eq!(objects(&c), ["externalLink:1:- OnlyBase FY2024.xlsx→"]);
    let f = formulas(&c);
    assert_eq!(f.len(), 2, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("[FY2024.xlsx]Sheet1!A1"));
    // The same workbook against itself still has nothing to report.
    let same = compare_books(&base, &base);
    assert!(formulas(&same).is_empty() && same.objects.is_empty());
}

#[test]
fn a_rewrite_through_a_renumbered_link_shows_the_expected_formula() {
    let base = linked_book(&["Prices.xlsx", "Rates.xlsx"], &[("Widgets", "[1]Sheet1!A1+1", 11.0)], "[1]Sheet1!$A$1");
    let other = linked_book(&["Rates.xlsx", "Prices.xlsx"], &[("Widgets", "[2]Sheet1!A1+2", 12.0)], "[1]Sheet1!$A$1");
    let c = compare_books(&base, &other);
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].base.as_ref().unwrap().formula.as_deref(), Some("[1]Sheet1!A1+1"));
    assert_eq!(f[0].expected.as_deref(), Some("[2]Sheet1!A1+1"));
    // Both files are linked on both sides, so no link is listed; the name
    // kept its text and so now reads the other file.
    assert_eq!(objects(&c), ["name:Rate Changed [1]Sheet1!$A$1→[1]Sheet1!$A$1"]);
    assert_eq!(c.objects[0].expected.as_deref(), Some("[2]Sheet1!$A$1"));
}

#[test]
fn a_validation_list_follows_a_renumbered_link() {
    // A list validation whose source is in another workbook. The other
    // workbook links to one more file first, so the same source is `[2]`.
    let book = |links: &[&str], source: &str| {
        let main = xldif_fixtures::raw::MAIN_NS;
        let xml = format!(
            r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><dataValidations count="1"><dataValidation type="list" sqref="A1"><formula1>{source}</formula1></dataValidation></dataValidations></worksheet>"#
        );
        let mut book = xldif_fixtures::raw::RawBook::new().sheet_part("Entry", &xml);
        for target in links {
            book = book.external_link(target);
        }
        read_bytes(book.build()).unwrap()
    };
    let validations = |c: &Comparison| c.sheets[0].changes.iter().filter(|c| c.kind == Kind::Validation).count();
    let base = book(&["Lists.xlsx"], "[1]Codes!$A$1:$A$9");
    let renumbered = book(&["Budget.xlsx", "Lists.xlsx"], "[2]Codes!$A$1:$A$9");
    assert_eq!(validations(&compare_books(&base, &renumbered)), 0);
    // The same number for the new first link reads another file.
    let another = book(&["Budget.xlsx", "Lists.xlsx"], "[1]Codes!$A$1:$A$9");
    assert_eq!(validations(&compare_books(&base, &another)), 1);
}

#[test]
fn rows_of_linked_formulas_pair_through_a_renumbered_link() {
    // Rows with no labels, each a formula into another workbook, and a row
    // inserted. The link is `[1]` in one workbook and `[2]` in the other, so
    // a row's formula is the same token on both sides only when read in one
    // numbering; otherwise each row shares its value alone, too little to
    // pair.
    let book = |links: &[&str], link: u32, bump: u32, extra: bool| {
        use std::fmt::Write as _;
        let mut xml = String::new();
        let mut r = 1;
        for i in 0..12u32 {
            if extra && i == 5 {
                let _ = write!(xml, r#"<row r="{r}"><c r="A{r}"><v>999</v></c></row>"#);
                r += 1;
            }
            let _ = write!(
                xml,
                r#"<row r="{r}"><c r="A{r}"><f>[{link}]Data!$A${}</f><v>{}</v></c></row>"#,
                i + 1,
                i * 10 + bump
            );
            r += 1;
        }
        let mut book = xldif_fixtures::raw::RawBook::new().sheet("Pull", &xml);
        for target in links {
            book = book.external_link(target);
        }
        read_bytes(book.build()).unwrap()
    };
    let (base, other) = (book(&["Data.xlsx"], 1, 0, false), book(&["Budget.xlsx", "Data.xlsx"], 2, 0, true));
    let c = compare_books(&base, &other);
    assert_eq!((c.summary.rows_only_other, c.summary.rows_only_base, c.summary.value), (1, 0, 0), "{:?}", c.summary);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
}

const CALC: Grid = &[&["Rate table", "2025"], &["Base", "3"], &["Extra", "4"], &["Low", "5"], &["High", "6"]];

/// `formulas` in column B of a sheet called Notes, each beside a label.
fn notes<'a>(formulas: &[&'a str]) -> Vec<[&'a str; 2]> {
    const LABELS: [&str; 9] = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india"];
    LABELS.iter().zip(formulas).map(|(label, f)| [*label, *f]).collect()
}

/// Compares a workbook of First, a sheet of figures, End, and Notes, with
/// the figures on `sheet` and the formulas on Notes given for each side.
fn renamed(base: (&str, Grid, &[&str]), other: (&str, Grid, &[&str])) -> Comparison {
    let first: Grid = &[&["Cover", "11"]];
    let end: Grid = &[&["Back page", "22"]];
    let (nb, no) = (notes(base.2), notes(other.2));
    let (nb, no): (Vec<&[&str]>, Vec<&[&str]>) =
        (nb.iter().map(|r| &r[..]).collect(), no.iter().map(|r| &r[..]).collect());
    run(
        &[("First", first), (base.0, base.1), ("End", end), ("Notes", &nb)],
        &[("First", first), (other.0, other.1), ("End", end), ("Notes", &no)],
    )
}

#[test]
fn a_renamed_sheet_is_followed_wherever_a_formula_names_it() {
    let c = renamed(
        (
            "Calc",
            CALC,
            &[
                "=Calc!Rate*2|6",
                "=Calc!#REF!+1|0",
                "=SUM(Calc:End!B9)|0",
                "=SUM(First:Calc!B9)|0",
                "=SUM([1]Calc:End!B9)|0",
                "=[1]Calc!Rate|0",
            ],
        ),
        (
            "Model",
            CALC,
            &[
                "=Model!Rate*2|6",
                "=Model!#REF!+1|0",
                "=SUM(Model:End!B9)|0",
                "=SUM(First:Model!B9)|0",
                // Another workbook's sheet of that name was not renamed.
                "=SUM([1]Calc:End!B9)|0",
                "=[1]Calc!Rate|0",
            ],
        ),
    );
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!((c.summary.sheets_renamed, c.summary.formulas_adjusted), (1, 4));

    // Names that need quotes, on either side.
    let c = renamed(
        ("Old name", CALC, &["='Old name'!Rate|3", "=SUM('Old name:End'!B9)|0"]),
        ("New name", CALC, &["='New name'!Rate|3", "=SUM('New name:End'!B9)|0"]),
    );
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!(c.summary.formulas_adjusted, 2);

    // Another name of the same sheet is a rewrite, and what was expected is
    // the old one under the new sheet name.
    let c = renamed(("Calc", CALC, &["=Calc!Rate|3"]), ("New name", CALC, &["='New name'!Extra|4"]));
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("'New name'!Rate"));
}

#[test]
fn a_three_d_reference_keeps_its_cells_when_an_end_is_renamed() {
    // A row inserted in the renamed sheet moves its own cells, but the span
    // reads B2 of every sheet in it.
    let later: Grid = &[CALC[0], &["New", "9"], CALC[1], CALC[2], CALC[3], CALC[4]];
    let c = renamed(
        ("Calc", CALC, &["=SUM(Calc:End!B2)|3", "=Calc!B2|3"]),
        ("Model", later, &["=SUM(Model:End!B2)|9", "=Model!B3|3"]),
    );
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!(c.summary.formulas_adjusted, 2);
}

#[test]
fn a_rename_alone_does_not_list_a_total_over_a_row_replaced_in_place() {
    // The last line of the total was replaced by another. Its formula was not
    // touched, whether or not its sheet was renamed.
    let later: Grid = &[CALC[0], CALC[1], CALC[2], CALC[3], &["Unrelated", "77"]];
    for name in ["Calc", "Model"] {
        let formula = format!("=SUM({name}!B2:B5)|89");
        let c = renamed(("Calc", CALC, &["=SUM(Calc!B2:B5)|18"]), (name, later, &[&formula]));
        assert!(formulas(&c).is_empty(), "{name}: {:?}", formulas(&c));
    }
}

#[test]
fn a_formula_left_on_a_renamed_sheets_old_name_is_a_change() {
    // Excel renames the sheet in every formula. A formula that still names
    // the old one, written by another tool, no longer reads its cell.
    let c = renamed(("Calc", CALC, &["=Calc!B2|3"]), ("Model", CALC, &["=Calc!B2|3"]));
    let f = formulas(&c);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].expected.as_deref(), Some("Model!B2"));
}

#[test]
fn a_formula_beside_an_inserted_row_reads_a_list_whose_last_line_was_typed_over() {
    // Each lookup moved down a row with its label, and the last rate it
    // covers was replaced by another: Excel moved the one reference and left
    // the other as it was.
    let rates = |last: [&'static str; 2]| [["Won", "1"], ["Dollar", "1400"], last];
    let look = |r: u32| format!("=VLOOKUP(A{r},Rates!$A$1:$B$3,2,0)+$B$1|9");
    let sheet = |added: bool| -> Vec<Vec<String>> {
        let mut rows = vec![vec!["Base".to_owned(), "5".to_owned()]];
        if added {
            rows.insert(0, vec!["New".to_owned(), "7".to_owned()]);
        }
        for label in ["Alpha", "Bravo", "Charlie"] {
            let r = rows.len() as u32 + 1;
            let formula = look(r).replace("$B$1|", if added { "$B$2|" } else { "$B$1|" });
            rows.push(vec![label.to_owned(), formula]);
        }
        rows
    };
    let (sb, so) = (sheet(false), sheet(true));
    let (gb, go) = (as_grid(&sb), as_grid(&so));
    let (gb, go): (Vec<&[&str]>, Vec<&[&str]>) =
        (gb.iter().map(Vec::as_slice).collect(), go.iter().map(Vec::as_slice).collect());
    let (rb, ro) = (rates(["Euro", "1500"]), rates(["Yen", "9.5"]));
    let (rb, ro): (Vec<&[&str]>, Vec<&[&str]>) =
        (rb.iter().map(|r| &r[..]).collect(), ro.iter().map(|r| &r[..]).collect());
    let c = run(&[("Lines", &gb), ("Rates", &rb)], &[("Lines", &go), ("Rates", &ro)]);
    assert_eq!((c.summary.rows_only_base, c.summary.rows_only_other), (1, 2), "{:?}", c.sheets[1].changes);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!(c.summary.formulas_adjusted, 3);
}

#[test]
fn rows_of_formulas_left_on_a_sheets_old_name_pair_either_way_round() {
    use std::fmt::Write as _;
    // Another tool renamed Calc and left the formulas into it. The rows have
    // no labels, and one was added at the top.
    let book = |sheet: &str, added: u32| {
        let (mut figures, mut pull) = (String::new(), String::new());
        for r in 1..=12u32 {
            let _ = write!(figures, r#"<row r="{r}"><c r="A{r}"><v>{}</v></c></row>"#, r * 7);
            let at = r + added;
            let _ = write!(
                pull,
                r#"<row r="{at}"><c r="A{at}"><f>Calc!$A${r}</f><v>{}</v></c><c r="B{at}"><f>Calc!Rate*{r}</f><v>{}</v></c></row>"#,
                r * 10,
                r * 1000,
            );
        }
        if added > 0 {
            pull.insert_str(0, r#"<row r="1"><c r="A1"><v>5</v></c><c r="B1"><v>6</v></c></row>"#);
        }
        named_book(&[(sheet, &figures), ("Pull", &pull)], "1")
    };
    let (base, other) = (book("Calc", 0), book("Model", 1));
    let (there, back) = (compare_books(&base, &other), compare_books(&other, &base));
    assert_eq!((there.summary.sheets_renamed, back.summary.sheets_renamed), (1, 1));
    assert_eq!((there.summary.rows_only_base, there.summary.rows_only_other), (0, 1), "{:?}", there.summary);
    assert_eq!((back.summary.rows_only_base, back.summary.rows_only_other), (1, 0), "{:?}", back.summary);
}

#[test]
fn a_quoted_item_of_a_link_follows_its_number() {
    // What a DDE or OLE link reads is an item, quoted when it is no name.
    let book = |links: &[&str], n: u8| {
        let rows = [("Widgets", format!("[{n}]!'item 1'"), 1.0), ("Gadgets", format!("[{n}]!'item 2'*2"), 2.0)];
        let rows: Vec<(&str, &str, f64)> = rows.iter().map(|(l, f, v)| (*l, f.as_str(), *v)).collect();
        linked_book(links, &rows, "1")
    };
    let c = compare_books(&book(&["Prices.xlsx", "Rates.xlsx"], 1), &book(&["Rates.xlsx", "Prices.xlsx"], 2));
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    let c = compare_books(&book(&["Prices.xlsx", "Rates.xlsx"], 1), &book(&["Prices.xlsx", "Rates.xlsx"], 2));
    assert_eq!(formulas(&c).len(), 2);
}

#[test]
fn a_defined_name_over_a_row_typed_over_is_not_a_change() {
    let sheet = |last: &str, n: u32| {
        format!(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Red</t></is></c><c r="B1"><v>41</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Green</t></is></c><c r="B2"><v>42</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>{last}</t></is></c><c r="B3"><v>{n}</v></c></row>"#
        )
    };
    let base = named_book(&[("Codes", &sheet("Blue", 43))], "Codes!$A$1:$A$3");
    let other = named_book(&[("Codes", &sheet("Violet", 97))], "Codes!$A$1:$A$3");
    let c = compare_books(&base, &other);
    assert_eq!((c.summary.rows_only_base, c.summary.rows_only_other), (1, 1), "{:?}", c.summary);
    assert!(c.objects.is_empty(), "{:?}", c.objects);
}

#[test]
fn a_reference_to_a_deleted_sheet_names_no_cell_here() {
    let base: Grid = &[&["k", "1"], &["l", "2"], &["m", "=#REF!A1+B2|0"], &["n", "=SUM(#REF!A1:A2)+B2|0"]];
    let other: Grid =
        &[&["new", "9"], &["k", "1"], &["l", "2"], &["m", "=#REF!A1+B3|0"], &["n", "=SUM(#REF!A1:A2)+B3|0"]];
    let c = run(&[("S", base)], &[("S", other)]);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert_eq!(c.summary.formulas_adjusted, 2);
}

/// Whole rows are what the rows repeated on each printed page are, and a range
/// may name its sheet at both ends.
#[test]
fn whole_rows_and_a_sheet_named_twice_follow_an_inserted_row() {
    let base: Grid = &[&["Cash", "11"], &["Loans", "12"], &["Tax", "13"]];
    let other: Grid = &[&["Cash", "11"], &["Stock", "14"], &["Loans", "12"], &["Tax", "13"]];
    for (was, is) in [
        ("SUM(Data!$2:$3)", "SUM(Data!$3:$4)"),
        ("SUM(Data!2:3)", "SUM(Data!3:4)"),
        ("SUM(Data!B2:Data!B3)", "SUM(Data!B3:Data!B4)"),
    ] {
        let (was_there, is_there) = (format!("={was}|25"), format!("={is}|25"));
        let c = run(
            &[("Data", base), ("Notes", &[&["sum", &was_there]])],
            &[("Data", other), ("Notes", &[&["sum", &is_there]])],
        );
        assert_eq!((formulas(&c).len(), c.summary.formulas_adjusted), (0, 1), "{was}");
        let c = run(
            &[("Data", base), ("Notes", &[&["sum", &was_there]])],
            &[("Data", other), ("Notes", &[&["sum", &was_there]])],
        );
        assert_eq!(formulas(&c).iter().map(|c| c.expected.as_deref()).collect::<Vec<_>>(), [Some(is)], "{was}");
    }
}

#[test]
fn a_reference_lost_with_a_deleted_sheet_is_a_change_excel_made() {
    let first: Grid = &[&["Cover", "11"]];
    let formulas_on = |formulas: &[&str], sheet: Option<Grid>| {
        let rows: Vec<Vec<String>> =
            formulas.iter().enumerate().map(|(i, f)| vec![format!("line {i}"), (*f).to_owned()]).collect();
        let rows = as_grid(&rows);
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let sheets: Vec<(&str, Grid)> =
            [("First", first)].into_iter().chain(sheet.map(|s| ("Calc", s))).chain([("Notes", &rows[..])]).collect();
        read_bytes(grid_book(&sheets)).unwrap()
    };
    // Excel writes `#REF!B2`, and other tools `#REF!`. One that was lost
    // before and one that was left as it was are no changes, and one that
    // was pointed elsewhere is what a person did.
    let base = ["=Calc!B2|3", "=SUM(Calc!B2:B3)+First!B1|18", "=Calc!#REF!|0", "=Calc!B4|5", "=Calc!B2*2|6"];
    let other = ["=#REF!B2|0", "=SUM(#REF!)+First!B1|0", "=#REF!#REF!|0", "=Calc!B4|5", "=First!B1*2|22"];
    let c = compare_books(&formulas_on(&base, Some(CALC)), &formulas_on(&other, None));
    let found: Vec<_> = formulas(&c).iter().map(|c| (c.id.clone(), c.expected.clone())).collect();
    let own = |n: u32, expected: Option<&str>| (format!("s2:formula:B{n}:B{n}"), expected.map(str::to_owned));
    assert_eq!(found, [own(1, Some("#REF!B2")), own(2, Some("SUM(#REF!)+First!B1")), own(5, None)]);
    assert_eq!(c.summary.formulas_adjusted, 1);
}

#[test]
fn a_defined_name_that_lost_its_cells_is_a_change() {
    let row = |r: u32, label: &str| {
        format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{label}</t></is></c><c r="B{r}"><v>{r}</v></c></row>"#)
    };
    let sheet = |labels: &[&str]| -> String { (1..).zip(labels).map(|(r, l)| row(r, l)).collect() };
    let (all, less) = (sheet(&["Red", "Green", "Blue"]), sheet(&["Red", "Blue"]));
    let pages = sheet(&["Cover", "Index"]);
    let changed = |base: &str, other: &str, sheets: &[(&str, &str)]| {
        let c = compare_books(&named_book(&[("Codes", &all), ("Pages", &pages)], base), &named_book(sheets, other));
        c.objects.iter().map(|c| c.expected.clone()).collect::<Vec<_>>()
    };
    let deleted_row = [("Codes", &less[..]), ("Pages", &pages)];
    assert_eq!(changed("Codes!$A$2", "Codes!#REF!", &deleted_row), [Some("Codes!#REF!".to_owned())]);
    assert!(changed("Codes!$A$1:$A$3", "Codes!$A$1:$A$2", &deleted_row).is_empty());
    let deleted_sheet = [("Pages", &pages[..])];
    assert_eq!(changed("Codes!$A$2", "#REF!$A$2", &deleted_sheet), [Some("#REF!$A$2".to_owned())]);
    assert!(changed("Codes!#REF!", "#REF!#REF!", &deleted_sheet).is_empty());
}

#[test]
fn an_escaped_bracket_in_a_column_name_does_not_hide_the_reference_after_it() {
    // The columns are called `Weight[kg]`, `Weight[kg`, and `kg]`.
    for column in ["Table1[Weight'[kg']]", "Table1[Weight'[kg]", "Table1[kg']]"] {
        let (before, after) = (format!("={column}+B2|2"), format!("={column}+B3|2"));
        let base: Grid = &[&["k", "1"], &["l", "2"], &["m", &before]];
        let other: Grid = &[&["new", "9"], &["k", "1"], &["l", "2"], &["m", &after]];
        let c = run(&[("S", base)], &[("S", other)]);
        assert!(formulas(&c).is_empty(), "{column}: {:?}", formulas(&c));
        assert_eq!(c.summary.formulas_adjusted, 1, "{column}");
    }
}

#[test]
fn external_names_and_spans_follow_a_renumbered_link() {
    let rows = |a: u8, b: u8| -> Vec<(&'static str, String, f64)> {
        vec![
            ("Widgets", format!("[{a}]!Rate"), 1.0),
            ("Gadgets", format!("[{a}]Sheet1!Rate"), 2.0),
            ("Sprockets", format!("'[{a}]Price list'!Rate"), 3.0),
            ("Flanges", format!("SUM([{b}]Jan:Dec!B5)"), 4.0),
            ("Gaskets", format!("'[{b}]Price list'!A1"), 5.0),
            ("Bearings", format!("SUM([{b}]!Rates[Amount])"), 6.0),
        ]
    };
    let book = |links: &[&str], rows: &[(&str, String, f64)], rate: &str| {
        let rows: Vec<(&str, &str, f64)> = rows.iter().map(|(l, f, v)| (*l, f.as_str(), *v)).collect();
        linked_book(links, &rows, rate)
    };
    let base = book(&["Prices.xlsx", "Rates.xlsx"], &rows(1, 2), "'[1]Price list'!Rate");
    let other = book(&["Rates.xlsx", "Prices.xlsx"], &rows(2, 1), "'[2]Price list'!Rate");
    let c = compare_books(&base, &other);
    assert!(formulas(&c).is_empty(), "{:?}", formulas(&c));
    assert!(c.objects.is_empty(), "{:?}", c.objects);
    assert_eq!(c.summary.formulas_adjusted, 0);
}

/// A workbook of `sheets`, each given as cells for its rows, and one defined
/// name `Fee`.
fn named_book(sheets: &[(&str, &str)], refers_to: &str) -> xldif::model::Workbook {
    let names = format!(r#"<definedNames><definedName name="Fee">{refers_to}</definedName></definedNames>"#);
    let book = sheets.iter().fold(xldif_fixtures::raw::RawBook::new(), |book, (name, xml)| book.sheet(name, xml));
    read_bytes(book.workbook_after(&names).build()).unwrap()
}

#[test]
fn a_defined_name_follows_a_renamed_sheets_name() {
    let rows = r#"<row r="1"><c r="A1"><v>41</v></c><c r="B1"><v>42</v></c></row>"#;
    let base = named_book(&[("Calc", rows)], "Calc!Rate*Calc!$A$1");
    let other = named_book(&[("Model", rows)], "Model!Rate*Model!$A$1");
    let c = compare_books(&base, &other);
    assert_eq!(c.summary.sheets_renamed, 1);
    assert!(c.objects.is_empty(), "{:?}", c.objects);
    let edited = named_book(&[("Model", rows)], "Model!Extra*Model!$A$1");
    let c = compare_books(&base, &edited);
    assert_eq!(objects(&c), ["name:Fee Changed Calc!Rate*Calc!$A$1→Model!Extra*Model!$A$1"]);
    assert_eq!(c.objects[0].expected.as_deref(), Some("Model!Rate*Model!$A$1"));
}

#[test]
fn a_sheets_own_name_goes_with_its_sheet() {
    // Sheets by name and a figure they alone hold, and names by the sheet
    // they belong to.
    let book = |sheets: &[(&str, u32)], names: &[(Option<usize>, &str, u32)]| {
        let cells = |n: u32| format!(r#"<row r="1"><c r="A1"><v>{n}1</v></c><c r="B1"><v>{n}2</v></c></row>"#);
        let book = sheets.iter().fold(xldif_fixtures::raw::RawBook::new(), |b, (name, n)| b.sheet(name, &cells(*n)));
        let own = |sheet: Option<usize>| sheet.map(|i| format!(r#" localSheetId="{i}""#)).unwrap_or_default();
        let name = |(sheet, name, value): &(Option<usize>, &str, u32)| {
            format!(r#"<definedName name="{name}"{}>{value}</definedName>"#, own(*sheet))
        };
        let names: String = names.iter().map(name).collect();
        read_bytes(book.workbook_after(&format!("<definedNames>{names}</definedNames>")).build()).unwrap()
    };
    let base = book(
        &[("Calc", 4), ("Notes", 5), ("Old", 6)],
        &[(None, "Rate", 1), (Some(0), "Rate", 2), (Some(1), "Rate", 3), (Some(2), "Rate", 4)],
    );
    let other = book(
        &[("NOTES", 5), ("Model", 4)],
        &[(None, "Rate", 1), (Some(0), "Rate", 8), (Some(1), "RATE", 2), (Some(1), "Fee", 9)],
    );
    let c = compare_books(&base, &other);
    assert_eq!((c.summary.sheets_renamed, c.summary.sheets_only_base), (2, 1));
    // Old's own name went with it, which the sheet's change says.
    assert_eq!(objects(&c), ["name:Notes!Rate Changed 3→8", "name:Model!Fee OnlyOther →9"]);
    let (inspected, _) = xldif::views::inspect("other.xlsx", &other);
    let scopes: Vec<Option<&str>> = inspected.defined_names.iter().map(|n| n.scope.as_deref()).collect();
    assert_eq!(scopes, [None, Some("NOTES"), Some("Model"), Some("Model")]);
}

#[test]
fn rows_of_formulas_into_a_renamed_sheet_pair() {
    use std::fmt::Write as _;
    // Rows with no labels, each two formulas into Calc, whose name and every
    // figure read from it changed: the formulas are all that says which row
    // is which.
    let book = |sheet: &str, bump: u32| {
        let (mut figures, mut pull) = (String::new(), String::new());
        for r in 1..=12u32 {
            let _ = write!(figures, r#"<row r="{r}"><c r="A{r}"><v>{}</v></c></row>"#, r * 7);
            let _ = write!(
                pull,
                r#"<row r="{r}"><c r="A{r}"><f>{sheet}!$A${r}</f><v>{}</v></c><c r="B{r}"><f>{sheet}!Rate*{r}</f><v>{}</v></c></row>"#,
                r * 10 + bump,
                r * 1000 + bump,
            );
        }
        named_book(&[(sheet, &figures), ("Pull", &pull)], "1")
    };
    let c = compare_books(&book("Calc", 0), &book("Model", 1));
    assert_eq!(c.summary.sheets_renamed, 1);
    assert_eq!((c.summary.rows_only_base, c.summary.rows_only_other), (0, 0), "{:?}", c.summary);
    assert_eq!((c.summary.value, c.summary.formula, c.summary.formulas_adjusted), (24, 0, 24));
}

/// A sheet of these rows, each the XML of its cells but for the row number,
/// which stands where they have `{r}`.
fn rows(cells: &[&str]) -> xldif::model::Workbook {
    let row = |(r, cells): (usize, &&str)| format!(r#"<row r="{r}">{}</row>"#, cells.replace("{r}", &r.to_string()));
    let rows: String = (1..).zip(cells).map(row).collect();
    read_bytes(xldif_fixtures::raw::RawBook::new().sheet("S", &rows).build()).unwrap()
}

fn text(at: &str, text: &str) -> String {
    format!(r#"<c r="{at}{{r}}" t="inlineStr"><is><t>{text}</t></is></c>"#)
}

/// `base => other` of each formula change, with what was expected and the
/// properties.
fn formula_changes(base: &xldif::model::Workbook, other: &xldif::model::Workbook) -> Vec<String> {
    let c = compare("a", base, "b", other, CompareOptions::default());
    let one = |c: &&Change| {
        let side = |l: &Option<xldif::diff::Location>| {
            let l = l.as_ref().unwrap();
            format!("{} {}", l.range().or(l.cell()).unwrap(), l.formula.as_deref().unwrap_or("-"))
        };
        let expected = c.expected.as_ref().map(|e| format!(", expected {e}")).unwrap_or_default();
        let properties = c.properties.iter().map(|p| format!(", {} {} => {}", p.name, p.base, p.other));
        format!("{} => {}{expected}{}", side(&c.base), side(&c.other), properties.collect::<Vec<_>>().concat())
    };
    formulas(&c).iter().map(one).collect()
}

#[test]
fn a_data_tables_input_is_part_of_its_formula() {
    let book = |table: &str, above: &[&str]| {
        let [rate, term, head] = ["rate", "term", "result"].map(|label| text("A", label));
        let inputs = [rate + r#"<c r="B{r}"><v>7</v></c>"#, term + r#"<c r="B{r}"><v>12</v></c>"#];
        let table = [head + r#"<c r="B{r}"><v>1</v></c><c r="C{r}">"# + table + "<v>5</v></c>"];
        let lines: Vec<&str> = above.iter().copied().chain(inputs.iter().chain(&table).map(String::as_str)).collect();
        rows(&lines)
    };
    let table = |attributes: &str| format!(r#"<f t="dataTable" ref="C3:C3" {attributes}/>"#);
    let base = book(&table(r#"dt2D="1" dtr="1" r1="B1" r2="B2""#), &[]);
    let changes = |other: &str| formula_changes(&base, &book(other, &[]));
    assert_eq!(changes(&table(r#"dt2D="1" dtr="1" r1="B2" r2="B1""#)), ["C3 TABLE(B1,B2) => C3 TABLE(B2,B1)"]);
    assert_eq!(changes(&table(r#"dt2D="0" dtr="1" r1="B1""#)), ["C3 TABLE(B1,B2) => C3 TABLE(B1,)"]);
    assert_eq!(changes("<f>B1*B2</f>"), ["C3 TABLE(B1,B2) => C3 B1*B2, arrayRange C3 => none"]);
    // Its inputs move with the rows above them, and one that was deleted is
    // lost.
    let added = text("A", "added");
    let moved = book(r#"<f t="dataTable" ref="C4:C4" dt2D="1" dtr="1" r1="B2" r2="B3"/>"#, &[&added]);
    assert_eq!(formula_changes(&base, &moved), [""; 0]);
    let lost = changes(&table(r#"dt2D="1" dtr="1" r1="B1" r2="B2" del2="1""#));
    assert_eq!(lost, ["C3 TABLE(B1,B2) => C3 TABLE(B1,#REF!)"]);
}

#[test]
fn an_array_formula_says_which_cells_it_fills() {
    // Amounts in A and B, and formulas in C.
    let book = |formulas: &[&str], above: &[&str]| {
        let amounts = |n: usize| format!(r#"<c r="A{{r}}"><v>{}</v></c><c r="B{{r}}"><v>{}</v></c>"#, n * 7, n * 11);
        let formula = |f: &str| format!(r#"<c r="C{{r}}">{f}<v>1</v></c>"#);
        let lines: Vec<String> = (1..).zip(formulas).map(|(n, f)| amounts(n) + &formula(f)).collect();
        rows(&above.iter().copied().chain(lines.iter().map(String::as_str)).collect::<Vec<_>>())
    };
    let plain = "<f>SUM(A1:A3*B1:B3)</f>";
    let array = |range: &str| format!(r#"<f t="array" ref="{range}">SUM(A1:A3*B1:B3)</f>"#);
    let changes = |base: &[&str], other: &[&str]| formula_changes(&book(base, &[]), &book(other, &[]));
    let (one, two, three) = (array("C1"), array("C1:C2"), array("C1:C3"));
    let entered = "C1 SUM(A1:A3*B1:B3) => C1 SUM(A1:A3*B1:B3), arrayRange";
    assert_eq!(changes(&[plain, "", ""], &[&one, "", ""]), [format!("{entered} none => C1")]);
    assert_eq!(changes(&[&one, "", ""], &[plain, "", ""]), [format!("{entered} C1 => none")]);
    assert_eq!(changes(&[&two, "", ""], &[&three, "", ""]), [format!("{entered} C1:C2 => C1:C3")]);
    assert_eq!(changes(&[&three, "", ""], &[&three, "", ""]), [""; 0]);
    // A formula shared with other cells is no array.
    let shared = r#"<f t="shared" si="0" ref="C1:C2">SUM(A1:A3*B1:B3)</f>"#;
    assert_eq!(changes(&[plain, "", ""], &[shared, "", ""]), [""; 0]);

    // The range goes with the rows it is on.
    let added = text("A", "added");
    let moved = r#"<f t="array" ref="C2:C4">SUM(A2:A4*B2:B4)</f>"#;
    assert_eq!(formula_changes(&book(&[&three, "", ""], &[]), &book(&[moved, "", ""], &[&added])), [""; 0]);
    let shorter = r#"<f t="array" ref="C2:C3">SUM(A2:A4*B2:B4)</f>"#;
    assert_eq!(
        formula_changes(&book(&[&three, "", ""], &[]), &book(&[shorter, "", ""], &[&added])),
        ["C1 SUM(A1:A3*B1:B3) => C2 SUM(A2:A4*B2:B4), expected SUM(A2:A4*B2:B4), arrayRange C1:C3 => C2:C3"]
    );

    // Entered as an array in each cell, it is one change filled down. Where
    // the arrays differ, it is not.
    let each = |array: bool, last: &str| -> Vec<String> {
        let one = |n: usize| {
            let range = if n == 3 { last.to_owned() } else { format!("C{n}") };
            let attributes = if array { format!(r#" t="array" ref="{range}""#) } else { String::new() };
            format!("<f{attributes}>A{n}*2</f>")
        };
        (1..=3).map(one).collect()
    };
    let filled = |last: &str| {
        let [base, other] = [each(false, last), each(true, last)];
        let [base, other] = [&base, &other].map(|f| f.iter().map(String::as_str).collect::<Vec<_>>());
        changes(&base, &other)
    };
    assert_eq!(filled("C3"), ["C1:C3 A1*2 => C1:C3 A1*2, arrayRange none => C1"]);
    assert_eq!(
        filled("C3:C4"),
        ["C1:C2 A1*2 => C1:C2 A1*2, arrayRange none => C1", "C3 A3*2 => C3 A3*2, arrayRange none => C3:C4"]
    );
}

/// Cells that a result spills into are as many as it has values, so they change
/// with the data, and a row put in among them adds none.
#[test]
fn a_formula_whose_result_spills_over_other_cells_has_not_changed_with_it() {
    // Amounts in A, and in C1 a formula over all of them.
    let book = |entry: &str, range: &str, amounts: &[u32]| {
        let line = |(k, n): (usize, &u32)| {
            let formula = format!(
                r#"<c r="C{{r}}"{entry}><f t="array" ref="{range}">UNIQUE(A1:A{})</f><v>7</v></c>"#,
                amounts.len()
            );
            format!(r#"<c r="A{{r}}"><v>{n}</v></c>{}"#, if k == 0 { &formula } else { "" })
        };
        rows(&amounts.iter().enumerate().map(line).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>())
    };
    let spilled = |range: &str, amounts: &[u32]| book(r#" cm="1""#, range, amounts);
    let entered = |range: &str, amounts: &[u32]| book("", range, amounts);
    let (amounts, inserted) = ([70, 80, 90, 100, 110], [70, 80, 85, 90, 100, 110]);
    let base = spilled("C1:C3", &amounts);
    assert_eq!(formula_changes(&base, &spilled("C1:C5", &amounts)), [""; 0]);
    assert_eq!(formula_changes(&base, &spilled("C1:C3", &inserted)), [""; 0]);
    assert_eq!(formula_changes(&base, &spilled("C1", &inserted)), [""; 0]);
    // An array keeps its cells until it is entered again.
    let resized = "C1 UNIQUE(A1:A5) => C1 UNIQUE(A1:A5), arrayRange C1:C3 => C1:C5";
    for other in [entered("C1:C5", &amounts), book(r#" cm="0""#, "C1:C5", &amounts)] {
        assert_eq!(formula_changes(&entered("C1:C3", &amounts), &other), [resized]);
        assert_eq!(formula_changes(&base, &other), [resized]);
    }
    for (base, other) in
        [(&base, entered("C1:C3", &inserted)), (&entered("C1:C3", &amounts), spilled("C1:C3", &inserted))]
    {
        assert_eq!(formula_changes(base, &other), [""; 0]);
    }
    // Excel puts no row among the cells of an array that was entered, so this
    // one was entered again, and leaves out the last line it had.
    assert_eq!(
        formula_changes(&entered("C1:C3", &amounts), &entered("C1:C3", &inserted)),
        ["C1 UNIQUE(A1:A5) => C1 UNIQUE(A1:A6), expected UNIQUE(A1:A6), arrayRange C1:C3 => C1:C3"]
    );
}
