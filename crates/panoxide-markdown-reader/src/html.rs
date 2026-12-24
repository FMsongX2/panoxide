//! Recognition of raw HTML tags.

use panoxide_core::uri::decode_entities;
use panoxide_core::util::escape_xml;
use panoxide_core::ast::Attr;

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
}

fn name_len(s: &str) -> usize {
    if !s.starts_with(char::is_alphabetic) {
        return 0;
    }
    let n = s.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | ':' | '_'))).unwrap_or(s.len());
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
        match b.get(i)? {
            b'>' => return Some((i + 1, false)),
            b'/' if b.get(i + 1) == Some(&b'>') => return Some((i + 2, true)),
            _ if i == start && !quoted => return None,
            _ => {}
        }
        quoted = false;
        let name = i;
        if !(b[i].is_ascii_alphabetic() || matches!(b[i], b'_' | b':')) {
            return None;
        }
        while b.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b':' | b'.' | b'-' | b'@')) {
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

/// Parses a tag, comment or processing instruction at the start of `s`.
pub fn tag(s: &str) -> Option<Tag<'_>> {
    let b = s.as_bytes();
    if b.first() != Some(&b'<') {
        return None;
    }
    let other = |end: usize| Some(Tag { kind: Kind::Other, name: String::new(), text: &s[..end] });
    match b.get(1)? {
        b'!' => {
            let body = s.strip_prefix("<!--")?;
            other(4 + body.find("-->")? + 3)
        }
        b'?' => other(2 + s[2..].find("?>")? + 2),
        b'/' => {
            let n = name_len(&s[2..]);
            let end = skip_ws(b, 2 + n);
            (n > 0 && b.get(end) == Some(&b'>')).then(|| Tag {
                kind: Kind::Close,
                name: s[2..2 + n].to_ascii_lowercase(),
                text: &s[..end + 1],
            })
        }
        _ => {
            let n = name_len(&s[1..]);
            if n == 0 {
                return None;
            }
            let (end, closed) = attributes(s, 1 + n, |_, _| {})?;
            Some(Tag {
                kind: if closed { Kind::SelfClosing } else { Kind::Open },
                name: s[1..1 + n].to_ascii_lowercase(),
                text: &s[..end],
            })
        }
    }
}

impl Tag<'_> {
    /// The attributes of a start tag.
    pub fn attr(&self) -> Attr {
        let mut attr = Attr::default();
        attributes(self.text, 1 + self.name.len(), |k, v| {
            let v = decode_entities(v).into_owned();
            match k {
                "id" => attr.0 = v,
                "class" => attr.1 = v.split_whitespace().map(String::from).collect(),
                _ => attr.2.push((k.to_string(), v)),
            }
        });
        attr
    }
}

/// Tags that always start or end a block, sorted.
const BLOCK_TAGS: &[&str] = &[
    "address", "article", "aside", "blockquote", "body", "canvas", "caption", "center", "col", "colgroup", "dd",
    "details", "dir", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "frameset", "h1",
    "h2", "h3", "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html", "isindex", "li", "main", "menu", "meta",
    "nav", "noframes", "ol", "output", "p", "pre", "section", "summary", "table", "tbody", "td", "textarea", "tfoot",
    "th", "thead", "title", "tr", "ul",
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
