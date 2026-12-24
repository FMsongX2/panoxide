//! A small XML tree for the parts of a reference presentation that are
//! rewritten, and the escaping used for all generated markup.

use panoxide_core::xml;

pub const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Elem(Elem),
    Text(String),
}

/// An element; names keep their namespace prefix as written.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Elem {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Node>,
}

impl Node {
    pub fn write(&self, out: &mut String) {
        match self {
            Node::Elem(e) => e.write(out),
            Node::Text(t) => escape_into(t, out),
        }
    }
}

impl Elem {
    pub fn new(name: &str, attrs: &[(&str, &str)]) -> Self {
        Elem {
            name: name.into(),
            attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            kids: Vec::new(),
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn elems(&self) -> impl Iterator<Item = &Elem> {
        self.kids.iter().filter_map(|n| if let Node::Elem(e) = n { Some(e) } else { None })
    }

    pub fn child(&self, name: &str) -> Option<&Elem> {
        self.elems().find(|e| e.name == name)
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Elem> {
        self.kids.iter_mut().find_map(|n| match n {
            Node::Elem(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    /// Follows a path of child names.
    pub fn path(&self, names: &[&str]) -> Option<&Elem> {
        names.iter().try_fold(self, |e, n| e.child(n))
    }

    /// Writes the start tag without its `>`.
    pub fn write_start(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            escape_into(v, out);
            out.push('"');
        }
    }

    pub fn write(&self, out: &mut String) {
        self.write_start(out);
        if self.kids.is_empty() {
            out.push_str(" />");
            return;
        }
        out.push('>');
        self.kids.iter().for_each(|k| k.write(out));
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }

    /// The element as a complete document.
    pub fn document(&self) -> Vec<u8> {
        let mut s = String::from(DECL);
        self.write(&mut s);
        s.into_bytes()
    }
}

pub fn escape_into(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(i) = rest.find(['&', '<', '>', '"', '\'']) {
        out.push_str(&rest[..i]);
        out.push_str(match rest.as_bytes()[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => "&#39;",
        });
        rest = &rest[i + 1..];
    }
    out.push_str(rest);
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    escape_into(s, &mut out);
    out
}

/// Parses a document and returns its root element.
pub fn parse(bytes: &[u8]) -> Result<Elem, String> {
    panoxide_core::xml::parse(&String::from_utf8_lossy(bytes)).map(Elem::from)
}

impl From<xml::Element> for Elem {
    fn from(e: xml::Element) -> Self {
        let name = |prefix: Option<String>, name: String| match prefix {
            Some(p) => format!("{p}:{name}"),
            None => name,
        };
        Elem {
            name: name(e.prefix, e.name),
            attrs: e.attrs.into_iter().map(|a| (name(a.prefix, a.name), a.value)).collect(),
            kids: e
                .nodes
                .into_iter()
                .map(|n| match n {
                    xml::Node::Elem(e) => Node::Elem(e.into()),
                    xml::Node::Text(t) => Node::Text(t),
                })
                .collect(),
        }
    }
}
