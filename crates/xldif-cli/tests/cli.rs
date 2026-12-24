//! The CLI as an external process: the process contract.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn xldif<'a>(args: impl IntoIterator<Item = &'a str>) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_xldif")).args(args).output().unwrap();
    Run {
        code: out.status.code().unwrap(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

/// A per-test scratch directory under the system temp dir, removed on drop.
struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("xldif-cli-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn basic(&self) -> PathBuf {
        self.file("basic.xlsx", &xldif_fixtures::basic().unwrap().save_to_buffer().unwrap())
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn envelope(run: &Run) -> Value {
    assert!(run.stdout.ends_with('\n') && run.stdout.matches('\n').count() == 1, "one line: {:?}", run.stdout);
    serde_json::from_str(&run.stdout).unwrap()
}

#[test]
fn bare_invocation_prints_root_help() {
    let bare = xldif([]);
    let help = xldif(["--help"]);
    assert_eq!((bare.code, help.code), (0, 0));
    assert_eq!(bare.stdout, help.stdout);
    assert!(bare.stdout.starts_with("Compare Excel workbooks"));
    assert!(bare.stderr.is_empty());
}

#[test]
fn version_is_plain_text() {
    let v = xldif(["--version"]);
    assert_eq!(v.code, 0);
    assert_eq!(v.stdout, format!("xldif {}\n", env!("CARGO_PKG_VERSION")));
    assert!(v.stderr.is_empty());
}

#[test]
fn invalid_invocation_is_a_json_failure_with_exit_2() {
    let run = xldif(["no-such-command"]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.is_empty());
    let env = envelope(&run);
    assert_eq!(env["ok"], false);
    assert_eq!(env["command"], "no-such-command");
    assert_eq!(env["result"], Value::Null);
    assert_eq!(env["error"]["code"], "invalid_invocation");
    assert!(env["error"]["hint"].as_str().unwrap().contains("xldif --help"));
    assert_eq!(env["metadata"]["tool"], "xldif");
    assert_eq!(env["metadata"]["contract"], "1");
    assert_eq!(env["metadata"]["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn pretty_indents_failures() {
    let run = xldif(["--pretty", "--no-such-flag"]);
    assert_eq!(run.code, 2);
    assert!(run.stdout.starts_with("{\n"));
    let env: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(env["command"], Value::Null);
    assert_eq!(env["error"]["code"], "invalid_invocation");
}

// ---------------------------------------------------------------------------
// inspect and cells

fn ok(run: &Run, command: &str) -> Value {
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(run.stderr.is_empty());
    let env = envelope(run);
    assert_eq!((env["ok"].clone(), env["command"].clone()), (Value::Bool(true), Value::from(command)));
    assert_eq!(env["error"], Value::Null);
    env
}

#[test]
fn inspect_reports_structure_without_contents() {
    let work = Work::new();
    let book = work.basic();
    let env = ok(&xldif(["inspect", s(&book)]), "inspect");
    let r = &env["result"];
    assert_eq!(r["file"], "basic.xlsx");
    assert_eq!(r["format"], "xlsx");
    assert_eq!(r["date1904"], false);
    assert_eq!(r["calculation"]["mode"], "auto");
    let bs = &r["sheets"][0];
    assert_eq!((bs["name"].clone(), bs["usedRange"].clone()), (Value::from("BS"), Value::from("A1:B4")));
    assert_eq!((bs["cells"].as_u64(), bs["formulas"].as_u64()), (Some(8), Some(1)));
    assert_eq!(bs["visibility"], "visible");
    assert!(!env.to_string().contains("Receivables"), "inspect must not print cell contents");
    let codes: Vec<&str> = env["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap()).collect();
    assert_eq!(codes, ["full_calc_on_load"]);
}

/// Settings that decide what a figure is: circular references that Excel does
/// not report, and values rounded to what they show.
#[test]
fn how_a_workbook_calculates_is_said_with_its_values() {
    let work = Work::new();
    let book = |calc: &str| {
        let book = xldif_fixtures::raw::RawBook::new()
            .sheet("S", r#"<row r="1"><c r="A1"><f>B1</f><v>1</v></c></row>"#)
            .workbook_after(calc);
        work.file("book.xlsx", &book.build())
    };
    let inspected = |calc: &str| {
        let book = book(calc);
        let env = ok(&xldif(["inspect", s(&book)]), "inspect");
        let codes: Vec<String> =
            env["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap().to_owned()).collect();
        for of_one in [&[][..], &["--sheet", "S"]] {
            let cells = ok(&xldif([&["cells", s(&book)], of_one].concat()), "cells");
            assert_eq!(cells["warnings"], env["warnings"]);
        }
        let calculation = &env["result"]["calculation"];
        (codes, [&calculation["iterative"], &calculation["precisionAsDisplayed"]].map(|on| on.as_bool().unwrap()))
    };
    for usual in ["", "<calcPr/>", r#"<calcPr iterate="0" fullPrecision="1"/>"#] {
        assert_eq!(inspected(usual), (vec![], [false, false]));
    }
    let both = r#"<calcPr iterate="1" iterateCount="50" fullPrecision="0"/>"#;
    let codes = ["iterative_calculation", "precision_as_displayed"].map(str::to_owned).to_vec();
    assert_eq!(inspected(both), (codes, [true, true]));
    let text = xldif(["inspect", s(&book(both)), "--format", "text"]).stdout;
    assert!(
        text.starts_with("book.xlsx (Xlsx, 1900 dates, calculation Auto, iterative, precision as displayed)"),
        "{text}"
    );
}

/// A figure is what the last save left, so each command says when that may not
/// be what the formulas give, and `compare` of which workbook.
#[test]
fn figures_that_may_be_stale_are_warned_of() {
    let work = Work::new();
    let book = |name: &str, calc: &str, value: &str| {
        let row = format!(r#"<row r="1"><c r="A1"><v>5</v></c><c r="B1"><f>A1*2</f>{value}</c></row>"#);
        let book = xldif_fixtures::raw::RawBook::new().sheet("S", &row).workbook_after(calc);
        work.file(name, &book.build())
    };
    let sound = book("sound.xlsx", "<calcPr/>", "<v>10</v>");
    for (calc, value, code, mode) in [
        ("<calcPr/>", "<v>10</v>", None, "auto"),
        (r#"<calcPr calcMode="autoNoTable"/>"#, "<v>10</v>", None, "autoNoTable"),
        (r#"<calcPr calcMode="manual"/>"#, "<v>10</v>", Some("manual_calculation"), "manual"),
        (r#"<calcPr fullCalcOnLoad="1"/>"#, "<v>10</v>", Some("full_calc_on_load"), "auto"),
        ("<calcPr/>", "", Some("formula_without_value"), "auto"),
    ] {
        let stale = book("stale.xlsx", calc, value);
        let warned = |args: &[&str]| {
            let env = ok(&xldif(args.iter().copied()), args[0]);
            let warnings = env["warnings"].as_array().unwrap().iter();
            let text = |w: &Value, key: &str| w[key].as_str().unwrap().to_owned();
            (warnings.map(|w| (text(w, "code"), text(w, "message"))).collect::<Vec<_>>(), env)
        };
        let (alone, env) = warned(&["inspect", s(&stale)]);
        assert_eq!(alone.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), Vec::from_iter(code), "{calc}");
        assert_eq!(env["result"]["calculation"]["mode"], mode);
        assert_eq!(warned(&["cells", s(&stale)]).0, alone);
        for (args, side) in [([s(&stale), s(&sound)], "base"), ([s(&sound), s(&stale)], "other")] {
            let of_side: Vec<_> = alone.iter().map(|(code, says)| (code.clone(), format!("{side}: {says}"))).collect();
            assert_eq!(warned(&["compare", args[0], args[1]]).0, of_side, "{calc}");
        }
    }
}

#[test]
fn inspect_text_lists_sheets() {
    let work = Work::new();
    let book = work.basic();
    let run = xldif(["inspect", s(&book), "--format", "text"]);
    assert_eq!(run.code, 0);
    assert!(run.stdout.starts_with("basic.xlsx ("));
    assert!(run.stdout.contains("1\tBS\tWorksheet\tVisible\tA1:B4\tcells 8\tformulas 1\n"), "{}", run.stdout);
}

#[test]
fn tables_are_listed_and_compared() {
    let work = Work::new();
    let main = xldif_fixtures::raw::MAIN_NS;
    let cell = |at: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{at}</t></is></c>"#);
    let row = |r: u32| format!(r#"<row r="{r}">{}{}</row>"#, cell(&format!("A{r}")), cell(&format!("B{r}")));
    let rows: String = (1..=4).map(row).collect();
    let book = |range: &str, mark: &str| {
        let part = format!(
            r#"<table xmlns="{main}" name="Sales" ref="{range}"><tableColumns><tableColumn name="Item"/><tableColumn name="Amount"/></tableColumns><tableStyleInfo name="Light1" {mark}="1"/></table>"#
        );
        let book = xldif_fixtures::raw::RawBook::new().sheet("Data", &rows).sheet_rel("table", "../tables/table1.xml");
        book.part("xl/tables/table1.xml", part.as_bytes()).build()
    };
    let base = work.file("base.xlsx", &book("A1:B4", "showRowStripes"));
    let striped = work.file("striped.xlsx", &book("A1:B4", "showColumnStripes"));
    let shorter = work.file("shorter.xlsx", &book("A1:B3", "showRowStripes"));

    let env = ok(&xldif(["inspect", s(&base)]), "inspect");
    let table = serde_json::json!({
        "name": "Sales", "sheet": "Data", "range": "A1:B4", "headerRow": true, "totalsRow": false,
        "columns": ["Item", "Amount"],
    });
    assert_eq!((&env["result"]["tables"], &env["warnings"]), (&serde_json::json!([table]), &serde_json::json!([])));
    let text = xldif(["inspect", s(&base), "--format", "text"]).stdout;
    assert!(text.contains("table\tSales\tData\tA1:B4\tItem, Amount\n"), "{text}");

    let listed = |other: &Path, args: &[&str]| {
        let args = ["compare", s(&base), s(other)].iter().chain(args).copied().collect::<Vec<_>>();
        let env = ok(&xldif(args), "compare");
        let changes = env["result"]["sheets"].as_array().unwrap().iter().flat_map(|s| s["changes"].as_array().unwrap());
        changes.map(|c| (c["kind"].clone(), c["properties"][0]["name"].clone())).collect::<Vec<_>>()
    };
    let one = |property: &str| vec![(Value::from("table"), Value::from(property))];
    assert_eq!(listed(&shorter, &["--kind", "table"]), one("range"));
    assert_eq!(listed(&shorter, &["--kind", "merge"]), []);
    // A style is formatting.
    assert_eq!(listed(&striped, &[]), []);
    assert_eq!(listed(&striped, &["--formats"]), one("style"));
}

/// A workbook with one formula through an external link, and the files it
/// links to in the order formulas number them.
fn linked_book(links: &[&str], formula: &str) -> Vec<u8> {
    let rows = format!(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Opening balance</t></is></c><c r="B1"><f>{formula}</f><v>10</v></c></row>"#
    );
    let mut book = xldif_fixtures::raw::RawBook::new().sheet("Summary", &rows);
    for target in links {
        book = book.external_link(target);
    }
    book.build()
}

#[test]
fn external_links_are_listed_and_compared_by_the_file_they_name() {
    let work = Work::new();
    let base = work.file("base.xlsx", &linked_book(&["FY2024.xlsx"], "[1]Sheet1!A1"));
    let renumbered = work.file("renumbered.xlsx", &linked_book(&["Budget.xlsx", "FY2024.xlsx"], "[2]Sheet1!A1"));
    let repointed = work.file("repointed.xlsx", &linked_book(&["FY2025.xlsx"], "[1]Sheet1!A1"));

    let env = ok(&xldif(["inspect", s(&renumbered)]), "inspect");
    assert_eq!(env["result"]["externalLinks"], serde_json::json!(["Budget.xlsx", "FY2024.xlsx"]));
    assert_eq!(env["warnings"], serde_json::json!([]));
    let text = xldif(["inspect", s(&renumbered), "--format", "text"]);
    assert!(text.stdout.contains("link\t[1]\tBudget.xlsx\nlink\t[2]\tFY2024.xlsx\n"), "{}", text.stdout);
    let env = ok(&xldif(["inspect", s(&work.basic())]), "inspect");
    assert_eq!(env["result"]["externalLinks"], serde_json::json!([]));

    // Another number for the same file is not a change; the new link is.
    let env = ok(&xldif(["compare", s(&base), s(&renumbered)]), "compare");
    let r = &env["result"];
    assert_eq!((r["summary"]["formula"].as_u64(), r["summary"]["objects"].as_u64()), (Some(0), Some(1)));
    let link = &r["objects"][0];
    assert_eq!(link["id"], "externalLink:-:1");
    assert_eq!((link["kind"].clone(), link["status"].clone()), ("externalLink".into(), "onlyOther".into()));
    assert_eq!(link["other"]["text"], "Budget.xlsx");

    // The same number for another file is one change, the link's; the
    // formula through it, whose text did not change, is not listed.
    let env = ok(&xldif(["compare", s(&base), s(&repointed)]), "compare");
    let r = &env["result"];
    assert_eq!(r["objects"][0]["id"], "externalLink:1:1");
    assert_eq!(r["objects"][0]["status"], "changed");
    assert_eq!(
        r["objects"][0]["properties"][0],
        serde_json::json!({"name": "target", "base": "FY2024.xlsx", "other": "FY2025.xlsx"})
    );
    assert_eq!(r["summary"]["formula"], 0);
    let text = xldif(["compare", s(&base), s(&repointed), "--format", "text"]);
    assert!(
        text.stdout.contains("externalLink:1:1\texternalLink\tchanged\t-→-\ttarget: FY2024.xlsx → FY2025.xlsx\n"),
        "{}",
        text.stdout
    );

    // The kind filters like any other.
    let env = ok(&xldif(["compare", s(&base), s(&repointed), "--kind", "external-link"]), "compare");
    assert_eq!(env["result"]["objects"].as_array().unwrap().len(), 1);
    let env = ok(&xldif(["compare", s(&base), s(&repointed), "--kind", "formula"]), "compare");
    assert_eq!(env["result"]["objects"].as_array().unwrap().len(), 0);

    // The report lists the link among the workbook's changes.
    let report = work.0.join("links.html");
    ok(&xldif(["compare", s(&base), s(&repointed), "--format", "html", "-o", s(&report)]), "compare");
    let html = std::fs::read_to_string(&report).unwrap();
    assert!(html.contains("externalLink:1:1") && html.contains("FY2025.xlsx"), "the report names the link");
}

#[test]
fn cells_lists_values_and_formulas() {
    let work = Work::new();
    let book = work.basic();
    let env = ok(&xldif(["cells", s(&book), "--sheet", "BS", "--range", "B3:B4"]), "cells");
    let cells = env["result"]["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0]["cell"], "B3");
    assert_eq!(cells[0]["type"], "number");
    assert_eq!(cells[0]["value"], 200.0);
    assert!(cells[0].get("formula").is_none());
    assert_eq!(cells[1]["formula"], "SUM(B2:B3)");
    assert_eq!(cells[1]["formulaKind"], "normal");
    assert_eq!(env["result"]["omitted"], 0);
}

#[test]
fn cells_limit_counts_what_it_leaves_out() {
    let work = Work::new();
    let book = work.basic();
    let env = ok(&xldif(["cells", s(&book), "--sheet", "BS", "--limit", "3"]), "cells");
    assert_eq!(env["result"]["cells"].as_array().unwrap().len(), 3);
    assert_eq!(env["result"]["omitted"], 5);
    let all = ok(&xldif(["cells", s(&book), "--sheet", "BS", "--limit", "0"]), "cells");
    assert_eq!(all["result"]["cells"].as_array().unwrap().len(), 8);
    let text = xldif(["cells", s(&book), "--sheet", "BS", "--format", "text", "--limit", "1"]).stdout;
    let (cells, warning) = text.split_once("warning\t").unwrap();
    assert_eq!(cells, "A1\ttext\tAccount\n... 7 more cells (raise --limit, or 0 for all)\n");
    assert!(warning.starts_with("full_calc_on_load\t"), "{warning}");
}

/// A visible sheet with a percentage, a hidden row, a hidden column, and a
/// formula; a chartsheet; and a hidden sheet, in that order.
fn sheets_book() -> Vec<u8> {
    use xldif_fixtures::rust_xlsxwriter::{Chart, ChartType, Format, Workbook};
    let mut book = Workbook::new();
    let data = book.add_worksheet().set_name("Data").unwrap();
    data.write_string(0, 0, "Rate").unwrap();
    data.write_number_with_format(0, 1, 0.125, &Format::new().set_num_format("0.0%")).unwrap();
    data.write_number(0, 2, 7.0).unwrap();
    data.write_string(1, 0, "Helper").unwrap();
    data.write_number(1, 1, 5.0).unwrap();
    data.write_formula(2, 1, xldif_fixtures::formula("=B1*2", "0.25")).unwrap();
    data.set_row_hidden(1).unwrap();
    data.set_column_hidden(2).unwrap();
    let mut chart = Chart::new(ChartType::Column);
    chart.add_series().set_values("Data!$B$1:$B$2");
    book.add_chartsheet().set_name("Chart").unwrap().insert_chart(0, 0, &chart).unwrap();
    let calc = book.add_worksheet().set_name("Calc").unwrap().set_hidden(true);
    calc.write_number(0, 0, 1.0).unwrap();
    calc.write_number(1, 0, 2.0).unwrap();
    book.save_to_buffer().unwrap()
}

fn names_and_counts(result: &Value) -> Vec<(String, usize, u64)> {
    result["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["sheet"].as_str().unwrap().to_owned(),
                s["cells"].as_array().unwrap().len(),
                s["omitted"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// A text listing of `sheets_book` without the warning its chartsheet
/// always brings.
fn listing(text: &str) -> &str {
    let (listing, warning) = text.split_once("warning\t").unwrap();
    assert!(warning.starts_with("not_compared\t") && warning.contains("chart sheets (1)"), "{text}");
    listing
}

#[test]
fn cells_without_a_sheet_lists_every_worksheet() {
    let work = Work::new();
    let book = work.file("sheets.xlsx", &sheets_book());
    let inspected = ok(&xldif(["inspect", s(&book)]), "inspect");
    assert_eq!(inspected["result"]["sheets"][1]["kind"], "chartsheet", "the fixture holds a chartsheet");

    let env = ok(&xldif(["cells", s(&book)]), "cells");
    let r = &env["result"];
    let visibility: Vec<&str> =
        r["sheets"].as_array().unwrap().iter().map(|s| s["visibility"].as_str().unwrap()).collect();
    assert_eq!(visibility, ["visible", "hidden"]);
    let owned = |n: &str, c, o| (n.to_owned(), c, o);
    assert_eq!(names_and_counts(r), [owned("Data", 6, 0), owned("Calc", 2, 0)]);
    assert_eq!((r["omitted"].clone(), r["range"].clone()), (Value::from(0), Value::Null));

    let data = r["sheets"][0]["cells"].as_array().unwrap();
    let cell = |name: &str| data.iter().find(|c| c["cell"] == name).unwrap();
    assert_eq!((cell("B1")["numberFormat"].clone(), cell("B1")["display"].clone()), ("0.0%".into(), "12.5%".into()));
    assert!(cell("A1").get("numberFormat").is_none(), "General is absent");
    assert_eq!((cell("A2")["hiddenRow"].clone(), cell("B2")["hiddenRow"].clone()), (true.into(), true.into()));
    assert_eq!(cell("C1")["hiddenColumn"], true);
    for shown in ["A1", "B1", "B3"] {
        assert!(cell(shown).get("hiddenRow").is_none() && cell(shown).get("hiddenColumn").is_none(), "{shown}");
    }
    assert!(cell("A2").get("hiddenColumn").is_none() && cell("C1").get("hiddenRow").is_none());

    // --range applies to every sheet.
    let env = ok(&xldif(["cells", s(&book), "--range", "A1:A2"]), "cells");
    assert_eq!(env["result"]["range"], "A1:A2");
    assert_eq!(names_and_counts(&env["result"]), [owned("Data", 2, 0), owned("Calc", 2, 0)]);

    let text = xldif(["cells", s(&book), "--format", "text", "--range", "A1:B1"]);
    assert_eq!(
        listing(&text.stdout),
        "[Data]\nA1\ttext\tRate\nB1\tnumber\t0.125 [12.5%]\n\n[Calc] hidden\nA1\tnumber\t1\n"
    );
}

#[test]
fn cells_limit_spans_every_sheet() {
    let work = Work::new();
    let book = work.file("sheets.xlsx", &sheets_book());
    let owned = |n: &str, c, o| (n.to_owned(), c, o);
    let env = ok(&xldif(["cells", s(&book), "--limit", "7"]), "cells");
    assert_eq!(names_and_counts(&env["result"]), [owned("Data", 6, 0), owned("Calc", 1, 1)]);
    assert_eq!(env["result"]["omitted"], 1);
    let env = ok(&xldif(["cells", s(&book), "--limit", "3"]), "cells");
    assert_eq!(names_and_counts(&env["result"]), [owned("Data", 3, 3), owned("Calc", 0, 2)]);
    assert_eq!(env["result"]["omitted"], 5);
    let env = ok(&xldif(["cells", s(&book), "--limit", "0"]), "cells");
    assert_eq!(env["result"]["omitted"], 0);

    let text = xldif(["cells", s(&book), "--format", "text", "--limit", "1"]);
    assert_eq!(
        listing(&text.stdout),
        "[Data]\nA1\ttext\tRate\n... 5 more cells\n\n[Calc] hidden\n... 2 more cells\n\n... 7 more cells in all (raise --limit, or 0 for all)\n"
    );
}

#[test]
fn cells_for_one_sheet_keeps_its_shape() {
    let work = Work::new();
    let book = work.file("sheets.xlsx", &sheets_book());
    let env = ok(&xldif(["cells", s(&book), "--sheet", "Calc"]), "cells");
    let mut keys: Vec<&str> = env["result"].as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["cells", "omitted", "range", "sheet"]);
    assert_eq!(env["result"]["sheet"], "Calc");
    let env = ok(&xldif(["cells", s(&book), "--sheet", "Data", "--range", "A2:B2"]), "cells");
    let cells = env["result"]["cells"].as_array().unwrap();
    assert!(cells.iter().all(|c| c["hiddenRow"] == true));
    // A chartsheet holds no cells; naming it lists none.
    let env = ok(&xldif(["cells", s(&book), "--sheet", "Chart"]), "cells");
    assert_eq!(env["result"]["cells"], Value::Array(Vec::new()));
}

fn failure(run: &Run, code: &str) -> Value {
    assert_eq!(run.code, 1, "{}", run.stdout);
    let env = envelope(run);
    assert_eq!(env["ok"], false);
    assert_eq!(env["error"]["code"], code, "{env}");
    env
}

#[test]
fn reading_failures_have_stable_codes() {
    let work = Work::new();
    let book = work.basic();
    let env = failure(&xldif(["cells", s(&book), "--sheet", "Nope"]), "invalid_argument");
    assert!(env["error"]["hint"].as_str().unwrap().contains(r#""BS", "Notes""#));
    failure(&xldif(["cells", s(&book), "--sheet", "BS", "--range", "B0"]), "invalid_argument");
    // Whole columns and rows.
    for (range, column) in [("B:B", true), ("3:3", false)] {
        let env = ok(&xldif(["cells", s(&book), "--sheet", "BS", "--range", range]), "cells");
        let cells: Vec<&str> =
            env["result"]["cells"].as_array().unwrap().iter().map(|c| c["cell"].as_str().unwrap()).collect();
        assert!(
            !cells.is_empty() && cells.iter().all(|c| if column { c.starts_with('B') } else { c.ends_with('3') }),
            "{cells:?}"
        );
    }
    failure(&xldif(["inspect", s(&work.0.join("missing.xlsx"))]), "file_not_found");
    failure(&xldif(["inspect", s(&work.0)]), "file_not_found");
    let text = work.file("notes.xlsx", b"just text");
    failure(&xldif(["inspect", s(&text)]), "invalid_archive");
    let ole = work.file("old.xls", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0]);
    let env = failure(&xldif(["inspect", s(&ole)]), "unsupported_format");
    assert!(env["error"]["hint"].is_string());
}

/// A bad Excel time limit fails before Excel starts, and only when Excel
/// would be asked.
#[cfg(windows)]
#[test]
fn a_bad_excel_timeout_fails_before_excel_starts() {
    let work = Work::new();
    let ole = work.file("old.xls", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0]);
    let run = |value: &str, path: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_xldif"))
            .args(["inspect", s(path)])
            .env("XLDIF_EXCEL_TIMEOUT", value)
            .output()
            .unwrap();
        Run {
            code: out.status.code().unwrap(),
            stdout: String::from_utf8(out.stdout).unwrap(),
            stderr: String::from_utf8(out.stderr).unwrap(),
        }
    };
    for bad in ["0", "1.5", "soon"] {
        let env = failure(&run(bad, &ole), "invalid_argument");
        assert!(env["error"]["message"].as_str().unwrap().starts_with("XLDIF_EXCEL_TIMEOUT must be"), "{env}");
        assert!(env["error"]["hint"].as_str().unwrap().contains("unset XLDIF_EXCEL_TIMEOUT"), "{env}");
    }
    // A workbook the reader takes never needs Excel, so the setting is not read.
    let book = work.basic();
    assert_eq!(run("soon", &book).code, 0);
}

/// A workbook's path need not be valid Unicode (Linux allows any bytes but
/// `/` and NUL in a name). macOS cannot run this: APFS refuses to create
/// such a name.
#[cfg(target_os = "linux")]
#[test]
fn a_path_that_is_not_unicode_is_read() {
    use std::os::unix::ffi::OsStrExt as _;
    let work = Work::new();
    let book = work.basic();
    let odd = work.0.join(std::ffi::OsStr::from_bytes(b"book-\xFF.xlsx"));
    std::fs::rename(&book, &odd).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_xldif")).arg("inspect").arg(&odd).output().unwrap();
    let run =
        Run { code: out.status.code().unwrap(), stdout: String::from_utf8(out.stdout).unwrap(), stderr: String::new() };
    assert!(out.stderr.is_empty());
    ok(&run, "inspect");
}

#[test]
fn cells_text_escapes_and_always_prints_a_document() {
    let work = Work::new();
    let rows = r#"<row r="1"><c r="A1" t="str"><f>LET(x,1,
x)</f><v>a\b</v></c><c r="B1" t="s"><v>9</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>_x001B_[31mred</t></is></c></row>"#;
    let book = work.file("odd.xlsx", &xldif_fixtures::raw::RawBook::new().sheet("S", rows).sheet("E", "").build());
    let run = xldif(["cells", s(&book), "--sheet", "S", "--format", "text"]);
    assert_eq!(run.code, 0);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines[0], r"A1	text	a\\b	=LET(x,1,\nx)");
    // ESC would start a terminal escape sequence; it is shown, not sent.
    assert_eq!(lines[2], r"A2	text	\u{1b}[31mred");
    assert!(lines.iter().any(|l| l.starts_with("warning\tunreadable_value")), "{}", run.stdout);
    let empty = xldif(["cells", s(&book), "--sheet", "E", "--format", "text"]);
    // Workbook warnings follow, whichever sheet is listed.
    assert!(empty.stdout.starts_with("(no cells)\nwarning\tunreadable_value"), "{}", empty.stdout);
}

#[test]
fn missing_arguments_are_named_with_the_command_help() {
    let cases: [(&[&str], &str); 3] =
        [(&["cells"], "<BOOK>"), (&["compare"], "<BASE> <OTHER>"), (&["compare", "a.xlsx"], "<OTHER>")];
    for (given, missing) in cases {
        let command = given[0];
        let run = xldif(given.iter().copied());
        assert_eq!(run.code, 2);
        let env = envelope(&run);
        assert_eq!(env["command"], command);
        let error = &env["error"];
        assert_eq!(error["code"], "invalid_invocation");
        let message = error["message"].as_str().unwrap();
        assert!(message.ends_with(&format!("were not provided: {missing}")), "{message}");
        assert_eq!(error["hint"], format!("run `xldif {command} --help` for options and examples"));
    }
}

// ---------------------------------------------------------------------------
// compare

#[test]
fn compare_reports_aligned_changes() {
    let work = Work::new();
    let base = work.file(
        "v1.xlsx",
        &xldif_fixtures::grid_book(&[("BS", &[&["Account", "2025"], &["Cash", "100"], &["Total", "100"]])]),
    );
    let other = work.file(
        "v2.xlsx",
        &xldif_fixtures::grid_book(&[(
            "BS",
            &[&["Account", "2025"], &["Cash", "100"], &["Prepaid", "5"], &["Total", "105"]],
        )]),
    );
    let env = ok(&xldif(["compare", s(&base), s(&other)]), "compare");
    let r = &env["result"];
    assert_eq!(
        (r["base"]["file"].clone(), r["other"]["file"].clone()),
        (Value::from("v1.xlsx"), Value::from("v2.xlsx"))
    );
    assert_eq!(r["summary"]["rowsOnlyOther"], 1);
    assert_eq!(r["summary"]["value"], 1);
    let changes = r["sheets"][0]["changes"].as_array().unwrap();
    assert_eq!(changes[0]["id"], "s0:row:-:3");
    assert_eq!(changes[1]["id"], "s0:value:B3:B4");
    assert_eq!(changes[1]["delta"], 5.0);
    // No row or column labels: guessed from nearby cells, they can name the
    // wrong thing in a sheet that is not a table.
    assert!(changes.iter().all(|c| c.get("labels").is_none()), "{changes:?}");
    assert_eq!(r["listed"], 2);

    let text = xldif(["compare", s(&base), s(&other), "--format", "text", "--kind", "value"]);
    assert_eq!(text.code, 0);
    assert!(text.stdout.contains("value\tchanged\tB3→B4\t100 → 105 (+5)\n"), "{}", text.stdout);
    assert!(text.stdout.contains("1 more change(s) left out"), "{}", text.stdout);

    let same = ok(&xldif(["compare", s(&base), s(&base)]), "compare");
    assert_eq!(same["result"]["sheets"].as_array().unwrap().len(), 0);
    assert_eq!(
        ok(&xldif(["compare", s(&base), s(&base), "--all"]), "compare")["result"]["sheets"][0]["status"],
        "same"
    );
}

#[test]
fn compare_rejects_bad_options() {
    let work = Work::new();
    let book = work.basic();
    failure(&xldif(["compare", s(&book), s(&book), "--sheet", "Nope"]), "invalid_argument");
    failure(&xldif(["compare", s(&book), s(&book), "--tolerance=-1"]), "invalid_argument");
    let run = xldif(["compare", s(&book), s(&book), "--kind", "colour"]);
    assert_eq!(run.code, 2);
}

#[test]
fn compare_reports_formula_changes_in_json_and_text() {
    let work = Work::new();
    let grid = |total: &str| -> Vec<u8> {
        xldif_fixtures::grid_book(&[(
            "BS",
            &[&["Account", "2025"], &["Cash", "100"], &["Debt", "40"], &["Net", total]],
        )])
    };
    let base = work.file("v1.xlsx", &grid("=B2-B3|60"));
    let other = work.file("v2.xlsx", &grid("=B2+B3|140"));
    let env = ok(&xldif(["compare", s(&base), s(&other), "--kind", "formula"]), "compare");
    let changes = env["result"]["sheets"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["id"], "s0:formula:B4:B4");
    assert_eq!(changes[0]["base"]["formula"], "B2-B3");
    assert_eq!(changes[0]["other"]["formula"], "B2+B3");
    assert_eq!(env["result"]["summary"]["formula"], 1);
    let text = xldif(["compare", s(&base), s(&other), "--kind", "formula", "--format", "text"]);
    assert!(
        text.stdout.contains(
            "formula	changed	B4→B4	=B2-B3 → =B2+B3
"
        ),
        "{}",
        text.stdout
    );
}

#[test]
fn compare_writes_a_self_contained_html_report() {
    let work = Work::new();
    let grid =
        |v: &str| xldif_fixtures::grid_book(&[("BS", &[&["Account", "2025"], &["<script>alert(1)</script>", v]])]);
    let base = work.file("v1.xlsx", &grid("1"));
    let other = work.file("v2.xlsx", &grid("2"));
    let report = work.0.join("report.html");

    let run = xldif(["compare", s(&base), s(&other), "--format", "html"]);
    assert_eq!(envelope(&failure_run(run))["error"]["code"], "invalid_argument");

    let env = ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report)]), "compare");
    assert_eq!(env["result"]["summary"]["value"], 1);
    let html = std::fs::read_to_string(&report).unwrap();
    assert!(html.starts_with("<!doctype html>"));
    // Self-contained: no external scripts, styles, images, or fonts.
    for needle in ["<script src", "<link", "<img", "url(http", "@import"] {
        assert!(!html.contains(needle), "{needle}");
    }
    // The policy lets nothing load, and nothing run but the report's own script.
    // It blocks a style written on an element too, so there is none.
    let policy = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'sha256-";
    assert!(html.contains(policy) && !html.contains(" style="));
    // J and K step through the changes, read by physical key so a Korean
    // input method does not swallow them; N and P are not shortcuts.
    assert!(html.contains("<kbd>J</kbd></dt><dd>다음 변경</dd><dt><kbd>K</kbd></dt><dd>이전 변경</dd>"));
    assert!(html.contains("e.code === 'KeyJ'") && !html.contains("KeyN") && !html.contains("<kbd>N</kbd>"));
    // The header carries the panel button, the search of drawn cells, and
    // the stepper; the panel lists the sheets.
    for needle in [
        "id=\"panel\" aria-expanded=\"true\"",
        "<input type=\"search\" id=\"find\"",
        "id=\"findin\" aria-keyshortcuts=\"Alt+C\"",
        "<output id=\"pos\"",
        "<a href=\"#\" class=\"changed\" data-t=\"2\" title=\"BS\"",
    ] {
        assert!(html.contains(needle), "{needle}");
    }
    // Workbook text never becomes markup, even inside the embedded data.
    assert!(!html.contains("<script>alert(1)"));

    let again = xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report)]);
    assert_eq!(envelope(&failure_run(again))["error"]["code"], "output_exists");
    ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report), "--force"]), "compare");
    let over_input = xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&base), "--force"]);
    assert_eq!(envelope(&failure_run(over_input))["error"]["code"], "output_exists");
    assert!(std::fs::read(&base).unwrap().starts_with(b"PK"), "the input is untouched");
}

/// A workbook is known by its file, however its path is written.
#[test]
fn nothing_is_written_over_a_compared_workbook() {
    let work = Work::new();
    let book = |v: &str| xldif_fixtures::grid_book(&[("S", &[&["Cash", v]])]);
    let (base, other) = (work.file("v1.xlsx", &book("1")), work.file("v2.xlsx", &book("2")));
    std::fs::create_dir(work.0.join("reports")).unwrap();
    for (workbook, content) in [(&base, book("1")), (&other, book("2"))] {
        let name = workbook.file_name().unwrap();
        let spelled = [workbook.clone(), work.0.join("reports").join("..").join(name)];
        #[cfg(unix)]
        let spelled = {
            let link = work.0.join("link.xlsx");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(workbook, &link).unwrap();
            let [same, around] = spelled;
            [same, around, link]
        };
        for path in &spelled {
            for format in ["json", "text", "html"] {
                let run = xldif(["compare", s(&base), s(&other), "--format", format, "-o", s(path), "--force"]);
                let error = &envelope(&failure_run(run))["error"];
                assert_eq!(error["code"], "output_exists", "{format} to {}", path.display());
                assert!(error["message"].as_str().unwrap().ends_with("over a compared workbook"), "{error}");
            }
        }
        assert!(std::fs::read(workbook).unwrap() == content, "{} was written to", workbook.display());
    }
}

fn failure_run(run: Run) -> Run {
    assert_eq!(run.code, 1, "{}", run.stdout);
    run
}

#[test]
fn html_grids_follow_the_alignment_whatever_is_listed() {
    let work = Work::new();
    let base =
        work.file("a.xlsx", &xldif_fixtures::grid_book(&[("S", &[&["k", "v"], &["Cash", "1"], &["Debt", "2"]])]));
    let other = work.file(
        "b.xlsx",
        &xldif_fixtures::grid_book(&[(
            "S",
            &[&["k", "v", "new"], &["Cash", "1", "x"], &["Loans", "9", ""], &["Debt", "3", "y"]],
        )]),
    );
    let report = work.0.join("r.html");
    ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report), "--kind", "value"]), "compare");
    let html = std::fs::read_to_string(&report).unwrap();
    // The inserted row is drawn (as a one-sided row) even though only values are listed.
    assert!(html.contains("class=\"r ro"), "inserted row missing");
    assert!(html.contains("Loans"));
    // Its review mark is on the side that has it, not on the placeholder
    // opposite.
    assert_eq!(html.matches("<th class=\"rn tk to\">3</th>").count(), 1, "inserted row's mark");
    assert!(html.contains("<th class=\"rn\"></th>"), "placeholder row");

    ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report), "--force"]), "compare");
    let html = std::fs::read_to_string(&report).unwrap();
    // The inserted column's header carries its change for navigation.
    assert!(html.contains("<th class=\"ch co\" data-c="), "column change not marked");

    let dir = work.0.join("a-dir");
    std::fs::create_dir(&dir).unwrap();
    // It says so whether or not it may replace a file: `--force` is no help.
    for more in [&[][..], &["--force"], &["--format", "html"]] {
        let args = ["compare", s(&base), s(&other), "-o", s(&dir)];
        let error = &envelope(&failure_run(xldif(args.into_iter().chain(more.iter().copied()))))["error"];
        assert_eq!(error["code"], "invalid_argument");
        assert!(error["message"].as_str().unwrap().ends_with("a-dir is a directory"), "{error}");
        assert_eq!(error["hint"], "give -o a file name, such as report.html");
    }
    let leftovers: Vec<_> = std::fs::read_dir(&work.0)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files left behind");
}

/// A sheet with a formatted amount, a date, and a plain number in row 2,
/// under labels in row 1.
fn formatted_book(amount: f64, date: f64) -> Vec<u8> {
    use xldif_fixtures::rust_xlsxwriter::{Format, Workbook};
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("S").unwrap();
    for (col, label) in ["Amount", "Date", "Plain"].into_iter().enumerate() {
        sheet.write_string(0, u16::try_from(col).unwrap(), label).unwrap();
    }
    sheet.write_number_with_format(1, 0, amount, &Format::new().set_num_format("#,##0.00")).unwrap();
    sheet.write_number_with_format(1, 1, date, &Format::new().set_num_format("yyyy-mm-dd")).unwrap();
    // A format that does not change how 7 reads.
    sheet.write_number_with_format(1, 2, 7.0, &Format::new().set_num_format("0")).unwrap();
    book.save_to_buffer().unwrap()
}

#[test]
fn formatting_is_compared_only_when_asked() {
    use xldif_fixtures::rust_xlsxwriter::{Format, Workbook};
    let book = |amount: f64, bold: bool| {
        let mut book = Workbook::new();
        let sheet = book.add_worksheet().set_name("S").unwrap();
        sheet.write_string(0, 0, "Total").unwrap();
        let format = if bold { Format::new().set_bold() } else { Format::new() };
        sheet.write_number_with_format(0, 1, amount, &format).unwrap();
        book.save_to_buffer().unwrap()
    };
    let work = Work::new();
    let (base, other) = (work.file("plain.xlsx", &book(600.0, false)), work.file("bold.xlsx", &book(600.0, true)));
    let skipped = ok(&xldif(["compare", s(&base), s(&other)]), "compare");
    assert_eq!(skipped["result"]["formatsCompared"], false);
    assert_eq!(skipped["result"]["summary"]["format"], 0);
    assert_eq!(skipped["result"]["summary"]["sheetsChanged"], 0);
    let text = xldif(["compare", s(&base), s(&other), "--format", "text"]);
    assert!(text.stdout.contains("formatting not compared (add --formats)"));
    for asked in [&["--formats"][..], &["--kind", "format"][..]] {
        let mut args = vec!["compare", s(&base), s(&other)];
        args.extend_from_slice(asked);
        let out = Command::new(env!("CARGO_BIN_EXE_xldif")).args(&args).output().unwrap();
        let env: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(env["result"]["formatsCompared"], true, "{asked:?}");
        assert_eq!(env["result"]["summary"]["format"], 1, "{asked:?}");
    }

    // The report always holds formatting, behind a filter that starts off
    // unless --formats asks for it, or, as here, the comparison has nothing
    // else to show. A filter for a kind the comparison lacks is disabled.
    let report = work.0.join("report.html");
    ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report)]), "compare");
    let html = std::fs::read_to_string(&report).unwrap();
    assert!(
        html.contains("<body class=\"only inp frm fmt\">")
            && html.contains("id=\"fmtck\" checked aria-keyshortcuts=\"F\">")
            && html.contains("id=\"resck\" disabled aria-keyshortcuts=\"C\">")
            && html.contains("<label title=\"이 비교에는 계산값 변경이 없습니다\">"),
        "{html}"
    );
    assert!(html.contains("\"fmt\":[0]") && html.contains("font.bold"), "formatting is in the report");
    // Beside an edit the switch starts off, and --formats turns it on.
    let edited = work.file("edited.xlsx", &book(700.0, true));
    let open = |extra: &[&str]| {
        let mut args = vec!["compare", s(&base), s(&edited), "--format", "html", "-o", s(&report), "--force"];
        args.extend_from_slice(extra);
        assert!(Command::new(env!("CARGO_BIN_EXE_xldif")).args(&args).output().unwrap().status.success());
        std::fs::read_to_string(&report).unwrap()
    };
    let html = open(&[]);
    assert!(html.contains("<body class=\"only inp frm\">") && html.contains("id=\"fmtck\" aria-keyshortcuts=\"F\">"));
    let html = open(&["--formats"]);
    assert!(
        html.contains("<body class=\"only inp frm fmt\">")
            && html.contains("id=\"fmtck\" checked aria-keyshortcuts=\"F\">")
    );
}

#[test]
fn cells_and_changes_carry_display_text_and_iso_dates() {
    let work = Work::new();
    let base = work.file("base.xlsx", &formatted_book(1234.5, 45_292.0));
    let other = work.file("other.xlsx", &formatted_book(1300.0, 45_293.0));
    let env = ok(&xldif(["cells", s(&base), "--sheet", "S", "--range", "A2:C2"]), "cells");
    let cells = env["result"]["cells"].as_array().unwrap();
    assert_eq!((cells[0]["value"].clone(), cells[0]["display"].clone()), (1234.5.into(), "1,234.50".into()));
    assert!(cells[0].get("date").is_none());
    assert_eq!((cells[1]["display"].clone(), cells[1]["date"].clone()), ("2024-01-01".into(), "2024-01-01".into()));
    assert!(cells[2].get("display").is_none() && cells[2].get("date").is_none(), "7 reads as 7");
    let text = xldif(["cells", s(&base), "--sheet", "S", "--range", "A2", "--format", "text"]);
    assert_eq!(text.stdout, "A2\tnumber\t1234.5 [1,234.50]\n");

    let env = ok(&xldif(["compare", s(&base), s(&other)]), "compare");
    let change = &env["result"]["sheets"][0]["changes"][1];
    assert_eq!(change["kind"], "value");
    assert_eq!(
        (change["base"]["date"].clone(), change["other"]["date"].clone()),
        ("2024-01-01".into(), "2024-01-02".into())
    );
    let text = xldif(["compare", s(&base), s(&other), "--format", "text"]);
    assert!(text.stdout.contains("45292 [2024-01-01] → 45293 [2024-01-02] (+1)"), "{}", text.stdout);
    assert!(text.stdout.contains("1234.5 [1,234.50] → 1300 [1,300.00] (+65.5)"), "{}", text.stdout);

    let report = work.0.join("report.html");
    ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report)]), "compare");
    let html = std::fs::read_to_string(&report).unwrap();
    assert!(html.contains(">2024-01-02<") && html.contains(">1,300.00<"), "the grid shows display text");
}

#[test]
fn a_property_that_one_side_lacks_says_so() {
    let book = |style: usize, author: &str| {
        let fonts = r#"<font><name val="Calibri"/><sz val="11"/></font><font><sz val="11"/></font>"#;
        let styles = format!(
            r#"<styleSheet><fonts>{fonts}</fonts><cellXfs><xf fontId="0"/><xf fontId="1"/></cellXfs></styleSheet>"#
        );
        let note = r#"<comment ref="A1" authorId="0"><text><t>why?</t></text></comment>"#;
        let notes = format!(
            "<comments><authors><author>{author}</author></authors><commentList>{note}</commentList></comments>"
        );
        xldif_fixtures::raw::RawBook::new()
            .workbook_rel("styles", "styles.xml")
            .part("xl/styles.xml", styles.as_bytes())
            .sheet("S", &format!(r#"<row r="1"><c r="A1" s="{style}"><v>1</v></c></row>"#))
            .sheet_rel("comments", "notes.xml")
            .part("xl/worksheets/notes.xml", notes.as_bytes())
            .build()
    };
    let work = Work::new();
    let (base, other) = (work.file("a.xlsx", &book(0, "")), work.file("b.xlsx", &book(1, "Kim")));
    let text = xldif(["compare", s(&base), s(&other), "--formats", "--format", "text"]).stdout;
    assert!(text.contains("\tfont.name: Calibri → none\n"), "{text}");
    assert!(text.contains("\tauthor: (none) → Kim\n"), "{text}");
}

#[test]
fn compare_warns_about_content_it_does_not_read() {
    let work = Work::new();
    let main = xldif_fixtures::raw::MAIN_NS;
    let planned = xldif_fixtures::raw::RawBook::new()
        .sheet_part(
            "S",
            &format!(
                r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><scenarios><scenario name="low"/></scenarios></worksheet>"#
            ),
        )
        .build();
    let plain = xldif_fixtures::raw::RawBook::new().sheet("S", r#"<row r="1"><c r="A1"><v>1</v></c></row>"#).build();
    let (base, other) = (work.file("plain.xlsx", &plain), work.file("planned.xlsx", &planned));
    let env = ok(&xldif(["compare", s(&base), s(&other)]), "compare");
    // Nothing the model holds changed, and the warning says what it leaves out.
    assert_eq!(env["result"]["summary"]["sheetsChanged"], 0);
    let warnings: Vec<(&str, &str)> = env["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["code"].as_str().unwrap(), w["message"].as_str().unwrap()))
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].0, "not_compared");
    assert!(warnings[0].1.starts_with("other: ") && warnings[0].1.ends_with("scenarios (1)"), "{warnings:?}");
    let inspected = ok(&xldif(["inspect", s(&other)]), "inspect");
    assert_eq!(inspected["warnings"][0]["code"], "not_compared");
    // The report a person reads carries it too.
    let report = work.0.join("report.html");
    ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report)]), "compare");
    let html = std::fs::read_to_string(&report).unwrap();
    assert!(html.contains("이후 파일: 읽지 않는 내용이 있어, 그 변경은 보고하지 않습니다: 시나리오 (1)."), "{html}");
    assert!(html.contains("title=\"other: "), "the original is the tooltip");
}

#[test]
fn a_malformed_formula_does_not_break_the_contract() {
    let work = Work::new();
    let main = xldif_fixtures::raw::MAIN_NS;
    let book = |formula: &str| {
        xldif_fixtures::raw::RawBook::new()
            .sheet_part(
                "S",
                &format!(
                    r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>{formula}</f><v>2</v></c></row></sheetData></worksheet>"#
                ),
            )
            .build()
    };
    let (base, other) = (work.file("a.xlsx", &book("A1+1")), work.file("b.xlsx", &book("A1+[")));
    let run = xldif(["compare", s(&base), s(&other)]);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let env = ok(&run, "compare");
    assert_eq!(env["result"]["summary"]["formula"], 1);
}

/// A one-sheet book: a rate and the revenue it drives, plus a note.
fn version_book(rate: f64, note: &str) -> Vec<u8> {
    let revenue = format!("{}", 1000.0 * (1.0 + rate));
    let grid: &[&[&str]] = &[
        &["Growth", &rate.to_string()],
        &["Base revenue", "1000"],
        &["Revenue", &format!("=B2*(1+B1)|{revenue}")],
        &["Note", note],
    ];
    xldif_fixtures::grid_book(&[("DCF", grid)])
}

#[test]
fn series_keeps_versions_with_enough_edits_since_the_last_kept() {
    let work = Work::new();
    work.file("DCF_261120_1637.xlsx", &version_book(0.1, "draft"));
    work.file("DCF_261120_1649.xlsx", &version_book(0.1, "draft 2"));
    work.file("DCF_261121_0900_review.xlsx", &version_book(0.2, "reviewed"));
    work.file("DCF_261122_1000.xlsx", &version_book(0.2, "final"));
    work.file("~$DCF_261122_1000.xlsx", b"owner");
    work.file("template.xlsx", &version_book(0.1, "x"));
    work.file("broken_261121_0800.xlsx", b"not a workbook");
    work.file("notes.txt", b"ignored");
    std::fs::create_dir(work.0.join("sub")).unwrap();
    work.file("sub/FS_261123_1112.xlsx", &version_book(0.1, "fs"));

    let r = &ok(&xldif(["series", s(&work.0), "--min-edits", "2"]), "series")["result"];
    let series = r["series"].as_array().unwrap();
    assert_eq!(series.len(), 2, "the subfolder is not read without --recursive");
    let dcf = &series[0];
    assert_eq!((dcf["name"].as_str(), dcf["folder"].as_str()), (Some("DCF"), Some("")));
    let verdicts: Vec<(&str, bool, Option<&str>, Option<u64>)> = dcf["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["reason"].as_str().unwrap(),
                v["keep"].as_bool().unwrap(),
                v["comparedWith"].as_str(),
                v["edits"].as_u64(),
            )
        })
        .collect();
    assert_eq!(
        verdicts,
        [
            ("first", true, None, None),
            ("fewEdits", false, Some("DCF_261120_1637.xlsx"), Some(1)),
            // The rate and the note: two edits; the revenue only recalculated.
            ("edited", true, Some("DCF_261120_1637.xlsx"), Some(2)),
            ("latest", true, Some("DCF_261121_0900_review.xlsx"), Some(1)),
        ]
    );
    let reviewed = &dcf["versions"][2]["summary"];
    assert_eq!((reviewed["valueInput"].as_u64(), reviewed["valueComputed"].as_u64()), (Some(2), Some(1)));
    let removed = dcf["versions"][1]["bytes"].as_u64().unwrap();
    assert_eq!((dcf["removable"].as_u64(), dcf["removableBytes"].as_u64()), (Some(1), Some(removed)));

    // A version that cannot be read is kept, with its error.
    let broken = &series[1]["versions"][0];
    assert_eq!((broken["reason"].as_str(), broken["keep"].as_bool()), (Some("unreadable"), Some(true)));
    assert_eq!(broken["error"]["code"], "invalid_archive");

    let skipped: Vec<(&str, &str)> = r["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["file"].as_str().unwrap(), s["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(skipped, [("template.xlsx", "noStamp"), ("~$DCF_261122_1000.xlsx", "lockFile")]);
    assert_eq!(r["totals"]["removable"], 1);

    let recursive = &ok(&xldif(["series", s(&work.0), "--recursive"]), "series")["result"];
    let folders: Vec<&str> =
        recursive["series"].as_array().unwrap().iter().map(|s| s["folder"].as_str().unwrap()).collect();
    assert_eq!(folders, ["", "", "sub"]);

    let text = xldif(["series", s(&work.0), "--min-edits", "2", "--format", "text"]);
    assert_eq!(text.code, 0);
    assert!(text.stdout.contains("keep 4, remove 1"), "{}", text.stdout);
    assert!(text.stdout.contains("261120_1649\tremove\tfewEdits\t1\t1\t0\t0\t0\t"), "{}", text.stdout);
    assert!(text.stdout.contains("skipped\tlockFile\t~$DCF_261122_1000.xlsx"), "{}", text.stdout);
}

#[test]
fn series_rejects_a_file_or_a_missing_folder() {
    let work = Work::new();
    let book = work.basic();
    failure(&xldif(["series", s(&book)]), "invalid_argument");
    failure(&xldif(["series", s(&work.0.join("missing"))]), "file_not_found");
    failure(&xldif(["series", s(&work.0), "--tolerance=-1"]), "invalid_argument");
}

#[test]
fn compare_lists_calculated_values_only_with_computed() {
    // Cash is typed; Total recalculates from it, and sheet T only copies it.
    let work = Work::new();
    let book = |cash: &str, total: &str| {
        let (cash, total) = (["Cash", cash], ["Total", total]);
        let copy = ["Copy", if cash[1] == "100" { "=S!B3|300" } else { "=S!B3|350" }];
        let rows: Vec<&[&str]> = vec![&cash, &["Debt", "200"], &total];
        let t: Vec<&[&str]> = vec![&copy];
        xldif_fixtures::grid_book(&[("S", &rows), ("T", &t)])
    };
    let base = work.file("base.xlsx", &book("100", "=B1+B2|300"));
    let other = work.file("other.xlsx", &book("150", "=B1+B2|350"));

    // By default the typed value is listed and the result is only counted.
    let r = &ok(&xldif(["compare", s(&base), s(&other)]), "compare")["result"];
    assert_eq!((r["summary"]["valueInput"].as_u64(), r["summary"]["valueComputed"].as_u64()), (Some(1), Some(2)));
    assert_eq!((r["computedListed"].as_bool(), r["listed"].as_u64()), (Some(false), Some(1)));
    assert_eq!(r["sheets"][0]["changes"][0]["base"]["cell"], "B1");
    // A sheet that only recalculated is left out, and counted.
    assert_eq!(r["sheets"].as_array().unwrap().len(), 1);
    assert_eq!(
        (r["omitted"]["S"]["valueComputed"].as_u64(), r["omitted"]["T"]["valueComputed"].as_u64()),
        (Some(1), Some(1))
    );
    let text = xldif(["compare", s(&base), s(&other), "--format", "text"]).stdout;
    assert!(
        text.contains("2 value change(s) on cells a formula or a pivot table fills not listed (add --computed)"),
        "{text}"
    );
    assert!(!text.contains("[T]") && !text.contains("more change(s) left out"), "{text}");
    // A sheet asked for by name stays. `omitted` keys computed values as
    // `counts` does whatever left them out, --kind included, but the text
    // hint names only what --computed would list.
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--sheet", "T"]), "compare")["result"];
    assert_eq!((r["sheets"][0]["other"].as_str(), r["omitted"]["T"]["valueComputed"].as_u64()), (Some("T"), Some(1)));
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--kind", "formula"]), "compare")["result"];
    assert_eq!(r["omitted"], serde_json::json!({"S": {"value": 1, "valueComputed": 1}, "T": {"valueComputed": 1}}));
    let text = xldif(["compare", s(&base), s(&other), "--kind", "formula", "--format", "text"]).stdout;
    assert!(!text.contains("add --computed") && text.contains("3 more change(s) left out"), "{text}");
    let text = xldif(["compare", s(&base), s(&other), "--sheet", "T", "--format", "text"]).stdout;
    assert!(
        text.lines()
            .any(|l| l == "1 value change(s) on cells a formula or a pivot table fills not listed (add --computed)"),
        "{text}"
    );
    assert!(text.contains("2 more change(s) left out"), "{text}");

    // --computed lists it, marked as computed.
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--computed"]), "compare")["result"];
    assert_eq!((r["computedListed"].as_bool(), r["listed"].as_u64()), (Some(true), Some(3)));
    let changes = r["sheets"][0]["changes"].as_array().unwrap();
    assert!(changes.iter().any(|c| c["base"]["cell"] == "B3" && c["computed"] == true));
    assert!(r["omitted"].as_object().unwrap().is_empty());
}

/// Sheets of labelled amounts: `(name, rows, shift, formula)` writes rows
/// `Item 1..=rows` with amount `row + shift`, and `formula` (`=EXPR|result`,
/// or empty for none) in C2. `rate` defines the name `Rate`.
fn amounts_book(sheets: &[(&str, u32, f64, &str)], rate: Option<&str>) -> Vec<u8> {
    let mut book = xldif_fixtures::Workbook::new();
    for &(name, rows, shift, formula) in sheets {
        let sheet = book.add_worksheet().set_name(name).unwrap();
        sheet.write_string(0, 0, "Item").unwrap();
        sheet.write_string(0, 1, "Amount").unwrap();
        for r in 1..=rows {
            sheet.write_string(r, 0, format!("Item {r}")).unwrap();
            sheet.write_number(r, 1, f64::from(r) + shift).unwrap();
        }
        if let Some((expression, result)) = formula.split_once('|') {
            sheet.write_formula(1, 2, xldif_fixtures::formula(expression, result)).unwrap();
        }
    }
    if let Some(rate) = rate {
        book.define_name("Rate", rate).unwrap();
    }
    book.save_to_buffer().unwrap()
}

/// A browser can't take any number of changes, so a report has a limit of its
/// own, whatever `--limit` says, and says what is past it.
#[test]
fn a_report_lists_as_many_changes_as_a_browser_takes() {
    let work = Work::new();
    let sheets = |shift| amounts_book(&[("Many", 20_005, shift, ""), ("Few", 3, shift, "")], None);
    let (base, other) = (work.file("a.xlsx", &sheets(0.0)), work.file("b.xlsx", &sheets(0.5)));
    let report = work.0.join("r.html");
    let env =
        ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report), "--limit", "1"]), "compare");
    let r = &env["result"];
    assert_eq!((&r["listed"], &r["summary"]["value"]), (&20_000.into(), &20_008.into()));
    assert_eq!(counted(&r["sheets"], "value"), 20_008);
    let html = std::fs::read_to_string(&report).unwrap();
    for said in ["변경이 너무 많아 20,008건 가운데 20,000건만 담았습니다.", "이 시트의 변경 20,005건 가운데 19,997건만"]
    {
        assert_eq!(html.matches(said).count(), 1, "{said}");
    }
}

/// `counts` summed over `sheets`, for one key.
fn counted(sheets: &Value, key: &str) -> u64 {
    sheets.as_array().unwrap().iter().filter_map(|s| s["counts"][key].as_u64()).sum()
}

#[test]
fn summary_names_every_changed_sheet_with_its_counts_and_lists_nothing() {
    let work = Work::new();
    // 40 sheets whose amounts all change, one whose only change is a
    // recalculated value, and one that is the same.
    let names: Vec<String> = (1..=40).map(|i| format!("S{i}")).collect();
    let book = |rows: u32, shift: f64, result: &str| {
        let calc = format!("=B2*3|{result}");
        let mut sheets: Vec<(&str, u32, f64, &str)> = names.iter().map(|n| (n.as_str(), rows, shift, "")).collect();
        sheets.extend([("Calc", 1, 0.0, calc.as_str()), ("Same", 3, 0.0, "")]);
        amounts_book(&sheets, None)
    };
    let (light_base, light_other) =
        (work.file("l1.xlsx", &book(2, 0.0, "3")), work.file("l2.xlsx", &book(2, 5.0, "4")));
    let (base, other) = (work.file("h1.xlsx", &book(60, 0.0, "3")), work.file("h2.xlsx", &book(60, 5.0, "4")));

    let run = xldif(["compare", s(&base), s(&other), "--summary"]);
    let r = &ok(&run, "compare")["result"];
    let mut keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["base", "computedListed", "formatsCompared", "objectCounts", "other", "sheets", "summary"]);
    let sheets = r["sheets"].as_array().unwrap();
    let named: Vec<&str> = sheets.iter().map(|s| s["other"].as_str().unwrap()).collect();
    assert_eq!(named.len(), 41, "every changed sheet, the recalculated one included: {named:?}");
    assert!(named.contains(&"Calc") && !named.contains(&"Same"), "{named:?}");
    assert_eq!(sheets[0]["counts"], serde_json::json!({"value": 60}));
    assert_eq!(sheets[40]["counts"], serde_json::json!({"valueComputed": 1}));
    assert_eq!(sheets[0]["alignment"], serde_json::json!({"method": "content", "fellBack": false}));
    assert!(sheets.iter().all(|s| s.get("changes").is_none()));
    assert_eq!(counted(&r["sheets"], "value"), r["summary"]["valueInput"].as_u64().unwrap());
    assert_eq!(counted(&r["sheets"], "valueComputed"), r["summary"]["valueComputed"].as_u64().unwrap());

    // Its size follows the sheets, not the changes: 30 times the changes
    // add only digits to the counts, while the full listing grows with them.
    let light = xldif(["compare", s(&light_base), s(&light_other), "--summary"]).stdout.len();
    assert!(run.stdout.len() <= light + 100, "{} against {light}", run.stdout.len());
    assert!(run.stdout.len() < 16 * 1024, "{}", run.stdout.len());
    let full = xldif(["compare", s(&base), s(&other), "--limit", "0"]).stdout.len();
    assert!(full > 20 * run.stdout.len(), "{full}");

    // In text, one line a sheet with its counts, and no changes.
    let text = xldif(["compare", s(&base), s(&other), "--summary", "--format", "text"]).stdout;
    assert_eq!(text.lines().filter(|l| l.starts_with('[')).count(), 41, "{text}");
    assert!(
        text.contains("\n[S1] changed\t60 value\n") && text.contains("\n[Calc] changed\t1 valueComputed\n"),
        "{text}"
    );
    assert!(!text.contains("value\tchanged"), "{text}");

    // --all and --sheet choose sheets as they do for a listing.
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--summary", "--all"]), "compare")["result"];
    assert_eq!(r["sheets"][41]["status"], "same");
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--summary", "--sheet", "S2"]), "compare")["result"];
    assert_eq!((r["sheets"].as_array().unwrap().len(), r["sheets"][0]["other"].as_str()), (1, Some("S2")));

    // The report holds every change, and the counts cover every kind.
    let report = work.0.join("r.html");
    failure(
        &xldif(["compare", s(&base), s(&other), "--summary", "--format", "html", "-o", s(&report)]),
        "invalid_argument",
    );
    failure(&xldif(["compare", s(&base), s(&other), "--summary", "--kind", "value"]), "invalid_argument");
    assert!(!report.exists());

    // A listing written to a file leaves the same overview on stdout.
    let listing = work.0.join("changes.json");
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--limit", "0", "-o", s(&listing)]), "compare")["result"];
    assert_eq!((r["sheets"].as_array().unwrap().len(), r["listed"].as_u64()), (41, Some(2400)));
    assert!(r["sheets"][0].get("changes").is_none() && r["written"].is_string() && r["bytes"].is_u64());
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--format", "html", "-o", s(&report)]), "compare")["result"];
    assert_eq!((r["sheets"].as_array().unwrap().len(), r["sheets"][0]["counts"]["value"].as_u64()), (41, Some(60)));
}

/// For every listed sheet and the workbook's objects, and for every key of
/// `counts`, the changes listed (a computed value under `valueComputed`)
/// plus those `omitted` are the count, and `omitted` has no other keys.
fn assert_listed_and_omitted_are_counted(r: &Value) {
    let check = |name: &str, counts: &Value, changes: &Value| {
        let mut seen: BTreeMap<String, u64> = BTreeMap::new();
        for c in changes.as_array().unwrap() {
            let key = if c["kind"] == "value" && c["computed"] == true {
                "valueComputed"
            } else {
                c["kind"].as_str().unwrap()
            };
            *seen.entry(key.to_owned()).or_default() += 1;
        }
        for (key, n) in r["omitted"][name].as_object().into_iter().flatten() {
            *seen.entry(key.clone()).or_default() += n.as_u64().unwrap();
        }
        let counts: BTreeMap<String, u64> =
            counts.as_object().unwrap().iter().map(|(k, n)| (k.clone(), n.as_u64().unwrap())).collect();
        assert_eq!(seen, counts, "{name}: listed plus omitted against counts");
    };
    for sheet in r["sheets"].as_array().unwrap() {
        check(sheet["other"].as_str().unwrap(), &sheet["counts"], &sheet["changes"]);
    }
    check("(workbook)", &r["objectCounts"], &r["objects"]);
}

#[test]
fn the_limit_is_shared_across_sheets_and_kinds() {
    // A busy first sheet with 300 amounts and a rewritten formula, two quiet
    // sheets with 5 amounts each, and a defined name pointed elsewhere.
    let work = Work::new();
    let book = |shift: f64, formula: &str, rate: &str| {
        amounts_book(&[("Busy", 300, shift, formula), ("Quiet1", 5, shift, ""), ("Quiet2", 5, shift, "")], Some(rate))
    };
    let base = work.file("a.xlsx", &book(0.0, "=B2+1|2", "=Busy!$B$2"));
    let other = work.file("b.xlsx", &book(1000.0, "=B2+2|1003", "=Busy!$B$3"));

    // The default limit is 100. Each bucket gets an equal share and what the
    // small ones leave goes to the busy sheet's amounts, so the quiet sheets
    // and the workbook's name are listed in full.
    let r = &ok(&xldif(["compare", s(&base), s(&other)]), "compare")["result"];
    assert_eq!(r["listed"], 100);
    let listed =
        |sheet: &Value, kind: &str| sheet["changes"].as_array().unwrap().iter().filter(|c| c["kind"] == kind).count();
    let (busy, quiet) = (&r["sheets"][0], &r["sheets"][2]);
    assert_eq!((listed(busy, "formula"), listed(busy, "value"), listed(quiet, "value")), (1, 88, 5));
    assert_eq!(r["objects"][0]["kind"], "name");
    // Inside a bucket, the first changes in document order.
    let cells: Vec<&str> = busy["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "value")
        .map(|c| c["base"]["cell"].as_str().unwrap())
        .collect();
    assert_eq!((cells[0], cells[87]), ("B2", "B89"));

    // Counts cover every change, listed or not, and agree with the summary
    // and with what is listed plus what is omitted.
    assert_eq!(busy["counts"], serde_json::json!({"formula": 1, "value": 300, "valueComputed": 1}));
    assert_eq!(r["objectCounts"], serde_json::json!({"name": 1}));
    assert_eq!(r["omitted"]["Busy"], serde_json::json!({"value": 212, "valueComputed": 1}));
    assert!(r["omitted"].get("Quiet2").is_none() && r["omitted"].get("(workbook)").is_none());
    assert_listed_and_omitted_are_counted(r);
    let summary = &r["summary"];
    assert_eq!(counted(&r["sheets"], "value"), summary["valueInput"].as_u64().unwrap());
    assert_eq!(counted(&r["sheets"], "formula"), summary["formula"].as_u64().unwrap());
    assert_eq!(summary["objects"], 1);
    let text = xldif(["compare", s(&base), s(&other), "--format", "text"]).stdout;
    assert!(text.contains("\n[Busy] changed\t1 formula, 300 value, 1 valueComputed\n"), "{text}");
    assert!(text.contains("\n[workbook]\t1 name\n"), "{text}");

    // Under every filter: with --computed the limit cuts the computed value
    // and `omitted` keys it as `counts` does, and --kind leaves kinds out
    // under the same keys.
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--computed", "--limit", "2"]), "compare")["result"];
    assert_eq!(r["omitted"]["Busy"], serde_json::json!({"value": 300, "valueComputed": 1}));
    assert_listed_and_omitted_are_counted(r);
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--computed", "--limit", "40"]), "compare")["result"];
    let changes = r["sheets"][0]["changes"].as_array().unwrap();
    assert!(changes.iter().any(|c| c["kind"] == "value" && c["computed"] == true), "listed and marked");
    assert_listed_and_omitted_are_counted(r);
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--kind", "value", "--limit", "20"]), "compare")["result"];
    assert_eq!(r["omitted"]["(workbook)"], serde_json::json!({"name": 1}));
    assert_listed_and_omitted_are_counted(r);
    let run = xldif(["compare", s(&base), s(&other), "--kind", "value", "--computed", "--limit", "20"]);
    assert_listed_and_omitted_are_counted(&ok(&run, "compare")["result"]);

    // A limit smaller than the number of buckets goes to the most material
    // kinds: the formula and the name, not the amounts.
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--limit", "2"]), "compare")["result"];
    assert_eq!(r["sheets"][0]["changes"].as_array().unwrap().len(), 1);
    assert_eq!(r["sheets"][0]["changes"][0]["kind"], "formula");
    assert_eq!(r["objects"][0]["kind"], "name");
    assert_eq!(r["sheets"].as_array().unwrap().len(), 3, "sheets whose changes are left out are still named");

    // 0 still lists everything.
    let r = &ok(&xldif(["compare", s(&base), s(&other), "--limit", "0"]), "compare")["result"];
    assert_eq!((r["listed"].as_u64(), r["omitted"].as_object().unwrap().len()), (Some(312), 1));
}

/// Two versions of a workbook that differ in every way a change has a kind
/// for, some of them more than once.
fn versions_that_differ_in_every_way() -> [Vec<u8>; 2] {
    let main = xldif_fixtures::raw::MAIN_NS;
    [0u32, 1].map(|later| {
        let text = |at: &str, text: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#);
        let line = |r: u32| {
            let (a, qty) = (text(&format!("A{r}"), &format!("line {r}")), r * 10 + if r == 3 { later } else { 0 });
            // Every other line is bold in the later version.
            let bold = if r.is_multiple_of(2) { later } else { 0 };
            format!(r#"<row r="{r}">{a}<c r="B{r}" s="{bold}"><v>{qty}</v></c><c r="C{r}"><v>{}</v></c></row>"#, r * 7)
        };
        let lines: String = (2..=6).map(line).collect();
        let sum = format!("SUM(B2:B{})", 6 - later);
        let rows = format!(
            r#"<row r="1">{}{}{}</row>{lines}<row r="7">{}<c r="B7"><f>{sum}</f><v>{}</v></c></row>"#,
            text("A1", "Item"),
            text("B1", "Qty"),
            text("C1", "Price"),
            text("A7", "Total"),
            200 - 59 * later
        );
        let each = |one: &dyn Fn(u32) -> String| (2..=6).map(one).collect::<String>();
        let merges = each(&|r| format!(r#"<mergeCell ref="E{r}:{}{r}"/>"#, ["F", "G"][later as usize]));
        let formats = each(&|r| {
            format!(
                r#"<conditionalFormatting sqref="B{r}"><cfRule type="expression" priority="{r}"><formula>B{r}&gt;{later}</formula></cfRule></conditionalFormatting>"#
            )
        });
        let validations = each(&|r| {
            format!(
                r#"<dataValidation type="whole" sqref="C{r}"><formula1>{}</formula1></dataValidation>"#,
                r * 100 + later
            )
        });
        let links = each(&|r| format!(r#"<hyperlink ref="A{r}" location="Other!A{}"/>"#, r + later));
        let sheet = format!(
            r#"<worksheet xmlns="{main}"><sheetData>{rows}</sheetData><mergeCells>{merges}</mergeCells>{formats}<dataValidations>{validations}</dataValidations><hyperlinks>{links}</hyperlinks></worksheet>"#
        );
        let notes = each(&|r| {
            format!(r#"<comment ref="B{r}" authorId="0"><text><t>note {later} on {r}</t></text></comment>"#)
        });
        let notes =
            format!("<comments><authors><author>Kim</author></authors><commentList>{notes}</commentList></comments>");
        let table = format!(
            r#"<table xmlns="{main}" name="Sales{later}" ref="A1:C6"><tableColumns><tableColumn name="Item"/><tableColumn name="Qty"/><tableColumn name="Price"/></tableColumns></table>"#
        );
        // A line and a column that only the later version has.
        let more = ["", r#"<c r="C1"><v>81</v></c>"#][later as usize];
        let added = ["", r#"<row r="3"><c r="A3"><v>91</v></c><c r="B3"><v>92</v></c></row>"#][later as usize];
        let other = format!(
            r#"<row r="1"><c r="A1"><v>11</v></c><c r="B1"><v>12</v></c>{more}</row><row r="2"><c r="A2"><v>21</v></c><c r="B2"><v>22</v></c></row>{added}"#
        );
        let name = |n: u32| format!(r#"<definedName name="Rate{n}">S!$B${}</definedName>"#, n + later);
        let names: String = (1..=9).map(name).collect();
        let styles = format!(
            r#"<styleSheet xmlns="{main}"><fonts><font><sz val="11"/></font><font><b/><sz val="11"/></font></fonts><cellXfs><xf fontId="0"/><xf fontId="1"/></cellXfs></styleSheet>"#
        );
        let theme = format!(
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="x"><a:accent1><a:srgbClr val="44546{later}"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#
        );
        xldif_fixtures::raw::RawBook::new()
            .sheet_part("S", &sheet)
            .sheet_rel("comments", "../comments1.xml")
            .part("xl/comments1.xml", notes.as_bytes())
            .sheet_rel("table", "../tables/table1.xml")
            .part("xl/tables/table1.xml", table.as_bytes())
            .sheet_with_state("Other", (later == 1).then_some("hidden"), &other)
            .workbook_rel("styles", "styles.xml")
            .part("xl/styles.xml", styles.as_bytes())
            .workbook_rel("theme", "theme/theme1.xml")
            .part("xl/theme/theme1.xml", theme.as_bytes())
            .external_link(["Budget.xlsx", "Forecast.xlsx"][later as usize])
            .workbook_after(&format!("<definedNames>{names}</definedNames>"))
            .build()
    })
}

/// The changes a listing holds, of the sheets and then of the workbook.
fn listed(result: &Value) -> Vec<Value> {
    let sheets = result["sheets"].as_array().unwrap().iter().map(|sheet| &sheet["changes"]);
    sheets.chain([&result["objects"]]).flat_map(|changes| changes.as_array().unwrap().clone()).collect()
}

#[test]
fn every_kind_of_change_is_listed_by_its_name_and_alike_each_time() {
    const KINDS: [(&str, &str); 15] = [
        ("value", "value"),
        ("formula", "formula"),
        ("format", "format"),
        ("merge", "merge"),
        ("comment", "comment"),
        ("validation", "validation"),
        ("conditional-format", "conditionalFormat"),
        ("hyperlink", "hyperlink"),
        ("sheet", "sheet"),
        ("name", "name"),
        ("theme", "theme"),
        ("external-link", "externalLink"),
        ("table", "table"),
        ("row", "row"),
        ("column", "column"),
    ];
    let work = Work::new();
    let [base, other] = versions_that_differ_in_every_way();
    let (base, other) = (work.file("v1.xlsx", &base), work.file("v2.xlsx", &other));
    let compared = |more: &[&str]| xldif(["compare", s(&base), s(&other)].iter().chain(more).copied());
    let everything = ["--formats", "--computed", "--limit", "0"];
    let run = compared(&everything);
    let result = ok(&run, "compare")["result"].take();
    let all = listed(&result);
    // Every one has an id of its own.
    let ids: std::collections::BTreeSet<&str> = all.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), all.len(), "{ids:?}");
    // What a process keeps in no order is in another one the next time.
    for _ in 0..3 {
        assert_eq!(compared(&everything).stdout, run.stdout);
    }

    for (asked, kind) in KINDS {
        let of_kind: Vec<Value> = all.iter().filter(|c| c["kind"] == kind).cloned().collect();
        assert!(!of_kind.is_empty(), "no {kind}");
        let only = ok(&compared(&["--kind", asked, "--computed", "--limit", "0"]), "compare");
        assert_eq!(listed(&only["result"]), of_kind, "{asked}");
    }
    let two = ok(&compared(&["--sheet", "S", "--kind", "formula,value"]), "compare");
    let two = listed(&two["result"]);
    let found: Vec<(&str, &str)> =
        two.iter().map(|c| (c["kind"].as_str().unwrap(), c["other"]["cell"].as_str().unwrap())).collect();
    assert_eq!(found, [("value", "B3"), ("formula", "B7")]);

    // The first line of the text counts them all.
    let count = |kinds: &[&str]| all.iter().filter(|c| kinds.contains(&c["kind"].as_str().unwrap())).count();
    let text = compared(&["--summary", "--formats", "--format", "text"]).stdout;
    let head = text.lines().next().unwrap();
    let objects = count(&[
        "merge",
        "comment",
        "validation",
        "conditionalFormat",
        "hyperlink",
        "sheet",
        "name",
        "theme",
        "externalLink",
        "table",
    ]);
    assert_eq!(
        head,
        format!(
            "v1.xlsx → v2.xlsx: 2 sheet(s) changed, 0 only in base, 0 only in other, 0 renamed; rows +1 -0 moved 0 restyled 0; columns +1 -0 moved 0 restyled 0; {} value, {} formula, {} format, {objects} object change(s)",
            count(&["value"]),
            count(&["formula"]),
            count(&["format"]),
        )
    );

    // A file gets the whole listing, and a report as many changes as it has room
    // for, whatever the limit is.
    let file = work.0.join("changes.json");
    let written = |more: &[&str]| {
        ok(&compared(&[more, &["-o", s(&file), "--force"]].concat()), "compare");
        std::fs::read_to_string(&file).unwrap()
    };
    assert_eq!(serde_json::from_str::<Value>(&written(&everything)).unwrap(), result);
    assert_eq!(written(&["--format", "text", "--limit", "1"]), compared(&["--format", "text", "--limit", "1"]).stdout);
    let report = written(&["--format", "html"]);
    assert!(written(&["--format", "html", "--limit", "1"]) == report, "a limit changes the report");
    for id in ids {
        assert!(report.contains(id), "{id} is not in the report");
    }
}

#[test]
fn a_tolerance_and_a_comparison_by_position_are_asked_for_by_option() {
    let work = Work::new();
    let book = |rows: &[&[&str]]| xldif_fixtures::grid_book(&[("S", rows)]);
    let base = work.file("v1.xlsx", &book(&[&["Cash", "100"], &["Debt", "40"]]));
    let noise = work.file("noise.xlsx", &book(&[&["Cash", "100.004"], &["Debt", "41"]]));
    let added = work.file("added.xlsx", &book(&[&["New", "7"], &["Cash", "100"], &["Debt", "40"]]));
    let found = |other: &Path, more: &[&str]| {
        let env = ok(&xldif(["compare", s(&base), s(other)].iter().chain(more).copied()), "compare");
        let ids = listed(&env["result"]).iter().map(|c| c["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        (ids, env["result"]["sheets"][0]["alignment"]["method"].clone())
    };
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    assert_eq!(found(&noise, &[]).0, ids(&["s0:value:B1:B1", "s0:value:B2:B2"]));
    assert_eq!(found(&noise, &["--tolerance", "0.005"]).0, ids(&["s0:value:B2:B2"]));
    assert_eq!(found(&added, &[]), (ids(&["s0:row:-:1"]), "content".into()));
    let (cells, method) = found(&added, &["--align", "position"]);
    assert_eq!((cells.len(), method), (6, "position".into()), "{cells:?}");
}
