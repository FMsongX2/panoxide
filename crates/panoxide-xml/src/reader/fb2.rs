//! Reader for FictionBook 2 e-books.

use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text};
use panoxide_core::xml::{parse_document, Element, Node, XLINK_NAMESPACE};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::HashMap;

const FB2_NAMESPACE: &str = "http://www.gribuser.ru/xml/fictionbook/2.0";

/// Reads `fb2`.
pub fn read_fb2(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let root = parse_document(&input.text(), opts, "")?;
    let mut reader = Reader { env, meta: Meta::new(), authors: Vec::new(), notes: HashMap::new(), level: 1 };
    let mut blocks = Vec::new();
    if root.is("FictionBook") {
        let notes = root.children("body").filter(|b| b.attr("name") == Some("notes"));
        reader.notes = notes.flat_map(|b| reader.notes(b)).collect();
        for e in root.elements() {
            match e.name.as_str() {
                "stylesheet" => {}
                "description" => reader.description(e),
                "body" if e.attr("name") == Some("notes") => {}
                "body" => reader.body(e, &mut blocks),
                "binary" => reader.binary(e),
                _ => reader.unexpected(e, "FictionBook"),
            }
        }
    } else {
        reader.unexpected(&root, "root");
    }
    let mut meta = reader.meta;
    if !reader.authors.is_empty() {
        meta.insert("author".to_string(), MetaValue::MetaList(reader.authors));
    }
    Ok(Pandoc::new(meta, blocks))
}

struct Reader<'a> {
    env: &'a mut Env,
    meta: Meta,
    authors: Vec<MetaValue>,
    /// Contents of the notes, by reference (`#id`).
    notes: HashMap<String, Vec<Block>>,
    /// Level of headers at the current position.
    level: i64,
}

fn class(c: &str) -> Attr {
    Attr(String::new(), vec![c.to_string()], Vec::new())
}

impl Reader<'_> {
    fn unexpected(&mut self, e: &Element, place: &str) {
        self.env.warn(format!("Unexpected XML element {} in {place}", e.name));
    }

    fn notes(&mut self, body: &Element) -> Vec<(String, Vec<Block>)> {
        let mut out = Vec::new();
        for section in body.children("section") {
            if let Some(id) = section.attr("id") {
                let mut blocks = Vec::new();
                for e in section.elements().filter(|e| !e.is("title")) {
                    self.section_child(e, &mut blocks);
                }
                out.push((format!("#{id}"), blocks));
            }
        }
        out
    }

    fn binary(&mut self, e: &Element) {
        if let (Some(id), Some(mime)) = (e.attr("id"), e.attr("content-type")) {
            if let Some(data) = decode_base64(&e.own_text()) {
                self.env.media.insert(id, mime, data);
            }
        }
    }

    fn description(&mut self, e: &Element) {
        for e in e.children("title-info").flat_map(Element::elements) {
            match e.name.as_str() {
                "author" => {
                    let mut name = Vec::new();
                    for (i, part) in e.elements().filter(|p| is_name_part(p)).enumerate() {
                        if i > 0 {
                            push_inline(&mut name, Inline::Space);
                        }
                        append_inlines(&mut name, text(&part.own_text()));
                    }
                    self.authors.push(MetaValue::MetaInlines(name));
                }
                "book-title" => self.set("title", MetaValue::MetaInlines(text(&e.own_text()))),
                "coverpage" => {
                    let image = e.children("image").find(|i| i.ns.as_deref() == Some(FB2_NAMESPACE));
                    if let Some(id) = image.and_then(image_source) {
                        self.set("cover-image", MetaValue::MetaString(id));
                    }
                }
                "date" => self.set("date", MetaValue::MetaInlines(text(&e.own_text()))),
                "keywords" => {
                    let words = e.own_text().split(',').map(|k| MetaValue::MetaString(k.trim().into())).collect();
                    self.set("keywords", MetaValue::MetaList(words));
                }
                "annotation" => {
                    let blocks = self.annotation(e);
                    self.set("abstract", MetaValue::MetaBlocks(blocks));
                }
                _ => {}
            }
        }
    }

    fn set(&mut self, key: &str, value: MetaValue) {
        self.meta.insert(key.to_string(), value);
    }

    fn body(&mut self, body: &Element, out: &mut Vec<Block>) {
        for e in body.elements() {
            match e.name.as_str() {
                "image" => out.extend(self.block_image(e)),
                "title" => out.push(self.title(e)),
                "epigraph" => out.push(self.epigraph(e)),
                "section" => out.push(self.section(e)),
                _ => self.unexpected(e, "body"),
            }
        }
    }

    fn section(&mut self, e: &Element) -> Block {
        self.level += 1;
        let mut blocks = Vec::new();
        for c in e.elements() {
            self.section_child(c, &mut blocks);
        }
        self.level -= 1;
        Block::Div(Attr(e.attr_or_empty("id").to_string(), vec!["section".to_string()], Vec::new()), blocks)
    }

    fn section_child(&mut self, e: &Element, out: &mut Vec<Block>) {
        match e.name.as_str() {
            "title" => out.push(self.title(e)),
            "epigraph" => out.push(self.epigraph(e)),
            "image" => out.extend(self.block_image(e)),
            "annotation" => out.extend(self.annotation(e)),
            "section" => out.push(self.section(e)),
            "p" => out.push(Block::Para(self.inlines(e))),
            "poem" => self.poem(e, out),
            "subtitle" => out.push(self.subtitle(e)),
            "cite" => out.push(self.cite(e)),
            "empty-line" => out.push(Block::HorizontalRule),
            "table" => {}
            _ => self.unexpected(e, "section"),
        }
    }

    /// Paragraphs of a title become lines of one header.
    fn title(&mut self, title: &Element) -> Block {
        let mut out = Vec::new();
        let mut first = true;
        for e in title.elements() {
            let line = match e.name.as_str() {
                "p" => self.inlines(e),
                "empty-line" => Vec::new(),
                _ => continue,
            };
            if !std::mem::take(&mut first) {
                push_inline(&mut out, Inline::LineBreak);
            }
            append_inlines(&mut out, line);
        }
        Block::Header(self.level, Attr::empty(), out)
    }

    fn subtitle(&mut self, e: &Element) -> Block {
        Block::Header(self.level, class("unnumbered"), self.inlines(e))
    }

    fn epigraph(&mut self, epigraph: &Element) -> Block {
        let mut out = Vec::new();
        for e in epigraph.elements() {
            match e.name.as_str() {
                "p" | "text-author" => out.push(Block::Para(self.inlines(e))),
                "poem" => self.poem(e, &mut out),
                "cite" => out.push(self.cite(e)),
                "empty-line" => out.push(Block::HorizontalRule),
                _ => self.unexpected(e, "epigraph"),
            }
        }
        let id = epigraph.attr_or_empty("id").to_string();
        Block::Div(Attr(id, vec!["epigraph".to_string()], Vec::new()), out)
    }

    fn annotation(&mut self, annotation: &Element) -> Vec<Block> {
        let mut out = Vec::new();
        for e in annotation.elements() {
            match e.name.as_str() {
                "p" => out.push(Block::Para(self.inlines(e))),
                "poem" => self.poem(e, &mut out),
                "cite" => out.push(self.cite(e)),
                "subtitle" => out.push(self.subtitle(e)),
                "table" => {}
                "empty-line" => out.push(Block::HorizontalRule),
                _ => self.unexpected(e, "annotation"),
            }
        }
        out
    }

    fn cite(&mut self, cite: &Element) -> Block {
        let mut out = Vec::new();
        for e in cite.elements() {
            match e.name.as_str() {
                "p" | "text-author" => out.push(Block::Para(self.inlines(e))),
                "poem" => self.poem(e, &mut out),
                "empty-line" => out.push(Block::HorizontalRule),
                "subtitle" => out.push(self.subtitle(e)),
                "table" => {}
                _ => self.unexpected(e, "cite"),
            }
        }
        Block::BlockQuote(out)
    }

    fn poem(&mut self, poem: &Element, out: &mut Vec<Block>) {
        for e in poem.elements() {
            match e.name.as_str() {
                "title" => out.push(self.title(e)),
                "subtitle" => out.push(self.subtitle(e)),
                "epigraph" => out.push(self.epigraph(e)),
                "stanza" => self.stanza(e, out),
                "text-author" => out.push(Block::Para(self.inlines(e))),
                "date" => out.push(Block::Para(text(&e.own_text()))),
                _ => self.unexpected(e, "poem"),
            }
        }
    }

    /// Runs of verse lines become line blocks.
    fn stanza(&mut self, stanza: &Element, out: &mut Vec<Block>) {
        let mut lines = Vec::new();
        for e in stanza.elements() {
            let header = match e.name.as_str() {
                "v" => {
                    lines.push(self.inlines(e));
                    continue;
                }
                "title" => self.title(e),
                "subtitle" => self.subtitle(e),
                _ => {
                    self.unexpected(e, "stanza");
                    continue;
                }
            };
            if !lines.is_empty() {
                out.push(Block::LineBlock(std::mem::take(&mut lines)));
            }
            out.push(header);
        }
        if !lines.is_empty() {
            out.push(Block::LineBlock(lines));
        }
    }

    fn block_image(&mut self, e: &Element) -> Option<Block> {
        let src = image_source(e)?;
        let attr = Attr(e.attr_or_empty("id").to_string(), Vec::new(), Vec::new());
        let target = Target(src, e.attr_or_empty("title").to_string());
        Some(Block::Para(vec![Inline::Image(attr, alt_text(e), target)]))
    }

    fn inlines(&mut self, parent: &Element) -> Vec<Inline> {
        let mut out = Vec::new();
        for n in &parent.nodes {
            match n {
                // Links cannot be nested directly.
                Node::Elem(e) if e.is("a") && parent.is("a") => {}
                Node::Text(t) => append_inlines(&mut out, text(t)),
                Node::Elem(e) => {
                    if let Some(i) = self.inline(e) {
                        push_inline(&mut out, i);
                    }
                }
            }
        }
        out
    }

    fn inline(&mut self, e: &Element) -> Option<Inline> {
        Some(match e.name.as_str() {
            "strong" => Inline::Strong(self.inlines(e)),
            "emphasis" => Inline::Emph(self.inlines(e)),
            "strikethrough" => Inline::Strikeout(self.inlines(e)),
            "sub" => Inline::Subscript(self.inlines(e)),
            "sup" => Inline::Superscript(self.inlines(e)),
            "code" => Inline::Code(Attr::empty(), e.own_text()),
            "style" => {
                let name = e.attr("name")?;
                Inline::Span(class(name), self.inlines(e))
            }
            "a" => {
                let href = e.attr_ns(XLINK_NAMESPACE, "href")?;
                match self.notes.get(href) {
                    Some(note) if e.attr("type") == Some("note") => Inline::Note(note.clone()),
                    _ => Inline::Link(Attr::empty(), self.inlines(e), Target(href.to_string(), String::new())),
                }
            }
            "image" => {
                let target = Target(image_source(e)?, String::new());
                Inline::Image(Attr::empty(), alt_text(e), target)
            }
            _ => return None,
        })
    }
}

fn is_name_part(e: &Element) -> bool {
    matches!(e.name.as_str(), "first-name" | "middle-name" | "last-name" | "nickname" | "home-page" | "email")
}

/// The alternative text as a single string, spaces included.
fn alt_text(e: &Element) -> Vec<Inline> {
    e.attr("alt").map(|alt| Inline::Str(alt.to_string())).into_iter().collect()
}

/// Images refer to embedded binaries as `#id`.
fn image_source(e: &Element) -> Option<String> {
    let href = e.attr_ns(XLINK_NAMESPACE, "href")?;
    Some(href.strip_prefix('#').unwrap_or(href).to_string())
}

/// Decodes base64, ignoring white space; `None` if the data is malformed.
fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut n) = (0u32, 0);
    let mut chars = s.bytes().filter(|b| !b.is_ascii_whitespace());
    for b in chars.by_ref().take_while(|&b| b != b'=') {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
            bits &= (1 << n) - 1;
        }
    }
    (n < 6 && chars.all(|b| b == b'=')).then_some(out)
}
