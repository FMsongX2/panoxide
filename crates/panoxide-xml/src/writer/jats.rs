//! JATS: the journal archiving, publishing and article authoring tag sets.

use super::citations::element_citation;
use super::dates::parse_date;
use super::markup::*;
use panoxide_bib::{inlines::Inlines, model::Reference};
use panoxide_core::ast::*;
use panoxide_core::media::mime_type_for;
use panoxide_core::util::{is_alnum, is_alpha, stringify, stringify_blocks, stringify_meta};
use panoxide_core::{ext, Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{cr, flush, literal, nowrap, space, vcat, Doc};
use panoxide_template::{meta_context, Context, Val};
use panoxide_writer::{list_markers, make_sections, place_rows, PlacedCell, SectionOptions};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagSet {
    Archiving,
    Publishing,
    ArticleAuthoring,
}

/// Writes `jats`, which is `jats_archiving`.
pub fn write_jats(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, TagSet::Archiving)
}

/// Writes `jats_archiving`.
pub fn write_jats_archiving(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, TagSet::Archiving)
}

/// Writes `jats_publishing`.
pub fn write_jats_publishing(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, TagSet::Publishing)
}

/// Writes `jats_articleauthoring`.
pub fn write_jats_articleauthoring(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, TagSet::ArticleAuthoring)
}

fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, tag_set: TagSet) -> Result<Output> {
    let references =
        if opts.has(ext::ELEMENT_CITATIONS) { panoxide_citeproc::cited_references(doc, env)? } else { Vec::new() };
    let mut w = Writer { opts, env, tag_set, notes: BTreeMap::new(), references, in_item: false };
    let mut blocks = doc.blocks.clone();
    mark_references(&mut blocks);
    let sections =
        SectionOptions { number_sections: opts.number_sections, number_offset: vec![0; 6], ..Default::default() };
    let (blocks, back) = split_back_matter(make_sections(&sections, blocks));
    let cell = std::cell::RefCell::new(&mut w);
    let mut ctx = meta_context(&doc.meta, &mut |b| cell.borrow_mut().blocks(b), &mut |i| {
        Ok(cell.borrow_mut().inlines(i)?.chomp())
    })?;
    if let Some(author) = ctx.0.get_mut("author") {
        add_role_names(author);
    }
    let title = w.inlines_with_breaks(&doc_title(&doc.meta))?;
    ctx.set("title", title);
    let body = w.blocks(&blocks)?;
    // Notes in the list of references are numbered, but not collected.
    let notes = w.notes.clone();
    let mut back = back.iter().map(|b| w.back_matter(b)).collect::<Result<Vec<_>>>()?;
    if !notes.is_empty() {
        back.push(block_tag("fn-group", &[], vcat(notes.into_values())));
    }
    if !opts.standalone() {
        return finish(opts, env, body, Context::new());
    }
    let back = vcat(back);
    ctx.set("back", back);
    if let Some(date) = doc.meta.get("date") {
        if !matches!(date, MetaValue::MetaMap(_)) {
            let date = parse_date(&stringify_meta(date)).map_or(Val::Null, |(year, month, day)| {
                let mut d = Context::new();
                d.set("iso-8601", format!("{year}-{month:02}-{day:02}"));
                d.set("year", year.to_string());
                d.set("month", month.to_string());
                d.set("day", day.to_string());
                Val::Map(d)
            });
            ctx.set("date", date);
        }
    }
    finish(opts, env, body, ctx)
}

/// Supplies the names of CRediT contributor roles given only by identifier.
fn add_role_names(author: &mut Val) {
    match author {
        Val::List(authors) => authors.iter_mut().for_each(add_role_names),
        Val::Map(author) => {
            if let Some(Val::List(roles)) = author.0.get_mut("roles") {
                for role in roles {
                    let Val::Map(role) = role else { continue };
                    if let Some(name) = role.text("credit").and_then(|id| role_name(&id)) {
                        role.define("credit-name", name);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Contributor roles defined by the CRediT taxonomy.
fn role_name(id: &str) -> Option<&'static str> {
    Some(match id {
        "conceptualization" => "Conceptualization",
        "data-curation" => "Data curation",
        "formal-analysis" => "Formal analysis",
        "funding-acquisition" => "Funding acquisition",
        "investigation" => "Investigation",
        "methodology" => "Methodology",
        "project-administration" => "Project administration",
        "resources" => "Resources",
        "software" => "Software",
        "supervision" => "Supervision",
        "validation" => "Validation",
        "visualization" => "Visualization",
        "writing-original-draft" => "Writing – original draft",
        "writing-review-editing" => "Writing – review &amp; editing",
        _ => return None,
    })
}

fn is_references(b: &Block) -> bool {
    matches!(b, Block::Div(Attr(id, ..), _) if id == "refs")
}

/// Gives the list of references a section of its own unless it directly follows a heading.
fn mark_references(blocks: &mut Vec<Block>) {
    if let Some(i) = blocks.iter().position(is_references) {
        if i == 0 || !matches!(blocks[i - 1], Block::Header(..)) {
            blocks.insert(i, Block::Header(1, Attr::empty(), Vec::new()));
        }
    }
}

/// A list of references with its title.
enum BackMatter {
    References(Vec<Inline>, Vec<Block>),
    Other(Box<Block>),
}

/// Takes the sections of references out of the document. Whatever follows
/// the references in such a section goes to the end of the body.
fn split_back_matter(sections: Vec<Block>) -> (Vec<Block>, Vec<BackMatter>) {
    let mut body = Vec::with_capacity(sections.len());
    let mut back = Vec::new();
    let mut rests = Vec::new();
    for b in sections {
        match b {
            Block::Div(attr, mut contents)
                if attr.0 != "refs"
                    && contents.len() > 1
                    && is_references(&contents[1])
                    && is_heading(&contents[0]) =>
            {
                rests.push(contents.split_off(2));
                let references = contents.pop();
                let title = contents.pop();
                if let (Some(Block::Header(_, _, title)), Some(Block::Div(_, entries))) = (title, references) {
                    back.push(BackMatter::References(title, entries));
                }
            }
            b if is_references(&b) => back.push(BackMatter::Other(Box::new(b))),
            b => body.push(b),
        }
    }
    body.extend(rests.into_iter().rev().flatten());
    (body, back)
}

fn is_heading(b: &Block) -> bool {
    matches!(b, Block::Header(..))
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    tag_set: TagSet,
    /// Finished notes by number.
    notes: BTreeMap<usize, Doc>,
    /// In a list item, definition or note.
    in_item: bool,
    references: Vec<Reference<Inlines>>,
}

/// Wraps blocks in a paragraph where only paragraphs are allowed.
type Allowed = fn(&Block) -> bool;

fn is_paragraph(b: &Block) -> bool {
    matches!(b, Block::Para(_) | Block::Plain(_))
}

fn is_list_item_content(b: &Block) -> bool {
    is_paragraph(b) || matches!(b, Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_))
}

fn is_cell_content(b: &Block) -> bool {
    is_list_item_content(b) || matches!(b, Block::CodeBlock(..) | Block::HorizontalRule | Block::RawBlock(..))
}

fn is_figure_content(b: &Block) -> bool {
    match b {
        Block::Plain(i) => matches!(i.as_slice(), [Inline::Image(..)]),
        Block::Para(_) | Block::BlockQuote(_) | Block::CodeBlock(..) | Block::Table(..) => true,
        _ => false,
    }
}

fn is_quote_content(b: &Block) -> bool {
    !matches!(b, Block::Header(..) | Block::HorizontalRule)
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block]) -> Result<Doc> {
        Ok(vcat(bs.iter().map(|b| self.block(b)).collect::<Result<Vec<_>>>()?))
    }

    fn wrapped_blocks(&mut self, bs: &[Block], allowed: Allowed) -> Result<Doc> {
        let docs = bs.iter().map(|b| {
            let d = self.block(b)?;
            Ok(if allowed(b) { d } else { block_tag("p", &[("specific-use", "wrapper".into())], d) })
        });
        Ok(vcat(docs.collect::<Result<Vec<_>>>()?))
    }

    /// Contents of list items, definitions and notes, where headings are
    /// plain paragraphs, however deeply they are nested.
    fn item_blocks(&mut self, bs: &[Block], allowed: Allowed) -> Result<Doc> {
        let outer = std::mem::replace(&mut self.in_item, true);
        let docs = bs.iter().map(|b| match b {
            Block::Header(..) => self.block(b),
            b => self.wrapped_blocks(std::slice::from_ref(b), allowed),
        });
        let docs = docs.collect::<Result<Vec<_>>>();
        self.in_item = outer;
        Ok(vcat(docs?))
    }

    fn para(&mut self, inl: &[Inline]) -> Result<Doc> {
        let contents = self.inlines(inl)?;
        Ok(inline_tag("p", &[], contents))
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) | Block::Para(i) => match i.as_slice() {
                [Inline::Image(attr, alt, target)] => self.graphic("graphic", attr, alt, "", target),
                i => self.para(i)?,
            },
            Block::LineBlock(lines) => self.block(&Block::Para(lines.join(&Inline::LineBreak)))?,
            Block::CodeBlock(attr, code) => {
                let (tag, attrs) = code_attributes(attr, "preformat", "code");
                inline_tag(tag, &attrs, flush(text(code)))
            }
            Block::RawBlock(f, s) if f == "jats" => literal(s),
            Block::RawBlock(..) | Block::HorizontalRule => Doc::Empty,
            Block::BlockQuote(bs) => {
                let allowed = if self.tag_set == TagSet::ArticleAuthoring { is_paragraph } else { is_quote_content };
                block_tag("disp-quote", &[], self.wrapped_blocks(bs, allowed)?)
            }
            Block::BulletList(items) if items.is_empty() => Doc::Empty,
            Block::BulletList(items) => self.list("bullet", None, items)?,
            Block::OrderedList(_, items) if items.is_empty() => Doc::Empty,
            Block::OrderedList(attrs, items) => {
                let ListAttributes(start, style, delim) = attrs;
                let kind = match style {
                    _ if self.tag_set == TagSet::ArticleAuthoring => "order",
                    ListNumberStyle::DefaultStyle | ListNumberStyle::Decimal | ListNumberStyle::Example => "order",
                    ListNumberStyle::UpperAlpha => "alpha-upper",
                    ListNumberStyle::LowerAlpha => "alpha-lower",
                    ListNumberStyle::UpperRoman => "roman-upper",
                    ListNumberStyle::LowerRoman => "roman-lower",
                };
                let simple = *start == 1 && matches!(delim, ListNumberDelim::DefaultDelim | ListNumberDelim::Period);
                self.list(kind, (!simple).then_some(attrs), items)?
            }
            Block::DefinitionList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (term, defs) in items {
                    let term = self.inlines(term)?;
                    let defs = defs.iter().map(|d| self.item_blocks(d, is_paragraph)).collect::<Result<Vec<_>>>()?;
                    let def = block_tag("def", &[], vcat(defs));
                    out.push(block_tag("def-item", &[], inline_tag("term", &[], term).above(def)));
                }
                block_tag("def-list", &[], vcat(out))
            }
            Block::Header(_, _, title) if self.in_item => self.para(title)?,
            Block::Header(_, _, title) => self.title(title)?,
            Block::Table(..) => self.table(&b.as_table().unwrap())?,
            Block::Figure(attr, caption, body) => self.figure(attr, caption, body)?,
            Block::Div(attr, body) => self.div(attr, body)?,
        })
    }

    fn title(&mut self, title: &[Inline]) -> Result<Doc> {
        let title = self.inlines_with_breaks(title)?;
        Ok(inline_tag("title", &[], title))
    }

    fn list(&mut self, kind: &str, labels: Option<&ListAttributes>, items: &[Vec<Block>]) -> Result<Doc> {
        let mut labels = labels.map(list_markers);
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let label = labels.as_mut().and_then(Iterator::next);
            let label = label.map_or(Doc::Empty, |l| inline_tag("label", &[], text(&l)));
            out.push(block_tag("list-item", &[], label.above(self.item_blocks(item, is_list_item_content)?)));
        }
        Ok(block_tag("list", &[("list-type", kind.into())], vcat(out)))
    }

    fn div(&mut self, attr: &Attr, body: &[Block]) -> Result<Doc> {
        if let (false, Some("section"), [Block::Header(_, _, title), rest @ ..]) =
            (self.in_item, attr.1.first().map(String::as_str), body)
        {
            let mut attrs = id_attribute(&attr.0);
            if let Some((_, id)) = attrs.first_mut() {
                id.to_mut().insert_str(0, &self.opts.identifier_prefix);
            }
            attrs.extend(allowed(attr, &["sec-type", "specific-use"]));
            let label = key(attr, "number").filter(|_| self.opts.number_sections);
            let label = label.map_or(Doc::Empty, |n| inline_tag("label", &[], text(n)));
            let title = self.title(title)?;
            return Ok(block_tag("sec", &attrs, label.above(title).above(self.blocks(rest)?)));
        }
        if attr.0 == "refs" && !self.in_item {
            return Ok(block_tag("ref-list", &[], self.references(body)?));
        }
        if let (true, [Block::Para(entry)]) = (attr.0.starts_with("ref-"), body) {
            let citation = inline_tag("mixed-citation", &[], self.inlines(entry)?);
            return Ok(block_tag("ref", &id_attribute(&attr.0), citation));
        }
        let mut attrs = if attr.0 == "refs" { Vec::new() } else { id_attribute(&attr.0) };
        attrs.extend(key(attr, "lang").map(|l| ("xml:lang", l.into())));
        if let [tag @ ("caption" | "fig" | "table-wrap")] = classes(attr).as_slice() {
            attrs.extend(allowed(attr, &["content-type", "orientation", "position", "specific-use"]));
            return Ok(block_tag(tag, &attrs, self.blocks(body)?));
        }
        attrs.extend(allowed(attr, &["content-type", "specific-use"]));
        let boxed = allowed(attr, &["orientation", "position"]);
        let tag =
            if boxed.is_empty() && body.iter().all(|b| matches!(b, Block::Plain(_))) { "p" } else { "boxed-text" };
        attrs.extend(boxed);
        let contents = self.blocks(body)?;
        Ok(if attrs.is_empty() { contents } else { block_tag(tag, &attrs, contents) })
    }

    fn back_matter(&mut self, b: &BackMatter) -> Result<Doc> {
        match b {
            BackMatter::Other(b) => self.block(b),
            BackMatter::References(title, entries) => {
                let title = self.title(title)?;
                Ok(block_tag("ref-list", &[], title.above(self.references(entries)?)))
            }
        }
    }

    /// The entries of the list of references. Cited references with known data replace the formatted ones.
    fn references(&mut self, entries: &[Block]) -> Result<Doc> {
        if self.references.is_empty() {
            return self.blocks(entries);
        }
        Ok(vcat(self.references.iter().map(|r| {
            let id = format!("ref-{}", r.id);
            block_tag("ref", &id_attribute(&id), element_citation(r))
        })))
    }

    fn figure(&mut self, attr: &Attr, caption: &Caption, body: &[Block]) -> Result<Doc> {
        let mut attrs = id_attribute(&attr.0);
        attrs.extend(allowed(attr, &["fig-type", "orientation", "position", "specific-use"]));
        let caption_text = stringify_blocks(&caption.1).replace('\n', "");
        let caption = match caption.1.as_slice() {
            [] => Doc::Empty,
            bs => inline_tag("caption", &[], self.blocks(bs)?),
        };
        if body.iter().all(|b| matches!(b, Block::Figure(..))) {
            return Ok(block_tag("fig-group", &attrs, caption.above(self.blocks(body)?)));
        }
        let mut contents = Vec::with_capacity(body.len());
        for b in body {
            contents.push(match b {
                Block::Plain(i) | Block::Para(i) if matches!(i.as_slice(), [Inline::Image(..)]) => {
                    let [Inline::Image(attr, alt, target)] = i.as_slice() else { unreachable!() };
                    self.graphic("graphic", attr, alt, &caption_text, target)
                }
                b => self.wrapped_blocks(std::slice::from_ref(b), is_figure_content)?,
            });
        }
        Ok(block_tag("fig", &attrs, caption.above(vcat(contents))))
    }

    /// An image. Its description is left out if it repeats the caption.
    fn graphic(&mut self, tag: &str, attr: &Attr, alt: &[Inline], caption: &str, target: &Target) -> Doc {
        let Target(url, title) = target;
        let mime = mime_type_for(url).unwrap_or("image/");
        let mime = mime.split(';').next().unwrap_or(mime);
        let (kind, subtype) = mime.split_once('/').unwrap_or((mime, ""));
        let mut attrs = id_attribute(&attr.0);
        attrs.push(("mimetype", key(attr, "mimetype").unwrap_or(kind).into()));
        attrs.push(("mime-subtype", key(attr, "mime-subtype").unwrap_or(subtype).into()));
        attrs.push(("xlink:href", url.as_str().into()));
        if !title.is_empty() {
            attrs.push(("xlink:title", title.as_str().into()));
        }
        attrs.extend(allowed(
            attr,
            &[
                "baseline-shift",
                "content-type",
                "specific-use",
                "xlink:actuate",
                "xlink:href",
                "xlink:role",
                "xlink:show",
                "xlink:type",
            ],
        ));
        let text = stringify(alt);
        if alt.is_empty() || !caption.is_empty() && text == caption {
            empty_tag(tag, &attrs)
        } else {
            let alt = text.split(' ').map(literal).reduce(|a, b| a + space() + b).unwrap_or_default();
            block_tag(tag, &attrs, inline_tag("alt-text", &[], alt))
        }
    }

    fn table(&mut self, t: &Table) -> Result<Doc> {
        let mut parts = Vec::new();
        if t.colspecs.iter().any(|c| c.1 != ColWidth::ColWidthDefault) {
            let cols = t.colspecs.iter().map(|c| match c.1 {
                ColWidth::ColWidth(w) => {
                    empty_tag("col", &[("width", format!("{}%", (w * 100.0).round_ties_even()).into())])
                }
                ColWidth::ColWidthDefault => empty_tag("col", &[]),
            });
            parts.push(block_tag("colgroup", &[], vcat(cols)));
        }
        let n = t.colspecs.len();
        // Rows without any contents are not worth a head or foot.
        let has_contents = |rows: &[Row]| rows.iter().any(|r| r.1.iter().any(|c| !c.4.is_empty()));
        if has_contents(&t.head.1) {
            let rows = self.table_rows(t, &t.head.1, place_rows(&t.head.1, n, n))?;
            parts.push(block_tag("thead", &section_attributes(&t.head.0), rows));
        }
        let foot_position = parts.len();
        for TableBody(attr, head_columns, head, body) in t.bodies {
            let head = self.table_rows(t, head, place_rows(head, n, n))?;
            let body = self.table_rows(t, body, place_rows(body, n, (*head_columns).max(0) as usize))?;
            parts.push(block_tag("tbody", &section_attributes(attr), head.above(body)));
        }
        if has_contents(&t.foot.1) {
            let rows = self.table_rows(t, &t.foot.1, place_rows(&t.foot.1, n, 0))?;
            parts.insert(foot_position, block_tag("tfoot", &section_attributes(&t.foot.0), rows));
        }
        // Notes are numbered in this order.
        let caption = match t.caption.1.as_slice() {
            [] => Doc::Empty,
            bs => block_tag("caption", &[], self.wrapped_blocks(bs, is_paragraph)?),
        };
        let mut attrs = id_attribute(&t.attr.0);
        attrs.extend(allowed(
            t.attr,
            &[
                "border",
                "cellpadding",
                "cellspacing",
                "content-type",
                "frame",
                "rules",
                "specific-use",
                "style",
                "summary",
                "width",
            ],
        ));
        Ok(block_tag("table-wrap", &[], caption.above(block_tag("table", &attrs, vcat(parts)))))
    }

    fn table_rows(&mut self, t: &Table, rows: &[Row], placed: Vec<Vec<PlacedCell>>) -> Result<Doc> {
        let mut out = Vec::with_capacity(rows.len());
        for (Row(attr, _), cells) in rows.iter().zip(placed) {
            let (head, body): (Vec<_>, Vec<_>) = cells.iter().partition(|c| c.is_head);
            let head = head.iter().map(|c| self.table_cell(t, "th", c)).collect::<Result<Vec<_>>>()?;
            let body = body.iter().map(|c| self.table_cell(t, "td", c)).collect::<Result<Vec<_>>>()?;
            out.push(block_tag("tr", &section_attributes(attr), vcat(head) + vcat(body)));
        }
        Ok(vcat(out))
    }

    fn table_cell(&mut self, t: &Table, tag: &str, placed: &PlacedCell) -> Result<Doc> {
        let align = match placed.cell.map(|c| c.1) {
            None | Some(Alignment::AlignDefault) => t.colspecs[placed.column].0,
            Some(a) => a,
        };
        let align = match align {
            Alignment::AlignLeft => Some("left"),
            Alignment::AlignRight => Some("right"),
            Alignment::AlignCenter => Some("center"),
            Alignment::AlignDefault => None,
        };
        let mut attrs: Attrs = align.map(|a| ("align", a.into())).into_iter().collect();
        for (name, span) in [("rowspan", placed.row_span), ("colspan", placed.col_span)] {
            if span > 1 {
                attrs.push((name, span.to_string().into()));
            }
        }
        let Some(Cell(attr, _, _, _, contents)) = placed.cell else {
            return Ok(inline_tag(tag, &attrs, Doc::Empty));
        };
        attrs.extend(id_attribute(&attr.0));
        attrs.extend(allowed(
            attr,
            &["abbr", "align", "axis", "char", "charoff", "content-type", "headers", "scope", "style", "valign"],
        ));
        let contents = match contents.as_slice() {
            [Block::Plain(i)] => self.inlines_with_breaks(i)?,
            bs => self.wrapped_blocks(bs, is_cell_content)?,
        };
        Ok(inline_tag(tag, &attrs, contents))
    }

    fn inlines(&mut self, inl: &[Inline]) -> Result<Doc> {
        inl.iter().map(|i| self.inline(i)).collect()
    }

    /// Inlines where line breaks have to be elements. Nested ones stay as they are.
    fn inlines_with_breaks(&mut self, inl: &[Inline]) -> Result<Doc> {
        let docs = inl.iter().map(|i| match i {
            Inline::LineBreak => Ok(literal("<break/>")),
            i => self.inline(i),
        });
        docs.collect()
    }

    fn tagged(&mut self, tag: &str, inl: &[Inline]) -> Result<Doc> {
        Ok(inline_tag(tag, &[], self.inlines(inl)?))
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => text(s),
            Inline::Emph(v) => self.tagged("italic", v)?,
            Inline::Underline(v) => self.tagged("underline", v)?,
            Inline::Strong(v) => self.tagged("bold", v)?,
            Inline::Strikeout(v) => self.tagged("strike", v)?,
            Inline::Superscript(v) => self.tagged("sup", v)?,
            Inline::Subscript(v) => self.tagged("sub", v)?,
            Inline::SmallCaps(v) => self.tagged("sc", v)?,
            Inline::Quoted(QuoteType::SingleQuote, v) => literal("‘") + self.inlines(v)? + literal("’"),
            Inline::Quoted(QuoteType::DoubleQuote, v) => literal("“") + self.inlines(v)? + literal("”"),
            Inline::Cite(_, v) => self.inlines(v)?,
            Inline::Code(attr, s) => {
                let (tag, attrs) = code_attributes(attr, "monospace", "monospace");
                inline_tag(tag, &attrs, text(s))
            }
            Inline::Space => space(),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => cr(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => cr(),
            Inline::Math(kind, tex) => self.math(*kind, tex),
            Inline::RawInline(f, s) if f == "jats" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(attr, label, target) => self.link(attr, label, target)?,
            Inline::Image(attr, alt, target) => self.graphic("inline-graphic", attr, alt, "", target),
            Inline::Note(bs) => self.note(bs)?,
            Inline::Span(attr, v) => {
                let contents = self.inlines(v)?;
                let mut attrs = id_attribute(&attr.0);
                attrs.extend(key(attr, "lang").map(|l| ("xml:lang", l.into())));
                attrs.extend(allowed(attr, &["alt", "specific-use"]));
                let content_type = key(attr, "content-type").or(attr.1.first().map(String::as_str));
                let tag = if let Some(c) = content_type {
                    attrs.push(("content-type", c.into()));
                    let vocabulary = ["rid", "vocab", "vocab-identifier", "vocab-term", "vocab-term-identifier"];
                    attrs.extend(allowed(attr, &vocabulary));
                    "named-content"
                } else {
                    attrs.extend(allowed(attr, &["style", "style-detail", "style-type", "toggle"]));
                    "styled-content"
                };
                if attrs.is_empty() {
                    contents
                } else {
                    inline_tag(tag, &attrs, contents)
                }
            }
        })
    }

    fn link(&mut self, attr: &Attr, label: &[Inline], Target(url, title): &Target) -> Result<Doc> {
        if let (Some(address), [Inline::Str(s)]) = (url.strip_prefix("mailto:"), label) {
            if s == address {
                return Ok(inline_tag("email", &[], text(address)));
            }
        }
        let mut attrs = id_attribute(&attr.0);
        if let Some(target) = url.strip_prefix('#') {
            if !label.is_empty() {
                attrs.push(("alt", stringify(label).into()));
            }
            attrs.push(("rid", identifier(target)));
            attrs.extend(allowed(attr, &["ref-type", "specific-use"]));
            if target.starts_with("ref-") {
                attrs.push(("ref-type", "bibr".into()));
            }
            return Ok(if label.is_empty() {
                empty_tag("xref", &attrs)
            } else {
                inline_tag("xref", &attrs, self.inlines(label)?)
            });
        }
        attrs.push(("ext-link-type", "uri".into()));
        attrs.push(("xlink:href", url.as_str().into()));
        if !title.is_empty() {
            attrs.push(("xlink:title", title.as_str().into()));
        }
        attrs.extend(allowed(
            attr,
            &["assigning-authority", "specific-use", "xlink:actuate", "xlink:role", "xlink:show", "xlink:type"],
        ));
        Ok(inline_tag("ext-link", &attrs, self.inlines(label)?))
    }

    fn note(&mut self, bs: &[Block]) -> Result<Doc> {
        if self.tag_set == TagSet::ArticleAuthoring {
            let contents = self.wrapped_blocks(bs, is_paragraph)?;
            return Ok(block_tag("fn", &[], contents));
        }
        let n = self.notes.len() + 1;
        let id = format!("fn{n}");
        let contents = self.item_blocks(bs, is_paragraph)?;
        let label = inline_tag("label", &[], literal(&n.to_string()));
        // Notes in this note took numbers from here on; the last one with a number is kept.
        self.notes.insert(n, block_tag("fn", &[("id", id.as_str().into())], label + contents));
        let attrs = [("ref-type", "fn".into()), ("rid", id.into())];
        Ok(inline_tag("xref", &attrs, literal(&n.to_string())))
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Doc {
        let tag = if kind == MathType::DisplayMath { "disp-formula" } else { "inline-formula" };
        let authoring = self.tag_set == TagSet::ArticleAuthoring;
        let cdata = |s: &str| literal("<![CDATA[") + literal(s) + literal("]]>");
        let contents = match panoxide_math::tex_to_mathml(kind, tex, false) {
            Ok(xml) => {
                let display = if kind == MathType::DisplayMath { "block" } else { "inline" };
                let attrs = format!(" display=\"{display}\" xmlns:mml=\"http://www.w3.org/1998/Math/MathML\"");
                let mathml = literal(&prefix_mathml(&xml, &attrs, false));
                if authoring {
                    mathml
                } else {
                    let tex = inline_tag("tex-math", &[], cdata(tex));
                    inline_tag("alternatives", &[], cr() + tex + cr() + mathml)
                }
            }
            Err(e) => {
                warn_math(self.env, tex, &e);
                if authoring {
                    cdata(tex)
                } else {
                    inline_tag("tex-math", &[], cdata(tex))
                }
            }
        };
        inline_tag(tag, &[], nowrap(contents))
    }
}

/// Tag and attributes for code, with `code_tag` if the language is known.
fn code_attributes<'a>(attr: &'a Attr, plain_tag: &'a str, code_tag: &'a str) -> (&'a str, Attrs<'a>) {
    let language = code_language(attr);
    let tag = if language.is_some() { code_tag } else { plain_tag };
    let mut attrs = id_attribute(&attr.0);
    attrs.extend(language.map(|l| ("language", l.into())));
    attrs.extend(allowed(
        attr,
        &[
            "code-type",
            "code-version",
            "executable",
            "language-version",
            "orientation",
            "platforms",
            "position",
            "specific-use",
        ],
    ));
    (tag, attrs)
}

fn classes(attr: &Attr) -> Vec<&str> {
    attr.1.iter().map(String::as_str).collect()
}

fn allowed<'a>(attr: &'a Attr, names: &[&str]) -> Attrs<'a> {
    let kvs = attr.2.iter().filter(|(k, _)| names.contains(&k.as_str()));
    kvs.map(|(k, v)| (k.as_str(), v.as_str().into())).collect()
}

/// Attributes of table heads, bodies, feet and rows.
fn section_attributes(attr: &Attr) -> Attrs<'_> {
    let mut a = id_attribute(&attr.0);
    a.extend(allowed(attr, &["align", "char", "charoff", "content-type", "style", "valign"]));
    a
}

fn id_attribute(id: &str) -> Attrs<'_> {
    if id.is_empty() {
        Vec::new()
    } else {
        vec![("id", identifier(id))]
    }
}

/// An identifier made into an XML name by replacing characters with their code.
fn identifier(id: &str) -> Cow<'_, str> {
    let ok = |i: usize, c: char| is_alpha(c) || c == '_' || i > 0 && (is_name_char(c) || matches!(c, '-' | '.' | '·'));
    if id.char_indices().all(|(i, c)| ok(i, c)) {
        return id.into();
    }
    let mut out = String::with_capacity(id.len() + 8);
    for (i, c) in id.char_indices() {
        if ok(i, c) {
            out.push(c);
        } else {
            let _ = write!(out, "U{:04X}", c as u32);
        }
    }
    out.into()
}

fn is_name_char(c: char) -> bool {
    is_alnum(c) && (c.is_ascii() || c.is_alphabetic())
}
