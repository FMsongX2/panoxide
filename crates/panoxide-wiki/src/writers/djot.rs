//! Djot.
//!
//! The document model, the rendering and the identifiers of headings are
//! ported from djot 0.1.4 (`Djot.AST`, `Djot.Djot`, `Djot.Blocks`).
//! Copyright (c) 2023 John MacFarlane. License: MIT (see `licenses/djot.txt`).

use super::common::*;
use panoxide_core::ast::{
    self, Alignment, Attr, Block, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Pandoc, QuoteType, Table,
    Target,
};
use panoxide_core::util::stringify;
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{
    after_break, blankline, cblock, char, cr, hang, hcat, lblock, literal, prefixed, rblock, space, vcat, vfill, vsep,
    Doc,
};
use panoxide_writer::{list_marker, make_sections, SectionOptions, SimpleTable};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Writes `djot`.
pub fn write_djot(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let body = render(&doc.blocks, opts, true);
    if opts.template.is_none() {
        return finish_with(opts, env, body, Default::default(), true);
    }
    let ctx = context(
        doc,
        opts,
        env,
        &mut &*opts,
        |opts, bs, _| Ok(render(bs, opts, false)),
        |opts, i, _| Ok(render(&[Block::Plain(i.to_vec())], opts, false).chomp()),
    )?;
    finish_with(opts, env, body, ctx, true)
}

type Attrs = Vec<(String, String)>;

struct Node<T> {
    attrs: Attrs,
    item: T,
}

enum Item {
    Str(String),
    SoftBreak,
    HardBreak,
    /// Inlines between delimiters.
    Marked(char, Vec<Node<Item>>),
    Verbatim(String),
    Math(MathType, String),
    Span(Vec<Node<Item>>),
    Link(Vec<Node<Item>>, Destination),
    Image(Vec<Node<Item>>, Destination),
    /// Email address or URL in angle brackets.
    Auto(String),
    Raw(String, String),
    Footnote(usize),
}

/// A term and what it means.
type Definition = (Vec<Node<Item>>, Vec<Node<Part>>);

enum Destination {
    Direct(String),
    Reference(String),
}

enum Part {
    Para(Vec<Node<Item>>),
    Section(Vec<Node<Part>>),
    Heading(i64, Vec<Node<Item>>),
    Quote(Vec<Node<Part>>),
    Code(String, String),
    Raw(String),
    Div(Vec<Node<Part>>),
    Ordered(ListAttributes, bool, Vec<Vec<Node<Part>>>),
    Bullet(bool, Vec<Vec<Node<Part>>>),
    Definitions(bool, Vec<Definition>),
    Break,
    Table(Vec<Node<Part>>, Vec<Alignment>, bool, Vec<Vec<Vec<Node<Item>>>>),
}

fn render(blocks: &[Block], opts: &WriterOptions, sections: bool) -> Doc {
    let mut c = Converter { reference_links: opts.reference_links, ..Default::default() };
    let parts =
        if sections { c.blocks(&make_sections(&SectionOptions::default(), blocks.to_vec())) } else { c.blocks(blocks) };
    let mut r = Renderer {
        auto_ids: c.auto_ids,
        note_order: HashMap::new(),
        after_space: true,
        nesting: [0; 6],
        bullet: None,
        preserve: opts.wrap == WrapOption::Preserve,
    };
    let body = r.parts(&parts);
    let mut refs = Vec::with_capacity(c.references.len());
    for (label, (url, attrs)) in &c.references {
        refs.push(attributes(attrs).above(literal(&format!("[{label}]:")).beside(literal(url))));
    }
    // Notes are sorted by the first reference; those without one come first.
    let mut labels: Vec<usize> = (1..=c.notes.len()).collect();
    labels.sort_by_cached_key(|n| n.to_string());
    labels.sort_by_key(|n| r.note_order.get(n).copied());
    let mut notes = Vec::with_capacity(labels.len());
    for n in labels {
        notes.push(hang(4, literal(&format!("[^{n}]:")) + space(), r.parts(&c.notes[n - 1])));
    }
    body.above(vcat(refs) + cr()).above(vsep(notes) + cr()) + cr()
}

/// Builds the Djot document.
#[derive(Default)]
struct Converter {
    reference_links: bool,
    /// Identifiers that readers assign to headings.
    auto_ids: HashSet<String>,
    /// Texts of the headings so far, which can be used as link labels.
    headings: HashSet<String>,
    references: BTreeMap<String, (String, Attrs)>,
    notes: Vec<Vec<Node<Part>>>,
}

fn node<T>(item: T) -> Node<T> {
    Node { attrs: Vec::new(), item }
}

fn attrs(Attr(id, classes, kvs): &Attr) -> Attrs {
    let mut out = Vec::new();
    if !id.is_empty() {
        out.push(("id".to_string(), id.clone()));
    }
    if !classes.is_empty() {
        out.push(("class".to_string(), classes.join(" ")));
    }
    out.extend(kvs.iter().cloned());
    out
}

/// `Semigroup Attr`: classes are joined, otherwise `b` wins.
fn merge(a: Attrs, b: Attrs) -> Attrs {
    let mut out = b;
    for (k, v) in a.into_iter().rev() {
        match out.iter().position(|(l, _)| *l == k) {
            None => out.insert(0, (k, v)),
            Some(i) if k == "class" => {
                let (_, w) = out.remove(i);
                out.insert(0, (k, format!("{v} {w}")));
            }
            Some(_) => {}
        }
    }
    out
}

/// Readers mark attributes of other elements with a wrapper that is not
/// part of the document.
fn is_wrapper(attr: &Attr) -> bool {
    attr.2.iter().any(|(k, v)| k == "wrapper" && v == "1")
}

fn wrapped_attrs(Attr(id, classes, kvs): &Attr) -> Attrs {
    attrs(&Attr(id.clone(), classes.clone(), kvs.iter().filter(|(k, _)| k != "wrapper").cloned().collect()))
}

fn with_class<T>(item: T, class: &str) -> Node<T> {
    Node { attrs: vec![("class".to_string(), class.to_string())], item }
}

fn ends_with_blank(s: &str) -> bool {
    s.is_empty() || s.ends_with([' ', '\t'])
}

fn push_node(out: &mut Vec<Node<Item>>, n: Node<Item>) {
    if let Some(Node { attrs, item: Item::Str(s) }) = out.last_mut() {
        match &n.item {
            Item::Str(t) if attrs.is_empty() && !n.attrs.is_empty() && !ends_with_blank(s) => {
                // Attributes belong to the whole word.
                match s.rfind([' ', '\t']) {
                    None => {
                        s.push_str(t);
                        *attrs = n.attrs;
                    }
                    Some(_) => s.push_str(t),
                }
                return;
            }
            Item::Str(t) if *attrs == n.attrs => {
                s.push_str(t);
                return;
            }
            Item::HardBreak if ends_with_blank(s) => {
                s.truncate(s.trim_end_matches([' ', '\t']).len());
            }
            _ => {}
        }
    }
    out.push(n);
}

impl Converter {
    fn blocks(&mut self, bs: &[Block]) -> Vec<Node<Part>> {
        let mut out = Vec::with_capacity(bs.len());
        for b in bs {
            self.block(b, &mut out);
        }
        out
    }

    fn block(&mut self, b: &Block, out: &mut Vec<Node<Part>>) {
        out.push(match b {
            Block::Para(i) | Block::Plain(i) => node(Part::Para(self.inlines(i))),
            Block::LineBlock(lines) => {
                let mut text = Vec::new();
                for (n, l) in lines.iter().enumerate() {
                    if n > 0 {
                        push_node(&mut text, node(Item::HardBreak));
                    }
                    for i in l {
                        self.inline(i, &mut text);
                    }
                }
                node(Part::Para(text))
            }
            Block::CodeBlock(attr, s) => {
                let lang = attr.2.iter().find(|(k, _)| k == "lang").map_or(String::new(), |(_, v)| format!(" {v}"));
                Node { attrs: attrs(attr), item: Part::Code(lang, s.clone()) }
            }
            Block::RawBlock(f, s) if f == "djot" => node(Part::Raw(s.clone())),
            Block::RawBlock(f, s) => node(Part::Code(format!("={f}"), s.clone())),
            Block::BlockQuote(bs) => node(Part::Quote(self.blocks(bs))),
            Block::BulletList(items) => {
                node(Part::Bullet(is_compact(items), items.iter().map(|i| self.blocks(i)).collect()))
            }
            Block::OrderedList(a, items) => {
                node(Part::Ordered(a.clone(), is_compact(items), items.iter().map(|i| self.blocks(i)).collect()))
            }
            Block::DefinitionList(items) => {
                let tight =
                    items.iter().all(|(_, defs)| defs.first().is_none_or(|d| is_compact(std::slice::from_ref(d))));
                let items = items.iter().map(|(term, defs)| {
                    let term = self.inlines(term);
                    let mut out = Vec::new();
                    for b in defs.iter().flatten() {
                        self.block(b, &mut out);
                    }
                    (term, out)
                });
                node(Part::Definitions(tight, items.collect()))
            }
            Block::Header(level, attr, i) => Node { attrs: attrs(attr), item: Part::Heading(*level, self.inlines(i)) },
            Block::HorizontalRule => node(Part::Break),
            Block::Div(attr @ Attr(id, classes, kvs), bs) => match bs.split_first() {
                Some((Block::Header(level, _, i), rest)) if classes.first().is_some_and(|c| c == "section") => {
                    let text = self.inlines(i);
                    let text = plain_text(&text);
                    self.auto_ids.insert(identifier(&text));
                    self.headings.insert(normalize_label(&text));
                    let mut inner = vec![node(Part::Heading(*level, self.inlines(i)))];
                    for b in rest {
                        self.block(b, &mut inner);
                    }
                    let attr = Attr(id.clone(), classes[1..].to_vec(), kvs.clone());
                    let attrs = if is_wrapper(&attr) { wrapped_attrs(&attr) } else { attrs(&attr) };
                    Node { attrs, item: Part::Section(inner) }
                }
                _ if is_wrapper(attr) => {
                    for n in self.blocks(bs) {
                        out.push(Node { attrs: merge(n.attrs, wrapped_attrs(attr)), item: n.item });
                    }
                    return;
                }
                _ => Node { attrs: attrs(attr), item: Part::Div(self.blocks(bs)) },
            },
            Block::Figure(attr, caption, bs) => {
                let mut inner = self.blocks(bs);
                inner.push(with_class(Part::Div(self.blocks(&caption.1)), "caption"));
                Node { attrs: attrs(attr), item: Part::Div(inner) }
            }
            Block::Table(attr, ..) => self.table(attr, &b.as_table().unwrap()),
        });
    }

    fn table(&mut self, attr: &Attr, t: &Table) -> Node<Part> {
        let simple = SimpleTable::new(t);
        let header = !t.head.1.is_empty();
        fn line(cell: &[Block]) -> Option<&[ast::Inline]> {
            match cell {
                [] => Some(&[]),
                [Block::Plain(i) | Block::Para(i)] if is_line(cell) => Some(i),
                _ => None,
            }
        }
        if simple.rows.iter().chain([&simple.header]).flatten().any(|c| line(c).is_none()) {
            let mut rows = Vec::with_capacity(simple.rows.len() + 1);
            for r in header.then_some(&simple.header).or(Some(&Vec::new())).into_iter().chain(&simple.rows) {
                let cells = r.iter().map(|c| self.blocks(c)).collect::<Vec<_>>();
                rows.push(vec![node(Part::Bullet(false, cells))]);
            }
            return with_class(Part::Bullet(false, rows), "table");
        }
        let caption = self.blocks(&t.caption.1);
        let mut rows = Vec::with_capacity(simple.rows.len() + 1);
        for r in header.then_some(&simple.header).into_iter().chain(&simple.rows) {
            rows.push(r.iter().map(|c| self.inlines(line(c).unwrap_or_default())).collect());
        }
        Node { attrs: attrs(attr), item: Part::Table(caption, simple.alignments.clone(), header, rows) }
    }

    fn inlines(&mut self, inl: &[ast::Inline]) -> Vec<Node<Item>> {
        let mut out = Vec::with_capacity(inl.len());
        for i in inl {
            self.inline(i, &mut out);
        }
        out
    }

    fn inline(&mut self, i: &ast::Inline, out: &mut Vec<Node<Item>>) {
        use ast::Inline::*;
        let n = match i {
            Str(s) => node(Item::Str(s.clone())),
            Space => node(Item::Str(" ".to_string())),
            SoftBreak => node(Item::SoftBreak),
            LineBreak => node(Item::HardBreak),
            Emph(x) => node(Item::Marked('_', self.inlines(x))),
            Strong(x) => node(Item::Marked('*', self.inlines(x))),
            Strikeout(x) => node(Item::Marked('-', self.inlines(x))),
            Superscript(x) => node(Item::Marked('^', self.inlines(x))),
            Subscript(x) => node(Item::Marked('~', self.inlines(x))),
            Quoted(QuoteType::SingleQuote, x) => node(Item::Marked('\'', self.inlines(x))),
            Quoted(QuoteType::DoubleQuote, x) => node(Item::Marked('"', self.inlines(x))),
            Underline(x) => with_class(Item::Span(self.inlines(x)), "underline"),
            SmallCaps(x) => with_class(Item::Span(self.inlines(x)), "smallcaps"),
            Span(Attr(id, classes, kvs), x) if id.is_empty() && kvs.is_empty() && classes[..] == ["mark"] => {
                node(Item::Marked('=', self.inlines(x)))
            }
            Span(a, x) if is_wrapper(a) => {
                for n in self.inlines(x) {
                    push_node(out, Node { attrs: merge(n.attrs, wrapped_attrs(a)), item: n.item });
                }
                return;
            }
            Span(a, x) => Node { attrs: attrs(a), item: Item::Span(self.inlines(x)) },
            Cite(_, x) => {
                for i in x {
                    self.inline(i, out);
                }
                return;
            }
            Code(a, s) => Node { attrs: attrs(a), item: Item::Verbatim(s.clone()) },
            Math(t, s) => node(Item::Math(*t, s.clone())),
            RawInline(f, s) => node(Item::Raw(f.clone(), s.clone())),
            Link(a, label, Target(src, title)) => {
                let text = stringify(label);
                let mail = src.strip_prefix("mailto:");
                let mut all = Vec::new();
                if !title.is_empty() {
                    all.push(("title".to_string(), title.clone()));
                }
                if text == *src || mail == Some(&text[..]) {
                    let Attr(id, classes, kvs) = a;
                    let classes = classes.iter().filter(|c| *c != "uri" && *c != "email").cloned().collect();
                    let all = merge(all, attrs(&Attr(id.clone(), classes, kvs.clone())));
                    Node { attrs: all, item: Item::Auto(text) }
                } else {
                    let all = merge(all, attrs(a));
                    let label = self.inlines(label);
                    let dest = self.destination(&label, src, &all);
                    Node { attrs: all, item: Item::Link(label, dest) }
                }
            }
            Image(a, alt, Target(src, title)) => {
                let mut all = Vec::new();
                if !title.is_empty() {
                    all.push(("title".to_string(), title.clone()));
                }
                let all = merge(all, attrs(a));
                let alt = self.inlines(alt);
                let dest = self.destination(&alt, src, &all);
                Node { attrs: all, item: Item::Image(alt, dest) }
            }
            Note(bs) => {
                let n = self.notes.len() + 1;
                let note = self.blocks(bs);
                if n > self.notes.len() {
                    self.notes.push(note);
                } else {
                    self.notes[n - 1] = note;
                }
                node(Item::Footnote(n))
            }
        };
        push_node(out, n);
    }

    fn destination(&mut self, label: &[Node<Item>], src: &str, attrs: &Attrs) -> Destination {
        if !self.reference_links {
            return Destination::Direct(src.to_string());
        }
        let text = normalize_label(&plain_text(label));
        if self.headings.contains(&text) {
            return Destination::Reference(text);
        }
        let n = (self.references.len() + 1).to_string();
        self.references.insert(n.clone(), (src.to_string(), attrs.clone()));
        Destination::Reference(n)
    }
}

/// `inlinesToByteString`.
fn plain_text(v: &[Node<Item>]) -> String {
    fn go(v: &[Node<Item>], out: &mut String) {
        for n in v {
            match &n.item {
                Item::Str(s) | Item::Verbatim(s) | Item::Auto(s) => out.push_str(s),
                Item::SoftBreak | Item::HardBreak => out.push('\n'),
                Item::Marked(c, x) => {
                    let (open, close) = match c {
                        '\'' => ("‘", "’"),
                        '"' => ("“", "”"),
                        _ => ("", ""),
                    };
                    out.push_str(open);
                    go(x, out);
                    out.push_str(close);
                }
                Item::Math(t, s) => {
                    let mark = if *t == MathType::DisplayMath { "$$" } else { "$" };
                    out.push_str(mark);
                    out.push_str(s);
                    out.push_str(mark);
                }
                Item::Span(x) | Item::Link(x, _) | Item::Image(x, _) => go(x, out),
                Item::Raw(..) => {}
                Item::Footnote(n) => out.push_str(&format!("[{n}]")),
            }
        }
    }
    let mut out = String::new();
    go(v, &mut out);
    out
}

fn normalize_label(s: &str) -> String {
    s.split([' ', '\t', '\r', '\n']).collect::<Vec<_>>().join(" ")
}

/// `toIdentifier`.
fn identifier(s: &str) -> String {
    let words = s.split(|c: char| c.is_whitespace() || "][~!@#$%^&*(){}`,.<>\\|=+/".contains(c));
    let id = words.filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    if id.is_empty() {
        "sec".to_string()
    } else {
        id
    }
}

struct Renderer {
    auto_ids: HashSet<String>,
    note_order: HashMap<usize, usize>,
    after_space: bool,
    /// How many marks of a kind are open.
    nesting: [usize; 6],
    /// Marker of the list just before.
    bullet: Option<char>,
    preserve: bool,
}

impl Renderer {
    fn parts(&mut self, v: &[Node<Part>]) -> Doc {
        v.iter().map(|n| self.part(n)).collect()
    }

    fn items(&mut self, tight: bool, items: Vec<Doc>) -> Doc {
        if tight {
            vcat(items.into_iter().map(Doc::chomp))
        } else {
            vsep(items)
        }
    }

    fn part(&mut self, n: &Node<Part>) -> Doc {
        let attrs = match &n.item {
            Part::Section(_) => {
                let shown = n.attrs.iter().filter(|(k, v)| k != "id" || !self.auto_ids.contains(v)).cloned();
                block_attributes(&shown.collect())
            }
            _ => block_attributes(&n.attrs),
        };
        let doc = match &n.item {
            Part::Para(i) => self.nodes(i),
            Part::Heading(level, i) => {
                let text = self.nodes(i);
                literal(&"#".repeat((*level).max(0) as usize)).beside(text)
            }
            Part::Section(bs) => self.parts(bs).above(blankline()),
            Part::Break => literal("* * * *"),
            Part::Bullet(tight, items) => {
                let marker = if self.bullet == Some('-') { "+" } else { "-" };
                let docs = items.iter().map(|i| hang(2, literal(marker) + space(), self.parts(i))).collect();
                self.items(*tight, docs)
            }
            Part::Ordered(attr, tight, items) => {
                let mut docs = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    let marker = marker(attr, attr.0 + i as i64);
                    let text = self.parts(item);
                    docs.push(hang(marker.chars().count() + 1, literal(&marker) + space(), text));
                }
                self.items(*tight, docs)
            }
            Part::Definitions(tight, items) => {
                let mut docs = Vec::with_capacity(items.len());
                for (term, def) in items {
                    let term = self.nodes(term);
                    let def = self.parts(def);
                    docs.push(hang(2, literal(":") + space(), term.above_blank(def)));
                }
                self.items(*tight, docs)
            }
            Part::Div(bs) => {
                let colons = literal(&":".repeat(nested_divs(bs, 0) + 3));
                let text = self.parts(bs);
                colons.clone().above(text).above(colons)
            }
            Part::Quote(bs) if bs.is_empty() => literal(">"),
            Part::Quote(bs) => prefixed("> ", self.parts(bs)),
            Part::Code(lang, s) => {
                let longest = s.lines().map(|l| l.bytes().take_while(|b| *b == b'`').count()).max().unwrap_or(0);
                let ticks = "`".repeat(if longest < 3 { 3 } else { longest + 1 });
                literal(&format!("{ticks}{lang}")).above(literal(s)).above(literal(&ticks))
            }
            Part::Table(caption, alignments, header, rows) => {
                let caption = match &caption[..] {
                    [] => Doc::Empty,
                    c => match self.parts(c).chomp() {
                        Doc::Empty => Doc::Empty,
                        c => hang(2, literal("^") + space(), c),
                    },
                };
                self.table(alignments, *header, rows).above_blank(caption)
            }
            Part::Raw(s) => literal(s),
        };
        self.after_space = true;
        self.bullet = match n.item {
            Part::Bullet(..) => Some(if self.bullet == Some('-') { '+' } else { '-' }),
            _ => None,
        };
        attrs.above(doc.above(blankline()))
    }

    fn table(&mut self, alignments: &[Alignment], header: bool, rows: &[Vec<Vec<Node<Item>>>]) -> Doc {
        if rows.is_empty() {
            return literal("|--|");
        }
        let mut widths = vec![0; alignments.len()];
        let mut cells = Vec::with_capacity(rows.len());
        for r in rows {
            let r: Vec<Doc> = r.iter().map(|c| self.nodes(c)).collect();
            for (w, c) in widths.iter_mut().zip(&r) {
                *w = (*w).max(c.offset());
            }
            cells.push(r);
        }
        let mut rule = "|".to_string();
        for (a, w) in alignments.iter().zip(&widths) {
            let dashes = |n: usize| "-".repeat(n);
            rule.push_str(&match a {
                Alignment::AlignLeft => format!(":{}|", dashes(w + 1)),
                Alignment::AlignRight => format!("{}:|", dashes(w + 1)),
                Alignment::AlignCenter => format!(":{}:|", dashes(*w)),
                Alignment::AlignDefault => format!("{}|", dashes(*w)),
            });
        }
        let rule = literal(&rule);
        let mut lines = Vec::with_capacity(rows.len() + 1);
        if !header && alignments.first().is_some_and(|a| *a != Alignment::AlignDefault) {
            lines.push(rule.clone());
        }
        for (n, r) in cells.into_iter().enumerate() {
            let mut line = vec![vfill("| ")];
            for (i, (c, (w, a))) in r.into_iter().zip(widths.iter().zip(alignments)).enumerate() {
                if i > 0 {
                    line.push(vfill(" | "));
                }
                line.push(match a {
                    Alignment::AlignRight => rblock(*w, c),
                    Alignment::AlignCenter => cblock(*w, c),
                    _ => lblock(*w, c),
                });
            }
            line.push(vfill(" |"));
            lines.push(hcat(line));
            if n == 0 && header {
                lines.push(rule.clone());
            }
        }
        vcat(lines)
    }

    fn nodes(&mut self, v: &[Node<Item>]) -> Doc {
        v.iter().map(|n| self.node(n)).collect()
    }

    fn node(&mut self, n: &Node<Item>) -> Doc {
        let doc = match &n.item {
            Item::Str(s) => text(s),
            Item::SoftBreak => {
                if self.preserve {
                    cr()
                } else {
                    space()
                }
            }
            Item::HardBreak => literal("\\") + cr(),
            Item::Marked(c, x) => self.surround(*c, x),
            Item::Verbatim(s) => literal(&verbatim(s)),
            Item::Math(MathType::DisplayMath, s) => literal(&format!("$${}", verbatim(s))),
            Item::Math(MathType::InlineMath, s) => literal(&format!("${}", verbatim(s))),
            Item::Span(x) => {
                let end = if n.attrs.is_empty() { "]{}" } else { "]" };
                literal("[") + self.nodes(x) + literal(end)
            }
            Item::Link(x, dest) => self.link("[", x, dest),
            Item::Image(x, dest) => self.link("![", x, dest),
            Item::Auto(s) => literal(&format!("<{s}>")),
            Item::Raw(f, s) if f == "djot" => literal(s),
            Item::Raw(f, s) => literal(&format!("{}{{={f}}}", verbatim(s))),
            Item::Footnote(l) => {
                let next = self.note_order.len() + 1;
                self.note_order.entry(*l).or_insert(next);
                literal(&format!("[^{l}]"))
            }
        };
        let attrs = attributes(&n.attrs);
        self.after_space = match &n.item {
            Item::Str(s) => s.ends_with([' ', '\t']),
            Item::SoftBreak | Item::HardBreak => true,
            _ => false,
        };
        doc + attrs
    }

    fn link(&mut self, open: &str, x: &[Node<Item>], dest: &Destination) -> Doc {
        let text = self.nodes(x);
        let suffix = match dest {
            Destination::Direct(url) => format!("]({url})"),
            Destination::Reference(l) if text.render(None) == *l => "][]".to_string(),
            Destination::Reference(l) => format!("][{l}]"),
        };
        literal(open) + text + literal(&suffix)
    }

    fn surround(&mut self, c: char, x: &[Node<Item>]) -> Doc {
        let starts_blank = matches!(x.first(), Some(Node { item: Item::Str(s), .. }) if s.starts_with([' ', '\t']));
        // Other marks always need braces.
        let kind = "_*~'\"^".find(c);
        if let Some(k) = kind {
            self.nesting[k] += 1;
        }
        let text = self.nodes(x);
        let outermost = kind.is_some_and(|k| {
            self.nesting[k] -= 1;
            self.nesting[k] == 0
        });
        let marked = char(c) + text + char(c);
        if outermost && !starts_blank && !self.after_space && !x.is_empty() {
            marked
        } else {
            char('{') + marked + char('}')
        }
    }
}

fn nested_divs(bs: &[Node<Part>], n: usize) -> usize {
    bs.iter().rev().fold(n, |n, b| match &b.item {
        Part::Div(inner) => (n + 1).max(nested_divs(inner, n + 1)),
        _ => n,
    })
}

fn marker(ListAttributes(_, style, delim): &ListAttributes, n: i64) -> String {
    let letter = |first: u8| {
        char::from_u32(u32::from(first) + (n - 1).rem_euclid(26) as u32).map_or(String::new(), String::from)
    };
    let number = match style {
        ListNumberStyle::UpperAlpha => letter(b'A'),
        ListNumberStyle::LowerAlpha => letter(b'a'),
        ListNumberStyle::UpperRoman | ListNumberStyle::LowerRoman if n <= 0 => if n < 0 { "?" } else { "" }.to_string(),
        ListNumberStyle::UpperRoman | ListNumberStyle::LowerRoman => {
            list_marker(n, *style, ListNumberDelim::Period).trim_end_matches('.').to_string()
        }
        _ => n.to_string(),
    };
    match delim {
        ListNumberDelim::OneParen => format!("{number})"),
        ListNumberDelim::TwoParens => format!("({number})"),
        _ => format!("{number}."),
    }
}

fn attribute_docs(attrs: &Attrs) -> Doc {
    let mut out = Doc::Empty;
    for (k, v) in attrs {
        match &k[..] {
            "id" => out = out.beside(literal(&format!("#{v}"))),
            "class" => {
                for c in v.split_whitespace() {
                    out = out.beside(literal(&format!(".{c}")));
                }
            }
            _ => out = out.beside(literal(&format!("{k}=\"{}\"", escape(v)))),
        }
    }
    out
}

fn attributes(attrs: &Attrs) -> Doc {
    match attribute_docs(attrs) {
        Doc::Empty => Doc::Empty,
        d => literal("{") + d + literal("}"),
    }
}

fn block_attributes(attrs: &Attrs) -> Doc {
    match attribute_docs(attrs) {
        Doc::Empty => Doc::Empty,
        d => hang(1, literal("{"), d + literal("}")),
    }
}

/// Escaped text; spaces that end up at the start of a line are marked.
fn text(s: &str) -> Doc {
    let s = escape(s);
    let mut out = Doc::Empty;
    let mut rest = &s[..];
    while !rest.is_empty() {
        let end = rest.find(' ').unwrap_or(rest.len());
        out += literal(&typographic(&rest[..end]));
        rest = &rest[end..];
        let blanks = rest.len() - rest.trim_start_matches(' ').len();
        if blanks > 0 {
            out += after_break("{}") + space() + literal(&rest[1..blanks]);
            rest = &rest[blanks..];
        }
    }
    out
}

fn typographic(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '—' => out.push_str("---"),
            '–' => out.push_str("--"),
            '…' => out.push_str("..."),
            '’' => out.push('\''),
            '“' => out.push('"'),
            c => out.push(c),
        }
    }
    out
}

/// `escapeDjot`.
fn escape(s: &str) -> String {
    let escapable = |c: char| "[]<>$!{}:-^~*_'\".|`\\".contains(c);
    let mut out = String::with_capacity(s.len() + 8);
    let mut rest = s.chars();
    while let Some(c) = rest.next() {
        let ahead = rest.as_str();
        match c {
            '$' if !ahead.is_empty() => {
                if ahead.starts_with('`') {
                    out.push('\\');
                }
                out.push('$');
                // The character after a dollar sign stays as it is.
                if ahead.starts_with('`') {
                    out.push('`');
                    rest.next();
                }
            }
            '-' | '.' => {
                let run = if c == '-' { "-" } else { ".." };
                if ahead.starts_with(run) {
                    out.push('\\');
                }
                out.push(c);
            }
            c => {
                if escapable(c) {
                    out.push('\\');
                }
                out.push(c);
                if c != ']' && ahead.strip_prefix(':').is_some_and(|r| r.is_empty() || r.starts_with(' ')) {
                    out.push(':');
                    rest.next();
                }
            }
        }
    }
    out
}

fn verbatim(s: &str) -> String {
    let (mut longest, mut run) = (0, 0);
    for b in s.bytes() {
        run = if b == b'`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let ticks = "`".repeat(longest + 1);
    let space = |tick: bool| if tick { " " } else { "" };
    format!("{ticks}{}{s}{}{ticks}", space(s.starts_with('`')), space(s.ends_with('`')))
}
