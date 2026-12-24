//! Block elements.

use super::super::common::read_int;
use super::{add_role, id_attr, is_block_element, is_ignored, role, words, wrapper, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text, trim_inlines};
use panoxide_core::xml::{Element, Node};

impl Reader<'_> {
    pub(super) fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        self.blocks_into(nodes, &mut out);
        out
    }

    /// The contents of the document or of an article or book in it, where
    /// articles, books and info elements add to the metadata.
    pub(super) fn document_blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        self.scoped(true, |r| r.block_nodes(nodes, &mut out));
        out
    }

    /// The contents of a note, which add to the metadata if its context does.
    pub(super) fn note_blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        self.block_nodes(nodes, &mut out);
        out
    }

    fn blocks_into(&mut self, nodes: &[Node], out: &mut Vec<Block>) {
        self.scoped(false, |r| r.block_nodes(nodes, out));
    }

    /// Runs `f` with articles and info elements adding to the metadata or not.
    fn scoped(&mut self, metadata: bool, f: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.metadata_allowed, metadata);
        f(self);
        self.metadata_allowed = outer;
    }

    fn block_nodes(&mut self, nodes: &[Node], out: &mut Vec<Block>) {
        for n in nodes {
            match n {
                Node::Elem(e) => {
                    self.document_metadata(e);
                    self.block(e, out);
                }
                _ if n.is_blank() => {}
                Node::Text(t) => {
                    let mut i = text(t);
                    trim_inlines(&mut i);
                    out.push(Block::Plain(i));
                }
            }
        }
    }

    /// Paragraphs, made by `wrap`, around the block elements among `nodes`.
    pub(super) fn mixed(&mut self, nodes: &[Node], wrap: fn(Vec<Inline>) -> Block, out: &mut Vec<Block>) {
        let is_block = |n: &Node| n.elem().is_some_and(|e| is_block_element(&e.name));
        for run in nodes.chunk_by(|a, b| !is_block(a) && !is_block(b)) {
            match &run[0] {
                Node::Elem(e) if is_block_element(&e.name) => {
                    self.document_metadata(e);
                    self.block(e, out);
                }
                _ => {
                    let i = self.trimmed_inlines(run);
                    if !i.is_empty() {
                        out.push(wrap(i));
                    }
                }
            }
        }
    }

    fn block(&mut self, e: &Element, out: &mut Vec<Block>) {
        let start = out.len();
        self.block_content(e, out);
        let Some(role) = role(e) else { return };
        if is_section(&e.name) {
            return;
        }
        for b in &mut out[start..] {
            match b {
                Block::Header(_, attr, _)
                | Block::CodeBlock(attr, _)
                | Block::Table(attr, ..)
                | Block::Div(attr, _) => add_role(attr, role),
                b => {
                    let inner = std::mem::replace(b, Block::HorizontalRule);
                    *b = Block::Div(wrapper(role), vec![inner]);
                }
            }
        }
    }

    fn block_content(&mut self, e: &Element, out: &mut Vec<Block>) {
        match e.name.as_str() {
            "para" | "simpara" | "ackno" | "biblioentry" | "bibliomisc" | "bibliomixed" => {
                self.mixed(&e.nodes, Block::Para, out)
            }
            "article" | "book" => {
                if !self.metadata_allowed {
                    self.in_book = e.is("book");
                }
                out.append(&mut self.document_blocks(&e.nodes));
            }
            "part" => {
                self.in_book = true;
                self.section(e, -1, out);
            }
            "chapter" => {
                self.in_book = true;
                self.section(e, 0, out);
            }
            "appendix" | "preface" | "glossary" | "bibliography" => self.section(e, 0, out),
            "bibliodiv" if e.child("title").is_none() => {}
            "sect1" | "refsect1" | "bibliodiv" => self.section(e, 1, out),
            "sect2" | "refsect2" => self.section(e, 2, out),
            "sect3" | "refsect3" => self.section(e, 3, out),
            "sect4" => self.section(e, 4, out),
            "sect5" => self.section(e, 5, out),
            "section" | "refsection" | "simplesect" | "qandadiv" => self.section(e, self.level + 1, out),
            "abstract" => out.push(Block::BlockQuote(self.blocks(&e.nodes))),
            "blockquote" => {
                let quote = self.titled(e, |r| r.quotation(e));
                out.push(quote);
            }
            "epigraph" => out.push(self.quotation(e)),
            "question" => self.answer(e, "Q:", out),
            "answer" => self.answer(e, "A:", out),
            "glosssee" => out.push(self.reference(e, "See")),
            "glossseealso" => out.push(self.reference(e, "See also")),
            "bridgehead" => out.push(Block::Para(vec![Inline::Strong(self.trimmed_inlines(&e.nodes))])),
            "note" | "tip" | "warning" | "caution" | "important" | "danger" => {
                let mut body = vec![title_div(e.child("title").map(|t| self.trimmed_inlines(&t.nodes)))];
                self.blocks_into(&e.nodes, &mut body);
                out.push(Block::Div(class_attr(e.attr_or_empty("id"), &e.name), body));
            }
            "formalpara" | "sidebar" | "example" | "informalexample" => {
                let informal = e.is("informalexample");
                let title = e.child("title").filter(|_| !informal);
                let mut body: Vec<_> =
                    title.map(|t| title_div(Some(self.trimmed_inlines(&t.nodes)))).into_iter().collect();
                self.blocks_into(&e.nodes, &mut body);
                let id = if informal { "" } else { e.attr_or_empty("id") };
                out.push(Block::Div(class_attr(id, &e.name), body));
            }
            "itemizedlist" => {
                let list = self.titled(e, |r| Block::BulletList(r.list_items(e)));
                out.push(list);
            }
            "orderedlist" => {
                let start = e.attr("startingnumber").and_then(read_int).unwrap_or(1);
                let style = match e.attr_or_empty("numeration") {
                    "loweralpha" => ListNumberStyle::LowerAlpha,
                    "upperalpha" => ListNumberStyle::UpperAlpha,
                    "lowerroman" => ListNumberStyle::LowerRoman,
                    "upperroman" => ListNumberStyle::UpperRoman,
                    _ => ListNumberStyle::Decimal,
                };
                let style = ListAttributes(start, style, ListNumberDelim::DefaultDelim);
                let list = self.titled(e, |r| Block::OrderedList(style, r.list_items(e)));
                out.push(list);
            }
            "calloutlist" => {
                let list =
                    self.titled(e, |r| Block::BulletList(e.children("callout").map(|c| r.blocks(&c.nodes)).collect()));
                out.push(list);
            }
            "procedure" | "substeps" => {
                let style = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
                let steps = e.children("step").map(|s| self.blocks(&s.nodes)).collect();
                out.push(Block::OrderedList(style, steps));
            }
            "variablelist" => out.push(self.definitions(e, "varlistentry", "term", "listitem")),
            "glosslist" | "glossdiv" => out.push(self.definitions(e, "glossentry", "glossterm", "glossdef")),
            "literallayout" if !words(e.attr_or_empty("class")).iter().any(|c| c == "monospaced") => {
                self.literal_layout = true;
                let lines = split_lines(self.inlines(&e.nodes));
                self.literal_layout = false;
                out.push(Block::LineBlock(lines));
            }
            "literallayout" | "programlisting" | "screen" => out.push(code_block(e)),
            "equation" => out.push(Block::Para(self.equations(e, MathType::DisplayMath))),
            "informalequation" => {
                let math = self.equations(e, MathType::DisplayMath);
                out.push(Block::Div(class_attr(e.attr_or_empty("id"), &e.name), vec![Block::Para(math)]));
            }
            "mediaobject" => out.push(Block::Para(vec![self.image(e)])),
            "figure" | "informalfigure" => out.push(self.figure(e)),
            "table" | "informaltable" => out.push(self.table(e)),
            name if is_ignored(name) => {}
            _ => self.blocks_into(&e.nodes, out),
        }
    }

    fn section(&mut self, e: &Element, depth: i64, out: &mut Vec<Block>) {
        let level = if self.in_book || depth == 0 { depth + 1 } else { depth };
        let title = e.child("title").or_else(|| e.child("info")?.child("title"));
        let title = title.map(|t| self.trimmed_inlines(&t.nodes)).unwrap_or_default();
        let mut attr = id_attr(e);
        if e.is("simplesect") {
            attr.1.push("unnumbered".to_string());
        }
        if let Some(role) = role(e) {
            attr.2.push(("role".to_string(), role.to_string()));
        }
        if let Some(short) = e.child("titleabbrev").or_else(|| e.child("info")?.child("titleabbrev")) {
            attr.2.push(("titleabbrev".to_string(), short.text()));
        }
        out.push(Block::Header(level, attr, title));
        self.level = depth;
        self.blocks_into(&e.nodes, out);
        self.level = depth - 1;
    }

    /// The block that `body` makes, below the title of `e` if it has one.
    fn titled(&mut self, e: &Element, body: impl FnOnce(&mut Self) -> Block) -> Block {
        let Some(t) = e.child("title") else { return body(self) };
        let title = title_div(Some(self.trimmed_inlines(&t.nodes)));
        Block::Div(id_attr(e), vec![title, body(self)])
    }

    fn quotation(&mut self, e: &Element) -> Block {
        let mut body = self.blocks(&e.nodes);
        if let Some(a) = e.child("attribution") {
            let mut source = vec![Inline::Str("\u{2014} ".to_string())];
            append_inlines(&mut source, self.inlines(&a.nodes));
            body.push(Block::Para(source));
        }
        Block::BlockQuote(body)
    }

    fn answer(&mut self, e: &Element, label: &str, out: &mut Vec<Block>) {
        let start = out.len();
        self.blocks_into(&e.nodes, out);
        if let Some(Block::Para(first)) = out.get_mut(start) {
            let mut labelled = vec![Inline::Strong(vec![Inline::Str(label.to_string())]), Inline::Str(" ".to_string())];
            append_inlines(&mut labelled, std::mem::take(first));
            *first = labelled;
        }
    }

    fn reference(&mut self, e: &Element, label: &str) -> Block {
        let mut out = text(label);
        push_inline(&mut out, Inline::Space);
        append_inlines(&mut out, self.trimmed_inlines(&e.nodes));
        push_inline(&mut out, Inline::Str(".".to_string()));
        Block::Para(out)
    }

    fn list_items(&mut self, list: &Element) -> Vec<Vec<Block>> {
        let compact = list.attr("spacing") == Some("compact");
        let mut items: Vec<_> = list.children("listitem").map(|i| self.blocks(&i.nodes)).collect();
        if compact {
            for b in items.iter_mut().flatten() {
                if let Block::Para(i) = b {
                    *b = Block::Plain(std::mem::take(i));
                }
            }
        }
        items
    }

    fn definitions(&mut self, list: &Element, entry: &str, term: &str, definition: &str) -> Block {
        let mut items = Vec::new();
        for e in list.children(entry) {
            let terms: Vec<_> = e.children(term).map(|t| self.trimmed_inlines(&t.nodes)).collect();
            let mut joined = Vec::new();
            for (i, t) in terms.into_iter().enumerate() {
                if i > 0 {
                    push_inline(&mut joined, Inline::Str("; ".to_string()));
                }
                append_inlines(&mut joined, t);
            }
            items.push((joined, e.children(definition).map(|d| self.blocks(&d.nodes)).collect()));
        }
        Block::DefinitionList(items)
    }

    fn figure(&mut self, e: &Element) -> Block {
        let title = e.child("title").map(|t| self.trimmed_inlines(&t.nodes)).unwrap_or_default();
        let caption = if title.is_empty() { Vec::new() } else { vec![Block::Plain(title)] };
        let mut body = self.blocks(&e.nodes);
        if let [Block::Para(i)] = &mut body[..] {
            if matches!(i[..], [Inline::Image(..)]) {
                body = vec![Block::Plain(std::mem::take(i))];
            }
        }
        Block::Figure(id_attr(e), Caption(None, caption), body)
    }
}

/// Sections whose role belongs to the header alone.
fn is_section(name: &str) -> bool {
    matches!(
        name,
        "sect1"
            | "sect2"
            | "sect3"
            | "sect4"
            | "sect5"
            | "section"
            | "refsect1"
            | "refsect2"
            | "refsect3"
            | "refsection"
            | "simplesect"
            | "qandadiv"
            | "bibliography"
            | "bibliodiv"
    )
}

fn class_attr(id: &str, class: &str) -> Attr {
    Attr(id.to_string(), vec![class.to_string()], Vec::new())
}

fn title_div(title: Option<Vec<Inline>>) -> Block {
    let body = title.filter(|t| !t.is_empty()).map(Block::Plain).into_iter().collect();
    Block::Div(class_attr("", "title"), body)
}

fn code_block(e: &Element) -> Block {
    let mut attr = id_attr(e);
    attr.1.extend(e.attr("language").filter(|l| !l.is_empty()).map(String::from));
    if e.attr("linenumbering") == Some("numbered") {
        attr.1.push("numberLines".to_string());
    }
    if let Some(role) = role(e) {
        attr.2.push(("role".to_string(), role.to_string()));
    }
    Block::CodeBlock(attr, e.text().trim_matches('\n').to_string())
}

/// Splits inlines at top-level line breaks.
fn split_lines(inlines: Vec<Inline>) -> Vec<Vec<Inline>> {
    let mut lines = vec![Vec::new()];
    for i in inlines {
        match i {
            Inline::LineBreak => lines.push(Vec::new()),
            i => lines.last_mut().unwrap().push(i),
        }
    }
    lines
}

/// White space collapsed as in inline code.
pub(super) fn normalize_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
