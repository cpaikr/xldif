//! A small pull parser over `quick-xml` for Office Open XML parts.
//!
//! It yields namespace-agnostic local names (generators differ in prefixes:
//! `<c>` and `<x:c>` are the same element), resolves entity and character
//! references in text and attributes, and caps nesting depth so hostile
//! input fails instead of exhausting the stack of a recursive consumer. A
//! part that ends early, or that holds more than one root element, is an
//! error and never a smaller document.

use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesStart, Event as QEvent};
use std::fmt::Write as _;

use quick_xml::{Reader, XmlVersion};

use crate::{Error, ErrorCode};

/// Deeper nesting than any part needs. Tables, text boxes, and groups of
/// shapes nest, but not this far.
pub const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// Local name, without any namespace prefix.
    pub name: String,
    /// Unescaped.
    pub value: String,
    /// Written with a namespace prefix.
    pub prefixed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Local name, without any namespace prefix.
    pub name: String,
    /// In document order, without the declarations of namespaces: those say how
    /// names are written, and nothing of the element.
    pub attrs: Vec<Attribute>,
}

impl Element {
    fn find(&self, wanted: impl Fn(&Attribute) -> bool) -> Option<&str> {
        self.attrs.iter().find(|a| wanted(a)).map(|a| a.value.as_str())
    }

    /// The first attribute called `name`, with a prefix or without one.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.find(|a| a.name == name)
    }

    /// The attribute `name` without a prefix. An element may have both:
    /// `<p:sldId id="256" r:id="rId2"/>`.
    pub fn plain_attr(&self, name: &str) -> Option<&str> {
        self.find(|a| a.name == name && !a.prefixed)
    }

    /// The attribute `name` with a prefix, such as `r:id`.
    pub fn prefixed_attr(&self, name: &str) -> Option<&str> {
        self.find(|a| a.name == name && a.prefixed)
    }

    /// Each attribute but those called one of `skip`, as `name=value`, in
    /// alphabetical order. A value that could be read as anything but one
    /// value is quoted, so two elements that differ never read alike.
    pub fn describe_attrs(&self, skip: &[&str]) -> Vec<String> {
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '#' | '%');
        let described = |Attribute { name, value, .. }: &Attribute| match value.as_str() {
            v if !v.is_empty() && v.chars().all(plain) => format!("{name}={v}"),
            v => format!("{name}={v:?}"),
        };
        let mut out: Vec<String> =
            self.attrs.iter().filter(|a| !skip.contains(&a.name.as_str())).map(described).collect();
        out.sort();
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// An opening tag. A self-closing tag yields `Start` then `End`.
    Start(Element),
    End(String),
    /// Character data with references resolved. Adjacent pieces may arrive
    /// as several events.
    Text(String),
    Eof,
}

/// Clone it to read an element twice.
#[derive(Clone)]
pub struct Parser<'a> {
    reader: Reader<&'a [u8]>,
    part: &'a str,
    depth: usize,
    /// The `End` owed for a self-closing tag.
    pending_end: Option<String>,
    /// The root element was opened.
    seen_root: bool,
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_owned()
}

impl<'a> Parser<'a> {
    /// `part` names the archive member in error messages.
    pub fn new(text: &'a str, part: &'a str) -> Self {
        let mut reader = Reader::from_str(text);
        reader.config_mut().trim_text(false);
        Self { reader, part, depth: 0, pending_end: None, seen_root: false }
    }

    fn error(&self, detail: impl std::fmt::Display) -> Error {
        Error::new(ErrorCode::InvalidXml, format!("{} is not well-formed XML: {detail}", self.part))
    }

    fn element(&self, start: &BytesStart<'_>) -> Result<Element, Error> {
        let mut attrs = Vec::new();
        for attr in start.attributes() {
            let attr = attr.map_err(|e| self.error(e))?;
            let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(|e| self.error(e))?.into_owned();
            let key: &str = attr.key.as_ref();
            if key != "xmlns" && !key.starts_with("xmlns:") {
                attrs.push(Attribute { name: local(key), value, prefixed: key.contains(':') });
            }
        }
        Ok(Element { name: local(start.name().as_ref()), attrs })
    }

    /// Counts an element that opens. At the top level only one may.
    fn open(&mut self) -> Result<(), Error> {
        if self.depth == 0 && std::mem::replace(&mut self.seen_root, true) {
            return Err(self.error("more than one root element"));
        }
        self.depth += 1;
        Ok(())
    }

    /// The root element, which must be one of `names`. A reader that looks
    /// for the elements it knows finds none in an empty part or in one of
    /// another kind, and would take that for a part with nothing in it.
    pub fn root(&mut self, names: &[&str]) -> Result<Element, Error> {
        let part = self.part;
        let invalid = |detail: String| Err(Error::new(ErrorCode::InvalidXml, format!("{part} {detail}")));
        loop {
            match self.next()? {
                Event::Start(e) if names.contains(&e.name.as_str()) => return Ok(e),
                Event::Start(e) => return invalid(format!("holds <{}>, not <{}>", e.name, names.join("> or <"))),
                Event::Eof => return invalid("is empty".to_owned()),
                Event::Text(_) | Event::End(_) => {}
            }
        }
    }

    /// The next event, for ever [`Event::Eof`] after the last: there is
    /// always one, so this is no iterator.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Event, Error> {
        if let Some(name) = self.pending_end.take() {
            self.depth -= 1;
            return Ok(Event::End(name));
        }
        loop {
            let event = self.reader.read_event().map_err(|e| self.error(e))?;
            return Ok(match event {
                QEvent::Start(start) => {
                    self.open()?;
                    if self.depth > MAX_DEPTH {
                        return Err(Error::new(
                            ErrorCode::InvalidArchive,
                            format!("{} nests deeper than {MAX_DEPTH} elements", self.part),
                        ));
                    }
                    Event::Start(self.element(&start)?)
                }
                QEvent::Empty(start) => {
                    self.open()?;
                    let element = self.element(&start)?;
                    self.pending_end = Some(element.name.clone());
                    Event::Start(element)
                }
                QEvent::End(end) => {
                    self.depth = self.depth.saturating_sub(1);
                    Event::End(local(end.name().as_ref()))
                }
                QEvent::Text(text) => Event::Text(text.xml10_content().into_owned()),
                QEvent::CData(data) => Event::Text(data.xml10_content().into_owned()),
                QEvent::GeneralRef(reference) => {
                    if let Some(ch) = reference.resolve_char_ref().map_err(|e| self.error(e))? {
                        Event::Text(ch.to_string())
                    } else {
                        let name: &str = &reference;
                        let resolved =
                            resolve_xml_entity(name).ok_or_else(|| self.error(format!("unknown entity &{name};")))?;
                        Event::Text(resolved.to_owned())
                    }
                }
                // A truncated part must not read as a complete, smaller one.
                QEvent::Eof if self.depth > 0 => return Err(self.error("the part ends inside an open element")),
                QEvent::Eof => Event::Eof,
                // Declarations, comments, processing instructions, doctypes.
                _ => continue,
            });
        }
    }

    /// Text up to the end of the element just started, skipping any child
    /// elements whose local name is in `skip` (with everything inside them)
    /// and collecting text from all others.
    pub fn text_until_end(&mut self, skip: &[&str]) -> Result<String, Error> {
        let mut out = String::new();
        let mut depth = 1usize;
        let mut skipping: Option<usize> = None;
        loop {
            match self.next()? {
                Event::Start(e) => {
                    depth += 1;
                    if skipping.is_none() && skip.contains(&e.name.as_str()) {
                        skipping = Some(depth);
                    }
                }
                Event::End(_) => {
                    if skipping == Some(depth) {
                        skipping = None;
                    }
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
                Event::Text(t) => {
                    if skipping.is_none() {
                        out.push_str(&t);
                    }
                }
                Event::Eof => return Err(self.error("unexpected end of part")),
            }
        }
    }

    /// The text inside `wanted` elements up to the end of the element just
    /// started, skipping any element named in `skip` with everything inside
    /// it. Text outside `wanted` (indentation between elements) is dropped.
    pub fn text_of(&mut self, wanted: &str, skip: &[&str]) -> Result<String, Error> {
        let mut out = String::new();
        let mut depth = 1usize;
        let mut skipping: Option<usize> = None;
        let mut inside: Option<usize> = None;
        loop {
            match self.next()? {
                Event::Start(e) => {
                    depth += 1;
                    if skipping.is_none() && skip.contains(&e.name.as_str()) {
                        skipping = Some(depth);
                    } else if skipping.is_none() && inside.is_none() && e.name == wanted {
                        inside = Some(depth);
                    }
                }
                Event::End(_) => {
                    if skipping == Some(depth) {
                        skipping = None;
                    }
                    if inside == Some(depth) {
                        inside = None;
                    }
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
                Event::Text(t) => {
                    if skipping.is_none() && inside.is_some() {
                        out.push_str(&t);
                    }
                }
                Event::Eof => return Err(self.error("unexpected end of part")),
            }
        }
    }

    /// A canonical description of the rest of the element just started:
    /// each child as `name(attr=value,…){…}` (see
    /// [`Element::describe_attrs`]), and text trimmed. Two elements written
    /// the same way, whatever their attribute order or whitespace, describe
    /// the same.
    pub fn describe_rest(&mut self) -> Result<String, Error> {
        let mut out = String::new();
        let mut depth = 1usize;
        loop {
            match self.next()? {
                Event::Start(e) => {
                    depth += 1;
                    let attrs = e.describe_attrs(&[]);
                    out.push_str(&e.name);
                    if !attrs.is_empty() {
                        out.push('(');
                        out.push_str(&attrs.join(","));
                        out.push(')');
                    }
                    out.push('{');
                }
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                    out.push('}');
                }
                Event::Text(t) => {
                    let t = t.trim();
                    if !t.is_empty() {
                        let _ = write!(out, "{t:?}");
                    }
                }
                Event::Eof => return Err(self.error("unexpected end of part")),
            }
        }
    }

    /// Skips the rest of the element just started.
    pub fn skip_element(&mut self) -> Result<(), Error> {
        let mut depth = 1usize;
        loop {
            match self.next()? {
                Event::Start(_) => depth += 1,
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(self.error("unexpected end of part")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, Parser};
    use crate::ErrorCode;

    fn events(xml: &str) -> Vec<Event> {
        let mut p = Parser::new(xml, "test.xml");
        let mut out = Vec::new();
        loop {
            let e = p.next().unwrap();
            if e == Event::Eof {
                return out;
            }
            out.push(e);
        }
    }

    #[test]
    fn prefixes_are_dropped_and_empty_tags_close() {
        let ev = events(r#"<x:c r="A1" x:t="s"/>"#);
        let Event::Start(e) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!(e.name, "c");
        assert_eq!(e.attr("t"), Some("s"));
        assert_eq!(ev[1], Event::End("c".into()));
    }

    #[test]
    fn an_attribute_may_be_asked_for_by_its_prefix() {
        let ev = events(r#"<p:sldId r:id="rId2" id="256"/>"#);
        let Event::Start(e) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!(
            (e.attr("id"), e.plain_attr("id"), e.prefixed_attr("id")),
            (Some("rId2"), Some("256"), Some("rId2"))
        );
        assert_eq!((e.plain_attr("name"), e.prefixed_attr("name")), (None, None));
    }

    #[test]
    fn a_declared_namespace_is_no_attribute() {
        let ev = events(r#"<x:c xmlns="urn:a" xmlns:id="urn:b" id="1" xmlnsx="2"/>"#);
        let Event::Start(e) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!(e.attr("id"), Some("1"));
        assert_eq!(e.describe_attrs(&[]), ["id=1", "xmlnsx=2"]);
    }

    #[test]
    fn a_part_must_have_the_root_asked_for() {
        let root = |xml: &str| Parser::new(xml, "t.xml").root(&["sst", "styleSheet"]).map_err(|e| (e.code, e.message));
        let declared = "<?xml version=\"1.0\"?>\n<!-- by hand -->\n<x:sst count=\"1\"><si/></x:sst>";
        assert_eq!(root(declared).unwrap().attr("count"), Some("1"));
        assert_eq!(root("<styleSheet/>").unwrap().name, "styleSheet");
        for (bad, message) in [
            ("", "t.xml is empty"),
            (" \n", "t.xml is empty"),
            ("<html><sst/></html>", "t.xml holds <html>, not <sst> or <styleSheet>"),
        ] {
            assert_eq!(root(bad).unwrap_err(), (ErrorCode::InvalidXml, message.to_owned()));
        }
    }

    #[test]
    fn a_second_root_element_is_malformed() {
        for xml in [r#"<Types/><Types><Override PartName="/x"/></Types>"#, "<a></a><b/>", "<a/><a/>"] {
            let mut p = Parser::new(xml, "t.xml");
            assert!(matches!(p.next(), Ok(Event::Start(_))));
            assert!(matches!(p.next(), Ok(Event::End(_))));
            assert_eq!(p.next().unwrap_err().code, ErrorCode::InvalidXml, "{xml}");
        }
    }

    #[test]
    fn a_description_reads_as_only_one_element() {
        let describe = |xml: &str| {
            let mut p = Parser::new(xml, "t.xml");
            p.next().unwrap();
            p.describe_rest().unwrap()
        };
        let ordered = describe(r#"<r><x a="1" b="Pick one"> t </x></r>"#);
        assert_eq!(ordered, r#"x(a=1,b="Pick one"){"t"}"#);
        assert_eq!(describe(r#"<r> <x b="Pick one" a="1">t</x></r>"#), ordered);
        // Each of these holds the text of the element with two attributes.
        for one in [r#"<x a="1,b=2"/>"#, r#"<x a='1",b="2'/>"#, r#"<x a="1" b="2"/><x/>"#] {
            assert_ne!(describe(&format!("<r>{one}</r>")), describe(r#"<r><x a="1" b="2"/></r>"#), "{one}");
        }
        assert_eq!(describe(r#"<r><x a=""/></r>"#), r#"x(a=""){}"#);
    }

    #[test]
    fn references_resolve_in_text_and_attributes() {
        let mut p = Parser::new(r#"<t a="&lt;&#x41;">x &amp; y&#66;</t>"#, "test.xml");
        let Event::Start(e) = p.next().unwrap() else { panic!() };
        assert_eq!(e.attr("a"), Some("<A"));
        assert_eq!(p.text_until_end(&[]).unwrap(), "x & yB");
    }

    #[test]
    fn skipped_children_drop_their_text() {
        let mut p = Parser::new("<si><r><t>a</t></r><rPh><t>b</t></rPh><t>c</t></si>", "test.xml");
        p.next().unwrap();
        assert_eq!(p.text_until_end(&["rPh"]).unwrap(), "ac");
    }

    #[test]
    fn text_of_keeps_only_wanted_elements() {
        let xml = "<si>\n  <r>\n    <t>rich </t>\n  </r>\n  <r><t>text</t></r>\n  <rPh><t>yomi</t></rPh>\n</si>";
        let mut p = Parser::new(xml, "test.xml");
        p.next().unwrap();
        assert_eq!(p.text_of("t", &["rPh"]).unwrap(), "rich text");
    }

    #[test]
    fn a_truncated_part_is_an_error() {
        let mut p = Parser::new("<worksheet><sheetData><row r=\"1\"><c><v>1</v></c>", "cut.xml");
        let err = loop {
            match p.next() {
                Ok(Event::Eof) => panic!("truncation accepted"),
                Ok(_) => {}
                Err(e) => break e,
            }
        };
        assert_eq!(err.code, ErrorCode::InvalidXml);
    }

    #[test]
    fn depth_is_capped() {
        let xml = "<a>".repeat(super::MAX_DEPTH + 1);
        let mut p = Parser::new(&xml, "deep.xml");
        let err = loop {
            match p.next() {
                Ok(Event::Eof) => panic!("no error"),
                Ok(_) => {}
                Err(e) => break e,
            }
        };
        assert_eq!(err.code, ErrorCode::InvalidArchive);
    }
}
