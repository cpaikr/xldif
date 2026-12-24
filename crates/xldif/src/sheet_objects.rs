//! Sheet objects outside the cell grid: row and column records, merged
//! ranges, data validation, conditional formatting, hyperlinks, and
//! comments. The reader calls these while it walks a sheet part (and its
//! related parts), so each takes a parser positioned on its element.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use dif_core::xml::{Attribute, Element, Event, Parser};

use crate::cellref::Range;
use crate::limits::{Budget, MAX_NAME, MAX_WORD, measure, short};
use crate::model::{Comment, LineProps, RangeRule, Text};
use crate::rich::PHONETIC;
use crate::styles::{Styles, read_dxf};
use crate::xstring::decode_xstring;
use crate::{Error, ErrorCode};

/// The conditional formats whose result in a cell depends on the other cells
/// of their ranges.
const OF_ALL_ITS_CELLS: &[&str] =
    &["colorScale", "dataBar", "iconSet", "top10", "aboveAverage", "duplicateValues", "uniqueValues"];

/// What an attribute of a rule says when it is left out (ECMA-376 Part 1,
/// 18.3.1, and [MS-XLSX] 5.4 for what only the extension list has), by its
/// element. One program writes what another leaves out, and `true` for `1`.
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
    (
        "cfRule",
        &[
            ("stopIfTrue", "0"),
            ("percent", "0"),
            ("bottom", "0"),
            ("equalAverage", "0"),
            ("aboveAverage", "1"),
            ("activePresent", "0"),
        ],
    ),
    (
        "dataBar",
        &[
            ("minLength", "10"),
            ("maxLength", "90"),
            ("showValue", "1"),
            ("border", "0"),
            ("gradient", "1"),
            ("direction", "context"),
            ("negativeBarColorSameAsPositive", "0"),
            ("negativeBarBorderColorSameAsPositive", "1"),
            ("axisPosition", "automatic"),
        ],
    ),
    (
        "iconSet",
        &[("iconSet", "3TrafficLights1"), ("showValue", "1"), ("percent", "1"), ("reverse", "0"), ("custom", "0")],
    ),
    ("cfvo", &[("gte", "1")]),
    ("color", &[("tint", "0")]),
    ("fillColor", &[("tint", "0")]),
    ("borderColor", &[("tint", "0")]),
    ("negativeFillColor", &[("tint", "0")]),
    ("negativeBorderColor", &[("tint", "0")]),
    ("axisColor", &[("tint", "0")]),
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
        match a.name.as_str() {
            "tint" => a.value = measure(&a.value),
            // The messages of a data validation.
            "prompt" | "promptTitle" | "error" | "errorTitle" => a.value = decode_xstring(&a.value),
            _ => {}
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

/// A threshold (`<cfvo>`, just started) as the main list has it. The extension
/// list has its value in an `<f>`, not in an attribute. The lowest and the
/// highest value of the cells have none, though Excel 2007 and other programs
/// write one there (from memory).
///
/// A value that is no number is a formula, whatever the type (`num` with
/// `$C$5`). It goes to the rule's `formulas`, which follow the cells they read,
/// and the threshold says that it has one: the first such has the first of them.
fn threshold(mut e: Element, p: &mut Parser<'_>, formulas: &mut Vec<String>) -> Result<Element, Error> {
    let value = p.text_of("f", &[])?;
    if !value.is_empty() {
        e.attrs.push(Attribute { name: "val".to_owned(), value, prefixed: false });
    }
    if matches!(e.attr("type"), Some("min" | "max" | "autoMin" | "autoMax")) {
        e.attrs.retain(|a| a.name != "val");
    }
    let is_number = |text: &str| text.trim().parse::<f64>().is_ok_and(f64::is_finite);
    if let Some(value) = e.attrs.iter_mut().find(|a| a.name == "val" && !is_number(&a.value)) {
        formulas.push(std::mem::replace(&mut value.value, "formula".to_owned()));
    }
    Ok(e)
}

/// Writes a part of a rule (just started) with what is inside it, but for the
/// formulas of its thresholds.
fn describe(out: &mut String, e: &Element, p: &mut Parser<'_>, formulas: &mut Vec<String>) -> Result<(), Error> {
    if e.name == "cfvo" {
        let _ = write!(out, "cfvo({}){{}}", attributes(&threshold(e.clone(), p, formulas)?, &[]).join(","));
        return Ok(());
    }
    out.push_str(&e.name);
    let attrs = attributes(e, &[]);
    if !attrs.is_empty() {
        let _ = write!(out, "({})", attrs.join(","));
    }
    out.push('{');
    loop {
        match p.next()? {
            Event::Start(c) => describe(out, &c, p, formulas)?,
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

/// What a protected sheet may lock, by the attributes of its
/// `<sheetProtection>` (ECMA-376 Part 1, 18.3.1.85), each with whether it does
/// when nothing says so.
const LOCKS: &[(&str, bool)] = &[
    ("objects", false),
    ("scenarios", false),
    ("formatCells", true),
    ("formatColumns", true),
    ("formatRows", true),
    ("insertColumns", true),
    ("insertRows", true),
    ("insertHyperlinks", true),
    ("deleteColumns", true),
    ("deleteRows", true),
    ("selectLockedCells", false),
    ("sort", true),
    ("autoFilter", true),
    ("pivotTables", true),
    ("selectUnlockedCells", false),
];

/// What a sheet with this `<sheetProtection>` still allows, unless it is off.
/// The password's hash is left out: it is another one each time a sheet is
/// protected.
pub fn protection(e: &Element) -> Option<Vec<&'static str>> {
    let locked = |name, unsaid| e.attr(name).map_or(unsaid, |v| truthy(Some(v)));
    let allowed = LOCKS.iter().filter(|(name, unsaid)| !locked(name, *unsaid)).map(|(name, _)| *name);
    truthy(e.attr("sheet")).then(|| allowed.collect())
}

/// Reads a `<dataValidation>` (just started) into a rule.
///
/// Newer Excel keeps some in the worksheet's extension list. There the ranges
/// are an element, not an attribute, and a formula is an `<f>` inside its
/// element, which is the same text.
pub fn data_validation(e: &Element, p: &mut Parser<'_>) -> Result<RangeRule, Error> {
    let mut sqref = e.attr("sqref").unwrap_or_default().to_owned();
    let mut formulas: Vec<String> = Vec::new();
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(c) => match c.name.as_str() {
                "formula1" | "formula2" => formulas.push(p.text_until_end(&[])?.trim().to_owned()),
                "sqref" => sqref = p.text_until_end(&[])?,
                // Items that hold a comma are quoted here, and the copy for
                // older programs, in the `<mc:Fallback>` after it, divides
                // them ([MS-XLSX] 2.4.66; not seen in a saved file). They are
                // no formula: an item may read like a cell's name.
                "list" => {
                    let items = decode_xstring(&p.text_until_end(&[])?).replace('"', "\"\"");
                    formulas.push(format!("\"{items}\""));
                }
                "Fallback" if !formulas.is_empty() => p.skip_element()?,
                _ => depth += 1,
            },
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a data validation is not closed")),
        }
    }
    // The operator says nothing of these types ([MS-XLSX] 2.6.5).
    let compares = !matches!(e.attr("type"), None | Some("none" | "list" | "custom"));
    let skip = ["sqref", "uid", "operator"];
    // Every attribute but the ranges (type, operator, messages, drop-down…),
    // in a fixed order, then the formulas.
    let said = attributes(e, if compares { &skip[..2] } else { &skip });
    let rule = Text([said.join("; ").into(), Arc::default(), Arc::default()]);
    Ok(RangeRule { ranges: parse_sqref(&sqref).into(), rule, formulas, priority: None, joins: true })
}

/// The conditional formats of a worksheet, from its main list and from the
/// extension list, where newer Excel keeps what the main one cannot hold.
///
/// Some rules there are whole. Others are the second half of a rule of the main
/// list, such as a data bar's border and axis, and the two are one rule.
#[derive(Default)]
pub struct ConditionalFormats {
    rules: Vec<RangeRule>,
    /// The rules that name a second half: its id, and the rule's place.
    halved: Vec<(String, usize)>,
    /// The second halves: the id, what each says, and its formulas.
    halves: Vec<(String, String, Vec<String>)>,
}

/// The id of a rule's halves, the same however a program writes it. It is a
/// GUID, so its letters may be of either case.
fn half_id(id: &str) -> String {
    id.trim().to_ascii_uppercase()
}

impl ConditionalFormats {
    /// Reads a `<conditionalFormatting>` (just started) of the main list, or
    /// of the `extension` list, where the ranges are an element after the
    /// rules.
    ///
    /// The rules share one list of ranges, but a change to any of them writes
    /// the list out several times. So each rule after the first is charged for
    /// the whole list, eight records a range.
    pub fn read(
        &mut self,
        e: &Element,
        p: &mut Parser<'_>,
        extension: bool,
        styles: &Styles,
        budget: &mut Budget,
    ) -> Result<(), Error> {
        let mut sqref = e.attr("sqref").unwrap_or_default().to_owned();
        let first = self.rules.len();
        let mut depth = 1;
        while depth > 0 {
            match p.next()? {
                Event::Start(c) if c.name == "cfRule" => {
                    budget.take()?;
                    self.rule(&c, p, extension, styles, budget)?;
                }
                Event::Start(c) if c.name == "sqref" => sqref = p.text_until_end(&[])?,
                Event::Start(_) => depth += 1,
                Event::End(_) => depth -= 1,
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "conditional formatting is not closed")),
            }
        }
        let ranges: Arc<[Range]> = parse_sqref(&sqref).into();
        let rules = &mut self.rules[first..];
        budget.take_n(ranges.len() * (8 * rules.len()).saturating_sub(7))?;
        for rule in rules {
            rule.ranges = Arc::clone(&ranges);
        }
        Ok(())
    }

    /// Reads a `<cfRule>` (just started), described by its attributes (priority
    /// left out, since reordering rules renumbers it), the style it applies
    /// (the resolved differential format, not its index, which renumbers
    /// whenever a rule is added elsewhere), and its children: formulas, also
    /// those of thresholds, and color scales, data bars, and icon sets with
    /// their thresholds and colors.
    fn rule(
        &mut self,
        c: &Element,
        p: &mut Parser<'_>,
        extension: bool,
        styles: &Styles,
        budget: &mut Budget,
    ) -> Result<(), Error> {
        let mut style = match c.attr("dxfId").and_then(|d| d.parse::<usize>().ok()) {
            Some(dxf) => Some(match styles.dxfs.get(dxf) {
                Some(dxf) => budget.share(dxf)?,
                None => format!("missing dxf {dxf}").into(),
            }),
            None => None,
        };
        // The id of the rule's other half. Excel gives the two another one each
        // time it saves.
        let mut id = half_id(c.attr("id").unwrap_or_default());
        // Formulas apart from the other children (color scales, data bars, icon
        // sets).
        let mut formulas = Vec::new();
        let mut rest = String::new();
        loop {
            match p.next()? {
                Event::Start(child) => match child.name.as_str() {
                    "formula" | "f" => formulas.push(p.text_until_end(&[])?),
                    "dxf" => style = Some(read_dxf(p)?.into()),
                    "extLst" => id = half_id(&p.text_of("id", &[])?),
                    _ => {
                        rest.push_str("; ");
                        describe(&mut rest, &child, p, &mut formulas)?;
                    }
                },
                Event::End(_) => break,
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a rule is not closed")),
            }
        }
        // A rule of the extension list without a priority is a half, and says
        // nothing by itself ([MS-XLSX] 2.6.27).
        if extension && c.attr("priority").is_none() {
            if !id.is_empty() {
                let says: String = attributes(c, &["type", "id"]).iter().flat_map(|a| ["; ", a.as_str()]).collect();
                self.halves.push((id, says + &rest, formulas));
            }
            return Ok(());
        }
        if !id.is_empty() && !extension {
            self.halved.push((id, self.rules.len()));
        }
        let mut attrs = attributes(c, &["priority", "dxfId", "id"]);
        attrs.extend(style.is_some().then(|| "style=".to_owned()));
        attrs.sort();
        // The style stands after its name, so the text is in three pieces: up
        // to there, the style, and the rest.
        let named = attrs.iter().position(|a| a == "style=").map_or(attrs.len(), |i| i + 1);
        let after: String = attrs.split_off(named).iter().flat_map(|a| ["; ", a.as_str()]).collect();
        let rule = Text([attrs.join("; ").into(), style.unwrap_or_default(), (after + &rest).into()]);
        let priority = c.attr("priority").and_then(|p| p.parse().ok());
        let joins = !c.attr("type").is_some_and(|kind| OF_ALL_ITS_CELLS.contains(&kind));
        self.rules.push(RangeRule { ranges: Arc::default(), rule, formulas, priority, joins });
        Ok(())
    }

    /// The rules, with both halves of each. A half whose rule is not there is
    /// left out, as Excel does. Of rules that share an id, each has one half, in
    /// the order of the file.
    pub fn finish(mut self) -> Vec<RangeRule> {
        self.halved.sort();
        self.halves.sort_by(|a, b| a.0.cmp(&b.0));
        let mut halves = self.halves.into_iter().peekable();
        for (id, place) in self.halved {
            while halves.next_if(|half| half.0 < id).is_some() {}
            let Some((_, says, formulas)) = halves.next_if(|half| half.0 == id) else { continue };
            let RangeRule { rule: Text([.., rest]), formulas: own, .. } = &mut self.rules[place];
            *rest = format!("{rest}{says}").into();
            own.extend(formulas);
        }
        self.rules
    }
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
