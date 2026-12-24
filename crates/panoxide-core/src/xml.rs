//! XML parsing into a small element tree.
//!
//! Which inputs are accepted, how entities expand and how errors are worded
//! follows the `xml-conduit` package (MIT, Copyright 2010 Suite Solutions), so
//! that malformed documents are rejected exactly where pandoc rejects them.

use crate::{Error, ReaderOptions};
use std::fmt::Write;
use std::rc::Rc;

/// Deepest element nesting accepted; readers recurse over the tree.
const MAX_DEPTH: usize = 1500;
pub const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
/// Largest expansion of one internal entity, in bytes.
const MAX_ENTITY_SIZE: usize = 8192;
/// Upper bound of nested entity references followed for one reference.
const MAX_ENTITY_STEPS: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Elem(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attribute {
    pub prefix: Option<String>,
    /// Namespace the prefix is bound to.
    pub ns: Option<Rc<str>>,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub prefix: Option<String>,
    /// Namespace of the element, from its prefix or the default namespace.
    pub ns: Option<Rc<str>>,
    /// Local name.
    pub name: String,
    pub attrs: Vec<Attribute>,
    pub nodes: Vec<Node>,
}

impl Element {
    /// Value of the first attribute with this local name, whatever its prefix.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.name == name).map(|a| a.value.as_str())
    }

    /// Value of the attribute with this local name in the namespace `ns`.
    pub fn attr_ns(&self, ns: &str, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.name == name && a.ns.as_deref() == Some(ns)).map(|a| a.value.as_str())
    }

    /// An attribute by its prefix as written and its local name.
    pub fn attr_prefixed(&self, prefix: &str, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.name == name && a.prefix.as_deref() == Some(prefix)).map(|a| a.value.as_str())
    }

    /// Like [`Element::attr`], with a missing attribute read as empty.
    pub fn attr_or_empty(&self, name: &str) -> &str {
        self.attr(name).unwrap_or_default()
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// Child elements.
    pub fn elements(&self) -> impl DoubleEndedIterator<Item = &Element> {
        self.nodes.iter().filter_map(Node::elem)
    }

    /// Child elements with the given name.
    pub fn children<'a>(&'a self, name: &'a str) -> impl DoubleEndedIterator<Item = &'a Element> {
        self.elements().filter(move |e| e.name == name)
    }

    /// First child element with the given name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// First descendant matching `pred`, in document order.
    pub fn find(&self, pred: &dyn Fn(&Element) -> bool) -> Option<&Element> {
        self.elements().find_map(|e| if pred(e) { Some(e) } else { e.find(pred) })
    }

    /// Text directly inside the element, without that of child elements.
    pub fn own_text(&self) -> String {
        let mut s = String::new();
        for n in &self.nodes {
            if let Node::Text(t) = n {
                s.push_str(t);
            }
        }
        s
    }

    /// All text inside the element.
    pub fn text(&self) -> String {
        let mut s = String::new();
        self.text_into(&mut s);
        s
    }

    fn text_into(&self, out: &mut String) {
        for n in &self.nodes {
            match n {
                Node::Text(t) => out.push_str(t),
                Node::Elem(e) => e.text_into(out),
            }
        }
    }

    /// The element as XML source, namespace prefixes included.
    pub fn to_xml(&self) -> String {
        let mut s = String::new();
        self.write_xml(&mut s);
        s
    }

    fn write_name(prefix: &Option<String>, name: &str, out: &mut String) {
        if let Some(p) = prefix {
            out.push_str(p);
            out.push(':');
        }
        out.push_str(name);
    }

    fn write_xml(&self, out: &mut String) {
        out.push('<');
        Self::write_name(&self.prefix, &self.name, out);
        for a in &self.attrs {
            out.push(' ');
            Self::write_name(&a.prefix, &a.name, out);
            out.push_str("=\"");
            escape_into(&a.value, out);
            out.push('"');
        }
        if self.nodes.is_empty() {
            out.push_str(" />");
            return;
        }
        out.push('>');
        for n in &self.nodes {
            match n {
                Node::Text(t) => escape_into(t, out),
                Node::Elem(e) => e.write_xml(out),
            }
        }
        out.push_str("</");
        Self::write_name(&self.prefix, &self.name, out);
        out.push('>');
    }
}

impl Node {
    pub fn elem(&self) -> Option<&Element> {
        match self {
            Node::Elem(e) => Some(e),
            Node::Text(_) => None,
        }
    }

    pub fn is_blank(&self) -> bool {
        matches!(self, Node::Text(t) if t.chars().all(char::is_whitespace))
    }
}

fn escape_into(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// XML white space, narrower than Unicode's.
pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Parses the root element of a document, keeping tabs. The error is the
/// parser's description of the problem.
pub fn parse(text: &str) -> Result<Element, String> {
    parse_with_bom(text.strip_prefix('\u{FEFF}').unwrap_or(text))
}

/// Like [`parse`], but a byte order mark counts as text before the root
/// element, which is an error.
pub fn parse_with_bom(text: &str) -> Result<Element, String> {
    let opts = ReaderOptions { preserve_tabs: true, ..Default::default() };
    parse_document(text, &opts, "").map_err(|e| e.to_string())
}

/// Parses a sequence of elements and text; `html_entities` also resolves the
/// named character references of HTML.
pub fn parse_nodes(text: &str, opts: &ReaderOptions, html_entities: bool) -> Result<Vec<Node>, Error> {
    let text = expand_tabs(text, opts);
    Parser::new(&text, html_entities, "").run()
}

/// Parses a document with exactly one root element. `label` describes the
/// input in error messages.
pub fn parse_document(text: &str, opts: &ReaderOptions, label: &str) -> Result<Element, Error> {
    let text = expand_tabs(text, opts);
    let nodes = Parser::new(&text, false, label).run()?;
    let mut nodes: Vec<Node> = nodes.into_iter().filter(|n| !n.is_blank()).collect();
    if !nodes.iter().any(|n| matches!(n, Node::Elem(_))) {
        return Err(xml_error(label, "XML document has no root element"));
    }
    match (nodes.len(), nodes.pop()) {
        (1, Some(Node::Elem(e))) => Ok(e),
        _ => Err(xml_error(label, "unexpected content after the root XML element")),
    }
}

/// The error pandoc reports for unusable XML (exit code 44).
pub fn xml_error(label: &str, message: &str) -> Error {
    let place = if label.is_empty() { String::new() } else { format!(" in '{label}'") };
    Error::Other(44, format!("Invalid XML{place}:\n{message}"))
}

/// Replaces tabs by spaces up to the next tab stop.
pub fn expand_tabs<'a>(text: &'a str, opts: &ReaderOptions) -> std::borrow::Cow<'a, str> {
    if opts.preserve_tabs || opts.tab_stop == 0 || !text.contains('\t') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = opts.tab_stop - col % opts.tab_stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    out.into()
}

type QName = (Option<String>, String);

/// Pieces of text or attribute values.
#[derive(Debug, Clone)]
enum Content {
    Text(String),
    Entity(String),
}

#[derive(Debug)]
enum Token {
    /// Declarations, processing instructions and comments.
    Skip,
    Doctype(Vec<(String, String)>),
    Begin(QName, Vec<(QName, Vec<Content>)>, bool),
    End(QName),
    Content(Content),
}

/// Failure at a byte offset, inside the named grammar rules.
struct Fail {
    at: usize,
    contexts: &'static [&'static str],
    message: &'static str,
}

impl Fail {
    fn new(at: usize, contexts: &'static [&'static str], message: &'static str) -> Self {
        Fail { at, contexts, message }
    }
}

const NO_CHAR: &str = "Failed reading: satisfy";

/// Low-level scanner over the source text.
#[derive(Clone, Copy)]
struct Scan<'a> {
    src: &'a str,
    pos: usize,
    html: bool,
}

impl<'a> Scan<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn eat(&mut self, s: &str) -> bool {
        let hit = self.rest().starts_with(s);
        if hit {
            self.pos += s.len();
        }
        hit
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn take_until(&mut self, stop: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let n = rest.find(stop).unwrap_or(rest.len());
        self.pos += n;
        &rest[..n]
    }

    /// Text up to `end`, which is consumed as well.
    fn through(&mut self, end: &str) -> Option<&'a str> {
        let rest = self.rest();
        let n = rest.find(end)?;
        self.pos += n + end.len();
        Some(&rest[..n])
    }

    fn ident(&mut self) -> Option<&'a str> {
        let s = self.take_until(|c| {
            matches!(c, '&' | '<' | '>' | ':' | '?' | '=' | '"' | '\'' | '/' | ';' | '#' | '[' | ']') || is_space(c)
        });
        (!s.is_empty()).then_some(s)
    }

    fn name(&mut self) -> Option<QName> {
        let first = self.ident()?;
        let before = self.pos;
        if self.eat(":") {
            if let Some(second) = self.ident() {
                return Some((Some(first.to_string()), second.to_string()));
            }
            self.pos = before;
        }
        Some((None, first.to_string()))
    }

    fn quoted(&mut self) -> Option<&'a str> {
        let start = self.pos;
        self.skip_space();
        for q in ["\"", "'"] {
            if self.eat(q) {
                if let Some(s) = self.through(q) {
                    return Some(s);
                }
            }
        }
        self.pos = start;
        None
    }

    /// `&...;` at the current position.
    fn reference(&mut self) -> Option<Content> {
        let start = self.pos;
        let c = self.reference_body();
        if c.is_none() {
            self.pos = start;
        }
        c
    }

    fn reference_body(&mut self) -> Option<Content> {
        if !self.eat("&") {
            return None;
        }
        if self.eat("#") {
            let radix = if self.eat("x") { 16 } else { 10 };
            let digits = self.take_until(|c| !c.is_digit(radix));
            let n = u32::from_str_radix(digits, radix).ok()?;
            let c = char::from_u32(n)
                .filter(|&c| matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}')))?;
            return self.eat(";").then(|| Content::Text(c.to_string()));
        }
        let (prefix, local) = self.name()?;
        if !self.eat(";") {
            return None;
        }
        let name = match prefix {
            Some(p) => format!("{p}:{local}"),
            None => local,
        };
        Some(match name.as_str() {
            "lt" => Content::Text("<".into()),
            "gt" => Content::Text(">".into()),
            "amp" => Content::Text("&".into()),
            "quot" => Content::Text("\"".into()),
            "apos" => Content::Text("'".into()),
            _ => match html_entity(&name).filter(|_| self.html) {
                Some(s) => Content::Text(s.into()),
                None => Content::Entity(name),
            },
        })
    }

    /// One run of text or one reference, up to markup or `quote`.
    fn content(&mut self, quote: Option<char>) -> Option<Content> {
        if self.peek() == Some(b'&') {
            return self.reference();
        }
        let s = self.take_until(|c| c == '&' || c == '<' || Some(c) == quote);
        if s.is_empty() {
            return None;
        }
        Some(Content::Text(if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s.into() }))
    }

    fn attribute(&mut self) -> Option<(QName, Vec<Content>)> {
        let start = self.pos;
        let a = self.attribute_body();
        if a.is_none() {
            self.pos = start;
        }
        a
    }

    fn attribute_body(&mut self) -> Option<(QName, Vec<Content>)> {
        self.skip_space();
        let key = self.name()?;
        self.skip_space();
        if !self.eat("=") {
            return None;
        }
        self.skip_space();
        let quote = match self.peek()? {
            b'"' => '"',
            b'\'' => '\'',
            _ => return None,
        };
        self.pos += 1;
        let mut val = Vec::new();
        while self.peek()? != quote as u8 {
            val.push(self.content(Some(quote))?);
        }
        self.pos += 1;
        Some((key, val))
    }

    fn token(&mut self) -> Result<Token, Fail> {
        if !self.eat("<") {
            let at = self.pos;
            return self.content(None).map(Token::Content).ok_or(Fail::new(
                at,
                &["text content"],
                "Failed reading: parseTextContent",
            ));
        }
        match self.peek() {
            Some(b'?') => {
                self.pos += 1;
                self.instruction()
            }
            Some(b'!') => {
                self.pos += 1;
                self.declaration()
            }
            Some(b'/') => {
                self.pos += 1;
                self.skip_space();
                let at = self.pos;
                let name = self.name().ok_or(Fail::new(
                    at,
                    &["close tag", "name", "identifier"],
                    "Failed reading: takeWhile1",
                ))?;
                self.skip_space();
                if !self.eat(">") {
                    return Err(Fail::new(self.pos, &["close tag", "'>'"], NO_CHAR));
                }
                Ok(Token::End(name))
            }
            _ => {
                self.skip_space();
                let at = self.pos;
                let name = self.name().ok_or(Fail::new(
                    at,
                    &["open tag", "name", "identifier"],
                    "Failed reading: takeWhile1",
                ))?;
                let mut attrs = Vec::new();
                while let Some(a) = self.attribute() {
                    attrs.push(a);
                }
                self.skip_space();
                let closed = self.eat("/");
                if closed {
                    self.skip_space();
                }
                if !self.eat(">") {
                    return Err(Fail::new(self.pos, &["open tag", "'>'"], NO_CHAR));
                }
                Ok(Token::Begin(name, attrs, closed))
            }
        }
    }

    fn instruction(&mut self) -> Result<Token, Fail> {
        let at = self.pos;
        let name = self.ident().ok_or(Fail::new(at, &["instruction", "identifier"], "Failed reading: takeWhile1"))?;
        if name == "xml" {
            while self.attribute().is_some() {}
            self.skip_space();
            if !self.eat("?") {
                return Err(Fail::new(self.pos, &["instruction", "'?'"], NO_CHAR));
            }
            if !self.eat(">") {
                return Err(Fail::new(self.pos, &["instruction", "'>'"], NO_CHAR));
            }
            self.newline();
        } else if self.through("?>").is_none() {
            return Err(Fail::new(self.src.len(), &["instruction"], NO_CHAR));
        }
        Ok(Token::Skip)
    }

    fn newline(&mut self) {
        if !self.eat("\r\n") {
            self.eat("\n");
        }
    }

    fn declaration(&mut self) -> Result<Token, Fail> {
        let start = self.pos;
        if self.eat("--") && self.through("-->").is_some() {
            return Ok(Token::Skip);
        }
        self.pos = start;
        if self.eat("[CDATA[") {
            if let Some(t) = self.through("]]>") {
                return Ok(Token::Content(Content::Text(t.to_string())));
            }
        }
        self.pos = start;
        if !self.eat("DOCTYPE") {
            return Err(Fail::new(start, &["DOCTYPE"], "string"));
        }
        self.skip_space();
        let at = self.pos;
        self.name().ok_or(Fail::new(at, &["DOCTYPE", "name", "identifier"], "Failed reading: takeWhile1"))?;
        self.skip_space();
        let before_id = self.pos;
        let has_id = if self.eat("PUBLIC") {
            self.quoted().is_some() && self.quoted().is_some()
        } else {
            self.eat("SYSTEM") && self.quoted().is_some()
        };
        if !has_id {
            self.pos = before_id;
        }
        self.skip_space();
        let mut entities = Vec::new();
        if self.eat("[") {
            let at = self.pos;
            entities = self.internal_subset().ok_or(Fail::new(at, &["DOCTYPE"], NO_CHAR))?;
            self.skip_space();
        }
        if !self.eat(">") {
            return Err(Fail::new(self.pos, &["DOCTYPE", "'>'"], NO_CHAR));
        }
        self.newline();
        Ok(Token::Doctype(entities))
    }

    /// Declarations up to `]`; everything except general entities is skipped.
    fn internal_subset(&mut self) -> Option<Vec<(String, String)>> {
        let mut out = Vec::new();
        loop {
            let start = self.pos;
            if self.eat("]") {
                return Some(out);
            }
            if let Some(e) = self.entity_declaration() {
                out.extend(e);
                continue;
            }
            self.pos = start;
            if self.eat("<!--") && self.through("-->").is_some() {
                continue;
            }
            self.pos = start;
            if self.eat("<") {
                loop {
                    let plain = self.take_until(|c| matches!(c, ']' | '<' | '>' | '\'' | '"'));
                    if plain.is_empty() && self.quoted().is_none() {
                        break;
                    }
                }
                if !self.eat(">") {
                    return None;
                }
            } else if self.take_until(|c| matches!(c, ']' | '<' | '>')).is_empty() {
                return None;
            }
        }
    }

    /// `Some(None)` for parameter entities, which are ignored.
    fn entity_declaration(&mut self) -> Option<Option<(String, String)>> {
        if !self.eat("<!ENTITY") {
            return None;
        }
        self.skip_space();
        let parameter = self.eat("%");
        if parameter {
            self.skip_space();
        }
        let name = self.ident()?.to_string();
        let value = self.quoted()?.to_string();
        self.skip_space();
        self.eat(">").then(|| (!parameter).then_some((name, value)))
    }
}

/// Internal entities, first declaration first.
struct Entities {
    table: Vec<(String, String)>,
    html: bool,
}

impl Entities {
    /// Tokens an entity stands for, with nested references resolved.
    fn expand(&self, name: &str) -> Option<Vec<Token>> {
        let mut out = Vec::new();
        self.expand_into(name, &mut Vec::new(), &mut out, &mut 0, &mut 0)?;
        Some(out)
    }

    fn expand_into(
        &self,
        name: &str,
        active: &mut Vec<String>,
        out: &mut Vec<Token>,
        size: &mut usize,
        steps: &mut usize,
    ) -> Option<()> {
        *steps += 1;
        if *steps > MAX_ENTITY_STEPS || active.len() > 100 || active.iter().any(|a| a == name) {
            return None;
        }
        let (_, src) = self.table.iter().find(|(n, _)| n == name)?;
        active.push(name.to_string());
        let mut scan = Scan { src, pos: 0, html: self.html };
        while scan.pos < src.len() {
            let start = scan.pos;
            match scan.token().ok()? {
                Token::Content(Content::Entity(e)) => self.expand_into(&e, active, out, size, steps)?,
                tok => {
                    *size += scan.pos - start;
                    if *size > MAX_ENTITY_SIZE {
                        return None;
                    }
                    out.push(tok);
                }
            }
        }
        active.pop();
        Some(())
    }
}

struct Parser<'a> {
    scan: Scan<'a>,
    entities: Entities,
    open: Vec<Element>,
    top: Vec<Node>,
    label: &'a str,
    /// Namespace declarations in scope with the depth of their element; the
    /// default namespace has an empty prefix.
    namespaces: Vec<(usize, String, Rc<str>)>,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, html: bool, label: &'a str) -> Self {
        Parser {
            scan: Scan { src, pos: 0, html },
            entities: Entities { table: Vec::new(), html },
            open: Vec::new(),
            top: Vec::new(),
            label,
            namespaces: Vec::new(),
        }
    }

    fn run(mut self) -> Result<Vec<Node>, Error> {
        while self.scan.pos < self.scan.src.len() {
            let start = self.scan.pos;
            let tok = self.scan.token().map_err(|f| self.describe(f))?;
            self.accept(tok, start, self.scan.pos)?;
        }
        match self.open.last() {
            Some(e) => {
                let mut name = String::new();
                Element::write_name(&e.prefix, &e.name, &mut name);
                Err(self.invalid(&format!("Missing close tag for {name}")))
            }
            None => Ok(self.top),
        }
    }

    fn position(&self, at: usize) -> String {
        let before = &self.scan.src[..at];
        let line = before.matches('\n').count() + 1;
        let col = before[before.rfind('\n').map_or(0, |i| i + 1)..].chars().count() + 1;
        format!("{line}:{col} ({})", before.chars().count())
    }

    fn invalid(&self, message: &str) -> Error {
        xml_error(self.label, message)
    }

    fn describe(&self, f: Fail) -> Error {
        let message = if f.at >= self.scan.src.len() && f.message == NO_CHAR { "not enough input" } else { f.message };
        let mut contexts = String::new();
        for c in f.contexts {
            let _ = write!(contexts, "{}\"{c}\"", if contexts.is_empty() { "" } else { "," });
        }
        self.invalid(&format!(
            "ParseError {{errorContexts = [{contexts}], errorMessage = \"{message}\", errorPosition = {}}}",
            self.position(f.at)
        ))
    }

    fn unresolved(&self, name: &str, start: usize, end: usize) -> Error {
        self.invalid(&format!("{}-{}: Unresolved entity &{name};", self.position(start), self.position(end)))
    }

    /// Namespace bound to a prefix; the empty prefix stands for the default namespace.
    fn namespace(&self, prefix: &str) -> Option<Rc<str>> {
        let uri = &self.namespaces.iter().rev().find(|n| n.1 == prefix)?.2;
        (!uri.is_empty()).then(|| uri.clone())
    }

    fn push_text(&mut self, t: String) {
        let nodes = self.open.last_mut().map_or(&mut self.top, |e| &mut e.nodes);
        if let Some(Node::Text(last)) = nodes.last_mut() {
            last.push_str(&t);
        } else if !t.is_empty() {
            nodes.push(Node::Text(t));
        }
    }

    fn close(&mut self) {
        if let Some(e) = self.open.pop() {
            self.open.last_mut().map_or(&mut self.top, |p| &mut p.nodes).push(Node::Elem(e));
            while self.namespaces.last().is_some_and(|n| n.0 > self.open.len()) {
                self.namespaces.pop();
            }
        }
    }

    /// Joined attribute value with entities resolved; markup inside entities is dropped.
    fn attribute_value(&self, val: Vec<Content>, start: usize, end: usize) -> Result<String, Error> {
        let mut out = String::new();
        for c in val {
            match c {
                Content::Text(t) if out.is_empty() => out = t,
                Content::Text(t) => out.push_str(&t),
                Content::Entity(e) => {
                    let toks = self.entities.expand(&e).ok_or_else(|| self.unresolved(&e, start, end))?;
                    for t in toks {
                        if let Token::Content(Content::Text(t)) = t {
                            out.push_str(&t);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn accept(&mut self, tok: Token, start: usize, end: usize) -> Result<(), Error> {
        match tok {
            Token::Skip => {}
            Token::Doctype(es) => self.entities.table.extend(es),
            Token::Content(Content::Text(t)) => self.push_text(t),
            Token::Content(Content::Entity(e)) => {
                let toks = self.entities.expand(&e).ok_or_else(|| self.unresolved(&e, start, end))?;
                for t in toks {
                    self.accept(t, start, end)?;
                }
            }
            Token::Begin((prefix, name), attrs, closed) => {
                let mut list = Vec::with_capacity(attrs.len());
                for ((prefix, name), val) in attrs {
                    let value = self.attribute_value(val, start, end)?;
                    if prefix.as_deref() == Some("xmlns") {
                        self.namespaces.push((self.open.len() + 1, name.clone(), value.as_str().into()));
                    }
                    if prefix.is_none() && name == "xmlns" {
                        self.namespaces.push((self.open.len() + 1, String::new(), value.as_str().into()));
                    }
                    list.push(Attribute { prefix, ns: None, name, value });
                }
                for a in &mut list {
                    a.ns = match a.prefix.as_deref() {
                        None | Some("xmlns") => None,
                        Some("xml") => Some(XML_NAMESPACE.into()),
                        Some(p) => self.namespace(p),
                    };
                }
                if self.open.len() >= MAX_DEPTH {
                    return Err(Error::not_implemented(format!("XML nested deeper than {MAX_DEPTH} elements")));
                }
                let ns = self.namespace(prefix.as_deref().unwrap_or_default());
                self.open.push(Element { prefix, ns, name, attrs: list, nodes: Vec::new() });
                if closed {
                    self.close();
                }
            }
            Token::End((prefix, name)) => {
                if !self.open.last().is_some_and(|e| e.prefix == prefix && e.name == name) {
                    let mut shown = String::new();
                    Element::write_name(&prefix, &name, &mut shown);
                    return Err(self.invalid(&format!(
                        "{}-{}: Unexpected close tag {shown}",
                        self.position(start),
                        self.position(end)
                    )));
                }
                self.close();
            }
        }
        Ok(())
    }
}

/// HTML names pandoc does not know although HTML defines them.
const UNKNOWN_ENTITIES: &[&str] = &[
    "CenterDot",
    "CloseCurlyDoubleQuote",
    "CloseCurlyQuote",
    "DownArrow",
    "Iukcy",
    "Jukcy",
    "LeftArrow",
    "NonBreakingSpace",
    "OpenCurlyDoubleQuote",
    "OpenCurlyQuote",
    "PlusMinus",
    "RightArrow",
    "ThinSpace",
    "Uacute",
    "Ubrcy",
    "Ubreve",
    "Ucirc",
    "Ucy",
    "Udblac",
    "Ufr",
    "Ugrave",
    "Umacr",
    "Uogon",
    "Uopf",
    "UpArrow",
    "Upsi",
    "Upsilon",
    "Uring",
    "Uscr",
    "Utilde",
    "Uuml",
    "VerticalLine",
    "VeryThinSpace",
    "YIcy",
    "YUcy",
    "Ycy",
    "bigstar",
    "blacklozenge",
    "blacktriangle",
    "blacktriangledown",
    "blacktriangleleft",
    "blacktriangleright",
    "bullet",
    "centerdot",
    "checkmark",
    "circledR",
    "clubsuit",
    "ddagger",
    "diamondsuit",
    "div",
    "downarrow",
    "heartsuit",
    "iukcy",
    "jukcy",
    "lbrace",
    "lbrack",
    "leftarrow",
    "lozenge",
    "maltese",
    "natural",
    "pm",
    "rbrace",
    "rbrack",
    "rightarrow",
    "spadesuit",
    "triangle",
    "triangledown",
    "triangleleft",
    "triangleright",
    "uparrow",
    "vArr",
    "vert",
    "yicy",
];

fn html_entity(name: &str) -> Option<&'static str> {
    if UNKNOWN_ENTITIES.binary_search(&name).is_ok() {
        return None;
    }
    crate::uri::named_entity(name)
}
