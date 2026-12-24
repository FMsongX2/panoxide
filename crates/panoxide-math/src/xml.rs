//! Minimal element tree shared by the MathML and OMML code.

use std::borrow::Cow;
use std::fmt::Write;

type Name = Cow<'static, str>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: Name,
    pub attrs: Vec<(Name, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    pub fn new(name: impl Into<Name>) -> Element {
        Element {
            name: name.into(),
            ..Element::default()
        }
    }

    pub fn attr(mut self, name: impl Into<Name>, value: impl Into<String>) -> Element {
        self.attrs.push((name.into(), value.into()));
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Element {
        self.children.push(Node::Text(text.into()));
        self
    }

    pub fn child(mut self, e: Element) -> Element {
        self.children.push(Node::Element(e));
        self
    }

    pub fn children(mut self, l: impl IntoIterator<Item = Element>) -> Element {
        self.children.extend(l.into_iter().map(Node::Element));
        self
    }

    /// HTML-style serialization: `<mi></mi>`, invisible characters as references.
    pub fn to_html(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, false);
        out
    }

    /// XML serialization with `<m:deg />` for empty elements.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, true);
        out
    }

    fn write(&self, out: &mut String, xml: bool) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            let _ = write!(out, " {k}=\"");
            escape(v, xml, out);
            out.push('"');
        }
        if xml && self.children.is_empty() {
            out.push_str(" />");
            return;
        }
        out.push('>');
        for c in &self.children {
            match c {
                Node::Element(e) => e.write(out, xml),
                Node::Text(t) => escape(t, xml, out),
            }
        }
        let _ = write!(out, "</{}>", self.name);
    }
}

fn is_printable(c: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory::*};
    match c {
        '\n' | ' '..='~' => true,
        _ => !matches!(
            get_general_category(c),
            Control | Format | LineSeparator | ParagraphSeparator | PrivateUse | Surrogate | Unassigned
        ),
    }
}

fn escape(s: &str, xml: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ if !xml && !is_printable(c) => {
                let _ = write!(out, "&#{};", c as u32);
            }
            _ => out.push(c),
        }
    }
}
