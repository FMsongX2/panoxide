//! Block elements.

use super::super::common::read_int;
use super::super::table::{alignment, column_specs, columns};
use super::inlines::{code_attr, formula, image, labelled_formula};
use super::{id_attr, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::{self, append_inlines, push_inline, text, trim_inlines};
use panoxide_core::xml::{Element, Node};

/// Whether an element interrupts a paragraph.
fn is_block_element(e: &Element) -> bool {
    match e.name.as_str() {
        "ack"
        | "address"
        | "answer"
        | "answer-set"
        | "array"
        | "boxed-text"
        | "chem-struct-wrap"
        | "code"
        | "def-list"
        | "disp-formula-group"
        | "disp-quote"
        | "explanation"
        | "fig"
        | "fig-group"
        | "graphic"
        | "list"
        | "media"
        | "p"
        | "preformat"
        | "question"
        | "question-wrap"
        | "question-wrap-group"
        | "related-article"
        | "speech"
        | "statement"
        | "supplementary-material"
        | "table-wrap"
        | "table-wrap-group"
        | "verse-group" => true,
        "alternatives" => formula(e, MathType::DisplayMath).is_none(),
        // A formula without label or graphics stays in the text.
        "disp-formula" => {
            let mut children = e.elements();
            match (children.next(), children.next()) {
                (Some(_), None) => labelled_formula(e, MathType::DisplayMath).is_none(),
                _ => true,
            }
        }
        _ => false,
    }
}

/// Elements that are sections when they have a title.
fn is_section(name: &str) -> bool {
    matches!(
        name,
        "abstract"
            | "ack"
            | "answer"
            | "answer-set"
            | "app"
            | "app-group"
            | "author-comment"
            | "author-notes"
            | "back"
            | "bio"
            | "dedication"
            | "explanation"
            | "foreword"
            | "glossary"
            | "index"
            | "index-div"
            | "index-group"
            | "kwd-group"
            | "legend"
            | "list-item"
            | "notes"
            | "option"
            | "preface"
            | "question"
            | "question-preamble"
            | "question-wrap-group"
            | "sec"
            | "statement"
            | "supplement"
            | "table-wrap-foot"
            | "toc"
            | "toc-div"
            | "toc-entry"
            | "toc-group"
            | "trans-abstract"
            | "verse-group"
    )
}

impl<'a> Reader<'a> {
    pub(super) fn blocks(&mut self, nodes: &'a [Node]) -> Vec<Block> {
        let mut out = Vec::new();
        self.blocks_into(nodes, &mut out);
        out
    }

    fn blocks_into(&mut self, nodes: &'a [Node], out: &mut Vec<Block>) {
        for n in nodes {
            match n {
                Node::Elem(e) => self.block(e, out),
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
    fn mixed(&mut self, nodes: &'a [Node], wrap: fn(Vec<Inline>) -> Block, out: &mut Vec<Block>) {
        let is_block = |n: &Node| n.elem().is_some_and(is_block_element);
        for run in nodes.chunk_by(|a, b| !is_block(a) && !is_block(b)) {
            match &run[0] {
                Node::Elem(e) if is_block_element(e) => self.block(e, out),
                _ => {
                    let i = self.trimmed_inlines(run);
                    if !i.is_empty() {
                        out.push(wrap(i));
                    }
                }
            }
        }
    }

    fn block(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        match e.name.as_str() {
            "p" => self.mixed(&e.nodes, Block::Para, out),
            "article-meta" | "book-meta" | "custom-meta" | "journal-meta" => self.metadata(e),
            "processing-meta" | "title" | "label" | "index-title-group" | "toc-title-group" => {}
            "fn-group" => self.collect_notes(e),
            "book" | "book-part-wrapper" => {
                self.in_book = true;
                self.blocks_into(&e.nodes, out);
            }
            "code" | "preformat" => out.push(Block::CodeBlock(code_attr(e), e.text().trim_matches('\n').to_string())),
            "disp-quote" => {
                self.heading(e, None, self.level + 1, out);
                let mut body = self.nested_blocks(e, self.level + 1);
                if let Some(a) = e.child("attrib") {
                    let mut source = vec![Inline::Str("\u{2014} ".to_string())];
                    append_inlines(&mut source, self.inlines(&a.nodes));
                    body.push(Block::Para(source));
                }
                out.push(Block::BlockQuote(body));
            }
            "list" | "def-list" => {
                self.heading(e, None, self.level + 1, out);
                self.level += 1;
                out.push(if e.is("list") { self.list(e) } else { self.definitions(e) });
                self.level -= 1;
            }
            "ref-list" => self.reference_list(e, out),
            "disp-formula" if formula(e, MathType::DisplayMath).is_none() => out.push(self.container(e)),
            "disp-formula" => {
                out.extend(labelled_formula(e, MathType::DisplayMath).map(|math| Block::Para(vec![math])))
            }
            "alternatives" => match formula(e, MathType::DisplayMath) {
                Some(math) => out.push(Block::Para(vec![math])),
                None => self.blocks_into(&e.nodes, out),
            },
            "graphic" => out.push(Block::Para(vec![image(e)])),
            "fig" => out.push(self.figure(e)),
            "fig-group" | "table-wrap" => out.push(self.container(e)),
            "caption" if self.in_figure => {}
            "caption" => {
                let mut body = Vec::new();
                self.heading(e, None, 6, &mut body);
                body.extend(self.nested_blocks(e, 6));
                let mut attr = id_attr(e);
                attr.1.push(e.name.clone());
                out.push(Block::Div(attr, body));
            }
            "table" => out.push(self.table(e)),
            name if is_section(name) => {
                let default = match name {
                    "dedication" => Some("Dedication"),
                    "foreword" => Some("Foreword"),
                    "preface" => Some("Preface"),
                    _ => None,
                };
                self.heading(e, default, self.level + 1, out);
                out.extend(self.nested_blocks(e, self.level + 1));
            }
            _ => self.blocks_into(&e.nodes, out),
        }
    }

    /// Contents of a section at the given depth.
    fn nested_blocks(&mut self, e: &'a Element, level: i64) -> Vec<Block> {
        let outer = std::mem::replace(&mut self.level, level);
        let blocks = self.blocks(&e.nodes);
        self.level = outer;
        blocks
    }

    /// A header for the title of `e`, unless the title is blank or suppressed.
    fn heading(&mut self, e: &'a Element, default: Option<&str>, level: i64, out: &mut Vec<Block>) {
        let grouped = |name| e.child(name)?.child("title");
        let mut level = level + i64::from(self.in_book);
        let title = if let Some(t) = e.child("title") {
            if t.attr("suppress") == Some("yes") {
                return;
            }
            let title = self.trimmed_inlines(&t.nodes);
            if let Some(display) = t.attr("display-as").filter(|_| !title.is_empty()) {
                match read_int(display) {
                    Some(n) => level = n,
                    None => self.bad_level = true,
                }
            }
            title
        } else if let Some(default) = default {
            text(default)
        } else if let Some(t) = grouped("index-title-group").or_else(|| grouped("toc-title-group")) {
            self.trimmed_inlines(&t.nodes)
        } else {
            return;
        };
        if !title.is_empty() {
            out.push(Block::Header(level, id_attr(e), title));
        }
    }

    /// A `Div` with the name of the element as its class.
    fn container(&mut self, e: &'a Element) -> Block {
        let mut attr = id_attr(e);
        attr.1.push(e.name.clone());
        Block::Div(attr, self.blocks(&e.nodes))
    }

    fn list(&mut self, e: &'a Element) -> Block {
        let items = e.children("list-item").map(|i| self.blocks(&i.nodes)).collect();
        let style = match e.attr_or_empty("list-type") {
            "bullet" => return Block::BulletList(items),
            "roman-lower" => ListNumberStyle::LowerRoman,
            "roman-upper" => ListNumberStyle::UpperRoman,
            "alpha-lower" => ListNumberStyle::LowerAlpha,
            "alpha-upper" => ListNumberStyle::UpperAlpha,
            _ => ListNumberStyle::DefaultStyle,
        };
        let label = e.child("list-item").and_then(|i| i.find(&|c| c.is("label")));
        let start = label.and_then(|l| read_int(&l.own_text())).unwrap_or(1);
        Block::OrderedList(ListAttributes(start, style, ListNumberDelim::DefaultDelim), items)
    }

    fn definitions(&mut self, e: &'a Element) -> Block {
        let mut items = Vec::new();
        for item in e.children("def-item") {
            let mut terms = Vec::new();
            for (i, t) in item.children("term").enumerate() {
                if i > 0 {
                    push_inline(&mut terms, Inline::Str("; ".to_string()));
                }
                append_inlines(&mut terms, self.trimmed_inlines(&t.nodes));
            }
            items.push((terms, item.children("def").map(|d| self.blocks(&d.nodes)).collect()));
        }
        Block::DefinitionList(items)
    }

    /// The parts of the caption become lines of one paragraph.
    fn figure(&mut self, e: &'a Element) -> Block {
        let mut caption = Vec::new();
        for (i, part) in e.child("caption").into_iter().flat_map(Element::elements).enumerate() {
            if i > 0 {
                push_inline(&mut caption, Inline::LineBreak);
            }
            append_inlines(&mut caption, self.trimmed_inlines(&part.nodes));
        }
        let caption = if caption.is_empty() { Vec::new() } else { vec![Block::Plain(caption)] };
        self.in_figure = true;
        let body = self.blocks(&e.nodes);
        self.in_figure = false;
        Block::Figure(id_attr(e), Caption(None, caption), body)
    }

    fn table(&mut self, e: &'a Element) -> Block {
        let caption = e.elements().find(|c| c.is("title") || c.is("caption"));
        let caption = caption.map(|c| self.trimmed_inlines(&c.nodes)).unwrap_or_default();
        let caption = if caption.is_empty() { Vec::new() } else { vec![Block::Plain(caption)] };
        let group = e.child("tgroup").unwrap_or(e);
        let head = group.child("thead").map(|h| self.rows(h)).unwrap_or_default();
        let bodies: Vec<_> = group.children("tbody").map(|b| self.rows(b)).collect();
        let foot = group.child("tfoot").map(|f| self.rows(f)).unwrap_or_default();
        let count = bodies.iter().take(1).flatten().map(|r| r.1.len()).max().unwrap_or(0);
        builder::table(
            Attr::empty(),
            Caption(None, caption),
            columns(&column_specs(group), count, 1.0),
            TableHead(Attr::empty(), head),
            bodies.into_iter().map(|rows| TableBody(Attr::empty(), 0, Vec::new(), rows)).collect(),
            TableFoot(Attr::empty(), foot),
        )
    }

    fn rows(&mut self, section: &'a Element) -> Vec<Row> {
        let mut rows = Vec::new();
        for r in section.elements().filter(|r| r.is("row") || r.is("tr")) {
            let mut cells = Vec::new();
            for c in r.elements().filter(|c| c.is("entry") || c.is("td") || c.is("th")) {
                let span = |name| c.attr(name).and_then(read_int).unwrap_or(1);
                let mut blocks = Vec::new();
                self.mixed(&c.nodes, Block::Plain, &mut blocks);
                cells.push(Cell(Attr::empty(), alignment(c), span("rowspan"), span("colspan"), blocks));
            }
            rows.push(Row(Attr::empty(), cells));
        }
        rows
    }
}
