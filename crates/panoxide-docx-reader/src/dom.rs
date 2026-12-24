//! A small XML tree that borrows from the source text.
//!
//! Pandoc finds elements by prefix: `w:p` matches when the element's
//! namespace is the one the root element binds to `w`. [`Ns`] is that
//! comparison done once, while parsing. (`panoxide_core::xml` copies every
//! name and value and knows prefixes only, so it serves neither purpose here.)

use quick_xml::events::attributes::Attributes;
use quick_xml::events::{BytesRef, Event};
use quick_xml::Reader;
use std::borrow::Cow;

/// Deeper nesting is rejected so that recursive passes cannot exhaust the stack.
const MAX_DEPTH: usize = 256;

macro_rules! namespaces {
    ($($id:ident = $prefix:literal),* $(,)?) => {
        /// The conventional prefix an element or attribute belongs to.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Ns { $($id,)* None, Other }
        impl Ns {
            const ALL: &'static [Ns] = &[$(Ns::$id),*];
            pub fn prefix(self) -> &'static str {
                match self { $(Ns::$id => $prefix,)* Ns::None | Ns::Other => "" }
            }
            fn from_prefix(p: &str) -> Option<Ns> {
                match p { $($prefix => Some(Ns::$id),)* _ => None }
            }
        }
    };
}

namespaces!(
    A = "a",
    Asvg = "asvg",
    M = "m",
    Mc = "mc",
    O = "o",
    Pic = "pic",
    R = "r",
    V = "v",
    W = "w",
    W14 = "w14",
    Wp = "wp",
);

#[derive(Debug)]
pub struct Attr<'a> {
    pub ns: Ns,
    pub name: &'a str,
    pub value: Cow<'a, str>,
}

#[derive(Debug)]
pub enum Node<'a> {
    Elem(Elem<'a>),
    Text(Cow<'a, str>),
}

#[derive(Debug)]
pub struct Elem<'a> {
    pub ns: Ns,
    pub name: &'a str,
    pub attrs: Vec<Attr<'a>>,
    pub nodes: Vec<Node<'a>>,
}

impl<'a> Elem<'a> {
    pub fn is(&self, ns: Ns, name: &str) -> bool {
        self.name == name && self.ns == ns
    }

    pub fn attr(&self, ns: Ns, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.name == name && a.ns == ns).map(|a| &*a.value)
    }

    /// The `w:val` attribute.
    pub fn val(&self) -> Option<&str> {
        self.attr(Ns::W, "val")
    }

    pub fn children(&self) -> impl DoubleEndedIterator<Item = &Elem<'a>> {
        self.nodes.iter().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, ns: Ns, name: &str) -> Option<&Elem<'a>> {
        self.children().find(|e| e.is(ns, name))
    }

    /// The first element named `name` among the descendants, in document order.
    pub fn descendant(&self, ns: Ns, name: &str) -> Option<&Elem<'a>> {
        self.children().find_map(|e| if e.is(ns, name) { Some(e) } else { e.descendant(ns, name) })
    }

    /// The only child element, if there is exactly one.
    pub fn only_child(&self) -> Option<&Elem<'a>> {
        let mut it = self.children();
        it.next().filter(|_| it.next().is_none())
    }

    pub fn text(&self) -> String {
        let mut s = String::new();
        self.collect_text(&mut s);
        s
    }

    fn collect_text(&self, out: &mut String) {
        for n in &self.nodes {
            match n {
                Node::Text(t) => out.push_str(t),
                Node::Elem(e) => e.collect_text(out),
            }
        }
    }

    /// Writes the element with conventional prefixes.
    pub fn write_xml(&self, out: &mut String) {
        use panoxide_core::util::escape_xml;
        let name = |ns: Ns, n: &str, out: &mut String| {
            if !ns.prefix().is_empty() {
                out.push_str(ns.prefix());
                out.push(':');
            }
            out.push_str(n);
        };
        out.push('<');
        name(self.ns, self.name, out);
        for a in self.attrs.iter().filter(|a| a.ns != Ns::Other) {
            out.push(' ');
            name(a.ns, a.name, out);
            out.push_str("=\"");
            out.push_str(&escape_xml(&a.value, true));
            out.push('"');
        }
        out.push('>');
        for n in &self.nodes {
            match n {
                Node::Text(t) => out.push_str(&escape_xml(t, false)),
                Node::Elem(e) => e.write_xml(out),
            }
        }
        out.push_str("</");
        name(self.ns, self.name, out);
        out.push('>');
    }
}

/// Decodes a package part, honouring a UTF-16 byte order mark.
pub fn decode(bytes: Vec<u8>) -> String {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks(2).filter_map(|c| c.try_into().ok()).map(unit).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes[..] {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    }
}

/// Parses a document; `None` when it is not well-formed.
pub fn parse(src: &str) -> Option<Elem<'_>> {
    let src = src.trim_start_matches('\u{FEFF}').trim_start();
    let mut reader = Reader::from_str(src);
    let mut scope = Scope::default();
    let mut open: Vec<(Elem, usize)> = Vec::new();
    loop {
        let done = match reader.read_event().ok()? {
            Event::Start(e) => {
                let mark = scope.bindings.len();
                let end = reader.buffer_position() as usize - 1;
                let elem = scope.element(&src[end - e.len()..end], open.is_empty())?;
                if open.len() == MAX_DEPTH {
                    return None;
                }
                open.push((elem, mark));
                None
            }
            Event::Empty(e) => {
                let mark = scope.bindings.len();
                let end = reader.buffer_position() as usize - 2;
                let elem = scope.element(&src[end - e.len()..end], open.is_empty())?;
                scope.bindings.truncate(mark);
                Some(elem)
            }
            Event::End(_) => {
                let (elem, mark) = open.pop()?;
                scope.bindings.truncate(mark);
                Some(elem)
            }
            Event::Text(t) => {
                push_text(&mut open, normalize_eol(t.into_inner()));
                None
            }
            Event::CData(t) => {
                push_text(&mut open, normalize_eol(t.into_inner()));
                None
            }
            Event::GeneralRef(r) => {
                push_text(&mut open, resolve(&r)?);
                None
            }
            Event::Eof => return None,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => None,
        };
        if let Some(elem) = done {
            match open.last_mut() {
                Some((parent, _)) => parent.nodes.push(Node::Elem(elem)),
                None => return Some(elem),
            }
        }
    }
}

fn push_text<'a>(open: &mut [(Elem<'a>, usize)], text: Cow<'a, str>) {
    let Some((parent, _)) = open.last_mut() else { return };
    // Whitespace between elements never matters in these formats, except in runs' text.
    if parent.name != "t" && text.trim().is_empty() && !matches!(parent.name, "instrText" | "delText") {
        return;
    }
    parent.nodes.push(Node::Text(text));
}

fn normalize_eol(s: Cow<'_, str>) -> Cow<'_, str> {
    if s.contains('\r') {
        Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        s
    }
}

fn resolve(r: &BytesRef<'_>) -> Option<Cow<'static, str>> {
    if let Some(c) = r.resolve_char_ref().ok()? {
        return Some(Cow::Owned(c.to_string()));
    }
    quick_xml::escape::resolve_predefined_entity(r).map(Cow::Borrowed)
}

/// Namespace declarations in force.
#[derive(Default)]
struct Scope<'a> {
    bindings: Vec<(&'a str, Cow<'a, str>)>,
    /// Namespace the root element binds to each conventional prefix.
    root: Vec<(Ns, Cow<'a, str>)>,
}

impl<'a> Scope<'a> {
    fn element(&mut self, tag: &'a str, is_root: bool) -> Option<Elem<'a>> {
        let end = tag.find([' ', '\t', '\r', '\n']).unwrap_or(tag.len());
        let mut attrs = Vec::new();
        for a in Attributes::new(tag, end) {
            let a = a.ok()?;
            let key = a.key.0;
            // Revision and paragraph ids make up most attributes and are never used.
            if key.starts_with("w:rsid") || matches!(key, "w14:paraId" | "w14:textId") {
                continue;
            }
            let value = match a.value {
                Cow::Borrowed(v) => quick_xml::escape::unescape(v).ok()?,
                Cow::Owned(v) => Cow::Owned(v),
            };
            match key.strip_prefix("xmlns") {
                Some("") => self.bindings.push(("", value)),
                Some(p) if p.starts_with(':') => self.bindings.push((&p[1..], value)),
                _ => attrs.push((key, value)),
            }
        }
        if is_root {
            for (p, uri) in &self.bindings {
                if let Some(ns) = Ns::from_prefix(p) {
                    self.root.push((ns, uri.clone()));
                }
            }
        }
        let (ns, name) = self.split(&tag[..end], true);
        let attrs = attrs
            .into_iter()
            .map(|(key, value)| {
                let (ns, name) = self.split(key, false);
                Attr { ns, name, value }
            })
            .collect();
        Some(Elem { ns, name, attrs, nodes: Vec::new() })
    }

    fn split(&self, qname: &'a str, element: bool) -> (Ns, &'a str) {
        match qname.split_once(':') {
            Some((p, local)) => (self.resolve(p), local),
            None if element => (self.resolve(""), qname),
            None => (Ns::None, qname),
        }
    }

    fn resolve(&self, prefix: &str) -> Ns {
        let uri = self.bindings.iter().rev().find(|(p, _)| *p == prefix).map(|(_, u)| &**u);
        let at_root = |ns: Ns| self.root.iter().find(|(n, _)| *n == ns).map(|(_, u)| &**u);
        if let Some(ns) = Ns::from_prefix(prefix) {
            if at_root(ns).is_none_or(|u| Some(u) == uri) {
                return ns;
            }
        }
        match uri {
            Some(u) => Ns::ALL.iter().copied().find(|&ns| ns != Ns::Pic && at_root(ns) == Some(u)).unwrap_or(Ns::Other),
            None if prefix.is_empty() => Ns::None,
            None => Ns::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_follow_the_root_bindings() {
        let doc =
            parse(r#"<d xmlns:w="u:w" xmlns:x="u:w"><x:p x:val="1" val="2"/><w:p xmlns:w="u:z"/><p/></d>"#).unwrap();
        let ns: Vec<Ns> = doc.children().map(|e| e.ns).collect();
        assert_eq!(ns, [Ns::W, Ns::Other, Ns::None]);
        assert_eq!(doc.children().next().unwrap().val(), Some("1"));
    }

    #[test]
    fn text_is_decoded() {
        let doc = parse("<t>a&amp;b<![CDATA[<c>]]>&#x41;\r\n<!-- z -->q</t>").unwrap();
        assert_eq!(doc.text(), "a&b<c>A\nq");
        assert!(parse("<a><b></a>").is_none());
        assert!(parse(&"<a>".repeat(100_000)).is_none());
    }
}
