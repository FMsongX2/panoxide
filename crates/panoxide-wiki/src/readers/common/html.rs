//! HTML tags within wiki markup.

use panoxide_core::ast::Attr;
use panoxide_core::uri::decode_entities;

#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    /// Lowercase name.
    pub name: String,
    pub closing: bool,
    pub self_closing: bool,
    pub attrs: Vec<(String, String)>,
}

impl Tag {
    /// Identifier, classes and the other attributes.
    pub fn attr(&self) -> Attr {
        let mut out = Attr::empty();
        for (k, v) in &self.attrs {
            match k.as_str() {
                "id" => out.0.clone_from(v),
                "class" => out.1 = v.split_whitespace().map(str::to_string).collect(),
                _ => out.2.push((k.clone(), v.clone())),
            }
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum TagKind {
    /// Ends a paragraph.
    Block,
    /// Ends a paragraph only at the start of a line.
    Either,
    Inline,
}

/// The kind of a known element.
pub fn kind(name: &str) -> Option<TagKind> {
    Some(match name {
        "address" | "article" | "aside" | "blockquote" | "body" | "canvas" | "caption" | "center" | "col"
        | "colgroup" | "dd" | "details" | "dir" | "div" | "dl" | "dt" | "fieldset" | "figcaption" | "figure"
        | "footer" | "form" | "frameset" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "head" | "header" | "hgroup"
        | "hr" | "html" | "isindex" | "li" | "main" | "menu" | "meta" | "nav" | "noframes" | "ol" | "output" | "p"
        | "pre" | "section" | "summary" | "table" | "tbody" | "td" | "textarea" | "tfoot" | "th"
        | "thead" | "title" | "tr" | "ul" => TagKind::Block,
        "applet" | "area" | "audio" | "button" | "del" | "embed" | "iframe" | "ins" | "map" | "noscript"
        | "object" | "progress" | "source" | "style" | "svg" | "track" | "video" => TagKind::Either,
        "script" => TagKind::Block,
        "a" | "abbr" | "b" | "base" | "basefont" | "bdi" | "bdo" | "big" | "br" | "cite" | "code" | "command"
        | "data" | "datalist" | "dfn" | "dialog" | "em" | "font" | "frame" | "i" | "img" | "input" | "kbd" | "keygen"
        | "label" | "legend" | "link" | "mark" | "math" | "menuitem" | "meter" | "nobr" | "optgroup" | "option"
        | "param" | "picture" | "portal" | "q" | "rp" | "rt" | "ruby" | "s" | "samp" | "search" | "select" | "slot"
        | "small" | "span" | "strike" | "strong" | "sub" | "sup" | "template" | "time" | "tt" | "u" | "var"
        | "wbr" => TagKind::Inline,
        _ => return None,
    })
}

/// Parses the tag at the start of `s`; also gives its length.
pub fn tag(s: &str) -> Option<(Tag, usize)> {
    let mut rest = s.strip_prefix('<')?;
    let closing = rest.starts_with('/');
    if closing {
        rest = &rest[1..];
    }
    if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let is_name = |c: char| !(c.is_whitespace() || matches!(c, '>' | '/' | '<' | '=' | ';' | '"'));
    let n = rest.find(|c| !is_name(c))?;
    let mut tag = Tag { name: rest[..n].to_ascii_lowercase(), closing, self_closing: false, attrs: Vec::new() };
    rest = &rest[n..];
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("/>") {
            tag.self_closing = true;
            return Some((tag, s.len() - r.len()));
        }
        if let Some(r) = rest.strip_prefix('>') {
            return Some((tag, s.len() - r.len()));
        }
        if let Some(r) = rest.strip_prefix('/') {
            rest = r;
            continue;
        }
        let n = rest.find(|c| !is_name(c)).filter(|n| *n > 0)?;
        let key = rest[..n].to_ascii_lowercase();
        rest = &rest[n..];
        let mut value = "";
        if let Some(r) = rest.trim_start().strip_prefix('=') {
            let r = r.trim_start();
            if let Some(q) = r.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                let end = r[1..].find(q)?;
                value = &r[1..=end];
                rest = &r[end + 2..];
                if !(rest.starts_with(['>', '/']) || rest.starts_with(char::is_whitespace)) {
                    return None;
                }
            } else {
                let end = r.find(|c: char| c.is_whitespace() || c == '>')?;
                let end = if r[..=end].ends_with("/>") { end - 1 } else { end };
                value = &r[..end];
                rest = &r[end..];
            }
        }
        tag.attrs.push((key, decode_entities(value).into_owned()));
    }
}

/// Length of the comment at the start of `s`.
pub fn comment(s: &str) -> Option<usize> {
    let r = s.strip_prefix("<!--")?;
    Some(r.find("-->")? + "<!---->".len())
}

/// Splits an element with the opening tag `open` just before `s` into its
/// content and the length up to the end of the closing tag. An unclosed
/// element extends to the end.
pub fn element_content<'a>(s: &'a str, name: &str) -> (&'a str, usize) {
    let mut at = 0;
    while let Some(i) = s[at..].find("</") {
        at += i;
        match tag(&s[at..]) {
            Some((t, n)) if t.name == name => return (&s[..at], at + n),
            _ => at += 2,
        }
    }
    (s, s.len())
}
