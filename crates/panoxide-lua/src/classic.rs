//! Classic custom writers: one global Lua function per element type.

use crate::func::Args;
use crate::lua::*;
use crate::options::{default_writer_options, peek_writer_options, WriterOpts};
use crate::peek::*;
use crate::push::push_seq;
use crate::template::{peek_context, push_context};
use crate::types::*;
use crate::userdata::push_ud;
use panoxide_core::ast::*;
use panoxide_core::WrapOption;
use panoxide_template::Context;
use std::ffi::c_int;

/// Renders elements by calling the global functions of a script.
struct Classic(Lua);

/// Pushes a rendered part: text or a list of texts.
enum Arg<'a> {
    Text(&'a str),
    Int(i64),
    Attr(&'a Attr),
    Texts(Vec<String>),
    Rows(Vec<Vec<String>>),
    Numbers(Vec<f64>),
    Citations(Vec<(&'a Citation, String, String)>),
    Definitions(Vec<(String, Vec<String>)>),
}

impl Classic {
    fn push(&self, a: &Arg) -> LuaResult<()> {
        let l = self.0;
        l.need(8)?;
        let texts = |l: Lua, v: &Vec<String>| {
            push_seq(l, v, |l, s| {
                l.push_str(s);
                Ok(())
            })
        };
        match a {
            Arg::Text(s) => l.push_str(s),
            Arg::Int(n) => l.push_int(*n),
            Arg::Attr(Attr(id, classes, kvs)) => {
                let mut all = vec![("id".to_string(), id.clone()), ("class".to_string(), classes.join(" "))];
                all.extend(kvs.iter().cloned());
                push_ud(l, AttrList(all))?;
            }
            Arg::Texts(v) => texts(l, v)?,
            Arg::Rows(v) => push_seq(l, v, texts)?,
            Arg::Numbers(v) => push_seq(l, v, |l, n| {
                l.push_num(*n);
                Ok(())
            })?,
            Arg::Citations(v) => push_seq(l, v, |l, (c, prefix, suffix)| {
                l.new_table(0, 6);
                for (k, s) in [("citationId", &c.id), ("citationPrefix", prefix), ("citationSuffix", suffix)] {
                    l.push_str(s);
                    l.raw_set_field(-2, k);
                }
                push_enum(l, &c.mode)?;
                l.raw_set_field(-2, "citationMode");
                l.push_int(c.note_num);
                l.raw_set_field(-2, "citationNoteNum");
                l.push_int(c.hash);
                l.raw_set_field(-2, "citationHash");
                Ok(())
            })?,
            Arg::Definitions(v) => push_seq(l, v, |l, (term, defs)| {
                l.new_table(0, 1);
                l.push_str(term);
                texts(l, defs)?;
                l.raw_set(-3);
                Ok(())
            })?,
        }
        Ok(())
    }

    fn call(&self, name: &str, args: &[Arg]) -> LuaResult<String> {
        let l = self.0;
        l.need(4)?;
        l.get_global(name)?;
        for a in args {
            self.push(a)?;
        }
        l.call_trace(args.len() as c_int, 1)?;
        let s = force(peek_text(l, l.top()));
        l.pop(1);
        s
    }

    fn inlines(&self, v: &[Inline]) -> LuaResult<String> {
        let mut out = String::new();
        for i in v {
            out.push_str(&self.inline(i)?);
        }
        Ok(out)
    }

    fn inline(&self, i: &Inline) -> LuaResult<String> {
        use Arg::*;
        let wrap = |name: &str, v: &[Inline]| self.call(name, &[Text(&self.inlines(v)?)]);
        match i {
            Inline::Str(s) => self.call("Str", &[Text(s)]),
            Inline::Space => self.call("Space", &[]),
            Inline::SoftBreak => self.call("SoftBreak", &[]),
            Inline::LineBreak => self.call("LineBreak", &[]),
            Inline::Emph(v) => wrap("Emph", v),
            Inline::Underline(v) => wrap("Underline", v),
            Inline::Strong(v) => wrap("Strong", v),
            Inline::Strikeout(v) => wrap("Strikeout", v),
            Inline::Superscript(v) => wrap("Superscript", v),
            Inline::Subscript(v) => wrap("Subscript", v),
            Inline::SmallCaps(v) => wrap("SmallCaps", v),
            Inline::Quoted(QuoteType::SingleQuote, v) => wrap("SingleQuoted", v),
            Inline::Quoted(QuoteType::DoubleQuote, v) => wrap("DoubleQuoted", v),
            Inline::Cite(cs, v) => {
                let text = self.inlines(v)?;
                let cs = cs
                    .iter()
                    .map(|c| Ok((c, self.inlines(&c.prefix)?, self.inlines(&c.suffix)?)))
                    .collect::<LuaResult<_>>()?;
                self.call("Cite", &[Text(&text), Citations(cs)])
            }
            Inline::Code(a, s) => self.call("Code", &[Text(s), Attr(a)]),
            Inline::Math(MathType::DisplayMath, s) => self.call("DisplayMath", &[Text(s)]),
            Inline::Math(MathType::InlineMath, s) => self.call("InlineMath", &[Text(s)]),
            Inline::RawInline(f, s) => self.call("RawInline", &[Text(f), Text(s)]),
            Inline::Link(a, v, t) => self.call("Link", &[Text(&self.inlines(v)?), Text(&t.0), Text(&t.1), Attr(a)]),
            Inline::Image(a, v, t) => self.call("Image", &[Text(&self.inlines(v)?), Text(&t.0), Text(&t.1), Attr(a)]),
            Inline::Note(b) => self.call("Note", &[Text(&self.blocks(b)?)]),
            Inline::Span(a, v) => self.call("Span", &[Text(&self.inlines(v)?), Attr(a)]),
        }
    }

    fn blocks(&self, v: &[Block]) -> LuaResult<String> {
        let parts = v.iter().map(|b| self.block(b)).collect::<LuaResult<Vec<_>>>()?;
        Ok(parts.join(&self.call("Blocksep", &[])?))
    }

    fn items(&self, v: &[Vec<Block>]) -> LuaResult<Vec<String>> {
        v.iter().map(|b| self.blocks(b)).collect()
    }

    fn block(&self, b: &Block) -> LuaResult<String> {
        use Arg::*;
        match b {
            Block::Plain(v) => self.call("Plain", &[Text(&self.inlines(v)?)]),
            Block::Para(v) => self.call("Para", &[Text(&self.inlines(v)?)]),
            Block::LineBlock(ls) => {
                let ls = ls.iter().map(|v| self.inlines(v)).collect::<LuaResult<_>>()?;
                self.call("LineBlock", &[Texts(ls)])
            }
            Block::CodeBlock(a, s) => self.call("CodeBlock", &[Text(s), Attr(a)]),
            Block::RawBlock(f, s) => self.call("RawBlock", &[Text(f), Text(s)]),
            Block::BlockQuote(b) => self.call("BlockQuote", &[Text(&self.blocks(b)?)]),
            Block::OrderedList(a, items) => self.call(
                "OrderedList",
                &[Texts(self.items(items)?), Int(a.0), Text(&format!("{:?}", a.1)), Text(&format!("{:?}", a.2))],
            ),
            Block::BulletList(items) => self.call("BulletList", &[Texts(self.items(items)?)]),
            Block::DefinitionList(items) => {
                let items =
                    items.iter().map(|(t, d)| Ok((self.inlines(t)?, self.items(d)?))).collect::<LuaResult<_>>()?;
                self.call("DefinitionList", &[Definitions(items)])
            }
            Block::Header(n, a, v) => self.call("Header", &[Int(*n), Text(&self.inlines(v)?), Attr(a)]),
            Block::HorizontalRule => self.call("HorizontalRule", &[]),
            Block::Table(..) => {
                let t = crate::modules::utils::to_simple_table(b.clone())?;
                let aligns = t.aligns.iter().map(|a| format!("{a:?}")).collect();
                let caption = self.inlines(&t.caption)?;
                let has_head = t.headers.iter().any(|c| !c.is_empty());
                let headers = if has_head { self.items(&t.headers)? } else { vec![] };
                let rows = t.rows.iter().map(|r| self.items(r)).collect::<LuaResult<_>>()?;
                self.call("Table", &[Text(&caption), Texts(aligns), Numbers(t.widths), Texts(headers), Rows(rows)])
            }
            Block::Figure(a, c, b) => {
                let caption = self.blocks(&c.1)?;
                self.call("Figure", &[Text(&caption), Text(&self.blocks(b)?), Attr(a)])
            }
            Block::Div(a, b) => self.call("Div", &[Text(&self.blocks(b)?), Attr(a)]),
        }
    }

    /// Pushes metadata with inlines and blocks rendered to strings.
    fn push_meta(&self, m: &Meta) -> LuaResult<()> {
        let l = self.0;
        l.need(6)?;
        l.new_table(0, m.len());
        for (k, v) in m {
            l.push_str(k);
            self.push_meta_value(v)?;
            l.raw_set(-3);
        }
        Ok(())
    }

    fn push_meta_value(&self, v: &MetaValue) -> LuaResult<()> {
        let l = self.0;
        match v {
            MetaValue::MetaMap(m) => self.push_meta(m)?,
            MetaValue::MetaList(v) => push_seq(l, v, |_, v| self.push_meta_value(v))?,
            MetaValue::MetaBool(b) => l.push_bool(*b),
            MetaValue::MetaString(s) => l.push_str(s),
            MetaValue::MetaInlines(i) => l.push_str(&self.inlines(i)?),
            MetaValue::MetaBlocks(b) => l.push_str(&self.blocks(b)?),
        }
        Ok(())
    }
}

/// Renders a document with the classic writer defined in the global environment.
pub fn render(l: Lua, doc: &Pandoc, opts: &WriterOpts) -> LuaResult<String> {
    let c = Classic(l);
    let body = c.blocks(&doc.blocks)?;
    let variables: Context =
        opts.opts.variables.iter().map(|(k, v)| (k.as_str(), panoxide_template::Val::from(v))).collect();
    l.need(8)?;
    let top = l.top();
    l.get_global("Doc")?;
    l.push_str(&body);
    c.push_meta(&doc.meta)?;
    push_context(l, &variables)?;
    l.call_trace(3, 2)?;
    let text = force(peek_text(l, top + 1))?;
    let extra = if l.is_none_or_nil(top + 2) { None } else { Some(force(peek_context(l, top + 2))?) };
    l.set_top(top);
    let Some(t) = &opts.template else { return Ok(text) };
    let error = |e: LuaError| e.into_error(l);
    let mut ctx = panoxide_template::meta_context(
        &doc.meta,
        &mut |b| c.blocks(b).map(|s| panoxide_layout::literal(&s)).map_err(error),
        &mut |i| c.inlines(i).map(|s| panoxide_layout::literal(&s)).map_err(error),
    )?;
    ctx.define("body", panoxide_layout::literal(&text));
    for (k, v) in variables.0.into_iter().chain(extra.unwrap_or_default().0) {
        ctx.0.insert(k, v);
    }
    let width = (opts.opts.wrap == WrapOption::Auto).then_some(opts.opts.columns);
    Ok(t.compiled.render(&ctx).render(width))
}

pub fn write_classic(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "write_classic");
    let doc = a.req(1, "doc", peek_pandoc)?;
    let opts = a.opt(2, "writer_options", peek_writer_options)?.unwrap_or_else(default_writer_options);
    l.push_str(&render(l, &doc, &opts)?);
    Ok(1)
}
