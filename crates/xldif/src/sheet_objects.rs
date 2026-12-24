//! Sheet objects outside the cell grid: row and column records, merged
//! ranges, data validation, conditional formatting, hyperlinks, and
//! comments. The reader calls these while it walks a sheet part (and its
//! related parts), so each takes a parser positioned on its element.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use dif_core::xml::{Element, Event, Parser};

use crate::cellref::Range;
use crate::limits::{Budget, MAX_NAME, MAX_WORD, measure, short};
use crate::model::{Comment, LineProps, RangeRule, Text};
use crate::rich::PHONETIC;
use crate::xstring::decode_xstring;
use crate::{Error, ErrorCode};

/// The conditional formats whose result in a cell depends on the other cells
/// of their ranges.
const OF_ALL_ITS_CELLS: &[&str] =
    &["colorScale", "dataBar", "iconSet", "top10", "aboveAverage", "duplicateValues", "uniqueValues"];

/// What an attribute of a rule says when it is left out (ECMA-376 Part 1,
/// 18.3.1), by its element. One program writes what another leaves out, and
/// `true` for `1`.
const DEFAULTS: &[(&str, &[(&str, &str)])] = &[
    (
        "dataValidation",
        &[
            ("type", "none"),
            ("errorStyle", "stop"),
            ("imeMode", "noControl"),
            ("operator", "between"),
            ("allowBlank", "0"),
            ("showDropDown", "0"),
            ("showInputMessage", "0"),
            ("showErrorMessage", "0"),
        ],
    ),
    ("cfRule", &[("stopIfTrue", "0"), ("percent", "0"), ("bottom", "0"), ("equalAverage", "0"), ("aboveAverage", "1")]),
    ("dataBar", &[("minLength", "10"), ("maxLength", "90"), ("showValue", "1")]),
    ("iconSet", &[("iconSet", "3TrafficLights1"), ("showValue", "1"), ("percent", "1"), ("reverse", "0")]),
    ("cfvo", &[("gte", "1")]),
    ("color", &[("tint", "0")]),
];

fn truthy(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true"))
}

/// What the attributes of a rule or a part of it say, but for `skip`, as
/// [`Element::describe_attrs`] has them.
fn attributes(e: &Element, skip: &[&str]) -> Vec<String> {
    let defaults = DEFAULTS.iter().find(|(name, _)| *name == e.name).map_or(&[][..], |(_, defaults)| defaults);
    let mut said = e.clone();
    said.attrs.retain_mut(|a| {
        if a.name == "tint" {
            a.value = measure(&a.value);
        }
        let Some((_, default)) = defaults.iter().find(|(name, _)| *name == a.name) else { return true };
        match a.value.as_str() {
            "true" => "1".clone_into(&mut a.value),
            "false" => "0".clone_into(&mut a.value),
            _ => {}
        }
        a.value != *default
    });
    said.describe_attrs(skip)
}

/// Writes a part of a rule (just started) with what is inside it.
fn describe(out: &mut String, e: &Element, p: &mut Parser<'_>) -> Result<(), Error> {
    out.push_str(&e.name);
    let attrs = attributes(e, &[]);
    if !attrs.is_empty() {
        let _ = write!(out, "({})", attrs.join(","));
    }
    out.push('{');
    loop {
        match p.next()? {
            Event::Start(c) => describe(out, &c, p)?,
            Event::End(_) => break,
            Event::Text(text) if text.trim().is_empty() => {}
            Event::Text(text) => _ = write!(out, "{:?}", text.trim()),
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a rule is not closed")),
        }
    }
    out.push('}');
    Ok(())
}

/// `A1:B2 C3` (space-separated, as `sqref` writes it) into ranges; parts
/// that are not ranges are skipped. Excel writes a whole column as
/// `B1:B1048576`, other tools as `B:B`.
pub fn parse_sqref(text: &str) -> Vec<Range> {
    text.split_whitespace().filter_map(Range::parse).collect()
}

/// A `<row>` element's record, when it sets anything a person sees.
pub fn row_props(e: &Element, index: u32) -> Result<Option<LineProps>, Error> {
    let size = e.attr("ht").filter(|_| truthy(e.attr("customHeight")));
    let size = size.map(|height| short("a row's height", height, MAX_WORD)).transpose()?.map(|height| measure(&height));
    let hidden = truthy(e.attr("hidden"));
    let style = truthy(e.attr("customFormat")).then(|| e.attr("s").and_then(|s| s.parse().ok()).unwrap_or(0));
    Ok((size.is_some() || hidden || style.is_some()).then_some(LineProps { index, last: index, size, hidden, style }))
}

/// A `<col>` element's record (it may cover several columns), when it sets
/// anything a person sees.
pub fn col_props(e: &Element) -> Result<Option<LineProps>, Error> {
    let first = e.attr("min").and_then(|m| m.parse().ok()).filter(|m| (1..=crate::cellref::MAX_COL).contains(m));
    let Some(index) = first else { return Ok(None) };
    let last: u32 = e.attr("max").and_then(|m| m.parse().ok()).unwrap_or(index).clamp(index, crate::cellref::MAX_COL);
    let size = e.attr("width").filter(|_| truthy(e.attr("customWidth")));
    let size = size.map(|width| short("a column's width", width, MAX_WORD)).transpose()?.map(|width| measure(&width));
    let hidden = truthy(e.attr("hidden"));
    let style = e.attr("style").and_then(|s| s.parse().ok()).filter(|s| *s != 0);
    Ok((size.is_some() || hidden || style.is_some()).then_some(LineProps { index, last, size, hidden, style }))
}

/// Reads a `<dataValidation>` (just started) into a rule.
pub fn data_validation(e: &Element, p: &mut Parser<'_>) -> Result<RangeRule, Error> {
    let mut formulas: Vec<(String, String)> = Vec::new();
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(c) => {
                if c.name == "formula1" || c.name == "formula2" {
                    let text = p.text_until_end(&[])?;
                    formulas.push((c.name.clone(), text));
                } else {
                    depth += 1;
                }
            }
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a data validation is not closed")),
        }
    }
    // Every attribute but the ranges (type, operator, messages, drop-down…),
    // in a fixed order, then the formulas.
    let rule = Text([attributes(e, &["sqref", "uid"]).join("; ").into(), Arc::default(), Arc::default()]);
    let formulas = formulas.into_iter().map(|(_, text)| text).collect();
    let ranges = parse_sqref(e.attr("sqref").unwrap_or_default()).into();
    Ok(RangeRule { ranges, rule, formulas, priority: None, joins: true })
}

/// Reads a `<conditionalFormatting>` (just started): one rule per
/// `<cfRule>`, described by its attributes (priority left out, since
/// reordering rules renumbers it), the style it applies (the resolved
/// differential format, not its index, which renumbers whenever a rule is
/// added elsewhere), and its children: formulas, color scales, data bars,
/// and icon sets with their thresholds and colors.
///
/// The rules share one list of ranges, but a change to any of them writes the
/// list out several times. So each rule after the first is charged for the
/// whole list, eight records a range.
pub fn conditional_formatting(
    e: &Element,
    p: &mut Parser<'_>,
    styles: &crate::styles::Styles,
    budget: &mut Budget,
) -> Result<Vec<RangeRule>, Error> {
    let ranges: Arc<[Range]> = parse_sqref(e.attr("sqref").unwrap_or_default()).into();
    let mut rules = Vec::new();
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(c) if c.name == "cfRule" => {
                budget.take_n(1 + ranges.len() * if rules.is_empty() { 1 } else { 8 })?;
                let mut attrs = attributes(&c, &["priority", "dxfId"]);
                let mut style = Arc::default();
                if let Some(dxf) = c.attr("dxfId").and_then(|d| d.parse::<usize>().ok()) {
                    attrs.push("style=".to_owned());
                    style = match styles.dxfs.get(dxf) {
                        Some(dxf) => budget.share(dxf)?,
                        None => format!("missing dxf {dxf}").into(),
                    };
                }
                attrs.sort();
                // The style stands after its name, so the text is in three
                // pieces: up to there, the style, and the rest.
                let named = attrs.iter().position(|a| a == "style=").map_or(attrs.len(), |i| i + 1);
                let after = attrs.split_off(named);
                let mut rest: String = after.iter().flat_map(|a| ["; ", a.as_str()]).collect();
                // Formulas apart from the other children (color scales, data
                // bars, icon sets).
                let mut formulas = Vec::new();
                let mut inner = 1;
                while inner > 0 {
                    match p.next()? {
                        Event::Start(child) if child.name == "formula" => formulas.push(p.text_until_end(&[])?),
                        // Excel gives the rule another id there each time it
                        // saves.
                        Event::Start(child) if child.name == "extLst" => p.skip_element()?,
                        Event::Start(child) => {
                            rest.push_str("; ");
                            describe(&mut rest, &child, p)?;
                        }
                        Event::End(_) => inner -= 1,
                        Event::Text(_) => {}
                        Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a rule is not closed")),
                    }
                }
                let rule = Text([attrs.join("; ").into(), style, rest.into()]);
                let priority = c.attr("priority").and_then(|p| p.parse().ok());
                let joins = !c.attr("type").is_some_and(|kind| OF_ALL_ITS_CELLS.contains(&kind));
                rules.push(RangeRule { ranges: Arc::clone(&ranges), rule, formulas, priority, joins });
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "conditional formatting is not closed")),
        }
    }
    Ok(rules)
}

/// Legacy notes (`commentsN.xml`).
pub fn legacy_comments(text: &str, part: &str, budget: &mut Budget) -> Result<Vec<Comment>, Error> {
    let mut p = Parser::new(text, part);
    p.root(&["comments"])?;
    let mut authors: Vec<Arc<str>> = Vec::new();
    let mut out = Vec::new();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "author" => {
                budget.take()?;
                let name = decode_xstring(&p.text_until_end(&[])?);
                authors.push(short(format_args!("an author in {part}"), &name, MAX_NAME)?.into());
            }
            Event::Start(e) if e.name == "comment" => {
                budget.take()?;
                let Some((row, col)) = e.attr("ref").and_then(crate::cellref::parse_cell) else {
                    p.skip_element()?;
                    continue;
                };
                let author = e.attr("authorId").and_then(|a| a.parse::<usize>().ok()).and_then(|a| authors.get(a));
                let author = author.map_or_else(|| Ok(Arc::default()), |a| budget.share(a))?;
                let text = decode_xstring(&p.text_of("t", PHONETIC)?);
                out.push(Comment { row, col, author, text, resolved: false });
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// The people a workbook's threads name by id.
pub type People = HashMap<String, Arc<str>>;

/// People named by threaded comments (`persons.xml`): id → display name.
pub fn persons(text: &str, part: &str, budget: &mut Budget) -> Result<People, Error> {
    let mut p = Parser::new(text, part);
    p.root(&["personList"])?;
    let mut out = HashMap::new();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "person" => {
                budget.take()?;
                if let (Some(id), Some(name)) = (e.attr("id"), e.attr("displayName")) {
                    out.insert(id.to_owned(), short(format_args!("a displayName in {part}"), name, MAX_NAME)?.into());
                }
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// Reads threaded comments into `threads`, one [`Comment`] for each cell:
/// the first author, and every entry as `author: text` on its own line, in
/// file order. `done` says that a thread is resolved (from [MS-XLSX] 2.6.205,
/// unverified; Excel is expected to write it on the entry the others answer).
pub fn threaded_comments(
    text: &str,
    part: &str,
    people: &People,
    threads: &mut BTreeMap<(u32, u32), Comment>,
    budget: &mut Budget,
) -> Result<(), Error> {
    let mut p = Parser::new(text, part);
    p.root(&["ThreadedComments"])?;
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "threadedComment" => {
                budget.take()?;
                let Some((row, col)) = e.attr("ref").and_then(crate::cellref::parse_cell) else {
                    p.skip_element()?;
                    continue;
                };
                let author = e.attr("personId").and_then(|id| people.get(id));
                let author = author.map_or_else(|| Ok(Arc::default()), |a| budget.share(a))?;
                let line = format!("{author}: {}", decode_xstring(&p.text_of("text", &[])?));
                let resolved = truthy(e.attr("done")) && e.attr("parentId").is_none();
                match threads.entry((row, col)) {
                    Entry::Vacant(entry) => _ = entry.insert(Comment { row, col, author, text: line, resolved }),
                    Entry::Occupied(mut entry) => {
                        let thread = entry.get_mut();
                        thread.text.push('\n');
                        thread.text.push_str(&line);
                        thread.resolved |= resolved;
                    }
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

/// An external address as links share it: up to its first `#`, and from
/// there. Excel divides an address so, and keeps the second part as the
/// link's location; other programs leave it whole or divide it elsewhere.
pub fn address(target: &str) -> [Arc<str>; 2] {
    let (page, place) = target.split_at(target.find('#').unwrap_or(target.len()));
    [page.into(), place.into()]
}

/// What a `<hyperlink>` points to: its external address, if any, and the
/// `location` it names inside a workbook, in the pieces [`address`] gives the
/// whole of it.
pub fn hyperlink(e: &Element, address: Option<&[Arc<str>; 2]>, budget: &mut Budget) -> Result<Text, Error> {
    let mut pieces = <[Arc<str>; 3]>::default();
    if let Some([page, place]) = address {
        pieces[0] = budget.share(page)?;
        pieces[1] = budget.share(place)?;
    }
    if let Some(location) = e.attr("location") {
        // This link has the address's own part to itself from here on.
        budget.take_n(pieces[1].len() / 8)?;
        pieces[1] = format!("{}#{location}", pieces[1]).into();
    }
    Ok(Text(pieces))
}
