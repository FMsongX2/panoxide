//! Inline elements.

use super::blocks::normalize_spaces;
use super::{add_role, id_attr, role, words, wrapper, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text, trim_inlines};
use panoxide_core::util::escape_xml;
use panoxide_core::xml::{Element, Node};

const DOCBOOK_NAMESPACE: &str = "http://docbook.org/ns/docbook";
const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

impl Reader<'_> {
    pub(super) fn inlines(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let mut out = Vec::new();
        for n in nodes {
            append_inlines(&mut out, self.node_inlines(n));
        }
        out
    }

    pub(super) fn trimmed_inlines(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let mut i = self.inlines(nodes);
        trim_inlines(&mut i);
        i
    }

    fn node_inlines(&mut self, n: &Node) -> Vec<Inline> {
        match n {
            Node::Text(t) if self.literal_layout => literal_text(t),
            Node::Text(t) => text(t),
            Node::Elem(e) => {
                let mut i = self.inline(e);
                if !e.is("emphasis") {
                    mark_role(&mut i, e);
                }
                i
            }
        }
    }

    /// The contents of several elements with a separator in between.
    pub(super) fn join<'e>(&mut self, items: impl Iterator<Item = &'e Element>, sep: &[Inline]) -> Vec<Inline> {
        let mut out = Vec::new();
        for (i, e) in items.enumerate() {
            if i > 0 {
                append_inlines(&mut out, sep.to_vec());
            }
            let mut i = self.inlines(&e.nodes);
            mark_role(&mut i, e);
            append_inlines(&mut out, i);
        }
        out
    }

    fn inline(&mut self, e: &Element) -> Vec<Inline> {
        vec![match e.name.as_str() {
            "anchor" => Inline::Span(id_attr(e), Vec::new()),
            "phrase" if e.attr("id").is_some_and(|i| !i.is_empty()) || role(e).is_some() => {
                let attr = Attr(e.attr_or_empty("id").to_string(), words(e.attr_or_empty("role")), Vec::new());
                Inline::Span(attr, self.inlines(&e.nodes))
            }
            "indexterm" => Inline::Span(index_attr(e), Vec::new()),
            "equation" | "informalequation" => return self.equations(e, MathType::DisplayMath),
            "inlineequation" => return self.equations(e, MathType::InlineMath),
            "subscript" => Inline::Subscript(self.inlines(&e.nodes)),
            "superscript" => Inline::Superscript(self.inlines(&e.nodes)),
            "inlinemediaobject" => self.image(e),
            "foreignphrase" | "wordasword" => Inline::Emph(self.inlines(&e.nodes)),
            "emphasis" => {
                let body = self.inlines(&e.nodes);
                match e.attr_or_empty("role") {
                    "bf" | "bold" | "strong" => Inline::Strong(body),
                    "strikethrough" => Inline::Strikeout(body),
                    "underline" => Inline::Underline(body),
                    _ => Inline::Emph(body),
                }
            }
            "quote" => {
                let kind = if self.single_quotes { QuoteType::SingleQuote } else { QuoteType::DoubleQuote };
                self.single_quotes = !self.single_quotes;
                let body = self.inlines(&e.nodes);
                self.single_quotes = !self.single_quotes;
                Inline::Quoted(kind, body)
            }
            "simplelist" => {
                let mut out = Vec::new();
                for (i, m) in e.children("member").enumerate() {
                    if i > 0 {
                        push_inline(&mut out, Inline::Str(",".to_string()));
                        push_inline(&mut out, Inline::Space);
                    }
                    append_inlines(&mut out, self.trimmed_inlines(&m.nodes));
                }
                return out;
            }
            "segmentedlist" => return self.segmented_list(e),
            "classname" | "code" | "command" | "computeroutput" | "constant" | "envar" | "filename" | "function"
            | "literal" | "markup" | "option" | "parameter" | "prompt" | "symbol" | "systemitem" | "type"
            | "userinput" | "varname" => {
                let mut attr = id_attr(e);
                attr.1.extend(e.attr("language").filter(|l| !l.is_empty()).map(String::from));
                Inline::Code(attr, normalize_spaces(&e.text()))
            }
            "varargs" => Inline::Code(Attr::empty(), "(...)".to_string()),
            "citerefentry" => {
                let name = e.child("refentrytitle").map(Element::own_text).unwrap_or_default();
                let volume = e.child("manvolnum").map(|v| format!("({})", v.own_text())).unwrap_or_default();
                Inline::Code(Attr(String::new(), vec![e.name.clone()], Vec::new()), name + &volume)
            }
            "optional" => return self.enclosed(e, "[", "]"),
            "replaceable" => return self.enclosed(e, "<", ">"),
            "keycap" => Inline::Str(e.own_text()),
            "keycombo" => {
                let mut keys = Vec::new();
                for (i, n) in e.nodes.iter().enumerate() {
                    if i > 0 {
                        push_inline(&mut keys, Inline::Str("+".to_string()));
                    }
                    append_inlines(&mut keys, self.node_inlines(n));
                }
                Inline::Span(Attr(String::new(), vec![e.name.clone()], Vec::new()), keys)
            }
            "menuchoice" => {
                let items = e.elements().filter(|c| {
                    matches!(c.name.as_str(), "guimenu" | "guimenuitem" | "guisubmenu")
                });
                let sep = [Inline::Space, Inline::Str(">".to_string()), Inline::Space];
                Inline::Span(Attr(String::new(), vec![e.name.clone()], Vec::new()), self.join(items, &sep))
            }
            "xref" => {
                let target = format!("#{}", e.attr_or_empty("linkend"));
                Inline::Link(Attr::empty(), self.xref_text(e), Target(target, String::new()))
            }
            "email" => {
                let address = e.own_text();
                let target = Target(format!("mailto:{address}"), String::new());
                Inline::Link(Attr::empty(), vec![Inline::Str(address)], target)
            }
            "uri" => {
                let uri = e.own_text();
                Inline::Link(Attr::empty(), vec![Inline::Str(uri.clone())], Target(uri, String::new()))
            }
            "ulink" => {
                let target = Target(e.attr_or_empty("url").to_string(), String::new());
                Inline::Link(Attr::empty(), self.inlines(&e.nodes), target)
            }
            "link" => {
                let href = match e.attr("href") {
                    Some(h) => h.to_string(),
                    None => format!("#{}", e.attr_or_empty("linkend")),
                };
                let mut label = self.inlines(&e.nodes);
                if label.is_empty() {
                    label.push(Inline::Str(href.clone()));
                }
                let attr = Attr(e.attr_or_empty("id").to_string(), words(e.attr_or_empty("role")), Vec::new());
                Inline::Link(attr, label, Target(href, String::new()))
            }
            "footnote" => Inline::Note(self.note_blocks(&e.nodes)),
            "pi-asciidoc-br" => Inline::LineBreak,
            "affiliation" | "title" => return Vec::new(),
            _ => return self.inlines(&e.nodes),
        }]
    }

    fn enclosed(&mut self, e: &Element, open: &str, close: &str) -> Vec<Inline> {
        let mut out = vec![Inline::Str(open.to_string())];
        append_inlines(&mut out, self.trimmed_inlines(&e.nodes));
        push_inline(&mut out, Inline::Str(close.to_string()));
        out
    }

    fn segmented_list(&mut self, e: &Element) -> Vec<Inline> {
        let mut out = vec![Inline::LineBreak];
        if let Some(t) = e.child("title") {
            let title = self.trimmed_inlines(&t.nodes);
            if !title.is_empty() {
                push_inline(&mut out, Inline::Strong(title));
                push_inline(&mut out, Inline::LineBreak);
            }
        }
        let titles: Vec<_> = e.children("segtitle").map(|t| self.trimmed_inlines(&t.nodes)).collect();
        for item in e.children("seglistitem") {
            for (title, seg) in titles.iter().zip(item.children("seg")) {
                let mut title = title.clone();
                push_inline(&mut title, Inline::Str(":".to_string()));
                push_inline(&mut out, Inline::Strong(title));
                push_inline(&mut out, Inline::Space);
                append_inlines(&mut out, self.trimmed_inlines(&seg.nodes));
                push_inline(&mut out, Inline::LineBreak);
            }
        }
        out
    }

    /// Text for a cross reference, which depends on the element referred to.
    fn xref_text(&self, e: &Element) -> Vec<Inline> {
        let unknown = || vec![Inline::Str("???".to_string())];
        let find = |id: &str| self.ids.get(id).copied();
        if let Some(end) = e.attr("endterm") {
            return find(end).map_or_else(unknown, |t| text(&t.own_text()));
        }
        let Some(target) = find(e.attr_or_empty("linkend")) else {
            return unknown();
        };
        if let Some(label) = target.attr("xreflabel").filter(|l| !l.is_empty()) {
            return text(label);
        }
        let descendant = match target.name.as_str() {
            "book" | "part" | "chapter" | "section" | "sect1" | "sect2" | "sect3" | "sect4" | "sect5" | "figure"
            | "table" => "title",
            "cmdsynopsis" => "command",
            "funcsynopsis" => "function",
            name => return vec![Inline::Str(format!("{name}_title"))],
        };
        target.find(&|c| c.is(descendant)).map_or_else(unknown, |t| text(&t.own_text()))
    }

    /// Formulas given as MathML come before those given as text.
    pub(super) fn equations(&mut self, e: &Element, kind: MathType) -> Vec<Inline> {
        let mathml = e
            .children("math")
            .filter(|m| m.ns.as_deref() == Some(MATHML_NAMESPACE))
            .filter_map(|m| panoxide_math::mathml_element_to_tex(m).ok());
        let phrases = e.children("mathphrase").map(inner_xml);
        mathml.chain(phrases).map(|tex| Inline::Math(kind, tex)).collect()
    }

    pub(super) fn image(&mut self, e: &Element) -> Inline {
        let alt = e.elements().find(|c| matches!(c.name.as_str(), "textobject" | "caption" | "alt"));
        let alt = alt.map(|a| self.trimmed_inlines(&a.nodes)).unwrap_or_default();
        let Some(object) = e.find(&|c| c.is("imageobject")) else {
            return Inline::Image(Attr::empty(), alt, Target::default());
        };
        let title = object.child("objectinfo").and_then(|i| i.child("title")).map(Element::own_text);
        let mut attr = Attr::empty();
        let mut url = String::new();
        if let Some(data) = object.child("imagedata") {
            url = data.attr_or_empty("fileref").to_string();
            attr = Attr(data.attr_or_empty("id").to_string(), words(data.attr_or_empty("role")), Vec::new());
            for (key, name) in [("width", "width"), ("depth", "height")] {
                if let Some(v) = data.attr(key).filter(|v| !v.is_empty()) {
                    attr.2.push((name.to_string(), v.to_string()));
                }
            }
        }
        Inline::Image(attr, alt, Target(url, title.unwrap_or_default()))
    }
}

/// Attaches the role of an element to an inline it produced.
fn mark_role(inlines: &mut [Inline], e: &Element) {
    let Some(role) = role(e) else { return };
    for i in inlines {
        match i {
            Inline::Span(attr, _) | Inline::Code(attr, _) | Inline::Link(attr, ..) | Inline::Image(attr, ..) => {
                add_role(attr, role)
            }
            i => {
                let inner = std::mem::replace(i, Inline::Space);
                *i = Inline::Span(wrapper(role), vec![inner]);
            }
        }
    }
}

/// Text whose line breaks are kept and whose spaces become non-breaking.
fn literal_text(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push(Inline::LineBreak);
        }
        out.push(Inline::Str(line.replace(' ', "\u{a0}")));
    }
    out
}

fn index_attr(e: &Element) -> Attr {
    let mut attr = id_attr(e);
    attr.1.push(e.name.clone());
    attr.1.extend(words(e.attr_or_empty("role")));
    if let Some(role) = role(e) {
        attr.2.push(("role".to_string(), role.to_string()));
    }
    for part in ["primary", "secondary", "tertiary", "see", "seealso"] {
        if let Some(c) = e.children(part).find(|c| c.ns.as_deref() == Some(DOCBOOK_NAMESPACE)) {
            attr.2.push((part.to_string(), c.text()));
        }
    }
    for name in ["significance", "startref", "scope", "class"] {
        if let Some(v) = e.attr(name) {
            attr.2.push((name.to_string(), v.to_string()));
        }
    }
    attr
}

/// Contents of an element as XML without namespace prefixes. Text directly
/// inside the element is not escaped.
fn inner_xml(e: &Element) -> String {
    let mut out = String::new();
    for n in &e.nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Elem(e) => write_xml(e, &mut out),
        }
    }
    out
}

fn write_xml(e: &Element, out: &mut String) {
    let escape = |s: &str| escape_xml(s, true).replace('\'', "&#39;");
    out.push('<');
    out.push_str(&e.name);
    for a in &e.attrs {
        out.push_str(&format!(" {}=\"{}\"", a.name, escape(&a.value)));
    }
    if e.nodes.is_empty() {
        out.push_str(" />");
        return;
    }
    out.push('>');
    for n in &e.nodes {
        match n {
            Node::Text(t) => out.push_str(&escape(t)),
            Node::Elem(e) => write_xml(e, out),
        }
    }
    out.push_str(&format!("</{}>", e.name));
}
