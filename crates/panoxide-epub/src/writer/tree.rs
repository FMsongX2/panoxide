//! Indented XML.

use std::fmt::Write;

/// An element with either text or child elements.
pub struct Elem {
    name: &'static str,
    attrs: Vec<(&'static str, String)>,
    text: Option<String>,
    children: Vec<Elem>,
}

pub fn elem(name: &'static str) -> Elem {
    Elem { name, attrs: Vec::new(), text: None, children: Vec::new() }
}

impl Elem {
    pub fn attr(mut self, name: &'static str, value: impl Into<String>) -> Elem {
        self.attrs.push((name, value.into()));
        self
    }

    pub fn attr_opt(self, name: &'static str, value: Option<impl Into<String>>) -> Elem {
        match value {
            Some(v) => self.attr(name, v),
            None => self,
        }
    }

    pub fn text(mut self, text: impl Into<String>) -> Elem {
        self.text = Some(text.into());
        self
    }

    pub fn child(mut self, e: Elem) -> Elem {
        self.children.push(e);
        self
    }

    pub fn children(mut self, l: impl IntoIterator<Item = Elem>) -> Elem {
        self.children.extend(l);
        self
    }

    /// The element as a document of its own.
    pub fn document(&self) -> Vec<u8> {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        self.write(0, &mut out);
        out.into_bytes()
    }

    pub fn write(&self, indent: usize, out: &mut String) {
        let _ = write!(out, "{:indent$}<{}", "", self.name);
        for (name, value) in &self.attrs {
            let _ = write!(out, " {name}=\"{}\"", escape(value));
        }
        if let Some(text) = &self.text {
            let _ = writeln!(out, ">{}</{}>", escape(text), self.name);
        } else if self.children.is_empty() {
            out.push_str(" />\n");
        } else {
            out.push_str(">\n");
            for c in &self.children {
                c.write(indent + 2, out);
            }
            let _ = writeln!(out, "{:indent$}</{}>", "", self.name);
        }
    }
}

pub fn escape(s: &str) -> String {
    panoxide_core::util::escape_xml(s, true).replace('\'', "&#39;")
}
