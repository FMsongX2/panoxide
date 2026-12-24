//! TEI Simple.

use super::markup::*;
use panoxide_core::ast::*;
use panoxide_core::{Env, Output, Result, TopLevelDivision, WriterOptions};
use panoxide_layout::{cr, flush, literal, space, vcat, Doc};
use panoxide_template::{finish, meta_context, Context};
use panoxide_writer::{make_sections, SectionOptions, SimpleTable};
use std::borrow::Cow;

/// Writes `tei`.
pub fn write_tei(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, env };
    let base = match opts.top_level_division {
        TopLevelDivision::Part => -1,
        TopLevelDivision::Chapter => 0,
        TopLevelDivision::Default | TopLevelDivision::Section => 1,
    };
    let sections = SectionOptions { base_level: Some(base), ..Default::default() };
    let body = w.blocks(&make_sections(&sections, doc.blocks.clone()))?;
    if !opts.standalone() {
        return finish(opts, w.env, body, Context::new());
    }
    let cell = std::cell::RefCell::new(&mut w);
    let ctx =
        meta_context(&doc.meta, &mut |b| cell.borrow_mut().blocks(b), &mut |i| Ok(cell.borrow_mut().inlines(i)?.chomp()))?;
    finish(opts, env, body, ctx)
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
}

impl Writer<'_> {
    fn id_attribute(&self, id: &str) -> Attrs<'static> {
        if id.is_empty() {
            Vec::new()
        } else {
            vec![("xml:id", format!("{}{}", self.opts.identifier_prefix, xml_id(id)).into())]
        }
    }

    fn blocks(&mut self, bs: &[Block]) -> Result<Doc> {
        Ok(vcat(bs.iter().map(|b| self.block(b)).collect::<Result<Vec<_>>>()?))
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) | Block::Para(i) => inline_tag("p", &[], self.inlines(i)?),
            Block::LineBlock(lines) => {
                inline_tag("p", &[], self.inlines(&lines.join(&Inline::LineBreak))?)
            }
            Block::CodeBlock(attr, code) => {
                let language = code_language(attr).unwrap_or_default();
                let start = literal(&format!("<ab type='codeblock {}'>", escape(&language)));
                start + cr() + flush(text(code) + cr() + literal("</ab>"))
            }
            Block::RawBlock(f, s) if f == "tei" => literal(s),
            Block::RawBlock(..) => Doc::Empty,
            Block::BlockQuote(bs) => block_tag("quote", &[], self.blocks(bs)?),
            Block::BulletList(items) => {
                let items = items.iter().map(|it| self.item(it, None)).collect::<Result<Vec<_>>>()?;
                block_tag("list", &[("type", "unordered".into())], vcat(items))
            }
            Block::OrderedList(_, items) if items.is_empty() => Doc::Empty,
            Block::OrderedList(ListAttributes(start, style, _), items) => {
                let kind = match style {
                    ListNumberStyle::DefaultStyle => None,
                    ListNumberStyle::Decimal | ListNumberStyle::Example => Some("ordered:arabic"),
                    ListNumberStyle::UpperAlpha => Some("ordered:upperalpha"),
                    ListNumberStyle::LowerAlpha => Some("ordered:loweralpha"),
                    ListNumberStyle::UpperRoman => Some("ordered:upperroman"),
                    ListNumberStyle::LowerRoman => Some("ordered:lowerroman"),
                };
                let attrs: Attrs = kind.map(|k| ("type", k.into())).into_iter().collect();
                let first = (*start != 1).then_some(*start);
                let items = items.iter().enumerate().map(|(i, it)| self.item(it, first.filter(|_| i == 0)));
                block_tag("list", &attrs, vcat(items.collect::<Result<Vec<_>>>()?))
            }
            Block::DefinitionList(items) => {
                let mut out = Vec::with_capacity(items.len() * 2);
                for (term, defs) in items {
                    out.push(block_tag("label", &[], self.inlines(term)?));
                    let defs = defs.iter().map(|d| self.blocks(d)).collect::<Result<Vec<_>>>()?;
                    out.push(block_tag("item", &[], vcat(defs)));
                }
                block_tag("list", &[("type", "definition".into())], vcat(out))
            }
            // Headings that do not start a section, e.g. in lists.
            Block::Header(..) => Doc::Empty,
            Block::HorizontalRule => empty_tag(
                "milestone",
                &[("unit", "undefined".into()), ("type", "separator".into()), ("rend", "line".into())],
            ),
            Block::Table(..) => {
                let table = SimpleTable::new(&b.as_table().unwrap());
                let mut rows = Vec::with_capacity(table.rows.len() + 1);
                if !b.as_table().unwrap().head.1.is_empty() {
                    rows.push(self.table_row(&table.header, &[("role", "label".into())])?);
                }
                for r in &table.rows {
                    rows.push(self.table_row(r, &[])?);
                }
                block_tag("table", &[], vcat(rows))
            }
            Block::Figure(attr, caption, body) => self.div(attr, &[body.as_slice(), &caption.1].concat())?,
            Block::Div(attr, body) => self.div(attr, body)?,
        })
    }

    fn div(&mut self, attr: &Attr, body: &[Block]) -> Result<Doc> {
        if let (Some("section"), [Block::Header(level, _, title), rest @ ..]) =
            (attr.1.first().map(String::as_str), body)
        {
            let kind: Cow<str> = match level {
                ..=-1 => "part".into(),
                0 => "chapter".into(),
                1..=5 => format!("level{level}").into(),
                _ => "section".into(),
            };
            let mut attrs: Attrs = vec![("type", kind)];
            attrs.extend(self.id_attribute(&attr.0));
            let head = inline_tag("head", &[], self.inlines(title)?);
            let rest = if rest.is_empty() { inline_tag("p", &[], Doc::Empty) } else { self.blocks(rest)? };
            return Ok(block_tag("div", &attrs, head.above(rest)));
        }
        if let [Block::Para(i)] = body {
            return Ok(inline_tag("p", &self.id_attribute(&attr.0), self.inlines(i)?));
        }
        self.blocks(body)
    }

    fn item(&mut self, bs: &[Block], number: Option<i64>) -> Result<Doc> {
        let attrs: Attrs = number.map(|n| ("n", n.to_string().into())).into_iter().collect();
        Ok(block_tag("item", &attrs, self.blocks(bs)?))
    }

    fn table_row(&mut self, cells: &[Vec<Block>], attrs: &[(&str, Cow<str>)]) -> Result<Doc> {
        let cells = cells.iter().map(|c| Ok(inline_tag("cell", &[], self.blocks(c)?))).collect::<Result<Vec<_>>>()?;
        Ok(block_tag("row", attrs, vcat(cells)))
    }

    fn inlines(&mut self, inl: &[Inline]) -> Result<Doc> {
        inl.iter().map(|i| self.inline(i)).collect()
    }

    fn highlighted(&mut self, rendition: &'static str, inl: &[Inline]) -> Result<Doc> {
        Ok(inline_tag("hi", &[("rendition", rendition.into())], self.inlines(inl)?))
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => text(s),
            Inline::Emph(v) => self.highlighted("simple:italic", v)?,
            Inline::Underline(v) => self.highlighted("simple:underline", v)?,
            Inline::Strong(v) => self.highlighted("simple:bold", v)?,
            Inline::Strikeout(v) => self.highlighted("simple:strikethrough", v)?,
            Inline::Superscript(v) => self.highlighted("simple:superscript", v)?,
            Inline::Subscript(v) => self.highlighted("simple:subscript", v)?,
            Inline::SmallCaps(v) => self.highlighted("simple:smallcaps", v)?,
            Inline::Quoted(_, v) => inline_tag("quote", &[], self.inlines(v)?),
            Inline::Cite(_, v) | Inline::Span(_, v) => self.inlines(v)?,
            Inline::Code(_, s) => inline_tag("seg", &[("type", "code".into())], text(s)),
            Inline::Math(kind, tex) => {
                let formula = inline_tag("formula", &[("notation", "TeX".into())], literal(tex));
                match kind {
                    MathType::InlineMath => formula,
                    MathType::DisplayMath => block_tag("figure", &[("type", "math".into())], formula),
                }
            }
            Inline::RawInline(f, s) if f == "tei" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::LineBreak => empty_tag("lb", &[]),
            Inline::Space | Inline::SoftBreak => space(),
            Inline::Link(attr, label, Target(url, _)) => self.link(attr, label, url)?,
            Inline::Image(attr, alt, Target(url, title)) => {
                let head = if alt.is_empty() { Doc::Empty } else { inline_tag("head", &[], self.inlines(alt)?) };
                let mut attrs: Attrs = vec![("url", url.as_str().into())];
                attrs.extend(self.id_attribute(&attr.0));
                for name in ["width", "height"] {
                    attrs.extend(dimension(attr, name).map(|d| (name, d.into())));
                }
                let description = if title.is_empty() { Doc::Empty } else { inline_tag("figDesc", &[], text(title)) };
                block_tag("figure", &[], vcat([head, empty_tag("graphic", &attrs), description]))
            }
            Inline::Note(bs) => block_tag("note", &[], self.blocks(bs)?),
        })
    }

    fn link(&mut self, attr: &Attr, label: &[Inline], url: &str) -> Result<Doc> {
        if let Some(address) = url.strip_prefix("mailto:") {
            let email = text(address);
            return Ok(if matches!(label, [Inline::Str(s)] if s == address) {
                email
            } else {
                self.inlines(label)? + space() + literal("(") + email + literal(")")
            });
        }
        let target = url.strip_prefix('#').map_or(url.into(), |id| format!("#{}", xml_id(id)));
        let mut attrs: Attrs = vec![("target", target.into())];
        attrs.extend(self.id_attribute(&attr.0));
        Ok(inline_tag("ref", &attrs, self.inlines(label)?))
    }
}
