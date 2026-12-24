//! DocBook 4 and 5.

use super::markup::*;
use panoxide_core::ast::*;
use panoxide_core::util::{blocks_to_inlines, stringify};
use panoxide_core::{Env, Output, Result, TopLevelDivision, WriterOptions};
use panoxide_layout::{cr, flush, literal, nowrap, space, vcat, Doc};
use panoxide_template::{meta_context, Val};
use panoxide_writer::{make_sections, SectionOptions, SimpleTable};
use std::borrow::Cow;

/// Writes `docbook`, which is DocBook 5.
pub fn write_docbook(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, true)
}

/// Writes `docbook4`.
pub fn write_docbook4(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, false)
}

/// Writes `docbook5`.
pub fn write_docbook5(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, true)
}

fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, v5: bool) -> Result<Output> {
    let mut w = Writer { opts, env, v5 };
    // Level of the outermost sections, counting down from chapters and parts.
    let base = match opts.top_level_division {
        TopLevelDivision::Part => -1,
        TopLevelDivision::Chapter => 0,
        TopLevelDivision::Default | TopLevelDivision::Section => 1,
    };
    let sections = SectionOptions { base_level: Some(base), ..Default::default() };
    let body = w.blocks(&make_sections(&sections, doc.blocks.clone()))?;
    if !opts.standalone() {
        return finish(opts, w.env, body, Default::default());
    }
    let cell = std::cell::RefCell::new(&mut w);
    let mut ctx =
        meta_context(&doc.meta, &mut |b| cell.borrow_mut().blocks(b), &mut |i| cell.borrow_mut().inlines(i))?;
    let authors = doc_authors(&doc.meta).iter().map(|a| w.author(a).map(Val::from)).collect::<Result<Vec<_>>>()?;
    ctx.set("author", Val::List(authors));
    ctx.define("mathml", uses_mathml(opts));
    finish(opts, env, body, ctx)
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    v5: bool,
}

const ADMONITIONS: &[&str] = &["caution", "danger", "important", "note", "tip", "warning"];

impl Writer<'_> {
    fn id_attr<'a>(&self, id: &'a str) -> Attrs<'a> {
        if id.is_empty() {
            return Vec::new();
        }
        vec![(if self.v5 { "xml:id" } else { "id" }, xml_id(id))]
    }

    fn anchor(&self, id: &str) -> Doc {
        if id.is_empty() {
            Doc::Empty
        } else {
            empty_tag("anchor", &self.id_attr(id))
        }
    }

    fn author(&mut self, name: &[Inline]) -> Result<Doc> {
        let name = self.inlines(name)?.render(None);
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let part = |tag, s: &str| inline_tag(tag, &[], text(s.trim()));
        let contents = if let Some(comma) = name.find(',') {
            let (last, rest) = name.split_at(comma);
            part("firstname", rest) + part("surname", last)
        } else {
            let (first, last) = name.rsplit_once(' ').unwrap_or(("", &name));
            part("firstname", first) + cr() + part("surname", last)
        };
        Ok(block_tag("personname", &[], contents))
    }

    fn blocks(&mut self, bs: &[Block]) -> Result<Doc> {
        Ok(vcat(bs.iter().map(|b| self.block(b)).collect::<Result<Vec<_>>>()?))
    }

    /// Blocks where text without a paragraph gets one.
    fn para_blocks(&mut self, bs: &[Block]) -> Result<Doc> {
        let docs = bs.iter().map(|b| match b {
            Block::Plain(i) => self.para(&[], i),
            b => self.block(b),
        });
        Ok(vcat(docs.collect::<Result<Vec<_>>>()?))
    }

    fn para(&mut self, attrs: &[(&str, Cow<str>)], inl: &[Inline]) -> Result<Doc> {
        let contents = self.inlines(inl)?;
        Ok(if attrs.is_empty() && has_line_break(inl) {
            flush(nowrap(inline_tag("literallayout", &[], contents)))
        } else {
            block_tag("para", attrs, contents)
        })
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i)?,
            Block::Para(i) => self.para(&[], i)?,
            Block::LineBlock(lines) => {
                let lines = lines.iter().map(|l| self.inlines(l)).collect::<Result<Vec<_>>>()?;
                inline_tag("literallayout", &[], vcat(lines))
            }
            Block::CodeBlock(attr, code) => {
                let attrs: Attrs = code_language(attr).map(|l| ("language", l.into())).into_iter().collect();
                start_tag("programlisting", &attrs) + cr() + flush(text(code) + cr() + literal("</programlisting>"))
            }
            Block::RawBlock(f, s) => {
                if f == "docbook" || (f == "html" && !self.v5) {
                    literal(s)
                } else {
                    Doc::Empty
                }
            }
            Block::BlockQuote(bs) => block_tag("blockquote", &[], self.blocks(bs)?),
            Block::BulletList(items) => self.list("itemizedlist", Vec::new(), items)?,
            Block::OrderedList(attrs, items) => {
                let ListAttributes(start, style, _) = attrs;
                if items.is_empty() {
                    return Ok(Doc::Empty);
                }
                let numeration = match style {
                    ListNumberStyle::DefaultStyle => None,
                    ListNumberStyle::Decimal | ListNumberStyle::Example => Some("arabic"),
                    ListNumberStyle::UpperAlpha => Some("upperalpha"),
                    ListNumberStyle::LowerAlpha => Some("loweralpha"),
                    ListNumberStyle::UpperRoman => Some("upperroman"),
                    ListNumberStyle::LowerRoman => Some("lowerroman"),
                };
                let mut a: Attrs = numeration.map(|n| ("numeration", n.into())).into_iter().collect();
                if is_tight(items.iter()) {
                    a.push(("spacing", "compact".into()));
                }
                if *start != 1 {
                    a.push(("startingnumber", start.to_string().into()));
                }
                let items = items.iter().map(|it| self.list_item(it)).collect::<Result<Vec<_>>>()?;
                block_tag("orderedlist", &a, vcat(items))
            }
            Block::DefinitionList(items) => {
                let mut a = Attrs::new();
                if is_tight(items.iter().flat_map(|(_, defs)| defs)) {
                    a.push(("spacing", "compact".into()));
                }
                let mut entries = Vec::with_capacity(items.len());
                for (term, defs) in items {
                    let term = block_tag("term", &[], self.inlines(term)?);
                    let defs = defs.iter().map(|d| self.para_blocks(d)).collect::<Result<Vec<_>>>()?;
                    let defs = block_tag("listitem", &[], vcat(defs));
                    entries.push(block_tag("varlistentry", &[], term.above(defs)));
                }
                block_tag("variablelist", &a, vcat(entries))
            }
            // Headings that do not start a section, e.g. in lists.
            Block::Header(..) => {
                self.env.info("Not rendering heading outside of a section");
                Doc::Empty
            }
            Block::HorizontalRule => Doc::Empty,
            Block::Table(..) => self.table(&b.as_table().unwrap())?,
            // Figures cannot contain other figures or tables.
            Block::Figure(attr, caption, body)
                if any_block(body, &|b| matches!(b, Block::Figure(..) | Block::Table(..))) =>
            {
                let body = vcat([self.para_blocks(body)?, self.para_blocks(&caption.1)?]);
                self.anchor(&attr.0).above(body)
            }
            Block::Figure(_, caption, body) => self.figure(caption, body)?,
            Block::Div(attr, body) => self.div(attr, body)?,
        })
    }

    fn list(&mut self, tag: &str, mut attrs: Attrs, items: &[Vec<Block>]) -> Result<Doc> {
        if is_tight(items.iter()) {
            attrs.push(("spacing", "compact".into()));
        }
        let items = items.iter().map(|it| self.list_item(it)).collect::<Result<Vec<_>>>()?;
        Ok(block_tag(tag, &attrs, vcat(items)))
    }

    fn list_item(&mut self, bs: &[Block]) -> Result<Doc> {
        Ok(block_tag("listitem", &[], self.para_blocks(bs)?))
    }

    fn div(&mut self, attr: &Attr, body: &[Block]) -> Result<Doc> {
        if let (Some("section"), [Block::Header(level, _, title), rest @ ..]) =
            (attr.1.first().map(String::as_str), body)
        {
            return self.section(*level, attr, title, rest);
        }
        if let Some(kind) = attr.1.first().and_then(|c| ADMONITIONS.iter().find(|a| *a == c)) {
            let (title, rest) = match body {
                [Block::Div(Attr(_, classes, _), title), rest @ ..] if *classes == ["title"] => (Some(title), rest),
                _ => (None, body),
            };
            let title = match title.map(Vec::as_slice) {
                Some([Block::Para(i)]) => Some(self.inlines(i)?),
                Some(bs) => Some(self.blocks(bs)?),
                None => None,
            };
            let title = title.map_or(Doc::Empty, |t| inline_tag("title", &[], t));
            return Ok(block_tag(kind, &self.id_attr(&attr.0), title.above(self.para_blocks(rest)?)));
        }
        if let [Block::Para(i)] = body {
            return self.para(&self.id_attr(&attr.0), i);
        }
        Ok(self.anchor(&attr.0).above(self.para_blocks(body)?))
    }

    /// The identifier of a section or link target with the prefix of `--id-prefix`.
    fn section_id(&self, id: &str) -> String {
        format!("{}{}", self.opts.identifier_prefix, xml_id(id))
    }

    fn section(&mut self, level: i64, attr: &Attr, title: &[Inline], body: &[Block]) -> Result<Doc> {
        let tag: Cow<str> = match level {
            ..=-1 => "part".into(),
            0 => "chapter".into(),
            1..=5 if self.v5 => "section".into(),
            1..=5 => format!("sect{level}").into(),
            _ => "simplesect".into(),
        };
        let mut attrs = Attrs::new();
        let top = match self.opts.top_level_division {
            TopLevelDivision::Part => -1,
            TopLevelDivision::Chapter => 0,
            _ => 1,
        };
        if self.v5 && !self.opts.standalone() && level == top {
            attrs.push(("xmlns", "http://docbook.org/ns/docbook".into()));
            attrs.push(("xmlns:xlink", "http://www.w3.org/1999/xlink".into()));
        }
        if !attr.0.is_empty() {
            attrs.push((if self.v5 { "xml:id" } else { "id" }, self.section_id(&attr.0).into()));
        }
        let roles: Vec<&str> =
            has_class(attr, "unnumbered").then_some("unnumbered").into_iter().chain(key(attr, "role")).collect();
        if !roles.is_empty() {
            attrs.push(("role", roles.join(" ").into()));
        }
        let allowed = if self.v5 { is_docbook5_attribute } else { is_docbook4_attribute };
        attrs.extend(attr.2.iter().filter(|(k, v)| allowed(k, v)).map(|(k, v)| (k.as_str(), v.as_str().into())));
        let title = inline_tag("title", &[], self.inlines(title)?);
        let body = if body.is_empty() { self.para(&[], &[])? } else { self.blocks(body)? };
        Ok(block_tag(&tag, &attrs, title.above(body)))
    }

    fn figure(&mut self, caption: &Caption, body: &[Block]) -> Result<Doc> {
        let mut contents = Doc::Empty;
        for b in body {
            contents += match b {
                Block::Plain(i) => match i.as_slice() {
                    [Inline::Image(attr, alt, target)] => {
                        let mut d = self.image_object(attr, &target.0, "");
                        if !alt.is_empty() {
                            let phrase = inline_tag("phrase", &[], self.inlines(alt)?);
                            d = d.above(inline_tag("textobject", &[], phrase));
                        }
                        block_tag("mediaobject", &[], d)
                    }
                    _ if self.v5 => self.blocks(body)?,
                    _ => Doc::Empty,
                },
                _ if self.v5 => self.blocks(body)?,
                _ => Doc::Empty,
            };
        }
        if contents.is_empty() {
            return Ok(Doc::Empty);
        }
        let title = self.inlines(&blocks_to_inlines(&caption.1, &[Inline::LineBreak]))?;
        Ok(block_tag("figure", &[], inline_tag("title", &[], title).above(contents)))
    }

    fn table(&mut self, t: &Table) -> Result<Doc> {
        let title = self.inlines(&blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]))?;
        let table = SimpleTable::new(t);
        let columns = table.alignments.iter().zip(&table.widths).map(|(a, w)| {
            let mut attrs = Attrs::new();
            if *w > 0.0 {
                attrs.push(("colwidth", format!("{}*", (w * 100.0).trunc()).into()));
            }
            attrs.push(("align", alignment_name(*a).into()));
            empty_tag("colspec", &attrs)
        });
        let columns = vcat(columns.collect::<Vec<_>>());
        let head = if table.has_header() {
            block_tag("thead", &[], self.table_row(&table.header)?)
        } else {
            Doc::Empty
        };
        let rows = table.rows.iter().map(|r| self.table_row(r)).collect::<Result<Vec<_>>>()?;
        let n = table.alignments.len().to_string();
        let group =
            block_tag("tgroup", &[("cols", n.into())], vcat([columns, head, block_tag("tbody", &[], vcat(rows))]));
        Ok(if title.is_empty() {
            block_tag("informaltable", &[], group)
        } else {
            block_tag("table", &[], inline_tag("title", &[], title).above(group))
        })
    }

    fn table_row(&mut self, cells: &[Vec<Block>]) -> Result<Doc> {
        let cells = cells.iter().map(|c| Ok(block_tag("entry", &[], self.blocks(c)?))).collect::<Result<Vec<_>>>()?;
        Ok(block_tag("row", &[], vcat(cells)))
    }

    fn inlines(&mut self, inl: &[Inline]) -> Result<Doc> {
        inl.iter().map(|i| self.inline(i)).collect()
    }

    fn emphasis(&mut self, role: &'static str, inl: &[Inline]) -> Result<Doc> {
        Ok(inline_tag("emphasis", &[("role", role.into())], self.inlines(inl)?))
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => text(s),
            Inline::Emph(v) => inline_tag("emphasis", &[], self.inlines(v)?),
            Inline::Underline(v) => self.emphasis("underline", v)?,
            Inline::Strong(v) => self.emphasis("strong", v)?,
            Inline::Strikeout(v) => self.emphasis("strikethrough", v)?,
            Inline::SmallCaps(v) => self.emphasis("smallcaps", v)?,
            Inline::Superscript(v) => inline_tag("superscript", &[], self.inlines(v)?),
            Inline::Subscript(v) => inline_tag("subscript", &[], self.inlines(v)?),
            Inline::Quoted(_, v) => inline_tag("quote", &[], self.inlines(v)?),
            Inline::Cite(_, v) => self.inlines(v)?,
            Inline::Span(attr, v) => self.anchor(&attr.0) + self.inlines(v)?,
            Inline::Code(_, s) => inline_tag("literal", &[], text(s)),
            Inline::Math(kind, tex) => self.math(*kind, tex)?,
            Inline::RawInline(f, s) if f == "docbook" || f == "html" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::LineBreak => Doc::NewLine,
            Inline::Space | Inline::SoftBreak => space(),
            Inline::Link(attr, label, Target(url, _)) => self.link(attr, label, url)?,
            Inline::Image(attr, alt, target) => {
                let mut d = self.image_object(attr, &target.0, &target.1);
                if !alt.is_empty() {
                    let phrase = inline_tag("phrase", &[], literal(&stringify(alt)));
                    d = d.above(block_tag("textobject", &[], phrase));
                }
                block_tag("inlinemediaobject", &[], d)
            }
            Inline::Note(bs) => block_tag("footnote", &[], self.blocks(bs)?),
        })
    }

    fn link(&mut self, attr: &Attr, label: &[Inline], url: &str) -> Result<Doc> {
        if let Some(address) = url.strip_prefix("mailto:") {
            let email = inline_tag("email", &[], text(address));
            return Ok(if matches!(label, [Inline::Str(s)] if s == address) {
                email
            } else {
                self.inlines(label)? + space() + literal("(") + email + literal(")")
            });
        }
        let (tag, target) = match url.strip_prefix('#') {
            Some(id) => (if label.is_empty() { "xref" } else { "link" }, ("linkend", self.section_id(id).into())),
            None if self.v5 => ("link", ("xlink:href", url.into())),
            None => ("ulink", ("url", url.into())),
        };
        let mut attrs: Attrs = vec![target];
        attrs.extend(id_and_role(attr));
        Ok(inline_tag(tag, &attrs, self.inlines(label)?))
    }

    fn image_object(&mut self, attr: &Attr, url: &str, title: &str) -> Doc {
        let info = if title.is_empty() {
            Doc::Empty
        } else {
            block_tag("objectinfo", &[], inline_tag("title", &[], text(title)))
        };
        let mut attrs: Attrs = vec![("fileref", url.into())];
        attrs.extend(id_and_role(attr));
        for (name, key) in [("width", "width"), ("depth", "height")] {
            if let Some(d) = dimension(attr, key) {
                attrs.push((name, d.into()));
            }
        }
        block_tag("imageobject", &[], info.above(empty_tag("imagedata", &attrs)))
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Result<Doc> {
        if !uses_mathml(self.opts) {
            let inl = math_inlines(self.env, kind, tex);
            return self.inlines(&inl);
        }
        match panoxide_math::tex_to_mathml(kind, tex, false) {
            Ok(xml) => {
                let math = literal(&prefix_mathml(&xml, "", true));
                Ok(match kind {
                    MathType::InlineMath => inline_tag("inlineequation", &[], math),
                    MathType::DisplayMath => inline_tag("informalequation", &[], math),
                })
            }
            Err(e) => {
                warn_math(self.env, tex, &e);
                let d = if kind == MathType::DisplayMath { "$$" } else { "$" };
                Ok(text(&format!("{d}{tex}{d}")))
            }
        }
    }
}

fn id_and_role(attr: &Attr) -> Attrs<'_> {
    let mut a = Attrs::new();
    if !attr.0.is_empty() {
        a.push(("id", xml_id(&attr.0)));
    }
    if !attr.1.is_empty() {
        a.push(("role", attr.1.join(" ").into()));
    }
    a
}

fn alignment_name(a: Alignment) -> &'static str {
    match a {
        Alignment::AlignLeft | Alignment::AlignDefault => "left",
        Alignment::AlignRight => "right",
        Alignment::AlignCenter => "center",
    }
}

fn is_docbook4_attribute(name: &str, value: &str) -> bool {
    match name {
        "arch" | "condition" | "conformance" | "label" | "lang" | "os" | "remap" | "revision" | "security"
        | "status" | "vendor" | "xreflabel" => true,
        "revisionflag" => is_revision_flag(value),
        _ => false,
    }
}

fn is_docbook5_attribute(name: &str, value: &str) -> bool {
    match name {
        "annotations" | "label" | "linkend" | "linkends" | "remap" | "status" | "version" | "xreflabel"
        | "xml:lang" | "xml:base" | "xlink:href" | "xlink:type" | "xlink:role" | "xlink:arcrole" | "xlink:title"
        | "xlink:show" | "xlink:actuate" | "xlink:label" | "xlink:from" | "xlink:to" => true,
        "dir" => ["ltr", "rtl", "lro", "rlo"].contains(&value),
        "revisionflag" => is_revision_flag(value),
        _ => false,
    }
}

fn is_revision_flag(value: &str) -> bool {
    ["changed", "added", "deleted", "off"].contains(&value)
}
