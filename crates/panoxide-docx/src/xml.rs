//! Building XML text.

use panoxide_core::xml::{Element, Node};

pub const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

pub fn escape_into(s: &str, out: &mut String) {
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

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    escape_into(s, &mut out);
    out
}

/// `<w:NAME w:val="VALUE" />`
pub fn val(name: &str, value: &str) -> String {
    format!("<w:{name} w:val=\"{}\" />", escape(value))
}

/// Characters allowed in XML 1.0.
pub fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// Qualified name of an element, e.g. `w:sectPr`.
pub fn qname(e: &Element) -> String {
    match &e.prefix {
        Some(p) => format!("{p}:{}", e.name),
        None => e.name.clone(),
    }
}

/// An attribute with prefix `w` (or none), as used throughout WordprocessingML.
pub fn w_attr<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.attrs.iter().find(|a| a.name == name && a.prefix.as_deref() != Some("xmlns")).map(|a| a.value.as_str())
}

/// The element's start tag without the closing bracket.
fn start_tag(e: &Element) -> String {
    let mut s = format!("<{}", qname(e));
    for a in &e.attrs {
        s.push(' ');
        if let Some(p) = &a.prefix {
            s.push_str(p);
            s.push(':');
        }
        s.push_str(&a.name);
        s.push_str("=\"");
        escape_into(&a.value, &mut s);
        s.push('"');
    }
    s
}

/// Indented form with every child on a line of its own.
pub fn pretty(e: &Element, indent: usize) -> String {
    let mut out = String::new();
    pretty_into(e, indent, &mut out);
    out
}

fn pretty_into(e: &Element, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    out.push_str(&pad);
    out.push_str(&start_tag(e));
    match &e.nodes[..] {
        [] => out.push_str(" />"),
        [Node::Text(t)] => {
            out.push('>');
            escape_into(t, out);
            out.push_str(&format!("</{}>", qname(e)));
        }
        nodes => {
            out.push('>');
            for n in nodes {
                out.push('\n');
                match n {
                    Node::Elem(c) => pretty_into(c, indent + 2, out),
                    Node::Text(t) => {
                        let inner = " ".repeat(indent + 2);
                        for (i, line) in t.split('\n').enumerate() {
                            if i > 0 {
                                out.push('\n');
                            }
                            out.push_str(&inner);
                            escape_into(line, out);
                        }
                    }
                }
            }
            out.push_str(&format!("\n{pad}</{}>", qname(e)));
        }
    }
}
