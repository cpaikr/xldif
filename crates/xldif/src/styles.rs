//! Cell formatting from `styles.xml`, resolved into comparable properties.
//!
//! Each `cellXfs` entry becomes one [`CellFormat`] holding what a person
//! sees: number format code, font, fill, borders, alignment, protection,
//! and the named cell style. Colors stay symbolic ([`Color`]): a theme
//! index with tint, an indexed palette entry, an RGB value, or automatic.
//! Comparing symbols means a theme change is one change, not a different
//! RGB in every themed cell.
//!
//! Precedence (ECMA-376 Part 1, 18.3.1.4 and 18.8.45): a written cell uses
//! its own `s` index, 0 when absent. Excel writes the full set of a cell
//! format's properties on the `cellXfs` entry itself, so the parent named
//! style (`cellStyleXfs`, by `xfId`) contributes only its name; the
//! `applyX` flags are not consulted (unverified against files that rely on
//! inheriting from the named style).

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use dif_core::align::fnv;
use dif_core::xml::{Element, Event, Parser};

use crate::Error;
use crate::limits::{Budget, MAX_CODE, MAX_NAME, MAX_WORD, cut, measure, short};

/// A color as the file names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum Color {
    /// No color given (the application default).
    #[default]
    None,
    Auto,
    /// `AARRGGBB`, upper-cased, with tint, empty for none.
    Rgb {
        rgb: String,
        tint: String,
    },
    /// A theme color index with tint.
    Theme {
        index: u32,
        tint: String,
    },
    /// An entry of the indexed palette (possibly overridden by
    /// `indexedColors`) with tint.
    Indexed {
        index: u32,
        tint: String,
    },
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tint = match self {
            Self::None => return f.write_str("none"),
            Self::Auto => return f.write_str("auto"),
            Self::Rgb { rgb, tint } => write!(f, "rgb:{rgb}").map(|()| tint),
            Self::Theme { index, tint } => write!(f, "theme:{index}").map(|()| tint),
            Self::Indexed { index, tint } => write!(f, "indexed:{index}").map(|()| tint),
        }?;
        if tint.is_empty() { Ok(()) } else { write!(f, " tint {tint}") }
    }
}

/// A text attribute of at most `most` characters ([`short`]), empty when
/// absent: a format gives it to every cell that has the format.
fn text(e: &Element, name: &str, most: usize) -> Result<String, Error> {
    short(format_args!("the {name} of <{}>", e.name), e.attr(name).unwrap_or_default(), most)
}

fn color(e: &Element) -> Result<Color, Error> {
    let tint = Some(measure(&text(e, "tint", MAX_WORD)?));
    let tint = tint.filter(|t| t.parse::<f64>().is_ok_and(|v| v != 0.0)).unwrap_or_default();
    let color = if switch(e, "auto", false) {
        Color::Auto
    } else if e.attr("rgb").is_some() {
        Color::Rgb { rgb: text(e, "rgb", MAX_WORD)?.to_ascii_uppercase(), tint }
    } else if let Some(index) = e.attr("theme").and_then(|t| t.parse().ok()) {
        Color::Theme { index, tint }
    } else if let Some(index) = e.attr("indexed").and_then(|t| t.parse().ok()) {
        Color::Indexed { index, tint }
    } else {
        Color::None
    };
    Ok(color)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Font {
    pub name: String,
    /// Points.
    pub size: String,
    pub bold: bool,
    pub italic: bool,
    /// `single`, `double`, `singleAccounting`, …; empty for none.
    pub underline: String,
    pub strike: bool,
    /// `superscript` or `subscript`; empty for the baseline.
    pub vert_align: String,
    pub color: Color,
}

impl Font {
    /// The properties of a cell's format that are its font's.
    pub fn properties(&self) -> [(&'static str, String); 8] {
        [
            ("font.name", or_none(&self.name)),
            ("font.size", or_none(&self.size)),
            ("font.bold", yes_or_no(self.bold)),
            ("font.italic", yes_or_no(self.italic)),
            ("font.underline", or_none(&self.underline)),
            ("font.strike", yes_or_no(self.strike)),
            ("font.vertAlign", or_none(&self.vert_align)),
            ("font.color", self.color.to_string()),
        ]
    }
}

fn or_none(text: &str) -> String {
    if text.is_empty() { "none".to_owned() } else { text.to_owned() }
}

fn yes_or_no(flag: bool) -> String {
    if flag { "yes" } else { "no" }.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Fill {
    /// `solid`, `gray125`, `gradient:linear`, …; empty for none.
    pub pattern: String,
    pub fg: Color,
    /// The color behind the pattern; none for a cell's solid fill, which
    /// shows only `fg`. A cell's fill without a pattern has neither.
    pub bg: Color,
    /// A gradient's angle, or the place it starts from, and its colors by
    /// where they are; empty for another fill.
    pub gradient: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Edge {
    /// `thin`, `medium`, `double`, …; empty for none.
    pub style: String,
    pub color: Color,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Border {
    pub left: Edge,
    pub right: Edge,
    pub top: Edge,
    pub bottom: Edge,
    pub diagonal: Edge,
    pub diagonal_up: bool,
    pub diagonal_down: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Alignment {
    /// `left`, `center`, …; empty for `general`, which is what a format
    /// without one has.
    pub horizontal: String,
    /// `top`, `center`, …; empty for `bottom`, which is what a format without
    /// one has.
    pub vertical: String,
    pub wrap: bool,
    pub indent: u32,
    pub rotation: u32,
    pub shrink: bool,
    /// 0 for the order of the text itself, 1 for left to right, 2 for right to
    /// left.
    pub reading_order: u32,
    /// Whether the last line of a distributed text is spread out too.
    pub justify_last_line: bool,
}

/// Everything a person sees of one cell's format, plus its named style.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct CellFormat {
    /// The number format code, such as `#,##0` (built-in ids resolved).
    pub number_format: String,
    pub font: Font,
    pub fill: Fill,
    pub border: Border,
    pub alignment: Alignment,
    pub locked: bool,
    pub hidden: bool,
    /// The named cell style, such as `Normal` or `Comma [0]`.
    pub style: String,
}

impl CellFormat {
    /// `(property, value)` for every property, in a fixed order; two formats
    /// differ exactly where these differ. One that a format lacks is `none`.
    pub fn properties(&self) -> Vec<(&'static str, String)> {
        let edge = |e: &Edge| if e.style.is_empty() { "none".to_owned() } else { format!("{} {}", e.style, e.color) };
        let reading_order = match self.alignment.reading_order {
            0 => "none".to_owned(),
            1 => "leftToRight".to_owned(),
            2 => "rightToLeft".to_owned(),
            n => n.to_string(),
        };
        let mut all = vec![("numberFormat", or_none(&self.number_format))];
        all.extend(self.font.properties());
        all.extend([
            ("fill.pattern", or_none(&self.fill.pattern)),
            ("fill.fg", self.fill.fg.to_string()),
            ("fill.bg", self.fill.bg.to_string()),
            ("fill.gradient", or_none(&self.fill.gradient)),
            ("border.left", edge(&self.border.left)),
            ("border.right", edge(&self.border.right)),
            ("border.top", edge(&self.border.top)),
            ("border.bottom", edge(&self.border.bottom)),
            ("border.diagonal", edge(&self.border.diagonal)),
            ("border.diagonalUp", yes_or_no(self.border.diagonal_up)),
            ("border.diagonalDown", yes_or_no(self.border.diagonal_down)),
            ("alignment.horizontal", or_none(&self.alignment.horizontal)),
            ("alignment.vertical", or_none(&self.alignment.vertical)),
            ("alignment.wrap", yes_or_no(self.alignment.wrap)),
            ("alignment.indent", self.alignment.indent.to_string()),
            ("alignment.rotation", self.alignment.rotation.to_string()),
            ("alignment.shrink", yes_or_no(self.alignment.shrink)),
            ("alignment.readingOrder", reading_order),
            ("alignment.justifyLastLine", yes_or_no(self.alignment.justify_last_line)),
            ("protection.locked", yes_or_no(self.locked)),
            ("protection.hidden", yes_or_no(self.hidden)),
            ("style", or_none(&self.style)),
        ]);
        all
    }

    /// `(property, base, other)` where `self` (base) and `other` differ.
    pub fn differences(&self, other: &Self) -> Vec<(&'static str, String, String)> {
        self.properties()
            .into_iter()
            .zip(other.properties())
            .filter(|(a, b)| a.1 != b.1)
            .map(|((name, a), (_, b))| (name, a, b))
            .collect()
    }
}

/// A workbook's style tables. Cell formats are resolved on demand from the
/// tables, so a long font name shared by many formats is stored once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Styles {
    /// Number format codes by id. Of two with one id, the first is kept.
    num_fmts: HashMap<u32, String>,
    fonts: Vec<Font>,
    fills: Vec<Fill>,
    borders: Vec<Border>,
    xfs: Vec<Xf>,
    /// Names of cell styles by the format they stand for, the first of two.
    style_names: HashMap<usize, String>,
    /// Differential formats (the styles conditional formatting applies),
    /// each described by what it sets, so they compare by content, not index.
    pub dxfs: Vec<Arc<str>>,
}

impl Styles {
    /// How many cell formats the workbook defines.
    pub fn len(&self) -> usize {
        self.xfs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.xfs.is_empty()
    }

    /// The format of style index `s`; an index past the table falls back to
    /// the first format, then to defaults.
    pub fn format(&self, s: u32) -> CellFormat {
        let Some(xf) = self.xfs.get(s as usize).or_else(|| self.xfs.first()) else { return CellFormat::default() };
        CellFormat {
            number_format: self.num_fmts.get(&xf.num_fmt).cloned().unwrap_or_else(|| builtin_number_format(xf.num_fmt)),
            font: self.fonts.get(xf.font).cloned().unwrap_or_default(),
            fill: self.fills.get(xf.fill).cloned().unwrap_or_default(),
            border: self.borders.get(xf.border).cloned().unwrap_or_default(),
            alignment: xf.alignment.clone(),
            locked: xf.locked,
            hidden: xf.hidden,
            style: xf.parent.and_then(|parent| self.style_names.get(&parent)).cloned().unwrap_or_default(),
        }
    }

    /// Which of the workbook's fonts style index `s` has.
    pub fn font_number(&self, s: u32) -> usize {
        self.xfs.get(s as usize).or_else(|| self.xfs.first()).map_or(0, |xf| xf.font)
    }

    /// The number format code of style index `s`, resolved like
    /// [`Styles::format`] without building the whole format.
    pub fn number_format(&self, s: u32) -> String {
        let Some(xf) = self.xfs.get(s as usize).or_else(|| self.xfs.first()) else { return "General".to_owned() };
        self.num_fmts.get(&xf.num_fmt).cloned().unwrap_or_else(|| builtin_number_format(xf.num_fmt))
    }

    /// The number format code to render style `s` with: as
    /// [`Styles::number_format`], except that the built-in short date (14)
    /// and date-time (22), whose look follows the system locale, are named
    /// `builtin:<id>` so display does not show their ECMA-376 placeholder
    /// codes (`mm-dd-yy`) as if Excel did.
    pub fn display_number_format(&self, s: u32) -> String {
        let Some(xf) = self.xfs.get(s as usize).or_else(|| self.xfs.first()) else { return "General".to_owned() };
        if !self.num_fmts.contains_key(&xf.num_fmt) && matches!(xf.num_fmt, 14 | 22) {
            return format!("builtin:{}", xf.num_fmt);
        }
        self.number_format(s)
    }
}

/// The English name of built-in cell style `id` (ECMA-376 Part 1, 18.8.7);
/// `level` is the outline level of the row and column level styles (1 and
/// 2), counted from 0. Excel writes built-in styles under the name its own
/// language gives them (`표준` for `Normal`) with the same `builtinId`, as
/// observed in Excel-saved workbooks.
fn builtin_style_name(id: u32, level: Option<&str>) -> Option<String> {
    const ACCENTS: [&str; 4] = ["", "20% - ", "40% - ", "60% - "];
    let named = match id {
        0 => "Normal",
        1 | 2 => {
            let level = level.and_then(|l| l.parse::<u32>().ok()).unwrap_or(0) + 1;
            return Some(format!("{}Level_{level}", if id == 1 { "Row" } else { "Col" }));
        }
        3 => "Comma",
        4 => "Currency",
        5 => "Percent",
        6 => "Comma [0]",
        7 => "Currency [0]",
        8 => "Hyperlink",
        9 => "Followed Hyperlink",
        10 => "Note",
        11 => "Warning Text",
        12 => "Emphasis 1",
        13 => "Emphasis 2",
        14 => "Emphasis 3",
        15 => "Title",
        16 => "Heading 1",
        17 => "Heading 2",
        18 => "Heading 3",
        19 => "Heading 4",
        20 => "Input",
        21 => "Output",
        22 => "Calculation",
        23 => "Check Cell",
        24 => "Linked Cell",
        25 => "Total",
        26 => "Good",
        27 => "Bad",
        28 => "Neutral",
        29..=52 => {
            let n = id - 29;
            return Some(format!("{}Accent{}", ACCENTS[(n % 4) as usize], n / 4 + 1));
        }
        53 => "Explanatory Text",
        _ => return None,
    };
    Some(named.to_owned())
}

/// Built-in number formats (ECMA-376 Part 1, 18.8.30) that are the same in
/// every locale. Ids 5–8 and 23–44 vary by locale and are named
/// `builtin:<id>`, so format comparison never depends on a locale; display
/// gives them a code in `numfmt`.
fn builtin_number_format(id: u32) -> String {
    let code = match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        // ECMA-376 prints `mmss.0`; Excel has `mm:ss.0` (observed).
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return format!("builtin:{id}"),
    };
    code.to_owned()
}

/// One `<xf>` as written: indexes into the other tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Xf {
    num_fmt: u32,
    font: usize,
    fill: usize,
    border: usize,
    parent: Option<usize>,
    alignment: Alignment,
    locked: bool,
    hidden: bool,
}

fn index(e: &Element, name: &str) -> usize {
    e.attr(name).and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// Whether a switch is on, given what it is when nothing says so.
fn switch(e: &Element, name: &str, unsaid: bool) -> bool {
    e.attr(name).map_or(unsaid, |v| v != "0" && v != "false")
}

/// Reads `<font>`'s children up to its end into a font that has what they
/// don't say.
pub fn read_font(p: &mut Parser<'_>, mut font: Font) -> Result<Font, Error> {
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(e) => {
                depth += 1;
                let val = e.attr("val");
                match e.name.as_str() {
                    "name" | "rFont" => font.name = text(&e, "val", MAX_NAME)?,
                    "sz" => font.size = measure(&text(&e, "val", MAX_WORD)?),
                    "b" => font.bold = switch(&e, "val", true),
                    "i" => font.italic = switch(&e, "val", true),
                    "strike" => font.strike = switch(&e, "val", true),
                    "u" if val.is_none() => "single".clone_into(&mut font.underline),
                    "u" => font.underline = text(&e, "val", MAX_WORD)?,
                    "vertAlign" => font.vert_align = text(&e, "val", MAX_WORD)?,
                    "color" => font.color = color(&e)?,
                    _ => {}
                }
            }
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => break,
        }
    }
    if font.underline == "none" {
        font.underline.clear();
    }
    if font.vert_align == "baseline" {
        font.vert_align.clear();
    }
    Ok(font)
}

fn read_fill(p: &mut Parser<'_>, mut fill: Fill) -> Result<Fill, Error> {
    let mut stops: Vec<String> = Vec::new();
    let mut stop = String::new();
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(e) => {
                depth += 1;
                match e.name.as_str() {
                    "patternFill" if e.attr("patternType").is_none() => {}
                    "patternFill" => fill.pattern = text(&e, "patternType", MAX_WORD)?,
                    "fgColor" => fill.fg = color(&e)?,
                    "bgColor" => fill.bg = color(&e)?,
                    "gradientFill" => {
                        let kind = text(&e, "type", MAX_WORD)?;
                        fill.pattern = format!("gradient:{}", if kind.is_empty() { "linear" } else { &kind });
                        fill.gradient = gradient_place(&e)?;
                    }
                    "stop" => stop = measure(&text(&e, "position", MAX_WORD)?),
                    "color" => stops.push(format!("{stop} {}", color(&e)?)),
                    _ => {}
                }
            }
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => break,
        }
    }
    if fill.pattern == "none" {
        fill.pattern.clear();
    }
    if !stops.is_empty() {
        fill.gradient += &stops.join(", ");
        // Excel makes two or three stops. A program may write any number, and
        // each change to a cell that has the fill says them again.
        if let Cow::Owned(start) = cut(&fill.gradient, MAX_CODE) {
            fill.gradient = format!("{start} #{:016x}", fnv(&[fill.gradient.as_bytes()]));
        }
    }
    Ok(fill)
}

/// Where a gradient starts or which way it goes, before its stops: `degree 90:
/// `. Each of these is 0 when it is left out (ECMA-376 Part 1, 18.8.24).
fn gradient_place(e: &Element) -> Result<String, Error> {
    let mut place = Vec::new();
    for name in ["degree", "left", "right", "top", "bottom"] {
        let at = measure(&text(e, name, MAX_WORD)?);
        if !matches!(at.as_str(), "" | "0") {
            place.push(format!("{name} {at}"));
        }
    }
    Ok(if place.is_empty() { String::new() } else { format!("{}: ", place.join(", ")) })
}

fn read_border(e: &Element, p: &mut Parser<'_>, mut border: Border) -> Result<Border, Error> {
    border.diagonal_up = switch(e, "diagonalUp", border.diagonal_up);
    border.diagonal_down = switch(e, "diagonalDown", border.diagonal_down);
    let mut depth = 1;
    let mut edge: Option<String> = None;
    while depth > 0 {
        match p.next()? {
            Event::Start(e) => {
                depth += 1;
                match e.name.as_str() {
                    "left" | "start" | "right" | "end" | "top" | "bottom" | "diagonal" if depth == 2 => {
                        let style = text(&e, "style", MAX_WORD)?;
                        let style = if style == "none" { String::new() } else { style };
                        *edge_slot(&mut border, &e.name) = Edge { style, color: Color::None };
                        edge = Some(e.name.clone());
                    }
                    "color" => {
                        if let Some(name) = &edge {
                            edge_slot(&mut border, name).color = color(&e)?;
                        }
                    }
                    _ => {}
                }
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 1 {
                    edge = None;
                }
            }
            Event::Text(_) => {}
            Event::Eof => break,
        }
    }
    // A color on an edge without a style draws nothing.
    for e in [&mut border.left, &mut border.right, &mut border.top, &mut border.bottom, &mut border.diagonal] {
        if e.style.is_empty() {
            e.color = Color::None;
        }
    }
    Ok(border)
}

fn edge_slot<'a>(b: &'a mut Border, name: &str) -> &'a mut Edge {
    match name {
        "left" | "start" => &mut b.left,
        "right" | "end" => &mut b.right,
        "top" => &mut b.top,
        "bottom" => &mut b.bottom,
        _ => &mut b.diagonal,
    }
}

fn read_alignment(e: &Element, unsaid: Alignment) -> Result<Alignment, Error> {
    // Excel writes the one a cell has anyway, or leaves it out.
    let word = |name, usual, unsaid| match e.attr(name) {
        None => Ok(unsaid),
        Some(said) if said == usual => Ok(String::new()),
        Some(_) => text(e, name, MAX_WORD),
    };
    let number = |name, unsaid| e.attr(name).and_then(|v| v.parse().ok()).unwrap_or(unsaid);
    Ok(Alignment {
        horizontal: word("horizontal", "general", unsaid.horizontal)?,
        vertical: word("vertical", "bottom", unsaid.vertical)?,
        wrap: switch(e, "wrapText", unsaid.wrap),
        indent: number("indent", unsaid.indent),
        rotation: number("textRotation", unsaid.rotation),
        shrink: switch(e, "shrinkToFit", unsaid.shrink),
        reading_order: number("readingOrder", unsaid.reading_order),
        justify_last_line: switch(e, "justifyLastLine", unsaid.justify_last_line),
    })
}

/// A format with nothing in common with the one for the other `n`.
fn unlike(n: bool) -> CellFormat {
    let word = || n.to_string();
    let color = || Color::Indexed { index: n.into(), tint: String::new() };
    let edge = || Edge { style: word(), color: color() };
    CellFormat {
        number_format: word(),
        font: Font {
            name: word(),
            size: word(),
            bold: n,
            italic: n,
            underline: word(),
            strike: n,
            vert_align: word(),
            color: color(),
        },
        fill: Fill { pattern: word(), fg: color(), bg: color(), gradient: word() },
        border: Border {
            left: edge(),
            right: edge(),
            top: edge(),
            bottom: edge(),
            diagonal: edge(),
            diagonal_up: n,
            diagonal_down: n,
        },
        alignment: Alignment {
            horizontal: word(),
            vertical: word(),
            wrap: n,
            indent: n.into(),
            rotation: n.into(),
            shrink: n,
            reading_order: n.into(),
            justify_last_line: n,
        },
        locked: n,
        hidden: n,
        style: word(),
    }
}

/// Reads a differential format (just started), what a conditional format
/// changes of the cell's own one, in the words of [`CellFormat::properties`]:
/// `font.bold yes, fill.bg rgb:FFFFC7CE`.
///
/// It leaves out what it does not change. So it is read over two formats that
/// have nothing in common, and what both have then is what it sets.
pub fn read_dxf(p: &mut Parser<'_>) -> Result<String, Error> {
    let mut formats = [unlike(false), unlike(true)];
    loop {
        let e = match p.next()? {
            Event::Start(e) => e,
            Event::Text(_) => continue,
            Event::End(_) | Event::Eof => break,
        };
        // Both read the same element, and the parser goes on after it.
        let inside = p.clone();
        for format in &mut formats {
            *p = inside.clone();
            match e.name.as_str() {
                "font" => format.font = read_font(p, std::mem::take(&mut format.font))?,
                "fill" => format.fill = read_fill(p, std::mem::take(&mut format.fill))?,
                "border" => format.border = read_border(&e, p, std::mem::take(&mut format.border))?,
                name => {
                    match name {
                        "numFmt" if e.attr("formatCode").is_some() => {
                            format.number_format = text(&e, "formatCode", MAX_CODE)?;
                        }
                        "numFmt" => {
                            let id = e.attr("numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0);
                            format.number_format = builtin_number_format(id);
                        }
                        "alignment" => {
                            format.alignment = read_alignment(&e, std::mem::take(&mut format.alignment))?;
                        }
                        "protection" => {
                            format.locked = switch(&e, "locked", format.locked);
                            format.hidden = switch(&e, "hidden", format.hidden);
                        }
                        _ => {}
                    }
                    p.skip_element()?;
                }
            }
        }
    }
    let [a, b] = formats.map(|format| format.properties());
    let set = a.into_iter().zip(b).filter(|(a, b)| a == b).map(|(set, _)| set);
    let described = set.map(|(name, value)| {
        let plain = !value.contains([',', ';', '"']);
        if plain { format!("{name} {value}") } else { format!("{name} {value:?}") }
    });
    Ok(described.collect::<Vec<_>>().join(", "))
}

/// Reads a cell format up to its end.
fn read_xf(e: &Element, p: &mut Parser<'_>) -> Result<Xf, Error> {
    let mut xf = Xf {
        num_fmt: e.attr("numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0),
        font: index(e, "fontId"),
        fill: index(e, "fillId"),
        border: index(e, "borderId"),
        parent: e.attr("xfId").and_then(|v| v.parse().ok()),
        // Cells are locked unless the format says otherwise.
        locked: true,
        ..Xf::default()
    };
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(c) => {
                depth += 1;
                match c.name.as_str() {
                    "alignment" => xf.alignment = read_alignment(&c, Alignment::default())?,
                    "protection" => {
                        xf.locked = switch(&c, "locked", true);
                        xf.hidden = switch(&c, "hidden", false);
                    }
                    _ => {}
                }
            }
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => break,
        }
    }
    Ok(xf)
}

/// Parses `styles.xml` into its tables. Every entry (number format, font,
/// fill, border, format, differential format, named style) counts against
/// `budget`, so a small file cannot declare an unbounded table.
pub fn parse_styles(xml: &str, part: &str, budget: &mut Budget) -> Result<Styles, Error> {
    let mut p = Parser::new(xml, part);
    p.root(&["styleSheet"])?;
    let mut styles = Styles::default();
    // Which list an element belongs to.
    let mut section = "";
    loop {
        match p.next()? {
            Event::Start(e) => match e.name.as_str() {
                "numFmt" => {
                    budget.take()?;
                    if let Some(id) = e.attr("numFmtId").and_then(|v| v.parse().ok()) {
                        let code = text(&e, "formatCode", MAX_CODE)?;
                        styles.num_fmts.entry(id).or_insert(code);
                    }
                }
                "font" if section == "fonts" => {
                    budget.take()?;
                    styles.fonts.push(read_font(&mut p, Font::default())?);
                }
                "fill" if section == "fills" => {
                    budget.take()?;
                    let mut fill = read_fill(&mut p, Fill::default())?;
                    // Excel writes a background that a solid fill hides, and
                    // other programs none. Without a pattern no color shows.
                    // A rule's style has its color in the background, and sets
                    // the pattern and each color apart (`read_dxf`): what one
                    // rule leaves unsaid another on the cell can say
                    // ([MS-XLS] 2.5.95, `flsNinch` and `icvBNinch`).
                    match fill.pattern.as_str() {
                        "" => fill = Fill::default(),
                        "solid" => fill.bg = Color::None,
                        _ => {}
                    }
                    styles.fills.push(fill);
                }
                "border" if section == "borders" => {
                    budget.take()?;
                    styles.borders.push(read_border(&e, &mut p, Border::default())?);
                }
                "dxf" if section == "dxfs" => {
                    budget.take()?;
                    styles.dxfs.push(read_dxf(&mut p)?.into());
                }
                "xf" => {
                    budget.take()?;
                    let xf = read_xf(&e, &mut p)?;
                    if section == "cellXfs" {
                        styles.xfs.push(xf);
                    }
                }
                "cellStyle" => {
                    budget.take()?;
                    if let Some(xf) = e.attr("xfId").and_then(|v| v.parse().ok()) {
                        // A built-in style is named in the language of the
                        // Excel that saved it (Normal, 표준), so it is known
                        // by its builtinId instead.
                        let known = e
                            .attr("builtinId")
                            .and_then(|id| id.parse().ok())
                            .and_then(|id| builtin_style_name(id, e.attr("iLevel")));
                        let name = known.map_or_else(|| text(&e, "name", MAX_NAME), Ok)?;
                        styles.style_names.entry(xf).or_insert(name);
                    }
                }
                "fonts" | "fills" | "borders" | "cellStyleXfs" | "cellXfs" | "dxfs" => {
                    section = match e.name.as_str() {
                        "fonts" => "fonts",
                        "fills" => "fills",
                        "borders" => "borders",
                        "cellStyleXfs" => "cellStyleXfs",
                        "dxfs" => "dxfs",
                        _ => "cellXfs",
                    };
                }
                "extLst" | "tableStyles" | "colors" => p.skip_element()?,
                _ => {}
            },
            Event::End(name)
                if matches!(name.as_str(), "fonts" | "fills" | "borders" | "cellStyleXfs" | "cellXfs" | "dxfs") =>
            {
                section = "";
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(styles)
}

#[cfg(test)]
mod tests {
    use super::{Color, Fill, Styles};
    use crate::Error;
    use crate::limits::{Budget, Limits};

    fn parse(xml: &str, max_records: usize) -> Result<Styles, Error> {
        super::parse_styles(xml, "styles.xml", &mut Budget::new(&Limits { max_records, ..Limits::default() }))
    }

    const STYLES: &str = r##"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
      <numFmts count="1"><numFmt numFmtId="164" formatCode="#,##0;[Red]\(#,##0\)"/></numFmts>
      <fonts count="2">
        <font><sz val="11"/><color theme="1"/><name val="Calibri"/></font>
        <font><b/><i val="0"/><u/><sz val="10"/><color rgb="ffff0000"/><name val="Arial"/></font>
      </fonts>
      <fills count="3">
        <fill><patternFill patternType="none"/></fill>
        <fill><patternFill patternType="gray125"/></fill>
        <fill><patternFill patternType="solid"><fgColor theme="4" tint="0.39997558519241921"/><bgColor indexed="64"/></patternFill></fill>
      </fills>
      <borders count="2">
        <border><left/><right/><top/><bottom/><diagonal/></border>
        <border><left style="thin"><color indexed="64"/></left><right/><top/><bottom style="double"><color auto="1"/></bottom><diagonal/></border>
      </borders>
      <cellStyleXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="3" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="3">
        <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
        <xf numFmtId="164" fontId="1" fillId="2" borderId="1" xfId="1" applyNumberFormat="1"><alignment horizontal="center" wrapText="1"/><protection locked="0"/></xf>
        <xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0"/>
      </cellXfs>
      <cellStyles count="2"><cellStyle name="Normal" xfId="0" builtinId="0"/><cellStyle name="Comma [0]" xfId="1" builtinId="6"/></cellStyles>
      <dxfs count="1"><dxf><font><b/></font></dxf></dxfs>
    </styleSheet>"##;

    #[test]
    fn cell_formats_resolve_every_property() {
        let styles = parse(STYLES, 1000).unwrap();
        assert_eq!(styles.len(), 3);
        assert_eq!(styles.dxfs, ["font.bold yes".into()]);
        let plain = styles.format(0);
        assert_eq!((plain.number_format.as_str(), plain.font.name.as_str()), ("General", "Calibri"));
        assert_eq!(plain.font.color, Color::Theme { index: 1, tint: String::new() });
        assert!(plain.locked && plain.style == "Normal");
        let fancy = styles.format(1);
        assert_eq!(fancy.number_format, r"#,##0;[Red]\(#,##0\)");
        assert!(fancy.font.bold && !fancy.font.italic);
        assert_eq!(fancy.font.underline, "single");
        assert_eq!(fancy.font.color, Color::Rgb { rgb: "FFFF0000".into(), tint: String::new() });
        assert_eq!(fancy.fill.pattern, "solid");
        assert_eq!(fancy.fill.fg.to_string(), "theme:4 tint 0.4");
        assert_eq!(fancy.border.left.style, "thin");
        assert_eq!(fancy.border.bottom.color, Color::Auto);
        assert!(fancy.border.top.style.is_empty());
        assert_eq!((fancy.alignment.horizontal.as_str(), fancy.alignment.wrap), ("center", true));
        assert!(!fancy.locked);
        assert_eq!(fancy.style, "Comma [0]");
        assert_eq!(styles.format(2).number_format, "mm-dd-yy");
        // An index past the table falls back to the first format.
        assert_eq!(styles.format(99), plain);
    }

    #[test]
    fn built_in_styles_are_known_by_id_whatever_their_language() {
        let korean = STYLES
            .replace(r#"name="Normal" xfId="0" builtinId="0""#, r#"name="표준" xfId="0" builtinId="0""#)
            .replace(r#"name="Comma [0]""#, r#"name="쉼표 [0]""#);
        let styles = parse(&korean, 1000).unwrap();
        assert_eq!((styles.format(0).style.as_str(), styles.format(1).style.as_str()), ("Normal", "Comma [0]"));
        assert_eq!(super::builtin_style_name(31, None).as_deref(), Some("40% - Accent1"));
        assert_eq!(super::builtin_style_name(52, None).as_deref(), Some("60% - Accent6"));
        assert_eq!(super::builtin_style_name(1, Some("2")).as_deref(), Some("RowLevel_3"));
        // A custom style keeps the name it was given.
        let custom = STYLES.replace(r#"name="Comma [0]" xfId="1" builtinId="6""#, r#"name="합계" xfId="1""#);
        assert_eq!(parse(&custom, 1000).unwrap().format(1).style, "합계");
    }

    /// Excel stores a built-in style under the name its own language gives it,
    /// and a built-in number format by its id alone. One without a name here
    /// would differ between two languages, or show as a number.
    #[test]
    fn every_built_in_style_and_number_format_has_a_name() {
        let styles: Vec<String> = (0..=53).filter_map(|id| super::builtin_style_name(id, None)).collect();
        let different: std::collections::BTreeSet<_> = styles.iter().collect();
        assert_eq!((styles.len(), different.len()), (54, 54), "{styles:?}");
        // The others have another code in each locale.
        let unnamed = (0..=49).filter(|&id| super::builtin_number_format(id).starts_with("builtin:"));
        assert_eq!(unnamed.collect::<Vec<_>>(), (5..=8).chain(23..=44).collect::<Vec<_>>());
    }

    /// Going through a table for each format that names an entry of it takes
    /// minutes here.
    #[test]
    fn many_formats_each_find_their_number_format_and_style() {
        let each = |f: fn(u32) -> String| -> String { (0..100_000).map(f).collect() };
        let codes = each(|i| format!(r#"<numFmt numFmtId="{}" formatCode="0.0&quot;{i}&quot;"/>"#, 200 + i));
        let xfs = each(|i| format!(r#"<xf numFmtId="{}" xfId="{i}"/>"#, 200 + i));
        let names = each(|i| format!(r#"<cellStyle name="s{i}" xfId="{i}"/>"#));
        // Of two with one id, the first is the one.
        let xml = format!(
            r#"<styleSheet><numFmts>{codes}<numFmt numFmtId="200" formatCode="@"/></numFmts><cellXfs>{xfs}</cellXfs><cellStyles>{names}<cellStyle name="late" xfId="0"/></cellStyles></styleSheet>"#
        );
        let styles = parse(&xml, 1_000_000).unwrap();
        for i in 0..100_000 {
            let (format, code) = (styles.format(i), format!("0.0\"{i}\""));
            assert_eq!((format.number_format.as_str(), format.style), (code.as_str(), format!("s{i}")));
            assert_eq!((styles.number_format(i), styles.display_number_format(i)), (code.clone(), code));
        }
    }

    #[test]
    fn a_differential_format_is_what_it_sets() {
        let dxf = |inside: &str| {
            let xml = format!("<styleSheet><dxfs><dxf>{inside}</dxf></dxfs></styleSheet>");
            parse(&xml, 1000).unwrap().dxfs[0].to_string()
        };
        assert_eq!(dxf(""), "");
        assert_eq!(dxf(r#"<numFmt numFmtId="4"/>"#), "numberFormat \"#,##0.00\"");
        assert_eq!(dxf(r#"<numFmt numFmtId="4" formatCode="0.0"/>"#), "numberFormat 0.0");
        assert_eq!(
            dxf(r#"<alignment horizontal="left" wrapText="true"/><protection locked="false"/>"#),
            "alignment.horizontal left, alignment.wrap yes, protection.locked no"
        );
        assert_eq!(dxf(r#"<protection hidden="1"/>"#), "protection.hidden yes");
        // Two that differ do not read the same.
        let font = |name: &str, rest: &str| dxf(&format!(r#"<font><rFont val="{name}"/>{rest}</font>"#));
        assert_ne!(font("Arial, font.bold yes", ""), font("Arial", "<b/>").replace("font.bold yes, ", ""));
        assert_eq!(font("A, B", ""), r#"font.name "A, B""#);
        assert_eq!(font("", "<b/>"), "font.name none, font.bold yes");
        // One that sets what a cell has anyway still sets it.
        assert_eq!(dxf(r#"<alignment vertical="bottom"/>"#), "alignment.vertical none");
        assert_eq!(
            dxf(r#"<alignment readingOrder="2" justifyLastLine="1"/>"#),
            "alignment.readingOrder rightToLeft, alignment.justifyLastLine yes"
        );
        let stops = r#"<stop position="0"><color auto="1"/></stop><stop position="1"><color rgb="FF00FF00"/></stop>"#;
        assert_eq!(
            dxf(&format!(r#"<fill><gradientFill degree="45">{stops}</gradientFill></fill>"#)),
            r#"fill.pattern gradient:linear, fill.gradient "degree 45: 0 auto, 1 rgb:FF00FF00""#
        );
    }

    /// Two formats, each given by its font, its fill's color, and its
    /// alignment.
    fn compared(base: [&str; 3], other: [&str; 3]) -> Vec<String> {
        let parts = |i: usize, name: &str| format!("<{name}>{}</{name}><{name}>{}</{name}>", base[i], other[i]);
        let fill = |color: &str| format!(r#"<patternFill patternType="solid"><fgColor {color}/></patternFill>"#);
        let xml = format!(
            r#"<styleSheet><fonts>{}</fonts><fills><fill>{}</fill><fill>{}</fill></fills>
               <cellXfs><xf fontId="0" fillId="0">{}</xf><xf fontId="1" fillId="1">{}</xf></cellXfs></styleSheet>"#,
            parts(0, "font"),
            fill(base[1]),
            fill(other[1]),
            base[2],
            other[2]
        );
        let styles = parse(&xml, 1000).unwrap();
        let differences = styles.format(0).differences(&styles.format(1));
        differences.into_iter().map(|(name, base, other)| format!("{name}: {base} → {other}")).collect()
    }

    #[test]
    fn a_format_written_another_way_is_no_change() {
        let format = [r#"<sz val="11"/>"#, r#"theme="4" tint="0.79998168889431442""#, ""];
        let written = [
            r#"<sz val="11.0"/>"#,
            r#"theme="4" tint="0.79998168889431""#,
            r#"<alignment horizontal="general" vertical="bottom"/>"#,
        ];
        assert_eq!(compared(format, written), [""; 0]);
        let changed = [
            r#"<sz val="11.5"/>"#,
            r#"theme="4" tint="0.59999389629810485""#,
            r#"<alignment horizontal="center" vertical="top"/>"#,
        ];
        assert_eq!(
            compared(written, changed),
            [
                "font.size: 11 → 11.5",
                "fill.fg: theme:4 tint 0.8 → theme:4 tint 0.6",
                "alignment.horizontal: none → center",
                "alignment.vertical: none → top",
            ]
        );
    }

    #[test]
    fn a_tint_counts_on_any_color_that_has_one() {
        let format = |color: &'static str| [r#"<sz val="9"/>"#, color, ""];
        for (color, shown) in
            [(r#"rgb="FF00B050""#, "rgb:FF00B050"), (r#"indexed="17""#, "indexed:17"), (r#"theme="4""#, "theme:4")]
        {
            let tinted: &'static str = format!(r#"{color} tint="0.79998168889431442""#).leak();
            assert_eq!(compared(format(color), format(tinted)), [format!("fill.fg: {shown} → {shown} tint 0.8")]);
            let untinted: &'static str = format!(r#"{color} tint="0""#).leak();
            assert_eq!(compared(format(color), format(untinted)), [""; 0]);
        }
    }

    #[test]
    fn a_solid_fill_is_the_one_color_it_shows() {
        let fills = |fill: &str| {
            let xml = format!(
                r"<styleSheet><fills><fill>{fill}</fill></fills><cellXfs><xf/></cellXfs><dxfs><dxf><fill>{fill}</fill></dxf></dxfs></styleSheet>"
            );
            let styles = parse(&xml, 1000).unwrap();
            (styles.format(0).fill, styles.dxfs[0].to_string())
        };
        let pattern = |kind: &str, bg: &str| {
            fills(&format!(r#"<patternFill patternType="{kind}"><fgColor rgb="FFFFFF00"/>{bg}</patternFill>"#))
        };
        let (excel, other) = (r#"<bgColor indexed="64"/>"#, r#"<bgColor rgb="FF00FF00"/>"#);
        assert_eq!(pattern("solid", excel).0, pattern("solid", "").0);
        assert_eq!(pattern("solid", excel).0.fg.to_string(), "rgb:FFFFFF00");
        // Another pattern shows both, and a rule's solid fill the other one.
        assert_ne!(pattern("gray125", excel).0, pattern("gray125", other).0);
        assert_eq!(pattern("solid", other).1, "fill.pattern solid, fill.fg rgb:FFFFFF00, fill.bg rgb:FF00FF00");
        // No pattern shows none. In a rule's style it is said, and so are the
        // colors.
        let none = pattern("none", other);
        assert_eq!(none.0, Fill::default());
        assert_eq!(fills(&format!("<patternFill>{other}</patternFill>")).0, Fill::default());
        assert_eq!(none.1, "fill.pattern none, fill.fg rgb:FFFFFF00, fill.bg rgb:FF00FF00");
    }

    #[test]
    fn a_gradient_is_its_place_and_its_stops() {
        let fill = |xml: &str| {
            let xml = format!("<styleSheet><fills><fill>{xml}</fill></fills><cellXfs><xf/></cellXfs></styleSheet>");
            parse(&xml, 100_000).unwrap().format(0).fill
        };
        let stops = |second: &str| {
            format!(r#"<stop position="0"><color rgb="FFFFFFFF"/></stop><stop position="1"><color {second}/></stop>"#)
        };
        let blue = stops(r#"theme="4""#);
        let linear = fill(&format!(r#"<gradientFill degree="90">{blue}</gradientFill>"#));
        assert_eq!(linear.pattern, "gradient:linear");
        assert_eq!(linear.gradient, "degree 90: 0 rgb:FFFFFFFF, 1 theme:4");
        // The same, with what it has anyway written out.
        let same = format!(r#"<gradientFill type="linear" degree="90.0" left="0" top="0">{blue}</gradientFill>"#);
        assert_eq!(fill(&same), linear);
        let path = r#"<gradientFill type="path" left="0.5" right="0.5" top="0.5" bottom="0.5">"#;
        let path = fill(&format!("{path}{}</gradientFill>", stops(r#"indexed="9""#)));
        assert_eq!(path.pattern, "gradient:path");
        assert_eq!(path.gradient, "left 0.5, right 0.5, top 0.5, bottom 0.5: 0 rgb:FFFFFFFF, 1 indexed:9");
        assert_eq!(fill(&format!("<gradientFill>{blue}</gradientFill>")).gradient, "0 rgb:FFFFFFFF, 1 theme:4");

        // One with any number of stops is cut, and still differs from another.
        let many = |last: &str| fill(&format!("<gradientFill>{}{last}</gradientFill>", blue.repeat(10_000))).gradient;
        let (one, other) = (many(""), many(&blue));
        assert!(one.chars().count() < 1_100 && one != other, "{one}");
        assert_ne!(many(&stops(r#"theme="5""#)), other);
    }

    #[test]
    fn the_way_a_text_runs_is_part_of_a_format() {
        let aligned = |alignment: &str| [r#"<sz val="9"/>"#, r#"theme="1""#, alignment].map(str::to_owned);
        let changes = |base: &str, other: &str| {
            let [base, other] = [aligned(base), aligned(other)];
            compared(base.each_ref().map(String::as_str), other.each_ref().map(String::as_str))
        };
        let plain = r#"<alignment readingOrder="0" justifyLastLine="0"/>"#;
        assert_eq!(changes("", plain), [""; 0]);
        let turned = r#"<alignment readingOrder="2" justifyLastLine="1"/>"#;
        assert_eq!(
            changes(plain, turned),
            ["alignment.readingOrder: none → rightToLeft", "alignment.justifyLastLine: no → yes"]
        );
        let left_to_right = r#"<alignment readingOrder="1"/>"#;
        assert_eq!(changes("", left_to_right), ["alignment.readingOrder: none → leftToRight"]);
    }

    #[test]
    fn a_property_a_format_lacks_reads_none() {
        let full = r#"<styleSheet><numFmts><numFmt numFmtId="200" formatCode=""/></numFmts>
            <fonts><font><name val="Arial"/><sz val="9"/></font><font/></fonts>
            <cellXfs><xf numFmtId="0" fontId="0" xfId="0"/><xf numFmtId="200" fontId="1" xfId="7"/></cellXfs>
            <cellStyles><cellStyle name="Normal" xfId="0"/></cellStyles></styleSheet>"#;
        let styles = parse(full, 1000).unwrap();
        let none = |(name, _, other): (&'static str, _, String)| (name, other);
        let lacking: Vec<_> = styles.format(0).differences(&styles.format(1)).into_iter().map(none).collect();
        let expected = ["numberFormat", "font.name", "font.size", "style"].map(|name| (name, "none".to_owned()));
        assert_eq!(lacking, expected);
        // No property ever reads as nothing at all.
        let formats = [styles.format(1), super::CellFormat::default()];
        assert!(formats.iter().flat_map(super::CellFormat::properties).all(|(_, value)| !value.is_empty()));
    }

    #[test]
    fn style_tables_count_against_the_budget() {
        assert!(parse(STYLES, 5).is_err());
    }

    #[test]
    fn differences_name_each_property() {
        let styles = parse(STYLES, 1000).unwrap();
        let diff = styles.format(0).differences(&styles.format(2));
        assert_eq!(diff, [("numberFormat", "General".to_owned(), "mm-dd-yy".to_owned())]);
        assert!(styles.format(1).differences(&styles.format(1)).is_empty());
    }
}
