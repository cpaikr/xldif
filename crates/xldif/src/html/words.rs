//! What the comparison says of formats, rules, and tables, in Korean.
//!
//! Its own texts are for programs (`allowBlank=1; type=list; formula="A,B"`),
//! and stay that way in the JSON. Here they are put as Excel's Korean dialogs
//! put them. What the workbook's author wrote stays as it is, and so does a
//! text this cannot read to its end: nothing is ever left out.

use std::borrow::Cow;

use crate::diff::{Change, Kind};

/// What a kind of change is called, by the key `Counts` has it under.
pub const KINDS: &[(&str, &str)] = &[
    ("value", "입력값"),
    ("valueComputed", "계산값"),
    ("formula", "수식"),
    ("format", "서식"),
    ("row", "행"),
    ("column", "열"),
    ("merge", "병합"),
    ("comment", "메모"),
    ("validation", "데이터 유효성"),
    ("conditionalFormat", "조건부 서식"),
    ("hyperlink", "하이퍼링크"),
    ("table", "표"),
    ("sheet", "시트"),
    ("name", "이름 정의"),
    ("theme", "테마"),
    ("externalLink", "외부 연결"),
];

/// What a change's properties are called; where a kind of change has its own
/// name for one, under `kind:property`. The names of a row's or column's own
/// format, which begin with `style.`, are a cell's after that.
pub const NAMES: &[(&str, &str)] = &[
    ("ranges", "적용 범위"),
    ("rule", "규칙"),
    ("hyperlink:rule", "연결 대상"),
    ("priority", "우선순위"),
    ("text", "내용"),
    ("author", "작성자"),
    ("resolved", "해결됨"),
    ("refersTo", "참조 대상"),
    ("target", "연결한 파일"),
    ("visibility", "표시 상태"),
    ("height", "높이"),
    ("width", "너비"),
    ("hidden", "숨김"),
    ("arrayRange", "배열 수식 범위"),
    ("text.runs", "일부 글자 서식"),
    ("protection", "시트 보호"),
    ("name", "이름"),
    ("range", "범위"),
    ("headerRow", "머리글 행"),
    ("columns", "열"),
    ("totalsRow", "요약 행"),
    ("style", "스타일"),
    ("numberFormat", "표시 형식"),
    ("protection.locked", "잠금"),
    ("protection.hidden", "수식 숨김"),
    ("font.name", "글꼴"),
    ("font.size", "글꼴 크기"),
    ("font.bold", "굵게"),
    ("font.italic", "기울임꼴"),
    ("font.underline", "밑줄"),
    ("font.strike", "취소선"),
    ("font.vertAlign", "첨자"),
    ("font.color", "글꼴 색"),
    ("fill.pattern", "채우기 무늬"),
    ("fill.fg", "채우기 색"),
    ("fill.bg", "채우기 배경색"),
    ("fill.gradient", "그라데이션"),
    ("border.left", "왼쪽 테두리"),
    ("border.right", "오른쪽 테두리"),
    ("border.top", "위쪽 테두리"),
    ("border.bottom", "아래쪽 테두리"),
    ("border.diagonal", "대각선"),
    ("border.diagonalUp", "상향 대각선"),
    ("border.diagonalDown", "하향 대각선"),
    ("alignment.horizontal", "가로 맞춤"),
    ("alignment.vertical", "세로 맞춤"),
    ("alignment.wrap", "자동 줄 바꿈"),
    ("alignment.indent", "들여쓰기"),
    ("alignment.rotation", "글자 방향"),
    ("alignment.shrink", "셀에 맞춤"),
    ("alignment.readingOrder", "텍스트 방향"),
    ("alignment.justifyLastLine", "마지막 줄 균등 분할"),
];

/// What a property says when that is one word of the file format's or of the
/// comparison's.
const WORDS: &[(&str, &str)] = &[
    ("yes", "예"),
    ("no", "아니요"),
    ("none", "없음"),
    ("default", "기본값"),
    ("auto", "자동"),
    ("visible", "보임"),
    ("hidden", "숨김"),
    ("veryhidden", "숨김(VBA로만 표시)"),
    ("left", "왼쪽"),
    ("right", "오른쪽"),
    ("center", "가운데"),
    ("top", "위쪽"),
    ("bottom", "아래쪽"),
    ("fill", "채우기"),
    ("justify", "양쪽 맞춤"),
    ("centerContinuous", "선택 영역의 가운데"),
    ("distributed", "균등 분할"),
    ("leftToRight", "왼쪽에서 오른쪽"),
    ("rightToLeft", "오른쪽에서 왼쪽"),
    ("superscript", "위 첨자"),
    ("subscript", "아래 첨자"),
    ("single", "실선"),
    ("double", "이중 실선"),
    ("singleAccounting", "실선(회계용)"),
    ("doubleAccounting", "이중 실선(회계용)"),
    ("hair", "아주 가는 선"),
    ("thin", "가는 선"),
    ("medium", "중간 선"),
    ("thick", "굵은 선"),
    ("dashed", "파선"),
    ("dotted", "점선"),
    ("dashDot", "일점쇄선"),
    ("dashDotDot", "이점쇄선"),
    ("mediumDashed", "중간 파선"),
    ("mediumDashDot", "중간 일점쇄선"),
    ("mediumDashDotDot", "중간 이점쇄선"),
    ("slantDashDot", "기울어진 일점쇄선"),
    ("solid", "단색"),
    ("darkGray", "75% 회색"),
    ("mediumGray", "50% 회색"),
    ("lightGray", "25% 회색"),
    ("gray125", "12.5% 회색"),
    ("gray0625", "6.25% 회색"),
    ("darkHorizontal", "가로 줄무늬"),
    ("darkVertical", "세로 줄무늬"),
    ("darkDown", "역방향 대각선 줄무늬"),
    ("darkUp", "대각선 줄무늬"),
    ("darkGrid", "대각선 교차 무늬"),
    ("darkTrellis", "굵은 대각선 교차 무늬"),
    ("lightHorizontal", "가는 가로 줄무늬"),
    ("lightVertical", "가는 세로 줄무늬"),
    ("lightDown", "가는 역방향 대각선 줄무늬"),
    ("lightUp", "가는 대각선 줄무늬"),
    ("lightGrid", "가는 가로 교차 무늬"),
    ("lightTrellis", "가는 대각선 교차 무늬"),
    ("gradient:linear", "선형 그라데이션"),
    ("gradient:path", "사각형 그라데이션"),
];

/// Where a gradient starts or which way it goes.
const GRADIENT: &[(&str, &str)] =
    &[("degree", "각도"), ("left", "왼쪽"), ("right", "오른쪽"), ("top", "위쪽"), ("bottom", "아래쪽")];

/// What a protected sheet still allows.
const ALLOWED: &[(&str, &str)] = &[
    ("objects", "개체 편집"),
    ("scenarios", "시나리오 편집"),
    ("formatCells", "셀 서식"),
    ("formatColumns", "열 서식"),
    ("formatRows", "행 서식"),
    ("insertColumns", "열 삽입"),
    ("insertRows", "행 삽입"),
    ("insertHyperlinks", "하이퍼링크 삽입"),
    ("deleteColumns", "열 삭제"),
    ("deleteRows", "행 삭제"),
    ("selectLockedCells", "잠긴 셀 선택"),
    ("sort", "정렬"),
    ("autoFilter", "자동 필터 사용"),
    ("pivotTables", "피벗 테이블 사용"),
    ("selectUnlockedCells", "잠기지 않은 셀 선택"),
];

/// The marks of a table's style, as `tables.rs` puts them after its name.
const MARKS: &[(&str, &str)] = &[
    (", first column", ", 첫째 열"),
    (", last column", ", 마지막 열"),
    (", row stripes", ", 줄무늬 행"),
    (", column stripes", ", 줄무늬 열"),
];

/// The function of a column's cell in the totals row.
const TOTALS: &[(&str, &str)] = &[
    (" (total: sum)", " (요약: 합계)"),
    (" (total: average)", " (요약: 평균)"),
    (" (total: count)", " (요약: 개수)"),
    (" (total: countNums)", " (요약: 숫자 개수)"),
    (" (total: max)", " (요약: 최대값)"),
    (" (total: min)", " (요약: 최소값)"),
    (" (total: stdDev)", " (요약: 표본 표준 편차)"),
    (" (total: var)", " (요약: 표본 분산)"),
    (" (total: custom)", " (요약: 다른 함수)"),
];

/// What a rule's attributes say, but for those that make up its condition: by
/// name and value, or by name alone (`*`) and then followed by the value.
const ATTRIBUTES: &[(&str, &str, &str)] = &[
    ("allowBlank", "1", "공백 무시"),
    ("showDropDown", "1", "드롭다운 표시 안 함"),
    ("showInputMessage", "1", "설명 메시지 표시"),
    ("showErrorMessage", "1", "오류 메시지 표시"),
    ("errorStyle", "warning", "오류 스타일 경고"),
    ("errorStyle", "information", "오류 스타일 정보"),
    ("promptTitle", "*", "설명 메시지 제목"),
    ("prompt", "*", "설명 메시지"),
    ("errorTitle", "*", "오류 메시지 제목"),
    ("error", "*", "오류 메시지"),
    ("imeMode", "*", "입력기 모드"),
    ("stopIfTrue", "1", "True일 경우 중지"),
    ("minLength", "*", "최소 길이"),
    ("maxLength", "*", "최대 길이"),
    ("showValue", "0", "값 표시 안 함"),
    ("border", "1", "테두리"),
    ("gradient", "0", "단색 채우기"),
    ("direction", "leftToRight", "방향 왼쪽에서 오른쪽"),
    ("direction", "rightToLeft", "방향 오른쪽에서 왼쪽"),
    ("negativeBarColorSameAsPositive", "1", "음수 막대도 같은 색"),
    ("negativeBarBorderColorSameAsPositive", "0", "음수 막대 테두리는 다른 색"),
    ("axisPosition", "middle", "축 셀 가운데"),
    ("axisPosition", "none", "축 없음"),
    ("reverse", "1", "아이콘 순서 거꾸로"),
    ("percent", "0", "백분율 아님"),
    ("custom", "1", "사용자 지정 아이콘"),
];

/// The colors of a data bar.
const BAR_COLORS: &[(&str, &str)] = &[
    ("color", "색"),
    ("fillColor", "색"),
    ("borderColor", "테두리 색"),
    ("negativeFillColor", "음수 색"),
    ("negativeBorderColor", "음수 테두리 색"),
    ("axisColor", "축 색"),
];

/// How a value is compared, for two of the operators with two formulas.
const OPERATORS: &[(&str, &str)] = &[
    ("equal", "="),
    ("notEqual", "<>"),
    ("greaterThan", ">"),
    ("greaterThanOrEqual", ">="),
    ("lessThan", "<"),
    ("lessThanOrEqual", "<="),
];

pub fn find(table: &[(&str, &'static str)], word: &str) -> Option<&'static str> {
    table.iter().find(|(en, _)| *en == word).map(|(_, ko)| *ko)
}

/// A change with what it says in Korean. Two texts that differ never come to
/// read the same: if they did, they stay as they are.
pub fn reworded(change: &Change) -> Cow<'_, Change> {
    let kind = change.kind;
    if change.properties.is_empty() && change.expected.is_none() && matches!(kind, Kind::Value | Kind::Formula) {
        return Cow::Borrowed(change);
    }
    let mut new = change.clone();
    for p in &mut new.properties {
        let [base, other] = [&p.base, &p.other].map(|text| said(kind, &p.name, text));
        if (base == other) == (p.base == p.other) {
            (p.base, p.other) = (base.into(), other.into());
        }
    }
    // An object's own text, and what it should say, read as the property that
    // changes when they do.
    let property = match kind {
        Kind::Validation | Kind::ConditionalFormat => "rule",
        Kind::Table => "columns",
        _ => "text",
    };
    for loc in [&mut new.base, &mut new.other].into_iter().flatten() {
        loc.text = loc.text.take().map(|text| said(kind, property, &text));
    }
    let is = |c: &Change, text: &str| c.properties.iter().any(|p| *p.other == *text);
    new.expected = change.expected.as_ref().map(|text| {
        let said = said(kind, property, text);
        if is(&new, &said) == is(change, text) { said } else { text.clone() }
    });
    Cow::Owned(new)
}

/// What a property says, in Korean.
fn said(kind: Kind, property: &str, text: &str) -> String {
    let text = cut_short(text);
    let property = property.strip_prefix("style.").unwrap_or(property);
    let korean = match (kind, property) {
        (Kind::Validation | Kind::ConditionalFormat, "rule") => rule(kind, &text),
        (Kind::Table, "style") => Some(replaced(MARKS, &text)).filter(|_| text != "none"),
        (_, "columns") => Some(replaced(TOTALS, &text)),
        (_, "range") => text.strip_suffix(" (gone)").map(|range| format!("{range} (남은 셀 없음)")),
        (_, "protection") => protection(&text),
        (_, "text.runs") => runs(&text),
        (_, "rule" | "text" | "author" | "refersTo" | "target" | "name" | "ranges") => return text.into_owned(),
        _ if is_name(property) => None,
        // What a format without one has.
        (_, "alignment.horizontal") if text == "none" => Some("일반".to_owned()),
        (_, "alignment.vertical") if text == "none" => Some("아래쪽".to_owned()),
        (_, "fill.gradient") => gradient(&text),
        _ => value(&text),
    };
    korean.or_else(|| (text == "none").then(|| "없음".to_owned())).unwrap_or_else(|| text.into_owned())
}

/// Whether a format's property is a name or a code, in which no word is ours.
fn is_name(property: &str) -> bool {
    matches!(property, "numberFormat" | "font.name" | "style")
}

/// Says in Korean that a long text was cut (`limits::cut`, `limits::apart`).
fn cut_short(text: &str) -> Cow<'_, str> {
    let Some((start, rest)) = text.rsplit_once("… (cut here, ") else { return Cow::Borrowed(text) };
    let Some((bytes, rest)) = rest.split_once(" bytes in all)") else { return Cow::Borrowed(text) };
    let rest = rest.replacen(" (the two differ further on)", " (생략한 뒤쪽이 서로 다름)", 1);
    Cow::Owned(format!("{}… (이하 생략, 모두 {bytes}바이트){rest}", cut_short(start)))
}

fn replaced(table: &[(&str, &str)], text: &str) -> String {
    table.iter().fold(text.to_owned(), |text, (en, ko)| text.replace(en, ko))
}

/// `on, allowing sort, autoFilter`.
fn protection(text: &str) -> Option<String> {
    if text == "on" {
        return Some("켜짐".to_owned());
    }
    let allowed: Option<Vec<_>> = text.strip_prefix("on, allowing ")?.split(", ").map(|a| find(ALLOWED, a)).collect();
    Some(format!("켜짐 (허용: {})", allowed?.join(", ")))
}

/// One word, a color, or a border's line and color.
fn value(text: &str) -> Option<String> {
    find(WORDS, text).map(str::to_owned).or_else(|| color(text)).or_else(|| {
        let (line, of) = text.split_once(' ')?;
        let line = find(WORDS, line)?;
        // Excel draws a line that has no color, as openpyxl writes them.
        Some(if of == "none" { line.to_owned() } else { format!("{line} {}", value(of)?) })
    })
}

/// `degree 90: 0 rgb:FFFFFFFF, 1 theme:4`: where it goes, and its colors.
fn gradient(text: &str) -> Option<String> {
    let (place, stops) = text.split_once(": ").map_or((None, text), |(place, stops)| (Some(place), stops));
    let each = |text: &str, say: fn(&str, &str) -> Option<String>| -> Option<String> {
        let said: Option<Vec<_>> =
            text.split(", ").map(|part| part.split_once(' ').and_then(|(a, b)| say(a, b))).collect();
        Some(said?.join(", "))
    };
    let stops = each(stops, |at, color| Some(format!("{at} {}", value(color)?)))?;
    let Some(place) = place else { return Some(stops) };
    Some(format!("{}: {stops}", each(place, |name, at| Some(format!("{} {at}", find(GRADIENT, name)?)))?))
}

/// `rgb:FFFFC7CE`, `theme:4 tint 0.4`, or `indexed:64`.
fn color(text: &str) -> Option<String> {
    let (color, tint) = text.split_once(" tint ").map_or((text, None), |(color, tint)| (color, Some(tint)));
    let color = match color.split_once(':')? {
        // Excel shows every color as opaque, whatever its first two digits say.
        ("rgb", argb) if argb.len() == 8 && argb.is_ascii() => format!("#{}", &argb[2..]),
        ("rgb", _) => color.to_owned(),
        ("theme", index) => format!("테마 색 {index}"),
        ("indexed", index) => format!("색 번호 {index}"),
        _ => return None,
    };
    let tint = tint.map_or_else(String::new, |tint| format!(" (밝기 {tint})"));
    Some(color + &tint)
}

/// The looks of parts of a text: `1-4 font.bold yes; 6-9 font.italic yes`.
fn runs(text: &str) -> Option<String> {
    let run = |run: &str| {
        let (chars, look) = run.split_once(' ')?;
        let (first, last) = chars.split_once('-')?;
        let (first, last): (u32, u32) = (first.parse().ok()?, last.parse().ok()?);
        Some(format!("{first} ~ {last}번째 글자: {}", format(look)?))
    };
    Some(text.split("; ").map(run).collect::<Option<Vec<_>>>()?.join("\n"))
}

/// A format by what it sets: `font.bold yes, fill.bg rgb:FFFFC7CE`.
fn format(text: &str) -> Option<String> {
    let mut rest = Words(text);
    let mut said = Vec::new();
    loop {
        let (property, after) = rest.0.split_once(' ')?;
        let name = find(NAMES, property)?;
        rest.0 = after;
        // A value stands in quotes, or ends where the next property begins.
        let word = if after.starts_with('"') {
            rest.quoted()?
        } else {
            let next = |(at, _): &(usize, &str)| {
                after[at + 2..].split_once(' ').is_some_and(|(property, _)| find(NAMES, property).is_some())
            };
            let end = after.match_indices(", ").find(next).map_or(after.len(), |(at, _)| at);
            rest.0 = &after[end..];
            after[..end].to_owned()
        };
        said.push(match word.as_str() {
            "yes" if !is_name(property) => name.to_owned(),
            "no" if !is_name(property) => format!("{name} 아님"),
            _ => format!("{name} {}", self::said(Kind::Format, property, &word)),
        });
        if rest.0.is_empty() {
            return Some(said.join(", "));
        }
        rest.take(", ")?;
    }
}

/// A piece of a rule: `name=value`, or an element with its attributes and what
/// is inside it, `name(name=value,…){…}`.
struct Piece<'a> {
    name: &'a str,
    value: Option<String>,
    inside: Vec<Piece<'a>>,
}

/// A text that is read from its start.
struct Words<'a>(&'a str);

impl<'a> Words<'a> {
    fn take(&mut self, start: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(start)?;
        Some(())
    }

    fn while_of(&mut self, is: impl Fn(char) -> bool) -> Option<&'a str> {
        let (word, rest) = self.0.split_at(self.0.find(|c| !is(c)).unwrap_or(self.0.len()));
        self.0 = rest;
        (!word.is_empty()).then_some(word)
    }

    /// A text as Rust's `{:?}` writes it.
    fn quoted(&mut self) -> Option<String> {
        self.take("\"")?;
        let mut out = String::new();
        let mut chars = self.0.char_indices();
        loop {
            match chars.next()?.1 {
                '"' => break,
                '\\' => out.push(match chars.next()?.1 {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    '0' => '\0',
                    'u' => {
                        let code: String = chars.by_ref().map(|(_, c)| c).skip(1).take_while(|c| *c != '}').collect();
                        char::from_u32(u32::from_str_radix(&code, 16).ok()?)?
                    }
                    c => c,
                }),
                c => out.push(c),
            }
        }
        self.0 = chars.as_str();
        Some(out)
    }

    /// As `Element::describe_attrs` writes attributes, and `describe` in
    /// `sheet_objects.rs` elements.
    fn piece(&mut self) -> Option<Piece<'a>> {
        let name = self.while_of(|c| c.is_ascii_alphanumeric())?;
        if self.take("=").is_some() {
            let plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '#' | '%');
            let value = if self.0.starts_with('"') { self.quoted()? } else { self.while_of(plain)?.to_owned() };
            return Some(Piece { name, value: Some(value), inside: Vec::new() });
        }
        let mut inside = Vec::new();
        if self.take("(").is_some() {
            inside.push(self.piece()?);
            while self.take(",").is_some() {
                inside.push(self.piece()?);
            }
            self.take(")")?;
        }
        self.take("{")?;
        while self.take("}").is_none() {
            inside.push(self.piece()?);
        }
        Some(Piece { name, value: None, inside })
    }
}

/// The pieces of a rule that are still to be said.
struct Rest<'a> {
    pieces: Vec<Piece<'a>>,
    formulas: std::vec::IntoIter<&'a str>,
}

impl Rest<'_> {
    /// An attribute's value, which is said then.
    fn attribute(&mut self, name: &str) -> Option<String> {
        attribute(&mut self.pieces, name)
    }

    /// What a value is compared with: `> 5`, `1 ~ 10`.
    fn compared(&mut self, operator: &str) -> Option<String> {
        let mut formula = || self.formulas.next();
        Some(match operator {
            "between" => format!("{} ~ {}", formula()?, formula()?),
            "notBetween" => format!("{} ~ {} 제외", formula()?, formula()?),
            one => format!("{} {}", find(OPERATORS, one)?, formula()?),
        })
    }
}

fn attribute(pieces: &mut Vec<Piece<'_>>, name: &str) -> Option<String> {
    let at = pieces.iter().position(|p| p.name == name && p.value.is_some())?;
    pieces.remove(at).value
}

/// What a rule says, a line each: its condition with the formulas it has, the
/// format it gives, and then the rest.
fn rule(kind: Kind, text: &str) -> Option<String> {
    let mut words = Words(text);
    let mut rest = Rest { pieces: Vec::new(), formulas: Vec::new().into_iter() };
    let mut look = None;
    while !words.0.is_empty() {
        // A rule that says nothing but its formulas begins with this.
        let _ = words.take("; ");
        if words.take("formula=").is_some() {
            rest.formulas = formulas(words.0).into_iter();
            break;
        }
        if words.take("style=").is_some() {
            // A quote inside the quotes has a backslash before it.
            let (mut quoted, mut escaped) = (false, false);
            let end = words.0.find(|c| {
                quoted ^= c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                c == ';' && !quoted
            });
            let (style, after) = words.0.split_at(end.unwrap_or(words.0.len()));
            words.0 = after;
            look = Some(if style.is_empty() { "없음".to_owned() } else { format(style)? });
        } else {
            rest.pieces.push(words.piece()?);
        }
        if !words.0.is_empty() && !words.0.starts_with("; ") {
            return None;
        }
    }
    let mut lines =
        vec![if kind == Kind::Validation { validation(&mut rest)? } else { conditional_format(&mut rest)? }];
    let (elements, attributes): (Vec<_>, Vec<_>) = rest.pieces.into_iter().partition(|p| p.value.is_none());
    for element in elements {
        lines.push(scale(element, &mut rest.formulas)?);
    }
    // A color scale's line says all that its type does.
    lines.retain(|line| !line.is_empty());
    lines.extend(rest.formulas.map(|f| format!("수식 ={f}")));
    lines.extend(look.map(|look| format!("서식 {look}")));
    let flags: Vec<String> = attributes.iter().map(flag).collect();
    // A message may have lines of its own.
    let (long, short): (Vec<_>, Vec<_>) = flags.into_iter().partition(|flag| flag.contains('"'));
    lines.extend(long);
    lines.extend((!short.is_empty()).then(|| short.join(", ")));
    Some(lines.join("\n"))
}

/// A rule's formulas, one after another. A list's item may hold what parts them,
/// in its quotes. In a rule that Excel saved, every quote is closed.
fn formulas(text: &str) -> Vec<&str> {
    const NEXT: &str = "; formula=";
    let (mut all, mut from, mut quote) = (Vec::new(), 0, None);
    for (at, c) in text.char_indices() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '"' | '\'') {
            quote = Some(c);
        } else if quote.is_none() && text[at..].starts_with(NEXT) {
            all.push(&text[from..at]);
            from = at + NEXT.len();
        }
    }
    all.push(&text[from..]);
    if quote.is_some() { text.split(NEXT).collect() } else { all }
}

/// An attribute that is no part of the condition. One without a name here is
/// said as it is stored.
fn flag(piece: &Piece<'_>) -> String {
    let value = piece.value.as_deref().unwrap_or_default();
    let known = ATTRIBUTES.iter().find(|(name, said, _)| *name == piece.name && (*said == value || *said == "*"));
    let simple = !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    match known {
        Some((_, "*", korean)) if simple => format!("{korean} {value}"),
        Some((_, "*", korean)) => format!("{korean} \"{value}\""),
        Some((.., korean)) => (*korean).to_owned(),
        None if simple => format!("{}={value}", piece.name),
        None => format!("{}=\"{value}\"", piece.name),
    }
}

/// What a data validation allows.
fn validation(rest: &mut Rest<'_>) -> Option<String> {
    let of = rest.attribute("type");
    let what = match of.as_deref() {
        None => return Some("모든 값".to_owned()),
        // Its items, or where they stand.
        Some("list") => {
            let items = rest.formulas.next()?;
            return Some(if items.starts_with('"') { format!("목록 {items}") } else { format!("목록 ={items}") });
        }
        Some("custom") => return Some(format!("수식 ={}", rest.formulas.next()?)),
        Some("whole") => "정수",
        Some("decimal") => "소수점",
        Some("date") => "날짜",
        Some("time") => "시간",
        Some("textLength") => "텍스트 길이",
        Some(_) => return None,
    };
    let operator = rest.attribute("operator");
    Some(format!("{what} {}", rest.compared(operator.as_deref().unwrap_or("between"))?))
}

/// When a conditional format applies.
fn conditional_format(rest: &mut Rest<'_>) -> Option<String> {
    let of = rest.attribute("type")?;
    let text = |rest: &mut Rest<'_>, operator: &str, what: &str| {
        // The type says it already.
        if rest.pieces.iter().any(|p| p.name == "operator" && p.value.as_deref() == Some(operator)) {
            rest.attribute("operator");
        }
        Some(format!("{what} \"{}\"", rest.attribute("text")?))
    };
    Some(match of.as_str() {
        "cellIs" => {
            let operator = rest.attribute("operator")?;
            format!("셀 값 {}", rest.compared(&operator)?)
        }
        "expression" => format!("수식 ={}", rest.formulas.next()?),
        "containsText" => text(rest, "containsText", "다음 텍스트 포함")?,
        "notContainsText" => text(rest, "notContains", "다음 텍스트 포함하지 않음")?,
        "beginsWith" => text(rest, "beginsWith", "다음 텍스트로 시작")?,
        "endsWith" => text(rest, "endsWith", "다음 텍스트로 끝남")?,
        "containsBlanks" => "빈 셀".to_owned(),
        "notContainsBlanks" => "비어 있지 않은 셀".to_owned(),
        "containsErrors" => "오류가 있는 셀".to_owned(),
        "notContainsErrors" => "오류가 없는 셀".to_owned(),
        "duplicateValues" => "중복 값".to_owned(),
        "uniqueValues" => "고유 값".to_owned(),
        "top10" => {
            let end = if rest.attribute("bottom").is_some() { "하위" } else { "상위" };
            let unit = if rest.attribute("percent").is_some() { "%" } else { "개" };
            format!("{end} {}{unit}", rest.attribute("rank")?)
        }
        "aboveAverage" => {
            let or_equal = rest.attribute("equalAverage").is_some();
            let side = match (rest.attribute("aboveAverage").is_none(), or_equal) {
                (true, false) => "평균 초과",
                (true, true) => "평균 이상",
                (false, false) => "평균 미만",
                (false, true) => "평균 이하",
            };
            let deviations = rest.attribute("stdDev").map(|n| format!(" (표준 편차 {n})"));
            format!("{side}{}", deviations.unwrap_or_default())
        }
        "timePeriod" => {
            let period = rest.attribute("timePeriod")?;
            let periods = [
                ("yesterday", "어제"),
                ("today", "오늘"),
                ("tomorrow", "내일"),
                ("last7Days", "지난 7일"),
                ("lastWeek", "지난 주"),
                ("thisWeek", "이번 주"),
                ("nextWeek", "다음 주"),
                ("lastMonth", "지난 달"),
                ("thisMonth", "이번 달"),
                ("nextMonth", "다음 달"),
            ];
            format!("날짜 {}", find(&periods, &period)?)
        }
        "colorScale" | "dataBar" | "iconSet" if rest.pieces.iter().any(|p| p.name == of) => String::new(),
        _ => return None,
    })
}

/// A color scale, a data bar, or an icon set, with its thresholds.
fn scale<'a>(element: Piece<'a>, formulas: &mut impl Iterator<Item = &'a str>) -> Option<String> {
    let Piece { name, mut inside, .. } = element;
    let mut what = match name {
        "colorScale" => "색조".to_owned(),
        "dataBar" => "데이터 막대".to_owned(),
        // The set it has when it names none.
        "iconSet" => {
            let set = attribute(&mut inside, "iconSet");
            format!("아이콘 집합 {}", set.as_deref().unwrap_or("3TrafficLights1"))
        }
        _ => return None,
    };
    let (mut thresholds, mut colors, mut flags) = (Vec::new(), Vec::new(), Vec::new());
    for piece in inside {
        match piece.name {
            _ if piece.value.is_some() => flags.push(flag(&piece)),
            "cfvo" => thresholds.push(threshold(piece.inside, formulas)?),
            "cfIcon" => {
                let mut of = piece.inside;
                let (set, id) = (attribute(&mut of, "iconSet")?, attribute(&mut of, "iconId")?);
                flags.push(of.is_empty().then(|| format!("아이콘 {set} {id}"))?);
            }
            color => {
                let color = find(BAR_COLORS, color)?;
                colors.push((color, color_of(piece.inside)?));
            }
        }
    }
    if name == "colorScale" && thresholds.len() == colors.len() {
        // Each threshold has its color.
        let points = thresholds.iter().zip(&colors).map(|(at, (_, color))| format!("{at} {color}"));
        what = format!("{what} {}", points.collect::<Vec<_>>().join(" ~ "));
    } else {
        let between = if name == "dataBar" { " ~ " } else { ", " };
        if !thresholds.is_empty() {
            what = format!("{what} {}", thresholds.join(between));
        }
        flags.splice(0..0, colors.iter().map(|(what, color)| format!("{what} {color}")));
    }
    flags.insert(0, what);
    Some(flags.join(", "))
}

/// `cfvo(type=num,val=formula)`, whose formula is the next of the rule's.
fn threshold<'a>(mut of: Vec<Piece<'a>>, formulas: &mut impl Iterator<Item = &'a str>) -> Option<String> {
    let kind = match attribute(&mut of, "type")?.as_str() {
        "min" => "최소값",
        "max" => "최대값",
        "autoMin" => "자동 최소값",
        "autoMax" => "자동 최대값",
        "num" => "숫자",
        "percent" => "백분율",
        "percentile" => "백분위수",
        "formula" => "수식",
        _ => return None,
    };
    let value = match attribute(&mut of, "val") {
        Some(value) if value == "formula" => format!(" ={}", formulas.next()?),
        Some(value) => format!(" {value}"),
        None => String::new(),
    };
    // At the threshold itself, or only past it.
    let past = if attribute(&mut of, "gte").is_some() { " 초과" } else { "" };
    of.is_empty().then(|| format!("{kind}{value}{past}"))
}

/// `color(rgb=FF638EC6)`, as a format's color would be written.
fn color_of(mut of: Vec<Piece<'_>>) -> Option<String> {
    let tint = attribute(&mut of, "tint").map_or_else(String::new, |tint| format!(" tint {tint}"));
    let [Piece { name, value: Some(value), .. }] = &of[..] else { return None };
    if *name == "auto" { Some("자동".to_owned()) } else { color(&format!("{name}:{value}{tint}")) }
}

#[cfg(test)]
mod tests {
    use super::{NAMES, reworded, said};
    use crate::diff::{Change, Kind, Property, Status};

    #[test]
    fn a_rule_reads_as_excels_dialogs_put_it() {
        use Kind::{ConditionalFormat, Validation};
        for (kind, text, korean) in [
            (
                Validation,
                r#"allowBlank=1; showErrorMessage=1; type=list; formula="정상,담보""#,
                "목록 \"정상,담보\"\n공백 무시, 오류 메시지 표시",
            ),
            (Validation, "type=list; formula=코드!$A$2:$A$9", "목록 =코드!$A$2:$A$9"),
            (Validation, "type=whole; formula=1; formula=B$2*2", "정수 1 ~ B$2*2"),
            (Validation, "operator=notBetween; type=decimal; formula=0; formula=1", "소수점 0 ~ 1 제외"),
            (Validation, "operator=lessThanOrEqual; type=textLength; formula=20", "텍스트 길이 <= 20"),
            (Validation, "type=custom; formula=ISNUMBER(A1)", "수식 =ISNUMBER(A1)"),
            // An item, and a sheet's name, may hold what parts two formulas.
            (Validation, r#"type=list; formula="a; formula=b,c""#, r#"목록 "a; formula=b,c""#),
            (Validation, r#"type=whole; formula='4"; formula=1'!A1; formula=9"#, r#"정수 '4"; formula=1'!A1 ~ 9"#),
            (Validation, r#"type=whole; formula="1; formula=2"#, r#"정수 "1 ~ 2"#),
            (Validation, "prompt=\"금액을\\n\\\"원\\\"으로\"", "모든 값\n설명 메시지 \"금액을\n\"원\"으로\""),
            (
                Validation,
                "errorStyle=warning; errorTitle=확인; futureThing=3; type=time; formula=0.5; formula=0.75",
                "시간 0.5 ~ 0.75\n오류 메시지 제목 \"확인\"\n오류 스타일 경고, futureThing=3",
            ),
            (
                ConditionalFormat,
                "operator=greaterThan; style=font.bold yes, fill.bg rgb:FFFFC7CE; type=cellIs; formula=0.2",
                "셀 값 > 0.2\n서식 굵게, 채우기 배경색 #FFC7CE",
            ),
            (
                ConditionalFormat,
                "stopIfTrue=1; style=numberFormat \"#,##0;[Red]-#,##0\", font.italic no, font.color theme:1 tint 0.4; type=expression; formula=$B2>#REF!",
                "수식 =$B2>#REF!\n서식 표시 형식 #,##0;[Red]-#,##0, 기울임꼴 아님, 글꼴 색 테마 색 1 (밝기 0.4)\nTrue일 경우 중지",
            ),
            (
                ConditionalFormat,
                "operator=containsText; text=미수; type=containsText; formula=NOT(ISERROR(SEARCH(\"미수\",A1)))",
                "다음 텍스트 포함 \"미수\"\n수식 =NOT(ISERROR(SEARCH(\"미수\",A1)))",
            ),
            // A font and a number format may be called anything.
            (
                ConditionalFormat,
                "style=numberFormat yes, font.name no, font.bold no, border.top thin none; type=duplicateValues",
                "중복 값\n서식 표시 형식 yes, 글꼴 no, 굵게 아님, 위쪽 테두리 가는 선",
            ),
            (
                ConditionalFormat,
                r##"style=numberFormat "#,##0\"; \"0"; type=duplicateValues"##,
                "중복 값\n서식 표시 형식 #,##0\"; \"0",
            ),
            (
                ConditionalFormat,
                "style=fill.pattern gradient:linear, fill.gradient \"degree 45: 0 auto, 1 rgb:FF00FF00\"; type=uniqueValues",
                "고유 값\n서식 채우기 무늬 선형 그라데이션, 그라데이션 각도 45: 0 자동, 1 #00FF00",
            ),
            (ConditionalFormat, "bottom=1; percent=1; rank=10; type=top10", "하위 10%"),
            (ConditionalFormat, "aboveAverage=0; stdDev=1; type=aboveAverage", "평균 미만 (표준 편차 1)"),
            (ConditionalFormat, "timePeriod=lastMonth; type=timePeriod; formula=A1>0", "날짜 지난 달\n수식 =A1>0"),
            (
                ConditionalFormat,
                "type=colorScale; colorScale{cfvo(type=min){}cfvo(type=percentile,val=50){}cfvo(type=max){}color(rgb=FFF8696B){}color(rgb=FFFFEB84){}color(theme=4,tint=0.4){}}",
                "색조 최소값 #F8696B ~ 백분위수 50 #FFEB84 ~ 최대값 테마 색 4 (밝기 0.4)",
            ),
            (
                ConditionalFormat,
                "type=dataBar; dataBar{cfvo(type=min){}cfvo(type=num,val=formula){}color(rgb=FF638EC6){}}; dataBar(border=1,maxLength=100){borderColor(auto=1){}}; formula=$C$5",
                "데이터 막대 최소값 ~ 숫자 =$C$5, 색 #638EC6\n데이터 막대, 테두리 색 자동, 테두리, 최대 길이 100",
            ),
            (
                ConditionalFormat,
                "type=iconSet; iconSet(reverse=1){cfvo(type=percent,val=0){}cfvo(gte=0,type=percent,val=33){}}",
                "아이콘 집합 3TrafficLights1 백분율 0, 백분율 33 초과, 아이콘 순서 거꾸로",
            ),
        ] {
            assert_eq!(said(kind, "rule", text), korean, "{text}");
        }
        // What this cannot read to its end stays as it is.
        for text in [
            "type=somethingNew; formula=1",
            "type=dataBar; dataBar{futureColor(rgb=FF638EC6){}}",
            "type=cellIs; formula=1",
            "type=expression; style=missing dxf 7; formula=1",
            "prompt=\"cut… (이하 생략, 모두 3000바이트); type=list",
        ] {
            assert_eq!(said(ConditionalFormat, "rule", text), text);
        }
    }

    #[test]
    fn what_a_property_says_reads_in_korean() {
        for (kind, name, text, korean) in [
            (Kind::Format, "font.bold", "yes", "예"),
            (Kind::Column, "style.fill.fg", "rgb:FFFFFF00", "#FFFF00"),
            (Kind::Format, "fill.fg", "rgb:00FFFF00", "#FFFF00"),
            (Kind::Format, "border.top", "thin indexed:64", "가는 선 색 번호 64"),
            (Kind::Format, "border.top", "double auto", "이중 실선 자동"),
            (Kind::Format, "border.left", "thin none", "가는 선"),
            (Kind::Format, "border.left", "none", "없음"),
            (Kind::Format, "alignment.vertical", "none", "아래쪽"),
            (Kind::Row, "style.alignment.horizontal", "none", "일반"),
            (Kind::Format, "fill.pattern", "gray125", "12.5% 회색"),
            (Kind::Format, "fill.pattern", "gradient:path", "사각형 그라데이션"),
            (Kind::Format, "fill.gradient", "0 rgb:FFFFFFFF, 1 theme:4 tint 0.4", "0 #FFFFFF, 1 테마 색 4 (밝기 0.4)"),
            (Kind::Format, "fill.gradient", "left 0.5, top 0.5: 0 auto, 1 none", "왼쪽 0.5, 위쪽 0.5: 0 자동, 1 없음"),
            (Kind::Format, "fill.gradient", "none", "없음"),
            (Kind::Format, "numberFormat", "none", "없음"),
            // A cell style may be called anything.
            (Kind::Format, "style", "center", "center"),
            (Kind::Format, "font.size", "11", "11"),
            (
                Kind::Format,
                "text.runs",
                "1-4 font.bold yes; 6-9 font.name A, B, font.size 9",
                "1 ~ 4번째 글자: 굵게\n6 ~ 9번째 글자: 글꼴 A, B, 글꼴 크기 9",
            ),
            (Kind::Format, "text.runs", "none", "없음"),
            (
                Kind::Table,
                "style",
                "TableStyleMedium2, first column, row stripes",
                "TableStyleMedium2, 첫째 열, 줄무늬 행",
            ),
            (Kind::Table, "columns", "수량 (total: sum), 금액 = B2*3", "수량 (요약: 합계), 금액 = B2*3"),
            (Kind::Table, "range", "A1:D5 (gone)", "A1:D5 (남은 셀 없음)"),
            (Kind::Sheet, "protection", "on, allowing sort, autoFilter", "켜짐 (허용: 정렬, 자동 필터 사용)"),
            (Kind::Sheet, "protection", "on", "켜짐"),
            (Kind::Sheet, "protection", "none", "없음"),
            (Kind::Sheet, "visibility", "veryhidden", "숨김(VBA로만 표시)"),
            // The author's own words are no words of ours.
            (Kind::Comment, "text", "none", "none"),
            (Kind::Comment, "author", "center", "center"),
            (
                Kind::Hyperlink,
                "rule",
                "https://example.com/a… (cut here, 3000 bytes in all) (the two differ further on)",
                "https://example.com/a… (이하 생략, 모두 3000바이트) (생략한 뒤쪽이 서로 다름)",
            ),
        ] {
            assert_eq!(said(kind, name, text), korean, "{name} {text}");
        }
    }

    #[test]
    fn two_texts_that_differ_never_read_the_same() {
        let change = Change {
            id: String::new(),
            kind: Kind::ConditionalFormat,
            status: Status::Changed,
            base: None,
            other: None,
            delta: None,
            computed: false,
            expected: None,
            properties: Vec::new(),
        };
        let shown = |base: &str, other: &str| {
            // The other property is said in Korean whatever this one says.
            let properties = vec![Property::new("font.color", base, other), Property::new("font.bold", "yes", "no")];
            let said = reworded(&Change { kind: Kind::Format, properties, ..change.clone() }).into_owned();
            assert_eq!((&*said.properties[1].base, &*said.properties[1].other), ("예", "아니요"));
            [said.properties[0].base.to_string(), said.properties[0].other.to_string()]
        };
        assert_eq!(shown("rgb:FFFF0000", "rgb:00FFC7CE"), ["#FF0000", "#FFC7CE"]);
        assert_eq!(shown("rgb:FFFF0000", "rgb:00FF0000"), ["rgb:FFFF0000", "rgb:00FF0000"]);

        // Nor what a rule should say and what it says.
        let rule = |color: &str| format!("style=font.color {color}; type=duplicateValues");
        let expected = |was: &str, now: &str, should: &str| {
            let (expected, properties) = (Some(rule(should)), vec![Property::new("rule", rule(was), rule(now))]);
            reworded(&Change { expected, properties, ..change.clone() }).into_owned().expected.unwrap()
        };
        assert_eq!(expected("theme:1", "theme:2", "theme:3"), "중복 값\n서식 글꼴 색 테마 색 3");
        assert_eq!(expected("theme:1", "rgb:FFFF0000", "rgb:00FF0000"), rule("rgb:00FF0000"));
    }

    #[test]
    fn no_property_has_two_names() {
        let mut names: Vec<_> = NAMES.iter().map(|(name, _)| name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), NAMES.len());
    }
}
