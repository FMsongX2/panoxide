//! Recognition of raw HTML tags.

use panoxide_core::ast::Attr;
use panoxide_core::uri::decode_entities;
use panoxide_core::util::{escape_xml, is_alnum, is_alpha};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Open,
    /// `<br/>`.
    SelfClosing,
    Close,
    /// Comments, processing instructions and declarations.
    Other,
}

#[derive(Debug, Clone)]
pub struct Tag<'a> {
    pub kind: Kind,
    /// Lowercased name; empty for [`Kind::Other`].
    pub name: String,
    pub text: &'a str,
    /// The source of the attributes, which is longer than the text in case of
    /// self-closing tags with `>` in quotes.
    source: &'a str,
}

fn name_len(s: &str) -> usize {
    if !s.starts_with(is_alpha) {
        return 0;
    }
    let n = s.find(|c: char| !(is_alnum(c) || matches!(c, '-' | ':' | '_'))).unwrap_or(s.len());
    if s[..n].ends_with(':') {
        return 0;
    }
    n
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

/// Parses attributes from `i` up to `>` or `/>`, calling `f` for each; returns
/// the end offset and whether the tag closes itself.
fn attributes<'a>(s: &'a str, mut i: usize, mut f: impl FnMut(&'a str, &'a str)) -> Option<(usize, bool)> {
    let b = s.as_bytes();
    // A quoted value also separates attributes.
    let mut quoted = false;
    loop {
        let start = i;
        i = skip_ws(b, i);
        // Slashes separate attributes, too.
        while b.get(i) == Some(&b'/') && b.get(i + 1) != Some(&b'>') {
            i = skip_ws(b, i + 1);
        }
        match b.get(i)? {
            b'>' => return Some((i + 1, false)),
            b'/' if b.get(i + 1) == Some(&b'>') => return Some((i + 2, true)),
            _ if i == start && !quoted => return None,
            _ => {}
        }
        quoted = false;
        let name = i;
        if !(b[i].is_ascii_alphabetic() || b[i] >= 0x80) {
            return None;
        }
        while b.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b':' | b'-' | 0x80..)) {
            i += 1;
        }
        let name_end = i;
        let eq = skip_ws(b, i);
        if b.get(eq) != Some(&b'=') {
            f(&s[name..name_end], "");
            continue;
        }
        i = skip_ws(b, eq + 1);
        match b.get(i)? {
            &q @ (b'"' | b'\'') => {
                let end = i + 1 + b[i + 1..].iter().position(|c| *c == q)?;
                f(&s[name..name_end], &s[i + 1..end]);
                i = end + 1;
                quoted = true;
            }
            _ => {
                let v = i;
                while b.get(i).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'>') {
                    i += 1;
                }
                f(&s[name..name_end], &s[v..i]);
            }
        }
    }
}

/// Writes the attributes of the start tag of a complete element in a uniform way.
pub fn normalize_start_tag(text: &mut String) {
    let name = 1 + text[1..].find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(0);
    let mut out = text[..name].to_string();
    attributes(text, name, |k, v| {
        if k == "markdown" {
            return;
        }
        out.push(' ');
        out.push_str(k);
        if !v.is_empty() {
            out.push_str("=\"");
            out.push_str(&escape_xml(&decode_entities(v), true));
            out.push('"');
        }
    });
    out.push('>');
    *text = out;
}

/// A start tag whose attributes do not follow the syntax.
pub fn malformed_tag(s: &str) -> Option<Tag<'_>> {
    let n = name_len(s.strip_prefix('<')?);
    if n == 0 || !s.as_bytes().get(1 + n)?.is_ascii_whitespace() {
        return None;
    }
    let end = loose_tag_end(s)?;
    Some(Tag { kind: Kind::Open, name: s[1..1 + n].to_ascii_lowercase(), text: &s[..end], source: &s[..end] })
}

/// Position of the `>` of a processing instruction, which may have quoted
/// strings after white space or an equals sign.
fn instruction_end(b: &[u8]) -> Option<usize> {
    let mut i = 2;
    loop {
        match b.get(i)? {
            b'>' => return Some(i),
            q @ (b'"' | b'\'') if b[i - 1].is_ascii_whitespace() || b[i - 1] == b'=' => {
                i += 1 + b[i + 1..].iter().position(|c| c == q)?;
            }
            _ => {}
        }
        i += 1;
    }
}

/// End of anything that starts like a tag.
pub fn loose_tag_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 1;
    while *b.get(i)? != b'>' {
        // Quoted values may contain `>`.
        if let (b'=', Some(q @ (b'"' | b'\''))) = (b[i], b.get(i + 1)) {
            i += 1 + b[i + 2..].iter().position(|c| c == q)? + 1;
        }
        i += 1;
    }
    Some(i + 1)
}

/// Parses a tag, comment or processing instruction at the start of `s`.
pub fn tag(s: &str) -> Option<Tag<'_>> {
    let b = s.as_bytes();
    if b.first() != Some(&b'<') {
        return None;
    }
    let other = |end: usize| Some(Tag { kind: Kind::Other, name: String::new(), text: &s[..end], source: "" });
    match b.get(1)? {
        b'!' => {
            let body = s.strip_prefix("<!--")?;
            other(4 + body.find("-->")? + 3)
        }
        b'?' if b.get(2)?.is_ascii_alphabetic() => other(instruction_end(b)? + 1),
        b'?' => None,
        b'/' => {
            let n = name_len(&s[2..]);
            // Anything may follow the name after a space or slash.
            let end = match b.get(2 + n)? {
                c if c.is_ascii_whitespace() || *c == b'/' => 2 + n + s[2 + n..].find('>')?,
                _ => 2 + n,
            };
            (n > 0 && b[end] == b'>').then(|| Tag {
                kind: Kind::Close,
                name: s[2..2 + n].to_ascii_lowercase(),
                text: &s[..end + 1],
                source: "",
            })
        }
        _ => {
            let n = name_len(&s[1..]);
            if n == 0 {
                return None;
            }
            let (mut end, mut closed) = attributes(s, 1 + n, |_, _| {})?;
            let source = &s[..end];
            // Quoted values with `>` cannot be in tags that close themselves.
            let first = s[..end - 1].find('>').filter(|i| closed && i + 1 < end - 1);
            if let Some(i) = first {
                (end, closed) = (i + 1, false);
            }
            Some(Tag {
                kind: if closed { Kind::SelfClosing } else { Kind::Open },
                name: s[1..1 + n].to_ascii_lowercase(),
                text: &s[..end],
                source,
            })
        }
    }
}

impl Tag<'_> {
    /// The attributes of a start tag.
    /// Whether the content is Markdown because of an attribute.
    pub fn markdown(&self) -> bool {
        self.attr().2.iter().any(|(k, v)| k == "markdown" && v != "0")
    }

    pub fn attr(&self) -> Attr {
        let mut attr = Attr::default();
        let (mut id, mut class) = (false, false);
        if self.source.is_empty() {
            return attr;
        }
        attributes(self.source, 1 + self.name.len(), |k, v| {
            let v = decode_entities(v).into_owned();
            match k.to_ascii_lowercase().as_str() {
                // Only the first of repeated attributes counts.
                "id" => {
                    attr.0 = if id { std::mem::take(&mut attr.0) } else { v };
                    id = true;
                }
                "class" => {
                    if !class {
                        attr.1 = v.split_whitespace().map(String::from).collect();
                    }
                    class = true;
                }
                k => attr.2.push((k.to_string(), v)),
            }
        });
        attr
    }
}

/// Tags of HTML and DocBook that always start or end a block, sorted.
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "bibliolist",
    "blockquote",
    "body",
    "calloutlist",
    "canvas",
    "caption",
    "case",
    "caution",
    "center",
    "classsynopsis",
    "cmdsynopsis",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "epigraph",
    "equation",
    "example",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "formalpara",
    "frameset",
    "funcsynopsis",
    "glosslist",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "important",
    "informalequation",
    "informalexample",
    "informalfigure",
    "informaltable",
    "isindex",
    "itemizedlist",
    "li",
    "literallayout",
    "main",
    "mediaobject",
    "menu",
    "meta",
    "msgset",
    "nav",
    "noframes",
    "note",
    "ol",
    "orderedlist",
    "output",
    "p",
    "para",
    "pre",
    "procedure",
    "programlisting",
    "programlistingco",
    "qandaset",
    "screen",
    "screenco",
    "screenshot",
    "section",
    "segmentedlist",
    "sidebar",
    "simpara",
    "simplelist",
    "summary",
    "switch",
    "synopsis",
    "table",
    "task",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "tip",
    "title",
    "tr",
    "ul",
    "variablelist",
    "warning",
];

/// Tags that are block-level at the start of a block and inline elsewhere, sorted.
const EITHER_TAGS: &[&str] = &[
    "applet", "area", "audio", "button", "del", "embed", "iframe", "ins", "map", "noscript", "object", "progress",
    "source", "svg", "track", "video",
];

impl Tag<'_> {
    /// Whether the tag interrupts a paragraph.
    pub fn is_block(&self) -> bool {
        BLOCK_TAGS.binary_search(&self.name.as_str()).is_ok() || (self.name == "script" && self.kind != Kind::Close)
    }

    /// Whether the tag is inline inside a paragraph but block-level where a block starts.
    pub fn is_either(&self) -> bool {
        EITHER_TAGS.binary_search(&self.name.as_str()).is_ok()
    }

    /// Elements without content.
    pub fn is_void(&self) -> bool {
        matches!(self.name.as_str(), "area" | "col" | "embed" | "hr" | "isindex" | "meta" | "source" | "track")
    }

    /// Elements whose content is never Markdown.
    pub fn is_verbatim(&self) -> bool {
        matches!(self.name.as_str(), "pre" | "script" | "style" | "textarea")
    }
}
