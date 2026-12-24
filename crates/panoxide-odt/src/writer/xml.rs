//! Building blocks for the XML markup of OpenDocument files.

use panoxide_layout::{literal, nest, Doc};

/// Escapes text or an attribute value, dropping characters XML cannot represent.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_escaped(&mut out, s);
    out
}

pub fn push_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
}

fn open(tag: &str, attrs: &[(&str, &str)], end: &str) -> Doc {
    let mut s = format!("<{tag}");
    for (k, v) in attrs {
        s.push(' ');
        s.push_str(k);
        s.push_str("=\"");
        push_escaped(&mut s, v);
        s.push('"');
    }
    s.push_str(end);
    literal(&s)
}

/// `<tag attrs />`
pub fn empty(tag: &str, attrs: &[(&str, &str)]) -> Doc {
    open(tag, attrs, " />")
}

/// The element on one line with its contents.
pub fn inline(tag: &str, attrs: &[(&str, &str)], contents: Doc) -> Doc {
    open(tag, attrs, ">") + contents + literal(&format!("</{tag}>"))
}

/// The element with its contents on separate, indented lines.
pub fn block(tag: &str, attrs: &[(&str, &str)], contents: Doc) -> Doc {
    open(tag, attrs, ">").above(nest(2, contents)).above(literal(&format!("</{tag}>")))
}

/// Like [`block`] without the indentation.
pub fn lines(tag: &str, attrs: &[(&str, &str)], contents: Doc) -> Doc {
    open(tag, attrs, ">").above(contents).above(literal(&format!("</{tag}>")))
}
