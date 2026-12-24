//! Inline elements.

use super::{id_attr, reference_id, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, text, trim_inlines};
use panoxide_core::xml::{Element, Node, XLINK_NAMESPACE};

const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

impl<'a> Reader<'a> {
    pub(super) fn inlines(&mut self, nodes: &'a [Node]) -> Vec<Inline> {
        let mut out = Vec::new();
        for n in nodes {
            let part = match n {
                Node::Text(t) => text(t),
                Node::Elem(e) => self.inline(e),
            };
            append_inlines(&mut out, part);
        }
        out
    }

    pub(super) fn trimmed_inlines(&mut self, nodes: &'a [Node]) -> Vec<Inline> {
        let mut i = self.inlines(nodes);
        trim_inlines(&mut i);
        i
    }

    fn inline(&mut self, e: &'a Element) -> Vec<Inline> {
        vec![match e.name.as_str() {
            "italic" => Inline::Emph(self.inlines(&e.nodes)),
            "bold" => Inline::Strong(self.inlines(&e.nodes)),
            "strike" => Inline::Strikeout(self.inlines(&e.nodes)),
            "sub" => Inline::Subscript(self.inlines(&e.nodes)),
            "sup" => Inline::Superscript(self.inlines(&e.nodes)),
            "underline" => Inline::Underline(self.inlines(&e.nodes)),
            "sc" => Inline::SmallCaps(self.inlines(&e.nodes)),
            "monospace" | "code" => Inline::Code(code_attr(e), e.text()),
            "disp-quote" => {
                let kind = if self.single_quotes { QuoteType::SingleQuote } else { QuoteType::DoubleQuote };
                self.single_quotes = !self.single_quotes;
                let body = self.inlines(&e.nodes);
                self.single_quotes = !self.single_quotes;
                Inline::Quoted(kind, body)
            }
            "break" => Inline::LineBreak,
            "fn" => Inline::Note(self.blocks(&e.nodes)),
            "inline-graphic" => image(e),
            "xref" => self.reference_link(e),
            "ext-link" => {
                let href = match e.attr_ns(XLINK_NAMESPACE, "href") {
                    Some(href) => href.to_string(),
                    None => match self.referenced_note(e) {
                        Some(note) => return vec![note],
                        None => format!("#{}", e.attr_or_empty("rid")),
                    },
                };
                let title = e.attr_ns(XLINK_NAMESPACE, "title").unwrap_or_default();
                let mut label = self.inlines(&e.nodes);
                if label.is_empty() {
                    label.push(Inline::Str(href.clone()));
                }
                Inline::Link(id_attr(e), label, Target(href, title.to_string()))
            }
            "uri" => {
                let uri = e.own_text();
                Inline::Link(Attr::empty(), vec![Inline::Str(uri.clone())], Target(uri, String::new()))
            }
            "email" => {
                let address = e.own_text();
                let target = Target(format!("mailto:{address}"), String::new());
                Inline::Link(Attr::empty(), vec![Inline::Str(address)], target)
            }
            "inline-formula" => return labelled_formula(e, MathType::InlineMath).into_iter().collect(),
            "disp-formula" => return labelled_formula(e, MathType::DisplayMath).into_iter().collect(),
            "tex-math" => Inline::Math(MathType::InlineMath, e.own_text()),
            "math" if is_mathml(e) => Inline::Math(MathType::InlineMath, mathml_tex(e)),
            "alternatives" => match formula(e, MathType::InlineMath) {
                Some(math) => math,
                None => return self.inlines(&e.nodes),
            },
            _ => return self.inlines(&e.nodes),
        }]
    }

    /// The note that `e` refers to, unless it is not to be shown here.
    fn referenced_note(&mut self, e: &'a Element) -> Option<Inline> {
        if !self.resolve_notes {
            return None;
        }
        let id = e.attr_or_empty("rid");
        self.wanted_notes.insert(id);
        self.notes.get(id).cloned().map(Inline::Note)
    }

    fn reference_link(&mut self, e: &'a Element) -> Inline {
        let rid = e.attr_or_empty("rid");
        let kind = e.attr_or_empty("ref-type");
        if kind == "bibr" {
            let cite = |id: &str| Citation {
                id: reference_id(id),
                prefix: Vec::new(),
                suffix: Vec::new(),
                mode: CitationMode::NormalCitation,
                note_num: 0,
                hash: 0,
            };
            return Inline::Cite(rid.split_whitespace().map(cite).collect(), self.inlines(&e.nodes));
        }
        if let Some(note) = self.referenced_note(e) {
            return note;
        }
        let mut attr = id_attr(e);
        if !kind.is_empty() {
            attr.2.push(("ref-type".to_string(), kind.to_string()));
        }
        Inline::Link(attr, self.inlines(&e.nodes), Target(format!("#{rid}"), String::new()))
    }
}

pub(super) fn code_attr(e: &Element) -> Attr {
    let mut attr = id_attr(e);
    attr.1.extend(e.attr("language").filter(|l| !l.is_empty()).map(String::from));
    attr
}

pub(super) fn image(e: &Element) -> Inline {
    let mut attr = id_attr(e);
    attr.1 = e.attr_or_empty("role").split_whitespace().map(String::from).collect();
    let alt = e.find(&|c| c.is("alt-text")).map(|a| text(&a.own_text())).unwrap_or_default();
    let target = Target(e.attr_or_empty("href").to_string(), e.attr_or_empty("title").to_string());
    Inline::Image(attr, alt, target)
}

fn is_mathml(e: &Element) -> bool {
    e.is("math") && e.ns.as_deref() == Some(MATHML_NAMESPACE)
}

fn mathml_tex(e: &Element) -> String {
    panoxide_math::mathml_element_to_tex(e).unwrap_or_default()
}

/// The formula of an element that may offer several representations.
pub(super) fn labelled_formula(e: &Element, kind: MathType) -> Option<Inline> {
    formula(e.find(&|c| c.is("alternatives")).unwrap_or(e), kind)
}

/// The formula among the children of `e`, preferring TeX to MathML.
pub(super) fn formula(e: &Element, kind: MathType) -> Option<Inline> {
    let tex = match e.child("tex-math") {
        Some(tex) => tex.own_text(),
        None => mathml_tex(e.elements().find(|c| is_mathml(c))?),
    };
    Some(Inline::Math(kind, tex))
}
