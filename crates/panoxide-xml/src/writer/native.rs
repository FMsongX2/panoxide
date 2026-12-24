//! XML representation of the document tree, the counterpart of [`crate::read_xml`].

use panoxide_core::ast::*;
use panoxide_core::util::escape_xml;
use panoxide_core::{Env, Output, Result, WriterOptions};
use std::borrow::Cow;
use std::fmt::Write;

/// Writes `xml`.
pub fn write_xml(doc: &Pandoc, opts: &WriterOptions, _env: &mut Env) -> Result<Output> {
    let mut w = Writer::default();
    if opts.standalone_requested {
        w.out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        let version: Vec<String> = API_VERSION.iter().map(ToString::to_string).collect();
        w.start("Pandoc", &[("api-version", &version.join(","))]);
        w.children("Pandoc", |w| {
            w.line();
            w.meta("meta", &doc.meta);
            w.line();
            w.container("blocks", &[], &doc.blocks, Writer::block);
        });
    } else {
        for b in &doc.blocks {
            w.block(b);
        }
    }
    w.out.push('\n');
    Ok(Output::Text(w.out))
}

#[derive(Default)]
struct Writer {
    out: String,
    depth: usize,
}

type Attrs<'a> = &'a [(&'a str, &'a str)];

impl Writer {
    fn line(&mut self) {
        self.out.push('\n');
        self.out.extend(std::iter::repeat_n("  ", self.depth));
    }

    fn escaped(&mut self, s: &str) {
        for (i, part) in escape_xml(s, true).split('\'').enumerate() {
            if i > 0 {
                self.out.push_str("&#39;");
            }
            self.out.push_str(part);
        }
    }

    fn attribute(&mut self, name: &str, value: &str) {
        let _ = write!(self.out, " {name}=\"");
        self.escaped(value);
        self.out.push('"');
    }

    /// A start tag without its final `>`.
    fn open(&mut self, tag: &str, attrs: Attrs) {
        let _ = write!(self.out, "<{tag}");
        for (name, value) in attrs {
            self.attribute(name, value);
        }
    }

    fn start(&mut self, tag: &str, attrs: Attrs) {
        self.open(tag, attrs);
        self.out.push('>');
    }

    /// Like [`Self::open`] with an attribute list. Its pairs come behind `attrs`.
    fn open_with(&mut self, tag: &str, Attr(id, classes, pairs): &Attr, attrs: Attrs) {
        self.open(tag, &[]);
        if !id.is_empty() {
            self.attribute("id", id);
        }
        let classes = classes.join(" ");
        if !classes.is_empty() {
            self.attribute("class", &classes);
        }
        for (name, value) in attrs {
            self.attribute(name, value);
        }
        for (name, value) in pairs.iter().filter(|(name, _)| !name.is_empty()) {
            self.attribute(&attribute_name(name), value);
        }
    }

    /// Lines written by `contents` between an open start tag and its end tag.
    fn children(&mut self, tag: &str, contents: impl FnOnce(&mut Self)) {
        self.depth += 1;
        contents(self);
        self.depth -= 1;
        self.line();
        self.end(tag);
    }

    fn end(&mut self, tag: &str) {
        let _ = write!(self.out, "</{tag}>");
    }

    /// An element with each item on lines of its own.
    fn container<T>(&mut self, tag: &str, attrs: Attrs, items: &[T], item: impl FnMut(&mut Self, &T)) {
        self.open(tag, attrs);
        self.items(tag, items, item);
    }

    /// The items of an element whose start tag is still open.
    fn items<T>(&mut self, tag: &str, items: &[T], mut item: impl FnMut(&mut Self, &T)) {
        if items.is_empty() {
            self.out.push_str(" />");
            return;
        }
        self.out.push('>');
        self.children(tag, |w| {
            for i in items {
                w.line();
                item(w, i);
            }
        });
    }

    fn text(&mut self, tag: &str, contents: &str) {
        self.out.push('>');
        self.escaped(contents);
        self.end(tag);
    }

    fn meta(&mut self, tag: &str, meta: &Meta) {
        let entries: Vec<_> = meta.iter().collect();
        self.container(tag, &[], &entries, |w, (key, value)| {
            w.container("entry", &[("key", key)], &[value], |w, v| w.meta_value(v));
        });
    }

    fn meta_value(&mut self, value: &MetaValue) {
        match value {
            MetaValue::MetaMap(m) => self.meta("MetaMap", m),
            MetaValue::MetaList(l) => self.container("MetaList", &[], l, Self::meta_value),
            MetaValue::MetaBool(b) => {
                self.open("MetaBool", &[("value", if *b { "true" } else { "false" })]);
                self.out.push_str(" />");
            }
            MetaValue::MetaString(s) => {
                self.open("MetaString", &[]);
                self.text("MetaString", s);
            }
            MetaValue::MetaInlines(i) => self.phrase("MetaInlines", i),
            MetaValue::MetaBlocks(b) => self.container("MetaBlocks", &[], b, Self::block),
        }
    }

    fn block(&mut self, b: &Block) {
        match b {
            Block::Plain(i) => self.phrase("Plain", i),
            Block::Para(i) => self.phrase("Para", i),
            Block::LineBlock(lines) => self.container("LineBlock", &[], lines, |w, l| w.phrase("line", l)),
            Block::CodeBlock(attr, code) => {
                self.open_with("CodeBlock", attr, &[]);
                self.text("CodeBlock", code);
            }
            Block::RawBlock(format, text) => {
                self.open("RawBlock", &[("format", format)]);
                self.text("RawBlock", text);
            }
            Block::BlockQuote(b) => self.container("BlockQuote", &[], b, Self::block),
            Block::OrderedList(ListAttributes(start, style, delim), items) => {
                let (start, style, delim) = (start.to_string(), format!("{style:?}"), format!("{delim:?}"));
                let attrs = [("start", &*start), ("number-style", &*style), ("number-delim", &*delim)];
                self.container("OrderedList", &attrs, items, |w, i| w.container("item", &[], i, Self::block));
            }
            Block::BulletList(items) => {
                self.container("BulletList", &[], items, |w, i| w.container("item", &[], i, Self::block));
            }
            Block::DefinitionList(items) => {
                self.container("DefinitionList", &[], items, |w, (term, definitions)| {
                    w.start("item", &[]);
                    w.children("item", |w| {
                        w.line();
                        w.phrase("term", term);
                        for d in definitions {
                            w.line();
                            w.container("def", &[], d, Self::block);
                        }
                    });
                });
            }
            Block::Header(level, attr, title) => {
                self.open_with("Header", attr, &[]);
                self.attribute("level", &level.to_string());
                self.inlines("Header", title);
            }
            Block::HorizontalRule => self.out.push_str("<HorizontalRule />"),
            Block::Table(..) => self.table(&b.as_table().unwrap()),
            Block::Figure(attr, caption, body) => {
                self.open_with("Figure", attr, &[]);
                self.out.push('>');
                self.children("Figure", |w| {
                    w.line();
                    w.caption(caption);
                    for b in body {
                        w.line();
                        w.block(b);
                    }
                });
            }
            Block::Div(attr, body) => {
                self.open_with("Div", attr, &[]);
                self.items("Div", body, Self::block);
            }
        }
    }

    fn caption(&mut self, Caption(short, long): &Caption) {
        if short.is_none() && long.is_empty() {
            self.out.push_str("<Caption />");
            return;
        }
        self.start("Caption", &[]);
        self.children("Caption", |w| {
            if let Some(short) = short {
                w.line();
                w.phrase("ShortCaption", short);
            }
            for b in long {
                w.line();
                w.block(b);
            }
        });
    }

    fn table(&mut self, t: &Table) {
        self.open_with("Table", t.attr, &[]);
        self.out.push('>');
        self.children("Table", |w| {
            w.line();
            w.caption(t.caption);
            w.line();
            w.container("colspecs", &[], t.colspecs, |w, ColSpec(alignment, width)| {
                let width = match width {
                    ColWidth::ColWidth(width) => show_double(*width),
                    ColWidth::ColWidthDefault => "0".into(),
                };
                w.open("ColSpec", &[("alignment", &format!("{alignment:?}")), ("col-width", &width)]);
                w.out.push_str(" />");
            });
            w.line();
            w.open_with("TableHead", &t.head.0, &[]);
            w.items("TableHead", &t.head.1, Self::row);
            for TableBody(attr, columns, header, body) in t.bodies {
                w.line();
                w.open_with("TableBody", attr, &[("row-head-columns", &columns.to_string())]);
                w.out.push('>');
                w.children("TableBody", |w| {
                    w.line();
                    w.container("header", &[], header, Self::row);
                    w.line();
                    w.container("body", &[], body, Self::row);
                });
            }
            w.line();
            w.open_with("TableFoot", &t.foot.0, &[]);
            w.items("TableFoot", &t.foot.1, Self::row);
        });
    }

    fn row(&mut self, Row(attr, cells): &Row) {
        self.open_with("Row", attr, &[]);
        self.items("Row", cells, |w, Cell(attr, alignment, rows, columns, contents)| {
            let (row_span, column_span, alignment) = (rows.to_string(), columns.to_string(), format!("{alignment:?}"));
            let mut attrs = Vec::with_capacity(3);
            if *columns > 1 {
                attrs.push(("col-span", &*column_span));
            }
            if *rows > 1 {
                attrs.push(("row-span", &*row_span));
            }
            attrs.push(("alignment", &*alignment));
            w.open_with("Cell", attr, &attrs);
            w.items("Cell", contents, Self::block);
        });
    }

    fn phrase(&mut self, tag: &str, contents: &[Inline]) {
        self.open(tag, &[]);
        self.inlines(tag, contents);
    }

    /// The inlines of an element whose start tag is still open.
    fn inlines(&mut self, tag: &str, contents: &[Inline]) {
        if contents.is_empty() {
            self.out.push_str(" />");
            return;
        }
        self.out.push('>');
        self.pieces(contents);
        self.end(tag);
    }

    /// White space is written as such where a reader is sure to find it again.
    fn pieces(&mut self, contents: &[Inline]) {
        let pieces = pieces(contents);
        for (i, piece) in pieces.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| &pieces[i]);
            let after = pieces.get(i + 1);
            let is_break = |p: Option<&Piece>| matches!(p, Some(Piece::SoftBreak));
            match piece {
                Piece::Text(s) => self.escaped(s),
                Piece::Spaces(1)
                    if before.is_none() || after.is_none() || is_break(before) || is_break(after) =>
                {
                    self.out.push_str("<Space />");
                }
                Piece::Spaces(1) => self.out.push(' '),
                Piece::Spaces(n) => {
                    let _ = write!(self.out, "<Space count=\"{n}\" />");
                }
                Piece::SoftBreak
                    if [before, after].iter().any(|p| matches!(p, Some(Piece::SoftBreak | Piece::Spaces(1)))) =>
                {
                    self.out.push_str("<SoftBreak />");
                }
                Piece::SoftBreak => self.line(),
                Piece::Element(i) => self.inline(i),
            }
        }
    }

    fn inline(&mut self, i: &Inline) {
        match i {
            Inline::Str(s) if s.is_empty() => self.out.push_str("<Str />"),
            Inline::Str(s) => {
                self.open("Str", &[("content", s)]);
                self.out.push_str(" />");
            }
            Inline::Space => self.out.push_str("<Space />"),
            Inline::SoftBreak => self.out.push_str("<SoftBreak />"),
            Inline::LineBreak => self.out.push_str("<LineBreak />"),
            Inline::Emph(i) => self.phrase("Emph", i),
            Inline::Underline(i) => self.phrase("Underline", i),
            Inline::Strong(i) => self.phrase("Strong", i),
            Inline::Strikeout(i) => self.phrase("Strikeout", i),
            Inline::Superscript(i) => self.phrase("Superscript", i),
            Inline::Subscript(i) => self.phrase("Subscript", i),
            Inline::SmallCaps(i) => self.phrase("SmallCaps", i),
            Inline::Quoted(kind, i) => {
                self.open("Quoted", &[("quote-type", &format!("{kind:?}"))]);
                self.inlines("Quoted", i);
            }
            Inline::Cite(citations, i) => {
                self.start("Cite", &[]);
                self.container("citations", &[], citations, Self::citation);
                self.pieces(i);
                self.end("Cite");
            }
            Inline::Code(attr, code) => {
                self.open_with("Code", attr, &[]);
                self.text("Code", code);
            }
            Inline::Math(kind, tex) => {
                self.open("Math", &[("math-type", &format!("{kind:?}"))]);
                self.text("Math", tex);
            }
            Inline::RawInline(format, text) => {
                self.open("RawInline", &[("format", format)]);
                self.text("RawInline", text);
            }
            Inline::Link(attr, i, target) => self.reference("Link", "href", attr, i, target),
            Inline::Image(attr, i, target) => self.reference("Image", "src", attr, i, target),
            Inline::Note(b) => self.container("Note", &[], b, Self::block),
            Inline::Span(attr, i) => {
                self.open_with("Span", attr, &[]);
                self.inlines("Span", i);
            }
        }
    }

    fn reference(&mut self, tag: &str, target: &str, attr: &Attr, text: &[Inline], Target(url, title): &Target) {
        self.open_with(tag, attr, &[]);
        for (name, value) in [(target, url), ("title", title)] {
            if !value.is_empty() {
                self.attribute(name, value);
            }
        }
        self.inlines(tag, text);
    }

    fn citation(&mut self, c: &Citation) {
        let (note, hash) = (c.note_num.to_string(), c.hash.to_string());
        let mode = format!("{:?}", c.mode);
        let attrs = [("id", &*c.id), ("mode", &*mode), ("note-num", &*note), ("hash", &*hash)];
        let affixes = [("prefix", &c.prefix), ("suffix", &c.suffix)];
        let affixes: Vec<_> = affixes.into_iter().filter(|(_, i)| !i.is_empty()).collect();
        self.container("Citation", &attrs, &affixes, |w, (tag, i)| w.phrase(tag, i));
    }
}

enum Piece<'a> {
    Text(&'a str),
    Spaces(usize),
    SoftBreak,
    Element(&'a Inline),
}

/// Splits inlines into text and elements. Strings that would run together
/// or contain spaces become elements, line breaks in others soft breaks.
fn pieces(contents: &[Inline]) -> Vec<Piece<'_>> {
    let mut out = Vec::with_capacity(contents.len());
    let mut after_text = false;
    for i in contents {
        let is_text = matches!(i, Inline::Str(s) if !after_text && !s.is_empty() && !s.contains(' '));
        match i {
            Inline::Str(s) if is_text => {
                for (n, line) in s.split('\n').enumerate() {
                    if n > 0 {
                        out.push(Piece::SoftBreak);
                    }
                    if !line.is_empty() {
                        out.push(Piece::Text(line));
                    }
                }
            }
            Inline::Space => match out.last_mut() {
                Some(Piece::Spaces(n)) => *n += 1,
                _ => out.push(Piece::Spaces(1)),
            },
            Inline::SoftBreak => out.push(Piece::SoftBreak),
            i => out.push(Piece::Element(i)),
        }
        after_text = is_text;
    }
    out
}

/// A key made into an XML name. Other characters are written like `_x0020_`.
fn attribute_name(key: &str) -> Cow<'_, str> {
    let ok = |i: usize, c: char| {
        (if i == 0 { is_name_start(c) } else { is_name_char(c) }) && !(c == '_' && key[i + 1..].starts_with('x'))
    };
    if key.char_indices().all(|(i, c)| ok(i, c)) {
        return key.into();
    }
    let mut out = String::with_capacity(key.len() + 8);
    for (i, c) in key.char_indices() {
        if ok(i, c) {
            out.push(c);
        } else {
            let _ = write!(out, "_x{:04X}_", c as u32);
        }
    }
    out.into()
}

fn is_name_start(c: char) -> bool {
    matches!(c, 'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}'
        | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}'
        | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}
