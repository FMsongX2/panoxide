//! FictionBook 2.

use super::markup::{doc_authors, doc_title, xml_id};
use panoxide_core::ast::*;
use panoxide_core::resource::{base64_encode, fetch, FetchError};
use panoxide_core::util::{blocks_to_inlines, escape_xml, stringify_blocks, stringify_meta};
use panoxide_core::walk::map_inlines;
use panoxide_core::xml::{parse_nodes, Node};
use panoxide_core::{Env, Output, ReaderOptions, Result, WriterOptions};
use panoxide_writer::{list_markers, make_sections, SectionOptions, SimpleTable};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Writes `fb2`.
pub fn write_fb2(doc: &Pandoc, _opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let first_warning = env.warnings.len();
    let mut w = Writer {
        env,
        notes: BTreeMap::new(),
        images: Vec::new(),
        image_count: 0,
        in_body: false,
        marker: String::new(),
    };
    let mut x = Xml::default();
    x.out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    x.out.push_str(
        "<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\" \
         xmlns:l=\"http://www.w3.org/1999/xlink\">",
    );
    w.description(&doc.meta, &mut x)?;
    let sections = make_sections(&SectionOptions::default(), doc.blocks.clone());
    w.in_body = true;
    x.elem("body", &[], |x| {
        x.elem("title", &[], |x| x.elem("p", &[], |x| w.inlines(&doc_title(&doc.meta), x)))?;
        w.body(&sections, x)
    })?;
    let notes = std::mem::take(&mut w.notes);
    if !notes.is_empty() {
        x.elem("body", &[("name", "notes")], |x| {
            notes.values().for_each(|n| x.raw(n));
            Ok(())
        })?;
    }
    for (n, mime, data) in w.images.iter().rev() {
        let attrs = [("id", format!("image{n}")), ("content-type", mime.clone())];
        x.elem("binary", &attrs.each_ref().map(|(k, v)| (*k, v.as_str())), |x| {
            x.raw(data);
            Ok(())
        })?;
    }
    // pandoc loads the images in reverse order.
    w.env.warnings[first_warning..].reverse();
    x.out.push_str("</FictionBook>\n");
    Ok(Output::Text(x.out))
}

/// XML under construction. Elements without any child nodes are closed at
/// once; empty text counts as a node.
#[derive(Default)]
struct Xml {
    out: String,
    /// Child nodes of the current element so far.
    nodes: usize,
}

impl Xml {
    fn elem(&mut self, tag: &str, attrs: &[(&str, &str)], f: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.out.push('<');
        self.out.push_str(tag);
        for (k, v) in attrs {
            let _ = write!(self.out, " {k}=\"{}\"", escape_all(v));
        }
        let outer = std::mem::take(&mut self.nodes);
        let end = self.out.len();
        self.out.push('>');
        f(self)?;
        if self.nodes == 0 {
            self.out.truncate(end);
            self.out.push_str(" />");
        } else {
            let _ = write!(self.out, "</{tag}>");
        }
        self.nodes = outer + 1;
        Ok(())
    }

    fn text(&mut self, s: &str) {
        self.raw(&escape_all(s));
    }

    fn raw(&mut self, s: &str) {
        self.out.push_str(s);
        self.nodes += 1;
    }

    fn empty(&mut self, tag: &str) {
        self.raw(&format!("<{tag} />"));
    }

    fn parsed(&mut self, nodes: &[Node]) -> Result<()> {
        for n in nodes {
            match n {
                Node::Text(t) => self.text(t),
                Node::Elem(e) => {
                    let name = |prefix: &Option<String>, name: &str| match prefix {
                        Some(p) => format!("{p}:{name}"),
                        None => name.to_string(),
                    };
                    let attrs: Vec<_> = e.attrs.iter().map(|a| (name(&a.prefix, &a.name), a.value.as_str())).collect();
                    let attrs: Vec<_> = attrs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                    self.elem(&name(&e.prefix, &e.name), &attrs, |x| x.parsed(&e.nodes))?;
                }
            }
        }
        Ok(())
    }
}

fn escape_all(s: &str) -> String {
    escape_xml(s, true).replace('\'', "&#39;")
}

struct Writer<'a> {
    env: &'a mut Env,
    /// Finished notes by number.
    notes: BTreeMap<usize, String>,
    /// Number, MIME type and base64 data of embedded images.
    images: Vec<(usize, String, String)>,
    /// In the main text, not in the description or in notes.
    in_body: bool,
    /// Images so far, including missing ones.
    image_count: usize,
    /// Markers of the current list item and the items around it.
    marker: String,
}

/// Indentation of definitions, and of quotations in lists.
const INDENT: &str = "\u{a0}\u{a0}\u{a0}\u{a0}";

enum ImageKind {
    Block,
    Inline,
}

impl Writer<'_> {
    fn description(&mut self, meta: &Meta, x: &mut Xml) -> Result<()> {
        let text = |s: &str| {
            let s = s.to_string();
            move |x: &mut Xml| {
                x.text(&s);
                Ok(())
            }
        };
        x.elem("description", &[], |x| {
            x.elem("title-info", &[], |x| {
                let genre = match meta.get("genre") {
                    Some(m @ (MetaValue::MetaString(_) | MetaValue::MetaInlines(_))) => stringify_meta(m),
                    Some(MetaValue::MetaBlocks(b)) => stringify_blocks(b),
                    _ => String::new(),
                };
                x.elem("genre", &[], text(if genre.is_empty() { "unrecognised" } else { &genre }))?;
                for author in doc_authors(meta) {
                    let author = plain(&author);
                    let (emails, names): (Vec<_>, Vec<_>) = author.split_whitespace().partition(|w| w.contains('@'));
                    x.elem("author", &[], |x| {
                        match names.as_slice() {
                            [] => {}
                            [name] => x.elem("nickname", &[], text(name))?,
                            [first, middle @ .., last] => {
                                x.elem("first-name", &[], text(first))?;
                                if !middle.is_empty() {
                                    x.elem("middle-name", &[], text(&middle.concat()))?;
                                }
                                x.elem("last-name", &[], text(last))?;
                            }
                        }
                        emails.first().map_or(Ok(()), |e| x.elem("email", &[], text(e)))
                    })?;
                }
                let title = doc_title(meta);
                if !title.is_empty() {
                    x.elem("book-title", &[], |x| self.inlines(&title, x))?;
                }
                if let Some(MetaValue::MetaBlocks(b)) = meta.get("abstract") {
                    x.elem("annotation", &[], |x| {
                        b.iter().try_for_each(|b| match b {
                            Block::Plain(i) => x.elem("p", &[], |x| self.inlines(i, x)),
                            b => self.block(b, x),
                        })
                    })?;
                }
                let date = match meta.get("date") {
                    Some(MetaValue::MetaInlines(i)) => i.clone(),
                    Some(MetaValue::MetaString(s)) => vec![Inline::Str(s.clone())],
                    Some(MetaValue::MetaBlocks(b)) => match b.as_slice() {
                        [Block::Plain(i) | Block::Para(i)] => i.clone(),
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                if !date.is_empty() {
                    x.elem("date", &[], |x| self.inlines(&date, x))?;
                }
                let cover = match meta.get("cover-image") {
                    Some(MetaValue::MetaString(s)) => Some(s.clone()),
                    Some(MetaValue::MetaInlines(i)) => match i.as_slice() {
                        [Inline::Str(s)] => Some(s.clone()),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(cover) = cover {
                    x.elem("coverpage", &[], |x| self.image(ImageKind::Inline, "", &cover, "", x))?;
                }
                let lang = match meta.get("lang") {
                    Some(MetaValue::MetaString(s)) => Some(s),
                    Some(MetaValue::MetaInlines(i)) => match i.as_slice() {
                        [Inline::Str(s)] => Some(s),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(lang) = lang {
                    x.elem("lang", &[], text(lang.split('-').next().unwrap_or_default()))?;
                }
                Ok(())
            })?;
            x.elem("document-info", &[], |x| x.elem("program-used", &[], text("pandoc")))
        })
    }

    /// Top-level blocks; what comes before the first section gets a section of its own.
    fn body(&mut self, bs: &[Block], x: &mut Xml) -> Result<()> {
        let n = bs.iter().take_while(|b| !is_section(b)).count();
        if n > 0 {
            x.elem("section", &[], |x| self.blocks(&bs[..n], x))?;
        }
        self.blocks(&bs[n..], x)
    }

    fn blocks(&mut self, bs: &[Block], x: &mut Xml) -> Result<()> {
        bs.iter().try_for_each(|b| self.block(b, x))
    }

    fn block(&mut self, b: &Block, x: &mut Xml) -> Result<()> {
        match b {
            Block::Plain(i) | Block::Para(i) => match i.as_slice() {
                [Inline::Image(_, alt, Target(url, title))] => {
                    self.image(ImageKind::Block, &plain(alt), url, title, x)?;
                }
                i @ [Inline::Math(MathType::DisplayMath, _)] => self.inlines(i, x)?,
                i if matches!(b, Block::Plain(_)) => self.inlines(i, x)?,
                i => x.elem("p", &[], |x| self.inlines(i, x))?,
            },
            Block::LineBlock(lines) => x.elem("poem", &[], |x| {
                split_parts(lines, |l| l.is_empty()).try_for_each(|s| {
                    x.elem("stanza", &[], |x| s.iter().try_for_each(|l| x.elem("v", &[], |x| self.inlines(l, x))))
                })
            })?,
            Block::CodeBlock(_, code) => self.code(code, "", x)?,
            Block::RawBlock(f, s) if f == "fb2" => {
                let opts = ReaderOptions { preserve_tabs: true, ..Default::default() };
                x.parsed(&parse_nodes(s, &opts, false)?)?;
            }
            Block::RawBlock(..) | Block::Header(..) => {}
            Block::BlockQuote(bs) => x.elem("cite", &[], |x| self.blocks(bs, x))?,
            Block::BulletList(items) => {
                for it in items {
                    self.item(it, "•\u{a0}", x)?;
                }
            }
            Block::OrderedList(attrs, items) => {
                for (it, marker) in items.iter().zip(list_markers(attrs)) {
                    self.item(it, &(marker + "\u{a0}"), x)?;
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    x.elem("p", &[], |x| x.elem("strong", &[], |x| self.inlines(term, x)))?;
                    let outer = std::mem::take(&mut self.marker);
                    for d in defs {
                        self.indented(d, INDENT, x)?;
                    }
                    self.marker = outer;
                }
            }
            Block::HorizontalRule => x.empty("empty-line"),
            Block::Table(..) => self.table(&b.as_table().unwrap(), x)?,
            Block::Figure(_, caption, body) => {
                // The caption describes all images that have no description.
                let alt = blocks_to_inlines(&caption.1, &[Inline::LineBreak]);
                let mut doc = Pandoc::new(Meta::new(), body.clone());
                if !alt.is_empty() {
                    map_inlines(&mut doc, |i| {
                        if let Inline::Image(_, a, _) = i {
                            if a.is_empty() {
                                *a = alt.clone();
                            }
                        }
                    });
                }
                self.blocks(&doc.blocks, x)?;
            }
            Block::Div(Attr(id, classes, _), body) => match body.as_slice() {
                [Block::Header(_, _, title), rest @ ..] if classes.first().is_some_and(|c| c == "section") => {
                    let id = xml_id(id);
                    let attrs = [("id", &*id)];
                    let attrs = if id.is_empty() { &[][..] } else { &attrs[..] };
                    x.elem("section", attrs, |x| {
                        if !title.is_empty() {
                            x.elem("title", &[], |x| {
                                split_parts(title, |i| *i == Inline::LineBreak)
                                    .try_for_each(|p| x.elem("p", &[], |x| self.inlines(p, x)))
                            })?;
                        }
                        self.blocks(rest, x)
                    })?;
                }
                body => self.blocks(body, x)?,
            },
        }
        Ok(())
    }

    fn code(&mut self, code: &str, indent: &str, x: &mut Xml) -> Result<()> {
        x.empty("empty-line");
        for line in code.split_terminator('\n') {
            x.elem("p", &[], |x| {
                x.elem("code", &[], |x| {
                    x.text(&format!("{indent}{line}"));
                    Ok(())
                })
            })?;
        }
        x.empty("empty-line");
        Ok(())
    }

    /// A list item: the marker comes before a first paragraph, further ones are indented.
    fn item(&mut self, bs: &[Block], marker: &str, x: &mut Xml) -> Result<()> {
        let outer = self.marker.len();
        self.marker.push_str(marker);
        let mut rest = bs;
        let marker = self.marker.clone();
        match bs.first() {
            Some(b @ (Block::Plain(i) | Block::Para(i))) => {
                self.item_para(&marker, i, matches!(b, Block::Para(_)), x)?;
                rest = &bs[1..];
            }
            Some(Block::CodeBlock(_, code)) => {
                self.code(code, &marker, x)?;
                rest = &bs[1..];
            }
            _ => {}
        }
        let indent = "\u{a0}".repeat(self.marker.chars().count());
        let r = self.indented(rest, &indent, x);
        self.marker.truncate(outer);
        r
    }

    fn item_para(&mut self, start: &str, inl: &[Inline], loose: bool, x: &mut Xml) -> Result<()> {
        x.elem("p", &[], |x| {
            x.text(start);
            self.inlines(inl, x)
        })?;
        if loose {
            x.empty("empty-line");
        }
        Ok(())
    }

    fn indented(&mut self, bs: &[Block], indent: &str, x: &mut Xml) -> Result<()> {
        for b in bs {
            match b {
                Block::Plain(i) => self.item_para(indent, i, false, x)?,
                Block::Para(i) => self.item_para(indent, i, true, x)?,
                Block::CodeBlock(_, code) => self.code(code, indent, x)?,
                Block::BlockQuote(bs) => self.indented_quote(bs, x)?,
                b => self.block(b, x)?,
            }
        }
        Ok(())
    }

    fn indented_quote(&mut self, bs: &[Block], x: &mut Xml) -> Result<()> {
        x.elem("cite", &[], |x| {
            for b in bs {
                match b {
                    Block::Plain(i) => {
                        x.text(INDENT);
                        self.inlines(i, x)?;
                    }
                    Block::Para(i) => self.item_para(INDENT, i, false, x)?,
                    Block::CodeBlock(_, code) => self.code(code, INDENT, x)?,
                    Block::BlockQuote(bs) => self.indented_quote(bs, x)?,
                    b => self.block(b, x)?,
                }
            }
            Ok(())
        })
    }

    fn table(&mut self, t: &Table, x: &mut Xml) -> Result<()> {
        let table = SimpleTable::new(t);
        x.elem("table", &[], |x| {
            if !t.head.1.is_empty() {
                self.table_row(&table, "th", &table.header, x)?;
            }
            table.rows.iter().try_for_each(|r| self.table_row(&table, "td", r, x))
        })?;
        let caption = blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]);
        x.elem("p", &[], |x| x.elem("emphasis", &[], |x| self.inlines(&caption, x)))
    }

    fn table_row(&mut self, t: &SimpleTable, tag: &str, cells: &[Vec<Block>], x: &mut Xml) -> Result<()> {
        x.elem("tr", &[], |x| {
            cells.iter().zip(&t.alignments).try_for_each(|(c, a)| {
                let align = match a {
                    Alignment::AlignLeft | Alignment::AlignDefault => "left",
                    Alignment::AlignRight => "right",
                    Alignment::AlignCenter => "center",
                };
                x.elem(tag, &[("align", align)], |x| self.blocks(c, x))
            })
        })
    }

    fn inlines(&mut self, inl: &[Inline], x: &mut Xml) -> Result<()> {
        inl.iter().try_for_each(|i| self.inline(i, x))
    }

    fn inline(&mut self, i: &Inline, x: &mut Xml) -> Result<()> {
        match i {
            Inline::Str(s) => x.text(s),
            Inline::Emph(v) => x.elem("emphasis", &[], |x| self.inlines(v, x))?,
            Inline::Underline(v) => x.elem("underline", &[], |x| self.inlines(v, x))?,
            Inline::Strong(v) => x.elem("strong", &[], |x| self.inlines(v, x))?,
            Inline::Strikeout(v) => x.elem("strikethrough", &[], |x| self.inlines(v, x))?,
            Inline::Superscript(v) => x.elem("sup", &[], |x| self.inlines(v, x))?,
            Inline::Subscript(v) => x.elem("sub", &[], |x| self.inlines(v, x))?,
            Inline::SmallCaps(v) => {
                let mut doc = Pandoc::new(Meta::new(), vec![Block::Plain(v.clone())]);
                map_inlines(&mut doc, |i| {
                    if let Inline::Str(s) = i {
                        *s = s.to_uppercase();
                    }
                });
                self.blocks(&doc.blocks, x)?;
            }
            Inline::Quoted(kind, v) => {
                let (open, close) = if *kind == QuoteType::SingleQuote { ("‘", "’") } else { ("“", "”") };
                x.text(open);
                self.inlines(v, x)?;
                x.text(close);
            }
            Inline::Cite(_, v) | Inline::Span(_, v) => self.inlines(v, x)?,
            Inline::Code(_, s) | Inline::Math(_, s) => x.elem("code", &[], |x| {
                x.text(s);
                Ok(())
            })?,
            Inline::Space => x.text(" "),
            Inline::SoftBreak | Inline::LineBreak => x.text("\n"),
            Inline::RawInline(..) => {}
            Inline::Link(_, label, Target(url, _)) => {
                let target = url.strip_prefix('#').map(|id| format!("#{}", xml_id(id)));
                x.elem("a", &[("l:href", target.as_ref().unwrap_or(url))], |x| self.inlines(label, x))?;
            }
            Inline::Image(_, alt, Target(url, title)) => {
                self.image(ImageKind::Inline, &plain(alt), url, title, x)?;
            }
            Inline::Note(bs) => {
                let n = self.notes.len() + 1;
                let id = format!("n{n}");
                let in_body = std::mem::replace(&mut self.in_body, false);
                let mut note = Xml::default();
                note.elem("section", &[("id", &id)], |x| {
                    x.elem("title", &[], |x| {
                        x.elem("p", &[], |x| {
                            x.text(&n.to_string());
                            Ok(())
                        })
                    })?;
                    self.blocks(bs, x)
                })?;
                self.in_body = in_body;
                // Notes in this note took numbers from here on; the last one with a number is kept.
                self.notes.insert(n, note.out);
                x.elem("a", &[("l:href", &format!("#{id}")), ("type", "note")], |x| {
                    x.text(&format!("[{n}]"));
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    /// An embedded image. In the main text, its description replaces it if it is not available.
    fn image(&mut self, kind: ImageKind, alt: &str, url: &str, title: &str, x: &mut Xml) -> Result<()> {
        self.image_count += 1;
        let n = self.image_count;
        match self.load_image(url) {
            Some((mime, data)) => self.images.push((n, mime, data)),
            None if self.in_body => {
                return match kind {
                    ImageKind::Block => x.elem("p", &[], |x| {
                        x.text(alt);
                        Ok(())
                    }),
                    ImageKind::Inline => {
                        x.text(alt);
                        Ok(())
                    }
                };
            }
            None => {}
        }
        let href = format!("#image{n}");
        let mut attrs = vec![("l:href", href.as_str())];
        match kind {
            ImageKind::Block => attrs.push(("l:type", "imageType")),
            ImageKind::Inline => attrs.push(("l:type", "inlineImageType")),
        }
        attrs.push(("alt", alt));
        if matches!(kind, ImageKind::Block) && !title.is_empty() {
            attrs.push(("title", title));
        }
        x.elem("image", &attrs, |_| Ok(()))
    }

    /// MIME type and base64 data of an image, if it is available.
    fn load_image(&mut self, url: &str) -> Option<(String, String)> {
        if let Some(uri) = url.get(..5).filter(|p| p.eq_ignore_ascii_case("data:")).map(|_| &url[5..]) {
            // Other characters make it something else than a URI, which is then loaded like a file.
            if !uri.contains(['<', '>', '|', '{', '}', '^', '`', '\\', '"', '\n']) {
                let (head, data) = uri.split_once(',')?;
                let mut params = head.split(';');
                let mime = params.next()?.trim().to_lowercase();
                let supported = params.any(|p| p == "base64") && ["image/jpeg", "image/png"].contains(&mime.as_str());
                return supported.then(|| (mime, data.to_string()));
            }
        }
        match fetch(url, self.env) {
            Ok((data, Some(mime))) => return Some((mime, base64_encode(&data))),
            Ok((_, None)) => self.env.warn(format!("Could not determine mime type for {url}")),
            Err(e) => self.env.warn(match &e {
                FetchError::NotFound(p) => format!("Could not fetch resource {p}: PandocResourceNotFound {p:?}"),
                FetchError::Io(p, m) => format!("Could not fetch resource {p}: PandocIOError {p:?} {m}"),
                FetchError::Http(p, m) => format!("Could not fetch resource {p}: PandocHttpError {p:?} {m:?}"),
            }),
        }
        None
    }
}

/// Text of a description, without quotation marks and notes.
fn plain(inl: &[Inline]) -> String {
    fn collect(inl: &[Inline], out: &mut String) {
        for i in inl {
            match i {
                Inline::Str(s) | Inline::Code(_, s) | Inline::Math(_, s) => out.push_str(s),
                Inline::Space | Inline::SoftBreak => out.push(' '),
                Inline::LineBreak => out.push('\n'),
                Inline::Emph(v)
                | Inline::Underline(v)
                | Inline::Strong(v)
                | Inline::Strikeout(v)
                | Inline::Superscript(v)
                | Inline::Subscript(v)
                | Inline::SmallCaps(v)
                | Inline::Quoted(_, v)
                | Inline::Cite(_, v)
                | Inline::Image(_, v, _)
                | Inline::Span(_, v) => collect(v, out),
                Inline::Link(_, v, Target(url, _)) => {
                    collect(v, out);
                    let _ = write!(out, " <{url}>");
                }
                Inline::RawInline(..) | Inline::Note(_) => {}
            }
        }
    }
    let mut out = String::new();
    collect(inl, &mut out);
    out
}

fn is_section(b: &Block) -> bool {
    matches!(b, Block::Div(Attr(_, classes, _), body)
        if classes.first().is_some_and(|c| c == "section") && matches!(body.first(), Some(Block::Header(..))))
}

/// The parts between separators; a separator at the end is dropped.
fn split_parts<T>(items: &[T], separator: impl Fn(&T) -> bool) -> impl Iterator<Item = &[T]> {
    let mut rest = items;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let n = rest.iter().position(&separator).unwrap_or(rest.len());
        let part = &rest[..n];
        rest = &rest[(n + 1).min(rest.len())..];
        Some(part)
    })
}
