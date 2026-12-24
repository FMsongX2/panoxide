//! Haddock documentation markup.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::uri::is_absolute_uri;
use panoxide_core::util::stringify;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::{blankline, cr, hang, literal, nest, nowrap, prefixed, space, vcat, vsep, Doc};
use panoxide_writer::{grid_table, list_markers};

/// Writes `haddock`.
pub fn write_haddock(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, notes: Vec::new() };
    let mut body = w.blocks(&doc.blocks, env)?;
    if !w.notes.is_empty() {
        body += blankline() + literal("#notes#") + blankline();
        let attrs = ListAttributes(1, ListNumberStyle::Decimal, ListNumberDelim::Period);
        let notes = Block::OrderedList(attrs, w.notes.clone());
        body += w.block(&notes, env)?;
    }
    standalone(doc, opts, env, &mut w, Writer::blocks, Writer::inlines, body, true)
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    notes: Vec<Vec<Block>>,
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let docs = bs.iter().map(|b| self.block(b, env)).collect::<Result<Vec<_>>>()?;
        Ok(vcat(docs))
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)? + cr(),
            Block::Para(i) => self.inlines(i, env)? + blankline(),
            Block::LineBlock(lines) => self.inlines(&joined_lines(lines), env)? + blankline(),
            Block::Div(_, bs) => self.blocks(bs, env)? + blankline(),
            Block::Figure(_, Caption(_, caption), bs) => {
                self.blocks(bs, env)? + cr() + self.blocks(caption, env)? + blankline()
            }
            Block::RawBlock(f, s) if f == "haddock" => literal(&format!("{s}\n")),
            Block::RawBlock(..) => Doc::Empty,
            Block::HorizontalRule => blankline() + literal(&"_".repeat(self.opts.columns)) + blankline(),
            Block::Header(level, Attr(id, ..), i) => {
                let anchor = if id.is_empty() { Doc::Empty } else { cr() + literal(&format!("#{id}#")) };
                let marker = "=".repeat((*level).max(0) as usize) + " ";
                literal(&marker) + nowrap(self.inlines(i, env)?) + anchor + blankline()
            }
            Block::CodeBlock(_, code) => prefixed("> ", literal(code)) + blankline(),
            Block::BlockQuote(bs) => self.blocks(bs, env)?,
            Block::Table(..) => {
                let t = b.as_table().unwrap();
                let caption = self.blocks(&t.caption.1, env)?;
                let caption = if caption.is_empty() { caption } else { blankline() + caption + blankline() };
                grid_table(self.opts, &t, true, &mut |bs| self.blocks(bs, env))? + caption + blankline()
            }
            Block::BulletList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.item("-   ", it, env)?);
                }
                self.join(items, out)
            }
            Block::OrderedList(ListAttributes(start, _, delim), items) => {
                let markers = list_markers(&ListAttributes(*start, ListNumberStyle::Decimal, *delim));
                let mut out = Vec::with_capacity(items.len());
                for (it, m) in items.iter().zip(markers) {
                    let marker = if m.len() < 3 { format!("{m:<4}") } else { m + " " };
                    out.push(self.item(&marker, it, env)?);
                }
                self.join(items, out)
            }
            Block::DefinitionList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (term, defs) in items {
                    let term = nowrap(self.inlines(term, env)?);
                    let end = if is_compact(defs) { cr() } else { blankline() };
                    let defs = defs
                        .iter()
                        .map(|d| Ok(nest(4, self.blocks(d, env)?) + end.clone()))
                        .collect::<Result<Vec<_>>>()?;
                    out.push(literal("[") + term + literal("]") + cr() + vcat(defs));
                }
                vcat(out) + blankline()
            }
        })
    }

    fn join(&self, items: &[Vec<Block>], docs: Vec<Doc>) -> Doc {
        (if is_compact(items) { vcat(docs) } else { vsep(docs) }) + blankline()
    }

    fn item(&mut self, marker: &str, item: &[Block], env: &mut Env) -> Result<Doc> {
        let text = self.blocks(item, env)?;
        let end = end_of(item);
        let text = if matches!(end, Doc::CarriageReturn) { text.chomp() } else { text };
        Ok(hang(4, literal(marker), text) + end)
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for i in inl {
            out += self.inline(i, env)?;
        }
        Ok(out)
    }

    fn wrapped(&mut self, open: &str, i: &[Inline], close: &str, env: &mut Env) -> Result<Doc> {
        Ok(literal(open) + self.inlines(i, env)? + literal(close))
    }

    fn inline(&mut self, i: &Inline, env: &mut Env) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => literal(&escape(s)),
            Inline::Emph(x) | Inline::Underline(x) => self.wrapped("/", x, "/", env)?,
            Inline::Strong(x) => self.wrapped("__", x, "__", env)?,
            Inline::Strikeout(x) => self.wrapped("~~", x, "~~", env)?,
            Inline::Superscript(x) | Inline::Subscript(x) | Inline::SmallCaps(x) | Inline::Cite(_, x) => {
                self.inlines(x, env)?
            }
            Inline::Quoted(QuoteType::SingleQuote, x) => self.wrapped("‘", x, "’", env)?,
            Inline::Quoted(QuoteType::DoubleQuote, x) => self.wrapped("“", x, "”", env)?,
            Inline::Span(Attr(id, ..), x) if x.is_empty() && !id.is_empty() => literal(&format!("#{id}#")),
            Inline::Span(_, x) => self.inlines(x, env)?,
            Inline::Code(_, s) => literal(&format!("@{}@", escape(s))),
            Inline::Space => space(),
            Inline::SoftBreak => soft_break_doc(self.opts),
            Inline::LineBreak => cr(),
            Inline::Math(MathType::InlineMath, s) => literal(&format!("\\({s}\\)")),
            Inline::Math(MathType::DisplayMath, s) => cr() + literal(&format!("\\[{s}\\]")) + cr(),
            Inline::RawInline(f, s) if f == "haddock" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(_, label, Target(src, _)) => {
                let auto = matches!(&label[..], [Inline::Str(s)] if s == src) && is_absolute_uri(src);
                let text = if auto { String::new() } else { format!(" {}", escape(&stringify(label))) };
                literal(&format!("<{src}{text}>"))
            }
            Inline::Image(_, alt, Target(src, _)) => literal(&format!("<<{src} {}>>", escape(&stringify(alt)))),
            Inline::Note(bs) => {
                self.notes.push(bs.clone());
                literal(&format!("<#notes [{}]>", self.notes.len()))
            }
        })
    }
}

/// Puts a backslash before characters that are special in Haddock.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\/'`\"@<".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
