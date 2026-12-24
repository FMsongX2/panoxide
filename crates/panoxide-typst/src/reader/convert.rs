//! Conversion of evaluated typst content to the pandoc AST. Behaviour is
//! specified by observing pandoc's output.

use super::eval;
use super::math;
use super::methods::format_number;
use super::value::*;
use panoxide_core::ast::*;
use panoxide_core::builder::{self, append_inlines, push_inline, trim_inlines};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::translations::{self, Term};
use panoxide_core::walk::{walk_inline, Visitor};
use panoxide_core::{util, ReaderOptions};
use std::collections::HashSet;
use std::rc::Rc;

/// Elements that are blocks exactly when they contain blocks.
const TRANSPARENT: [&str; 8] = ["align", "box", "rotate", "pad", "place", "text", "list.item", "enum.item"];

pub struct Converter<'a> {
    pub env: eval::Env<'a>,
    pub opts: &'a ReaderOptions,
    /// Labels defined anywhere in the document.
    pub labels: HashSet<Rc<str>>,
    pub meta: Meta,
    pub infos: Vec<String>,
    pub used_ids: UsedIdentifiers,
    pub depth: usize,
}

const MAX_DEPTH: usize = 5000;

fn elt_of(c: &Content) -> Option<&Rc<Elt>> {
    match c {
        Content::Elt(e) => Some(e),
        _ => None,
    }
}

fn is_named(c: &Content, name: &str) -> bool {
    elt_of(c).is_some_and(|e| &*e.name == name)
}

/// The content a style, `lower` or `upper` applies to.
fn body_field(name: &str) -> &'static str {
    if matches!(name, "lower" | "upper") {
        "text"
    } else {
        "body"
    }
}

fn field_content(e: &Elt, field: &str) -> Cs {
    e.get(field).map(Val::to_content).unwrap_or_default()
}

fn flag(e: &Elt, field: &str) -> bool {
    matches!(e.get(field), Some(Val::Bool(true)))
}

/// Whether an element is a block whatever it contains.
fn is_plain_block(e: &Elt) -> bool {
    match &*e.name {
        "heading" | "list" | "enum" | "terms" | "figure" | "table" | "grid" | "line" | "divider" | "pagebreak"
        | "block" | "columns" | "stack" | "rect" | "circle" | "ellipse" | "square" | "polygon" | "par"
        | "bibliography" | "numbering" | "title" => true,
        "raw" | "quote" => flag(e, "block"),
        _ => false,
    }
}

fn is_block(e: &Elt) -> bool {
    if !TRANSPARENT.contains(&&*e.name) {
        return is_plain_block(e);
    }
    let Some(Val::Content(body)) = e.get("body") else { return false };
    // A paragraph break at the very end does not count.
    let inner = match body.split_last() {
        Some((last, init)) if is_named(last, "parbreak") => init,
        _ => body,
    };
    inner.iter().any(ends_paragraph)
}

fn ends_paragraph(c: &Content) -> bool {
    elt_of(c).is_some_and(|e| &*e.name == "parbreak" || is_block(e))
}

/// Styles, and elements unknown to pandoc, are split at block boundaries.
fn is_split(e: &Elt) -> bool {
    let whole = matches!(
        &*e.name,
        "parbreak" | "quote" | "footnote" | "image" | "h" | "raw" | "cite" | "ref" | "linebreak" | "document"
    );
    let part = ["math.", "table.", "grid."].iter().any(|p| e.name.starts_with(p));
    !whole && !part && !is_plain_block(e) && !TRANSPARENT.contains(&&*e.name)
}

fn with_field(e: &Elt, field: &str, body: Vec<Content>) -> Content {
    let mut e = e.clone();
    e.fields.insert(field.into(), Val::content(body));
    Content::Elt(Rc::new(e))
}

/// Splits styled content at paragraph breaks and blocks, moving the style
/// into the paragraphs and into those blocks that can carry it. Applies to
/// content at all levels.
pub fn split_styles(cs: &[Content]) -> Vec<Content> {
    fn val(v: &Val) -> Val {
        match v {
            Val::Content(cs) => Val::content(split_styles(cs)),
            Val::Array(a) => Val::array(a.iter().map(val).collect()),
            Val::TermItem(t, d) => Val::TermItem(Rc::new(split_styles(t)), Rc::new(split_styles(d))),
            v => v.clone(),
        }
    }
    let mut out = Vec::with_capacity(cs.len());
    for c in cs {
        match c {
            Content::Elt(e) if !e.name.starts_with("math.") => {
                let fields = e.fields.iter().map(|(k, v)| (k.clone(), val(v))).collect();
                split_element(&Elt { fields, ..(**e).clone() }, &mut out);
            }
            c => out.push(c.clone()),
        }
    }
    out
}

/// Splits an element whose fields are already done.
fn split_element(e: &Elt, out: &mut Vec<Content>) {
    let field = body_field(&e.name);
    let body = match e.get(field) {
        Some(Val::Content(cs)) if is_split(e) && cs.iter().any(splits) => cs.clone(),
        _ => {
            out.push(Content::Elt(Rc::new(e.clone())));
            return;
        }
    };
    let mut run = Vec::new();
    for part in body.iter() {
        let Some(b) = elt_of(part).filter(|_| splits(part)) else {
            run.push(part.clone());
            continue;
        };
        if !run.is_empty() {
            out.push(with_field(e, field, std::mem::take(&mut run)));
        }
        let carries_style = matches!(
            &*b.name,
            "heading" | "figure" | "rect" | "circle" | "ellipse" | "square" | "columns" | "block" | "par" | "title"
        );
        out.push(match b.get("body") {
            Some(Val::Content(inner)) if carries_style => {
                let mut styled = Vec::new();
                if let Content::Elt(e) = with_field(e, field, inner.to_vec()) {
                    split_element(&e, &mut styled);
                }
                with_field(b, "body", styled)
            }
            _ => part.clone(),
        });
    }
    if !run.is_empty() {
        out.push(with_field(e, field, run));
    }
}

fn splits(c: &Content) -> bool {
    elt_of(c).is_some_and(|e| &*e.name == "parbreak" || (is_plain_block(e) && &*e.name != "quote"))
}

fn attr(id: &str, classes: &[&str], kvs: Vec<(&str, String)>) -> Attr {
    Attr(
        id.into(),
        classes.iter().map(|c| c.to_string()).collect(),
        kvs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    )
}

/// Collects the labels in content. Those in lists of children (list items,
/// table cells, ...) are not seen by references.
pub fn collect_labels(cs: &[Content], out: &mut HashSet<Rc<str>>) {
    for c in cs {
        match c {
            Content::Lab(l) => {
                out.insert(l.clone());
            }
            Content::Elt(e) => e.fields.values().for_each(|v| {
                if let Val::Content(cs) = v {
                    collect_labels(cs, out);
                }
            }),
            Content::Txt(_) => {}
        }
    }
}

/// Joins citations separated by nothing but whitespace.
fn merge_citations(v: &mut Vec<Inline>) {
    if v.iter().filter(|i| matches!(i, Inline::Cite(..))).count() < 2 {
        return;
    }
    let mut out: Vec<Inline> = Vec::with_capacity(v.len());
    for i in v.drain(..) {
        if let Inline::Cite(cs, text) = i {
            if matches!(out.as_slice(), [.., Inline::Cite(..), Inline::Space | Inline::SoftBreak]) {
                out.pop();
            }
            match out.last_mut() {
                Some(Inline::Cite(cs0, text0)) => {
                    cs0.extend(cs);
                    text0.extend(text);
                }
                _ => out.push(Inline::Cite(cs, text)),
            }
        } else {
            out.push(i);
        }
    }
    *v = out;
}

/// The width of an `h` element.
pub fn width_in_em(e: &Elt) -> f64 {
    match e.get("amount") {
        Some(Val::Length(l)) => match &**l {
            Length::Exact(x, LUnit::Em) => *x,
            Length::Exact(x, LUnit::Pt) => x / 12.0,
            _ => 1.0 / 3.0,
        },
        Some(Val::Fraction(_)) => 1.0,
        _ => 1.0 / 3.0,
    }
}

/// Spaces approximating a width given in em.
fn space_chars(mut em: f64) -> String {
    let mut quads = 0;
    while em >= 1.0 && quads < 10_000 {
        em -= 1.0;
        quads += 1;
    }
    let mut out = String::new();
    loop {
        out.push(match em * 18.0 {
            n if n <= 2.0 => '\u{200a}',
            n if n <= 3.0 => '\u{2006}',
            n if n <= 4.0 => '\u{a0}',
            n if n <= 5.0 => '\u{2005}',
            n if n <= 7.0 => '\u{2004}',
            n if n <= 9.0 => '\u{2000}',
            _ => {
                out.push('\u{2000}');
                em -= 0.5;
                continue;
            }
        });
        break;
    }
    out.extend(std::iter::repeat_n('\u{2001}', quads));
    out
}

impl Converter<'_> {
    fn unexpected<T>(&self, e: &Elt) -> Res<T> {
        match &e.pos {
            Some(p) => fail(format!("{p}:\nunexpected {} element", e.name)),
            None => fail(format!("unexpected {} element", e.name)),
        }
    }

    pub fn blocks(&mut self, cs: &[Content]) -> Res<Vec<Block>> {
        if self.depth >= MAX_DEPTH {
            return Err(Fault::Unsupported("typst content nested too deeply".into()));
        }
        self.depth += 1;
        let mut out = Vec::new();
        let mut i = 0;
        while i < cs.len() {
            if is_named(&cs[i], "parbreak") {
                // A label directly after a break between blocks disappears.
                i += 1 + usize::from(matches!(cs.get(i + 1), Some(Content::Lab(_))));
                continue;
            }
            if let Some(e) = elt_of(&cs[i]).filter(|e| is_block(e)) {
                i += 1;
                let mut label = "";
                let skip = usize::from(&*e.name == "heading" && cs.get(i).is_some_and(|c| is_named(c, "parbreak")));
                if let Some(Content::Lab(l)) = cs.get(i + skip) {
                    label = l;
                    i += skip + 1;
                }
                self.block(e, label, &mut out)?;
                continue;
            }
            let end = cs[i..].iter().position(ends_paragraph).map_or(cs.len(), |n| i + n);
            let mut inlines = self.inline_run(&cs[i..end])?;
            trim_inlines(&mut inlines);
            if !inlines.is_empty() {
                out.push(Block::Para(inlines));
            }
            i = end + usize::from(cs.get(end).is_some_and(|c| is_named(c, "parbreak")));
        }
        self.depth -= 1;
        Ok(out)
    }

    fn body(&mut self, e: &Elt) -> Res<Vec<Block>> {
        self.blocks(&field_content(e, "body"))
    }

    fn block(&mut self, e: &Elt, label: &str, out: &mut Vec<Block>) -> Res<()> {
        let children = || match e.get("children") {
            Some(Val::Array(a)) => a.clone(),
            _ => Rc::default(),
        };
        let block = match &*e.name {
            "heading" => {
                let level = match e.get("level") {
                    Some(v @ (Val::Int(_) | Val::Float(_) | Val::Ratio(_) | Val::Bool(_) | Val::Str(_))) => {
                        v.to_int().unwrap_or(1)
                    }
                    _ => 1,
                };
                let inlines = self.inlines(&field_content(e, "body"))?;
                let id = self.heading_id(label, &inlines);
                Block::Header(level as i64, attr(&id, &[], vec![]), inlines)
            }
            "list" => {
                let items = children().iter().map(|v| self.blocks(&v.to_content())).collect::<Res<_>>()?;
                Block::BulletList(items)
            }
            "enum" => {
                let items = children().iter().map(|v| self.blocks(&v.to_content())).collect::<Res<_>>()?;
                let start = e.get("start").and_then(|v| v.to_int().ok()).unwrap_or(1);
                let (style, delim) = match e.get("numbering") {
                    Some(Val::Str(s)) => list_numbering(s),
                    _ => (ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim),
                };
                Block::OrderedList(ListAttributes(start as i64, style, delim), items)
            }
            "terms" => {
                let mut items = Vec::new();
                for v in children().iter() {
                    if let Val::TermItem(t, d) = v {
                        items.push((self.inlines(t)?, vec![self.blocks(d)?]));
                    }
                }
                Block::DefinitionList(items)
            }
            "raw" => {
                let class = match e.get("lang") {
                    Some(Val::Str(l)) => vec![l.to_string()],
                    _ => Vec::new(),
                };
                Block::CodeBlock(Attr(label.into(), class, Vec::new()), self.text_field(e, "text"))
            }
            "quote" => {
                let mut blocks = self.body(e)?;
                if let Some(v) = e.get("attribution").filter(|v| !matches!(v, Val::None)) {
                    let mut line = vec![Inline::Str("\u{2014}\u{a0}".into())];
                    let source = self.inlines(&v.to_content())?;
                    append_inlines(&mut line, source);
                    trim_inlines(&mut line);
                    blocks.push(Block::Para(line));
                }
                Block::BlockQuote(blocks)
            }
            "figure" => {
                let blocks = self.body(e)?;
                let caption = match e.get("caption") {
                    Some(v) => Caption(None, self.blocks(&v.to_content())?),
                    None => Caption::default(),
                };
                match <[Block; 1]>::try_from(blocks) {
                    Ok([Block::Table(a, _, specs, h, b, f)]) => Block::Table(a, caption, specs, h, b, f),
                    Ok(blocks) => Block::Figure(attr(label, &[], vec![]), caption, blocks.into()),
                    Err(blocks) => Block::Figure(attr(label, &[], vec![]), caption, blocks),
                }
            }
            "table" | "grid" => self.table(e, label)?,
            "line" | "divider" => Block::HorizontalRule,
            "pagebreak" => {
                let a = attr("", &["page-break"], vec![("wrapper", "1".into())]);
                Block::Div(a, vec![Block::HorizontalRule])
            }
            "block" | "par" => {
                let blocks = if &*e.name == "par" {
                    vec![Block::Para(self.inlines(&field_content(e, "body"))?)]
                } else {
                    self.body(e)?
                };
                if label.is_empty() {
                    out.extend(blocks);
                    return Ok(());
                }
                Block::Div(attr(label, &[], vec![]), blocks)
            }
            "columns" => {
                let Some(Ok(count)) = e.get("count").map(Val::to_int) else { return self.unexpected(e) };
                let a = attr("", &["columns-flow"], vec![("count", count.to_string())]);
                Block::Div(a, self.body(e)?)
            }
            "stack" => {
                let dir = match e.get("dir") {
                    Some(v @ Val::Direction(_)) => repr(v),
                    _ => "ltr".into(),
                };
                let mut items = Vec::new();
                for v in children().iter() {
                    let blocks = match v {
                        Val::Fraction(_) => vec![Block::Div(attr("", &[], vec![("space", repr(v))]), vec![])],
                        v => self.blocks(&v.to_content())?,
                    };
                    items.push(Block::Div(Attr::empty(), blocks));
                }
                Block::Div(attr("", &[], vec![("stack", dir)]), items)
            }
            name @ ("rect" | "circle" | "ellipse" | "square" | "polygon") => {
                let blocks = if name == "polygon" { Vec::new() } else { self.body(e)? };
                Block::Div(attr("", &[name], vec![]), blocks)
            }
            "bibliography" => return self.bibliography(e, out),
            "numbering" => {
                let numbers: Vec<Val> = match e.get("numbers") {
                    Some(Val::Array(a)) => a.to_vec(),
                    _ => Vec::new(),
                };
                let cs = match e.get("numbering") {
                    Some(Val::Str(s)) => {
                        let parts = numbers.iter().map(|n| Ok(format_number(s, n.to_int()?)));
                        Rc::new(vec![Content::Txt(parts.collect::<Res<String>>()?.into())])
                    }
                    Some(Val::Func(f)) => {
                        Rc::new(split_styles(&self.env.call_pure(f, numbers)?.to_content()))
                    }
                    _ => Rc::default(),
                };
                let inlines = self.inlines(&cs)?;
                if inlines.is_empty() {
                    return Ok(());
                }
                Block::Plain(inlines)
            }
            "title" => {
                if let Some(v) = e.get("body") {
                    let depth = self.depth;
                    let title = match self.inlines(&v.to_content()) {
                        Err(Fault::Doc(_)) => {
                            self.depth = depth;
                            Vec::new()
                        }
                        r => r?,
                    };
                    self.meta.insert("title".into(), MetaValue::MetaInlines(title));
                }
                return Ok(());
            }
            "align" | "box" | "rotate" => {
                let a = self.container_attr(e);
                Block::Div(a, self.body(e)?)
            }
            "pad" | "place" | "text" | "list.item" | "enum.item" => {
                let blocks = self.body(e)?;
                out.extend(blocks);
                return Ok(());
            }
            _ => return self.unexpected(e),
        };
        out.push(block);
        Ok(())
    }

    fn heading_id(&mut self, label: &str, inlines: &[Inline]) -> String {
        if !label.is_empty() {
            return label.into();
        }
        util::heading_identifier(inlines, self.opts.extensions)
            .map_or(String::new(), |id| self.used_ids.unique(&id))
    }

    /// Attributes of the span or div made from an `align`, `box` or `rotate`.
    fn container_attr(&self, e: &Elt) -> Attr {
        match &*e.name {
            "align" => {
                let v = e.get("alignment").map(repr).unwrap_or_default();
                attr("", &[], vec![("align", v)])
            }
            "rotate" => match e.get("angle") {
                Some(Val::Angle(x)) => attr("", &["rotate"], vec![("angle", show_f64(*x))]),
                _ => attr("", &["rotate"], vec![]),
            },
            _ => attr("", &["box"], vec![]),
        }
    }

    fn text_field(&self, e: &Elt, field: &str) -> String {
        e.get(field).and_then(|v| v.to_text().ok()).map(|t| t.to_string()).unwrap_or_default()
    }

    /// Inlines for metadata: only a single paragraph counts.
    fn meta_inlines(&mut self, cs: &[Content]) -> Res<Vec<Inline>> {
        let blocks = self.blocks(&split_styles(cs))?;
        Ok(match <[Block; 1]>::try_from(blocks) {
            Ok([Block::Para(i) | Block::Plain(i)]) => i,
            _ => Vec::new(),
        })
    }

    pub fn document(&mut self, e: &Elt) -> Res<Vec<Block>> {
        for key in ["title", "date"] {
            if let Some(v) = e.get(key) {
                let inlines = self.meta_inlines(&v.to_content())?;
                if !inlines.is_empty() {
                    self.meta.insert(key.into(), MetaValue::MetaInlines(inlines));
                }
            }
        }
        for key in ["author", "keywords"] {
            let values = match e.get(key) {
                None | Some(Val::None) => continue,
                Some(Val::Array(a)) => a.to_vec(),
                Some(_) if key == "keywords" => continue,
                Some(v) => vec![v.clone()],
            };
            let mut items = Vec::new();
            for v in values {
                items.push(MetaValue::MetaInlines(self.meta_inlines(&v.to_content())?));
            }
            if !items.is_empty() {
                self.meta.insert(key.into(), MetaValue::MetaList(items));
            }
        }
        let body = split_styles(&field_content(e, "body"));
        self.blocks(&body)
    }

    fn bibliography(&mut self, e: &Elt, out: &mut Vec<Block>) -> Res<()> {
        let source = |v: &Val| match v {
            Val::Str(s) => MetaValue::MetaString(s.to_string()),
            _ => MetaValue::MetaBool(true),
        };
        let value = match e.get("sources") {
            Some(Val::Array(a)) => MetaValue::MetaList(a.iter().map(source).collect()),
            Some(v) => source(v),
            None => MetaValue::MetaBool(true),
        };
        self.meta.insert("bibliography".into(), value);
        let title = match e.get("title") {
            Some(Val::None) => None,
            Some(v @ (Val::Content(_) | Val::Str(_))) => Some(self.inlines(&v.to_content())?),
            _ => {
                let t = translations::translate("en", Term::References).unwrap_or("References");
                Some(vec![Inline::Str(t.into())])
            }
        };
        if let Some(t) = title {
            out.push(Block::Header(1, Attr::empty(), t));
        }
        out.push(Block::Div(attr("refs", &[], vec![]), Vec::new()));
        Ok(())
    }

    // ---- tables ----

    fn table(&mut self, e: &Elt, label: &str) -> Res<Block> {
        let fraction = |v: &Val| match v {
            Val::Fraction(x) => Some(*x),
            _ => None,
        };
        let widths: Vec<Option<f64>> = match e.get("columns") {
            None | Some(Val::None) => vec![None],
            Some(Val::Int(n)) if *n > 100_000 => {
                return Err(Fault::Unsupported("typst table has too many columns".into()))
            }
            Some(Val::Int(n)) => vec![None; (*n).max(0) as usize],
            Some(Val::Array(a)) => a.iter().map(fraction).collect(),
            _ => return self.unexpected(e),
        };
        // Fractions count in whole thousandths.
        let widths: Vec<Option<f64>> = widths.into_iter().map(|w| w.map(|w| (w * 1000.0).floor())).collect();
        let total: Option<f64> = widths.iter().copied().sum();
        let mut specs = Vec::with_capacity(widths.len());
        for (i, w) in widths.iter().enumerate() {
            let align = match e.get("align") {
                Some(Val::Array(a)) => a.get(i).map_or(Alignment::AlignDefault, alignment),
                Some(Val::Func(f)) => alignment(&self.env.call_pure(f, vec![Val::Int(i as i128), Val::Int(0)])?),
                Some(v) => alignment(v),
                None => Alignment::AlignDefault,
            };
            let width = match (w, total) {
                (Some(w), Some(t)) if t != 0.0 => ColWidth::ColWidth(w / t),
                _ => ColWidth::ColWidthDefault,
            };
            specs.push(ColSpec(align, width));
        }
        let mut sections: [Vec<Row>; 3] = Default::default();
        let mut cells = Vec::new();
        if let Some(Val::Array(children)) = e.get("children") {
            for v in children.iter() {
                let cs = v.to_content();
                let single = match cs.as_slice() {
                    [Content::Elt(e)] => Some(e),
                    _ => None,
                };
                match single.map(|e| &*e.name) {
                    Some(name @ ("table.header" | "table.footer")) => {
                        let mut row = Vec::new();
                        if let Some(Val::Array(a)) = single.and_then(|e| e.get("children")) {
                            for v in a.iter() {
                                row.extend(self.cell(&v.to_content())?);
                            }
                        }
                        let i = if name == "table.header" { 0 } else { 2 };
                        sections[i].extend(rows(specs.len(), row));
                    }
                    _ => cells.extend(self.cell(&cs)?),
                }
            }
        }
        sections[1] = rows(specs.len(), cells);
        // Paragraphs become plain text when no cell holds anything else.
        let mut all = sections.iter_mut().flatten().flat_map(|Row(_, cells)| cells);
        if all.all(|c| matches!(c.4.as_slice(), [] | [Block::Para(_) | Block::Plain(_)])) {
            for Cell(.., blocks) in sections.iter_mut().flatten().flat_map(|Row(_, cells)| cells) {
                if let [b @ Block::Para(_)] = blocks.as_mut_slice() {
                    if let Block::Para(i) = std::mem::replace(b, Block::HorizontalRule) {
                        *b = Block::Plain(i);
                    }
                }
            }
        }
        let [head, body, foot] = sections;
        Ok(builder::table(
            attr(label, &[], vec![]),
            Caption::default(),
            specs,
            TableHead(Attr::empty(), head),
            vec![TableBody(Attr::empty(), 0, Vec::new(), body)],
            TableFoot(Attr::empty(), foot),
        ))
    }

    fn cell(&mut self, cs: &Cs) -> Res<Option<Cell>> {
        let mut cell = builder::simple_cell(Vec::new());
        let mut body = cs.clone();
        if let [Content::Elt(e)] = cs.as_slice() {
            match &*e.name {
                "table.hline" | "table.vline" | "grid.hline" | "grid.vline" => return Ok(None),
                "table.cell" | "grid.cell" => {
                    let span = |k| e.get(k).and_then(|v| v.to_int().ok()).unwrap_or(1).clamp(0, 1 << 30) as i64;
                    cell.1 = e.get("align").map_or(Alignment::AlignDefault, alignment);
                    cell.2 = span("rowspan");
                    cell.3 = span("colspan");
                    body = field_content(e, "body");
                }
                _ => {}
            }
        }
        cell.4 = self.blocks(&body)?;
        Ok(Some(cell))
    }

    // ---- inlines ----

    /// Content that must consist of inline elements; one final paragraph
    /// break is tolerated.
    pub fn inlines(&mut self, cs: &[Content]) -> Res<Vec<Inline>> {
        let Some((_, init)) = cs.split_last().filter(|(l, _)| is_named(l, "parbreak")) else {
            return self.inline_run(cs);
        };
        let mut out = self.inline_run(init)?;
        push_inline(&mut out, Inline::SoftBreak);
        Ok(out)
    }

    fn inline_run(&mut self, cs: &[Content]) -> Res<Vec<Inline>> {
        if self.depth >= MAX_DEPTH {
            return Err(Fault::Unsupported("typst content nested too deeply".into()));
        }
        self.depth += 1;
        let mut out = Vec::new();
        for c in cs {
            let new = match c {
                Content::Txt(t) => builder::text(t),
                Content::Lab(l) => vec![Inline::Span(attr(l, &[], vec![]), Vec::new())],
                Content::Elt(e) => match self.citation(e) {
                    None => self.inline(e)?,
                    Some((c, shown)) => vec![Inline::Cite(vec![c], vec![shown])],
                },
            };
            append_inlines(&mut out, new);
        }
        self.depth -= 1;
        merge_citations(&mut out);
        Ok(out)
    }

    /// The citation made from a `cite` or a reference to no label of the document.
    fn citation(&self, e: &Elt) -> Option<(Citation, Inline)> {
        let (key, mode) = match &*e.name {
            "cite" => {
                let mode = match e.get("form") {
                    Some(Val::Str(s)) if &**s == "prose" => CitationMode::AuthorInText,
                    Some(Val::Str(s)) if &**s == "year" => CitationMode::SuppressAuthor,
                    _ => CitationMode::NormalCitation,
                };
                (e.get("key")?, mode)
            }
            "ref" => (e.get("target")?, CitationMode::NormalCitation),
            _ => return None,
        };
        let Val::Label(key) = key else { return None };
        if &*e.name == "ref" && self.labels.contains(key) {
            return None;
        }
        let c = Citation { id: key.to_string(), prefix: vec![], suffix: vec![], mode, note_num: 0, hash: 0 };
        Some((c, Inline::Str(format!("[{key}]"))))
    }

    fn inline(&mut self, e: &Elt) -> Res<Vec<Inline>> {
        if is_plain_block(e) {
            return self.unexpected(e);
        }
        let body = field_content(e, body_field(&e.name));
        Ok(vec![match &*e.name {
            "text" => {
                let inner = self.inlines(&body)?;
                if !matches!(e.get("weight"), Some(Val::Str(w)) if &**w == "bold") {
                    return Ok(inner);
                }
                Inline::Strong(inner)
            }
            "pad" | "place" | "list.item" | "enum.item" => return self.inlines(&body),
            "emph" => Inline::Emph(self.inlines(&body)?),
            "strong" => Inline::Strong(self.inlines(&body)?),
            "sub" => Inline::Subscript(self.inlines(&body)?),
            "super" => Inline::Superscript(self.inlines(&body)?),
            "strike" => Inline::Strikeout(self.inlines(&body)?),
            "smallcaps" => Inline::SmallCaps(self.inlines(&body)?),
            "underline" => Inline::Underline(self.inlines(&body)?),
            "highlight" => Inline::Span(attr("", &["mark"], vec![]), self.inlines(&body)?),
            "lower" | "upper" => {
                let mut inner = self.inlines(&body)?;
                let mut v = ChangeCase { upper: &*e.name == "upper" };
                inner.iter_mut().for_each(|i| walk_inline(&mut v, i));
                return Ok(inner);
            }
            "linebreak" => Inline::LineBreak,
            "raw" => Inline::Code(Attr::empty(), self.text_field(e, "text")),
            "quote" => {
                let mut inner = self.inlines(&body)?;
                trim_inlines(&mut inner);
                Inline::Quoted(QuoteType::DoubleQuote, inner)
            }
            "footnote" => Inline::Note(self.blocks(&body)?),
            "align" | "box" | "rotate" => {
                let a = self.container_attr(e);
                Inline::Span(a, self.inlines(&body)?)
            }
            "h" => Inline::Str(space_chars(width_in_em(e))),
            "link" => {
                let url = match e.get("dest") {
                    Some(Val::Str(s)) => s.to_string(),
                    Some(Val::Label(l)) => format!("#{l}"),
                    _ => "#".into(),
                };
                let text = match e.get("body") {
                    Some(_) if !body.is_empty() => {
                        let depth = self.depth;
                        match self.inlines(&body) {
                            Err(Fault::Doc(_)) => {
                                self.depth = depth;
                                util::blocks_to_inlines(&self.blocks(&body)?, &[Inline::LineBreak])
                            }
                            r => r?,
                        }
                    }
                    _ => {
                        let shown = url.strip_prefix("mailto:").or(url.strip_prefix("tel:")).unwrap_or(&url);
                        builder::text(shown)
                    }
                };
                Inline::Link(Attr::empty(), text, Target(url, String::new()))
            }
            "ref" => {
                let Some(Val::Label(l)) = e.get("target") else { return self.unexpected(e) };
                let text = match e.get("supplement") {
                    Some(v @ (Val::Content(_) | Val::Str(_))) => self.inlines(&v.to_content())?,
                    _ => vec![Inline::Str(format!("[{l}]"))],
                };
                Inline::Link(attr("", &["ref"], vec![]), text, Target(format!("#{l}"), String::new()))
            }
            "image" => {
                let src = match e.get("source") {
                    Some(Val::Str(s)) => s,
                    _ => return self.unexpected(e),
                };
                let dir = e.pos.as_ref().map(|p| super::files::parent_dir(&p.file));
                let src = match dir {
                    Some(d) if d != "." => super::files::join(&d, src),
                    _ => src.to_string(),
                };
                let size = |k| match e.get(k) {
                    Some(v @ (Val::Length(_) | Val::Ratio(_))) => Some((k, repr(v))),
                    _ => None,
                };
                let sizes = ["width", "height"].into_iter().filter_map(size).collect();
                let alt = builder::text(&self.text_field(e, "alt"));
                Inline::Image(attr("", &[], sizes), alt, Target(src, String::new()))
            }
            name if name.starts_with("math.") => match math::to_tex(e)? {
                Some((kind, tex)) => Inline::Math(kind, tex),
                None => return self.unexpected(e),
            },
            "cite" | "parbreak" => return self.unexpected(e),
            name => {
                let pos = e.pos.as_ref().map_or("Nothing".into(), |p| format!("Just {p}"));
                self.infos.push(format!("Ignored element unknown inline element {name} at {pos}"));
                return Ok(Vec::new());
            }
        }])
    }
}

struct ChangeCase {
    upper: bool,
}

impl Visitor for ChangeCase {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Str(s) = i {
            *s = if self.upper {
                s.chars().flat_map(char::to_uppercase).collect()
            } else {
                s.chars().flat_map(char::to_lowercase).collect()
            };
        }
    }
}

fn alignment(v: &Val) -> Alignment {
    match v {
        Val::Alignment(Some(h), _) => match h {
            Horiz::Start | Horiz::Left => Alignment::AlignLeft,
            Horiz::End | Horiz::Right => Alignment::AlignRight,
            Horiz::Center => Alignment::AlignCenter,
        },
        _ => Alignment::AlignDefault,
    }
}

fn list_numbering(s: &str) -> (ListNumberStyle, ListNumberDelim) {
    use {ListNumberDelim::*, ListNumberStyle::*};
    let (core, delim) = if let Some(c) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        (c, TwoParens)
    } else if let Some(c) = s.strip_suffix(')') {
        (c, OneParen)
    } else if let Some(c) = s.strip_suffix('.') {
        (c, Period)
    } else {
        return (DefaultStyle, DefaultDelim);
    };
    let style = match core {
        "1" => Decimal,
        "a" => LowerAlpha,
        "A" => UpperAlpha,
        "i" => LowerRoman,
        "I" => UpperRoman,
        _ => return (DefaultStyle, DefaultDelim),
    };
    (style, delim)
}

/// Distributes cells over rows of `width` columns.
fn rows(width: usize, cells: Vec<Cell>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    // Rows for which each column is still covered from above.
    let mut covered = vec![0i64; width];
    let mut col = 0;
    for c in cells {
        while covered.get(col).is_some_and(|n| *n > 0) {
            col += 1;
        }
        let span = c.3.max(1) as usize;
        if !row.is_empty() && col + span > width {
            out.push(Row(Attr::empty(), std::mem::take(&mut row)));
            covered.iter_mut().for_each(|n| *n = (*n - 1).max(0));
            col = 0;
            while covered.get(col).is_some_and(|n| *n > 0) {
                col += 1;
            }
        }
        let end = (col + span).min(width);
        covered[col.min(end)..end].fill(c.2.max(1));
        col += span;
        row.push(c);
    }
    if !row.is_empty() {
        out.push(Row(Attr::empty(), row));
    }
    out
}
