//! Reads AsciiDoc. The parser is a port of the asciidoc library; this module
//! turns its syntax tree into pandoc's.

mod ast;
mod block;
mod inline;
mod resolve;
mod state;
mod table;

use super::common::builder::{self, Inlines};
use super::common::{normalize, source, with_deep_stack};
use ast::{Admonition, Block as ABlock, BlockType, Inline as AInline, InlineType, ListType, SourceLine};
use panoxide_core::ast::*;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{ext, Env, Extensions, Input, ReaderOptions, Result};
use std::collections::HashMap;

/// Reads `asciidoc`.
pub fn read_asciidoc(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let path = env.sources.first().map(|s| s.0.clone()).unwrap_or_default();
    with_deep_stack(|| {
        let mut doc = block::parse_document(&path, &text).map_err(|at| resolve::parse_error(&path, &text, at))?;
        resolve::resolve(&mut doc, &path, &|t| normalize(&t, opts), env)?;
        let mut c = Converter { opts, env, notes: HashMap::new(), icons: "./images/icons".into() };
        if let Some(dir) = doc.meta.attributes.get("iconsdir") {
            c.icons.clone_from(dir);
        }
        let blocks = c.blocks(doc.blocks)?;
        let meta = c.meta(doc.meta)?;
        Ok(Pandoc::new(meta, blocks))
    })
}

struct Converter<'a> {
    opts: &'a ReaderOptions,
    env: &'a mut Env,
    /// Footnotes by identifier.
    notes: HashMap<String, Vec<Block>>,
    icons: String,
}

fn to_attr(a: ast::Attr) -> Attr {
    let mut out = Attr::empty();
    for (k, v) in a.named {
        match k.as_str() {
            "id" => out.0 = v,
            "role" => out.1 = v.split_whitespace().map(str::to_string).collect(),
            _ => out.2.push((k, v)),
        }
    }
    out
}

fn with_class(mut a: Attr, class: &str) -> Attr {
    a.1.push(class.to_string());
    a
}

fn wrapper(mut a: Attr) -> Attr {
    a.2.insert(0, ("wrapper".into(), "1".into()));
    a
}

fn text(s: &str) -> Vec<Inline> {
    Inlines::text(s).0
}

fn title_div(ils: Vec<Inline>) -> Block {
    Block::Div(builder::attr("", &["title"], &[]), vec![Block::Para(ils)])
}

impl Converter<'_> {
    fn meta(&mut self, m: ast::Meta) -> Result<Meta> {
        let string = |s: String| MetaValue::MetaString(s);
        let mut meta = Meta::new();
        for (k, v) in m.attributes {
            if k != "sectids" && k != "stem" {
                meta.insert(k, if v.is_empty() { MetaValue::MetaBool(true) } else { string(v) });
            }
        }
        if !m.title.is_empty() {
            meta.insert("title".into(), MetaValue::MetaInlines(self.inlines(m.title)?));
        }
        if !m.authors.is_empty() {
            let authors = m.authors.into_iter().map(|(name, email)| {
                let mut ils = Inlines::text(&name);
                if let Some(e) = email {
                    ils.push(Inline::Space);
                    ils.push_str("(");
                    ils.push(builder::link(Inlines::str(e.clone()), format!("mailto:{e}"), ""));
                    ils.push_str(")");
                }
                MetaValue::MetaInlines(ils.0)
            });
            meta.insert("author".into(), MetaValue::MetaList(authors.collect()));
        }
        if let Some(r) = m.revision {
            meta.insert("version".into(), string(r.version));
            if let Some(d) = r.date {
                meta.insert("date".into(), string(d));
            }
            if let Some(d) = r.remark {
                meta.insert("remark".into(), string(d));
            }
        }
        Ok(meta)
    }

    fn blocks(&mut self, bs: Vec<ABlock>) -> Result<Vec<Block>> {
        let mut out = Vec::with_capacity(bs.len());
        for b in bs {
            self.block(b, &mut out)?;
        }
        Ok(out)
    }

    fn block(&mut self, mut b: ABlock, out: &mut Vec<Block>) -> Result<()> {
        let mut list_attributes = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
        if let BlockType::List(ListType::Ordered(start), _) = &b.x {
            let named = b.attr.named.remove("start");
            list_attributes.0 = start.or_else(|| named?.parse().ok()).unwrap_or(1);
            list_attributes.1 = b.attr.positional.iter().find_map(|s| list_style(s)).unwrap_or(list_attributes.1);
        }
        let ordered = matches!(b.x, BlockType::DefinitionList(_)) && b.attr.positional.iter().any(|s| s == "ordered");
        if ordered {
            b.attr.named.remove("start");
        }
        let mut attr = to_attr(b.attr);
        let title = b.title.map(|t| self.inlines(t)).transpose()?;
        let content = match b.x {
            // These take the attributes and the title into a `Div`.
            BlockType::Example(bs) => (Some("example"), self.blocks(bs)?, None),
            BlockType::Sidebar(bs) => (Some("sidebar"), self.blocks(bs)?, None),
            BlockType::Open(bs) => (None, self.blocks(bs)?, None),
            BlockType::Admonition(kind, bs) => {
                let (class, name) = match kind {
                    Admonition::Note => ("note", "Note"),
                    Admonition::Tip => ("tip", "Tip"),
                    Admonition::Important => ("important", "Important"),
                    Admonition::Caution => ("caution", "Caution"),
                    Admonition::Warning => ("warning", "Warning"),
                };
                (Some(class), self.blocks(bs)?, Some(name))
            }
            BlockType::Include(path, bs) => {
                attr.2.push(("path".into(), path));
                (Some("included"), self.blocks(bs.unwrap_or_default())?, None)
            }
            BlockType::Toc => {
                if attr.0.is_empty() {
                    attr.0 = "toc".into();
                }
                (None, Vec::new(), None)
            }
            BlockType::PageBreak => {
                attr.2.push(("wrapper".into(), "1".into()));
                (Some("page-break"), vec![Block::HorizontalRule], None)
            }
            BlockType::List(ListType::Callout, items) => {
                let list = Block::OrderedList(list_attributes, self.items(items)?);
                (Some("callout-list"), vec![list], None)
            }
            BlockType::Table(t) => {
                let caption = title.map(Block::Plain).into_iter().collect();
                out.push(self.table(attr, caption, t)?);
                return Ok(());
            }
            BlockType::Image(t) => {
                let caption = title.map(Block::Plain).into_iter().collect();
                let image = Block::Plain(vec![image(Attr::empty(), t)]);
                let figure = Block::Figure(Attr::empty(), Caption(None, caption), vec![image]);
                out.push(if attr.is_empty() { figure } else { Block::Div(wrapper(attr), vec![figure]) });
                return Ok(());
            }
            x => {
                let from = out.len();
                self.simple_block(attr, title, x, list_attributes, out)?;
                if ordered {
                    out[from..].iter_mut().for_each(number_definitions);
                }
                return Ok(());
            }
        };
        let (class, mut bs, default_title) = content;
        if let Some(t) = title.or_else(|| default_title.map(text)) {
            bs.insert(0, title_div(t));
        }
        if let Some(c) = class {
            attr = with_class(attr, c);
        }
        out.push(Block::Div(attr, bs));
        Ok(())
    }

    /// Blocks that keep their attributes themselves or need a wrapper.
    fn simple_block(
        &mut self,
        attr: Attr,
        title: Option<Vec<Inline>>,
        x: BlockType,
        list_attributes: ListAttributes,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        // With a title the attributes belong to the surrounding `Div`.
        let (outer, inner) = if title.is_some() { (attr, Attr::empty()) } else { (Attr::empty(), attr) };
        let mut own = true;
        let blocks = match x {
            BlockType::Section(level, ils, bs) => {
                let mut v = vec![Block::Header(level, inner.clone(), self.inlines(ils)?)];
                for b in bs {
                    self.block(b, &mut v)?;
                }
                v
            }
            BlockType::DiscreteHeading(level, ils) => vec![Block::Header(level, inner.clone(), self.inlines(ils)?)],
            BlockType::Literal(s) => vec![Block::CodeBlock(inner.clone(), s)],
            BlockType::Listing(lang, lines) => {
                let a = match lang {
                    Some(l) => with_class(inner.clone(), &l),
                    None => inner.clone(),
                };
                vec![Block::CodeBlock(a, listing(lines))]
            }
            BlockType::List(kind, items) => {
                own = false;
                let items = self.items(items)?;
                vec![match kind {
                    ListType::Bullet => Block::BulletList(items),
                    _ => Block::OrderedList(list_attributes, items),
                }]
            }
            x => {
                own = false;
                self.plain_block(x)?
            }
        };
        match title {
            Some(t) => {
                let mut v = vec![title_div(t)];
                v.extend(blocks);
                out.push(Block::Div(outer, v));
            }
            None if own || inner.is_empty() => out.extend(blocks),
            None => out.push(Block::Div(wrapper(inner), blocks)),
        }
        Ok(())
    }

    fn plain_block(&mut self, x: BlockType) -> Result<Vec<Block>> {
        Ok(vec![match x {
            BlockType::Paragraph(ils) => Block::Para(self.inlines(ils)?),
            BlockType::Quote(source, bs) => {
                let mut bs = self.blocks(bs)?;
                if let Some(s) = source {
                    let mut ils = Inlines::str("\u{2014}");
                    ils.push(Inline::Space);
                    ils.append(text(&s));
                    bs.push(Block::Para(ils.0));
                }
                Block::BlockQuote(bs)
            }
            BlockType::Passthrough(s) => return self.html(s),
            BlockType::Math(s) => Block::Para(vec![Inline::Math(MathType::DisplayMath, s)]),
            BlockType::DefinitionList(items) => {
                let mut out = Vec::new();
                for (term, bs) in items {
                    out.push((self.inlines(term)?, vec![self.blocks(bs)?]));
                }
                Block::DefinitionList(out)
            }
            BlockType::Media(url) => Block::Plain(vec![builder::image(text(&url), url, "")]),
            BlockType::ThematicBreak => Block::HorizontalRule,
            _ => return Ok(Vec::new()),
        }])
    }

    fn items(&mut self, items: Vec<(Option<bool>, Vec<ABlock>)>) -> Result<Vec<Vec<Block>>> {
        let mut out = Vec::new();
        for (check, bs) in items {
            let mut bs = self.blocks(bs)?;
            if let Some(done) = check {
                let mark = Inline::Str(if done { "\u{2612}" } else { "\u{2610}" }.into());
                if let Some(Block::Para(ils) | Block::Plain(ils)) = bs.first_mut() {
                    ils.splice(0..0, [mark, Inline::Space]);
                }
            }
            out.push(bs);
        }
        Ok(out)
    }

    fn table(&mut self, attr: Attr, caption: Vec<Block>, t: ast::Table) -> Result<Block> {
        let align = |a: Option<ast::Align>| match a {
            Some(ast::Align::Left) => Alignment::AlignLeft,
            Some(ast::Align::Center) => Alignment::AlignCenter,
            Some(ast::Align::Right) => Alignment::AlignRight,
            None => Alignment::AlignDefault,
        };
        let total: i64 = t.specs.iter().map(|s| s.width.unwrap_or(1)).sum();
        let specs: Vec<ColSpec> = t
            .specs
            .iter()
            .map(|s| {
                let width = match s.width {
                    Some(w) => ColWidth::ColWidth(w as f64 / total as f64),
                    None => ColWidth::ColWidthDefault,
                };
                ColSpec(align(s.align), width)
            })
            .collect();
        let mut simple = true;
        let mut convert = |rows: Vec<Vec<ast::Cell>>| -> Result<Vec<Row>> {
            let mut out = Vec::new();
            for r in rows {
                let mut cells = Vec::new();
                for c in r {
                    let bs = self.blocks(c.content)?;
                    simple &= matches!(bs.as_slice(), [] | [Block::Para(_)]);
                    cells.push(builder::cell(align(c.align), c.rowspan, c.colspan, bs));
                }
                out.push(builder::row(cells));
            }
            Ok(out)
        };
        let (mut head, mut body, mut foot) = (convert(t.head)?, convert(t.body)?, convert(t.foot)?);
        if simple {
            for c in head.iter_mut().chain(&mut body).chain(&mut foot).flat_map(|r| &mut r.1) {
                if let Some(b) = c.4.first_mut() {
                    if let Block::Para(ils) = b {
                        *b = Block::Plain(std::mem::take(ils));
                    }
                }
            }
        }
        Ok(panoxide_core::builder::table(
            attr,
            Caption(None, caption),
            specs,
            TableHead(Attr::empty(), head),
            vec![TableBody(Attr::empty(), 0, Vec::new(), body)],
            TableFoot(Attr::empty(), foot),
        ))
    }

    /// Passthrough content is HTML.
    fn html(&mut self, s: String) -> Result<Vec<Block>> {
        if !s.contains(['<', '&']) {
            let ils = Inlines::text(&s).trimmed();
            return Ok(builder::plain(ils));
        }
        let mut opts = self.opts.clone();
        opts.format = "html".into();
        opts.extensions = Extensions::empty().with(ext::RAW_HTML);
        Ok(panoxide_html_reader::read_html(&Input::Text(s), &opts, self.env)?.blocks)
    }

    fn inlines(&mut self, ils: Vec<AInline>) -> Result<Vec<Inline>> {
        let mut out = Inlines::new();
        for i in ils {
            self.inline(i, &mut out)?;
        }
        Ok(out.0)
    }

    fn inline(&mut self, i: AInline, out: &mut Inlines) -> Result<()> {
        let attr = to_attr(i.attr);
        let span = |attr: Attr, class: &str, content| Inline::Span(with_class(attr, class), content);
        let x = match i.x {
            InlineType::Str(s) => Inlines::text(&s),
            InlineType::HardBreak => Inline::LineBreak.into(),
            InlineType::Bold(v) => Inline::Strong(self.inlines(v)?).into(),
            InlineType::Italic(v) => Inline::Emph(self.inlines(v)?).into(),
            InlineType::Superscript(v) => Inline::Superscript(self.inlines(v)?).into(),
            InlineType::Subscript(v) => Inline::Subscript(self.inlines(v)?).into(),
            InlineType::DoubleQuoted(v) => Inline::Quoted(QuoteType::DoubleQuote, self.inlines(v)?).into(),
            InlineType::SingleQuoted(v) => Inline::Quoted(QuoteType::SingleQuote, self.inlines(v)?).into(),
            InlineType::Math(s) => Inline::Math(MathType::InlineMath, s).into(),
            InlineType::Passthrough(s) => Inlines(blocks_to_inlines(&self.html(s)?, &[Inline::LineBreak])),
            InlineType::AttributeReference(name) => Inlines::str(format!("{{{name}}}")),
            InlineType::Footnote(id, v) => {
                let mut note = vec![Block::Para(self.inlines(v)?)];
                if let Some(id) = id {
                    note = self.notes.entry(id).or_insert(note).clone();
                }
                Inline::Note(note).into()
            }
            InlineType::Monospace(v) => {
                let ils = self.inlines(v)?;
                out.append(monospace(ils, &attr));
                return Ok(());
            }
            InlineType::Highlight(v) => {
                let v = self.inlines(v)?;
                out.push(span(attr, "mark", v));
                return Ok(());
            }
            InlineType::Span(v) => {
                let v = self.inlines(v)?;
                out.push(Inline::Span(attr, v));
                return Ok(());
            }
            InlineType::Icon(name) => {
                let url = format!("{}/{name}.png", self.icons);
                out.push(Inline::Image(with_class(attr, "icon"), Vec::new(), Target(url, String::new())));
                return Ok(());
            }
            InlineType::Button(s) => {
                out.push(span(attr, "button", vec![Inline::Strong(vec![Inline::Str(format!("[{s}]"))])]));
                return Ok(());
            }
            InlineType::Kbd(keys) => {
                for (n, k) in keys.into_iter().enumerate() {
                    if n > 0 {
                        out.push_str("+");
                    }
                    out.push(span(attr.clone(), "kbd", vec![Inline::Strong(vec![Inline::Str(k)])]));
                }
                return Ok(());
            }
            InlineType::Menu(items) => {
                let path = items.join("\u{a0}\u{203a}\u{a0}");
                out.push(span(attr, "menu", vec![Inline::Strong(vec![Inline::Str(path)])]));
                return Ok(());
            }
            InlineType::Link(url, label) => {
                let label = self.inlines(label)?;
                out.push(Inline::Link(attr, label, Target(url, String::new())));
                return Ok(());
            }
            InlineType::Image(t) => {
                out.push(image(attr, t));
                return Ok(());
            }
            InlineType::Anchor(id, _) => {
                let mut attr = attr;
                attr.0 = id;
                out.push(Inline::Span(attr, Vec::new()));
                return Ok(());
            }
            InlineType::CrossReference(id, label) => {
                let label = match label {
                    Some(l) => self.inlines(l)?,
                    None => vec![Inline::Str(id.clone())],
                };
                let attr = with_class(attr, "cross-reference");
                out.push(Inline::Link(attr, label, Target(format!("#{id}"), String::new())));
                return Ok(());
            }
            InlineType::IndexEntry(shown, terms) => {
                let content = if shown { text(&terms.concat()) } else { Vec::new() };
                let mut attr = with_class(attr, "index");
                attr.2.push(("term".into(), terms.join(",")));
                out.push(Inline::Span(attr, content));
                return Ok(());
            }
            InlineType::Counter(name, value) => {
                let mut attr = with_class(attr, "counter");
                attr.2.push(("name".into(), name));
                out.push(Inline::Span(attr, vec![Inline::Str(value)]));
                return Ok(());
            }
        };
        if attr.is_empty() {
            out.append(x);
        } else {
            out.push(Inline::Span(wrapper(attr), x.0));
        }
        Ok(())
    }
}

fn list_style(s: &str) -> Option<ListNumberStyle> {
    Some(match s {
        "arabic" | "decimal" => ListNumberStyle::Decimal,
        "loweralpha" => ListNumberStyle::LowerAlpha,
        "upperalpha" => ListNumberStyle::UpperAlpha,
        "lowerroman" => ListNumberStyle::LowerRoman,
        "upperroman" => ListNumberStyle::UpperRoman,
        _ => return None,
    })
}

fn image(mut attr: Attr, t: ast::Target) -> Inline {
    for (k, v) in [("width", t.width), ("height", t.height)] {
        if let Some(v) = v {
            attr.2.retain(|(k2, _)| k2 != k);
            attr.2.push((k.into(), format!("{v}px")));
        }
    }
    Inline::Image(attr, text(t.alt.as_deref().unwrap_or("")), Target(t.url, String::new()))
}

/// Lines of code with circled callout numbers.
fn listing(lines: Vec<SourceLine>) -> String {
    let mut out = String::new();
    for (n, (l, callouts)) in lines.into_iter().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        out.push_str(&l);
        for (i, c) in callouts.iter().enumerate() {
            match u32::try_from(*c).ok().filter(|c| (1..=20).contains(c)).and_then(|c| char::from_u32(0x245F + c)) {
                Some(c) => {
                    out.push(' ');
                    out.push(c);
                }
                None => {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(&format!("<{c}>"));
                }
            }
        }
    }
    out
}

/// Turns a definition list, which can be in a `Div`, into a numbered list of
/// its items.
fn number_definitions(b: &mut Block) {
    match b {
        Block::Div(_, bs) => {
            if let Some(last) = bs.last_mut() {
                number_definitions(last);
            }
        }
        Block::DefinitionList(items) => {
            let items = std::mem::take(items).into_iter().map(|i| vec![Block::DefinitionList(vec![i])]).collect();
            *b = Block::OrderedList(
                ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim),
                items,
            );
        }
        _ => {}
    }
}

/// Turns the words within inlines into code. Everything else gets the
/// attributes from a span around it.
fn monospace(ils: Vec<Inline>, attr: &Attr) -> Vec<Inline> {
    let nested = |v: Vec<Inline>| monospace(v, &Attr::empty());
    let convert = |i: Inline| {
        let i = match i {
            Inline::Str(s) => return Inline::Code(attr.clone(), s),
            Inline::Emph(v) => Inline::Emph(nested(v)),
            Inline::Strong(v) => Inline::Strong(nested(v)),
            Inline::Superscript(v) => Inline::Superscript(nested(v)),
            Inline::Subscript(v) => Inline::Subscript(nested(v)),
            Inline::Quoted(q, v) => Inline::Quoted(q, nested(v)),
            Inline::Span(a, v) => Inline::Span(a, nested(v)),
            Inline::Link(a, v, t) => Inline::Link(a, nested(v), t),
            Inline::Image(a, v, t) => Inline::Image(a, nested(v), t),
            Inline::Note(blocks) => Inline::Note(
                blocks
                    .into_iter()
                    .map(|b| match b {
                        Block::Para(v) => Block::Para(nested(v)),
                        b => b,
                    })
                    .collect(),
            ),
            x => x,
        };
        if *attr == Attr::empty() {
            return i;
        }
        let mut a = attr.clone();
        a.2.insert(0, ("wrapper".into(), "1".into()));
        Inline::Span(a, vec![i])
    };
    ils.into_iter().map(convert).collect()
}
