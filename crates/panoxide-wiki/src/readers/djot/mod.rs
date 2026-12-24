//! Reads djot. The parser is a port of the djot library; this module turns its
//! syntax tree into pandoc's.

mod ast;
mod attributes;
mod blocks;
mod inlines;

use super::common::builder::{self, Inlines as Out};
use super::common::{source, with_deep_stack};
use ast::{Block as DBlock, Inline as DInline, Node, Pos, Target as DTarget};
use panoxide_core::ast::*;
use panoxide_core::{ext, Env, Error, Input, ReaderOptions, Result};

/// Reads `djot`.
pub fn read_djot(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts) + "\n";
    let sourcepos = opts.has(ext::SOURCEPOS);
    with_deep_stack(|| {
        let doc = blocks::parse_doc(&text, sourcepos)?;
        let mut c = Converter { doc: &doc, open_notes: Vec::new() };
        Ok(Pandoc::new(Meta::new(), c.blocks(&doc.blocks)?))
    })
}

struct Converter<'a> {
    doc: &'a ast::Doc,
    /// Footnotes being converted, to detect notes that contain themselves.
    open_notes: Vec<&'a str>,
}

fn add_pos(attr: &mut Attr, pos: Option<Pos>) {
    if let Some(Pos(l1, c1, l2, c2)) = pos {
        attr.2.insert(0, ("data-pos".into(), format!("{l1}:{c1}-{l2}:{c2}")));
    }
}

fn to_attr(a: &ast::Attr) -> Attr {
    let mut out = Attr::empty();
    for (k, v) in &a.0 {
        match k.as_str() {
            "id" => out.0 = v.clone(),
            "class" => out.1 = v.split_whitespace().map(str::to_string).collect(),
            _ => out.2.push((k.clone(), v.clone())),
        }
    }
    out
}

/// Attributes for an element that has none of its own and needs a wrapper.
fn wrapper(mut attr: Attr) -> Option<Attr> {
    if attr.is_empty() {
        return None;
    }
    if !attr.2.iter().any(|(k, _)| k == "wrapper") {
        attr.2.insert(0, ("wrapper".into(), "1".into()));
    }
    Some(attr)
}

fn with_class(mut attr: Attr, class: &str) -> Attr {
    attr.1.push(class.to_string());
    attr
}

fn tighten(v: &mut [Block]) {
    for b in v {
        if let Block::Para(x) = b {
            *b = Block::Plain(std::mem::take(x));
        }
    }
}

impl<'a> Converter<'a> {
    fn inlines(&mut self, ils: &'a ast::Inlines) -> Result<Vec<Inline>> {
        let mut out = Out::new();
        for n in &ils.0 {
            self.inline(n, &mut out)?;
        }
        Ok(out.0)
    }

    fn inline(&mut self, n: &'a Node<DInline>, out: &mut Out) -> Result<()> {
        let mut attr = to_attr(&n.attr);
        add_pos(&mut attr, n.pos);
        let x = match &n.x {
            DInline::Str(s) => {
                match wrapper(attr) {
                    None => out.push_text(s),
                    Some(attr) => {
                        for x in Out::text(s).0 {
                            out.push(Inline::Span(attr.clone(), vec![x]));
                        }
                    }
                }
                return Ok(());
            }
            DInline::Emph(v) => Inline::Emph(self.inlines(v)?),
            DInline::Strong(v) => Inline::Strong(self.inlines(v)?),
            DInline::Superscript(v) => Inline::Superscript(self.inlines(v)?),
            DInline::Subscript(v) => Inline::Subscript(self.inlines(v)?),
            DInline::Highlight(v) => return self.span(attr, "mark", v, out),
            DInline::Insert(v) => return self.span(attr, "inserted", v, out),
            DInline::Delete(v) => return self.span(attr, "deleted", v, out),
            DInline::Span(v) => {
                out.push(Inline::Span(attr, self.inlines(v)?));
                return Ok(());
            }
            DInline::Verbatim(s) => {
                out.push(Inline::Code(attr, s.clone()));
                return Ok(());
            }
            DInline::Symbol(s) => {
                let content = match panoxide_core::emoji::from_alias(s) {
                    Some(emoji) => {
                        attr = with_class(attr, "emoji");
                        attr.2.push(("data-emoji".into(), s.clone()));
                        emoji
                    }
                    None => {
                        attr = with_class(attr, "symbol");
                        s.as_str()
                    }
                };
                out.push(Inline::Span(attr, vec![Inline::Str(content.to_string())]));
                return Ok(());
            }
            DInline::Math(display, s) => {
                Inline::Math(if *display { MathType::DisplayMath } else { MathType::InlineMath }, s.clone())
            }
            DInline::Link(v, t) => {
                let (url, attr) = self.target(t, attr);
                out.push(Inline::Link(attr, self.inlines(v)?, Target(url, String::new())));
                return Ok(());
            }
            DInline::Image(v, t) => {
                let (url, attr) = self.target(t, attr);
                out.push(Inline::Image(attr, self.inlines(v)?, Target(url, String::new())));
                return Ok(());
            }
            DInline::UrlLink(s) => {
                let label = vec![Inline::Str(s.clone())];
                out.push(Inline::Link(with_class(attr, "uri"), label, Target(s.clone(), String::new())));
                return Ok(());
            }
            DInline::EmailLink(s) => {
                let label = vec![Inline::Str(s.clone())];
                out.push(Inline::Link(with_class(attr, "email"), label, Target(format!("mailto:{s}"), String::new())));
                return Ok(());
            }
            DInline::FootnoteReference(label) => {
                let Some((key, blocks)) = self.doc.footnotes.get_key_value(&ast::normalize_label(label)) else {
                    return Ok(());
                };
                if self.open_notes.contains(&key.as_str()) {
                    return Err(Error::not_implemented("djot footnotes that refer to themselves"));
                }
                self.open_notes.push(key);
                let content = self.blocks(blocks)?;
                self.open_notes.pop();
                Inline::Note(content)
            }
            DInline::RawInline(f, s) => Inline::RawInline(f.clone(), s.clone()),
            DInline::NonBreakingSpace => Inline::Str("\u{a0}".into()),
            DInline::DoubleQuoted(v) => Inline::Quoted(QuoteType::DoubleQuote, self.inlines(v)?),
            DInline::SingleQuoted(v) => Inline::Quoted(QuoteType::SingleQuote, self.inlines(v)?),
            DInline::SoftBreak => Inline::SoftBreak,
            DInline::HardBreak => Inline::LineBreak,
        };
        out.push(match wrapper(attr) {
            Some(attr) => Inline::Span(attr, vec![x]),
            None => x,
        });
        Ok(())
    }

    fn span(&mut self, attr: Attr, class: &str, v: &'a ast::Inlines, out: &mut Out) -> Result<()> {
        out.push(Inline::Span(with_class(attr, class), self.inlines(v)?));
        Ok(())
    }

    fn target(&self, t: &DTarget, attr: Attr) -> (String, Attr) {
        let label = match t {
            DTarget::Direct(url) => return (url.clone(), attr),
            DTarget::Reference(label) => label,
        };
        let label = ast::normalize_label(label);
        match self.doc.references.get(&label).or_else(|| self.doc.auto_references.get(&label)) {
            None => (String::new(), attr),
            Some((url, a)) => {
                let (a, mut attr) = (to_attr(a), attr);
                if attr.0.is_empty() {
                    attr.0 = a.0;
                }
                attr.1.extend(a.1);
                if attr.2.first().is_some_and(|(k, _)| k == "data-pos") {
                    attr.2.rotate_left(1);
                }
                attr.2.retain(|(k, _)| a.2.iter().all(|(k2, _)| k2 != k));
                attr.2.extend(a.2);
                (url.clone(), attr)
            }
        }
    }

    fn blocks(&mut self, bs: &'a ast::Blocks) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        for n in bs {
            let b = self.block(n)?;
            out.push(b);
        }
        Ok(out)
    }

    fn item(&mut self, bs: &'a ast::Blocks, tight: bool) -> Result<Vec<Block>> {
        let mut v = self.blocks(bs)?;
        if tight {
            tighten(&mut v);
        }
        Ok(v)
    }

    fn block(&mut self, n: &'a Node<DBlock>) -> Result<Block> {
        let mut attr = to_attr(&n.attr);
        add_pos(&mut attr, n.pos);
        let x = match &n.x {
            DBlock::Para(v) => Block::Para(self.inlines(v)?),
            DBlock::Section(v) => {
                if !attr.1.iter().any(|c| c == "section") {
                    attr.1.push("section".into());
                }
                return Ok(Block::Div(attr, self.blocks(v)?));
            }
            DBlock::Heading(level, v) => return Ok(Block::Header(*level as i64, attr, self.inlines(v)?)),
            DBlock::BlockQuote(v) => Block::BlockQuote(self.blocks(v)?),
            DBlock::CodeBlock(lang, s) => {
                if !lang.is_empty() {
                    attr.1.push(lang.clone());
                }
                return Ok(Block::CodeBlock(attr, s.clone()));
            }
            DBlock::Div(v) => return Ok(Block::Div(attr, self.blocks(v)?)),
            DBlock::OrderedList(a, tight, items) => {
                let style = match a.style {
                    ast::ListStyle::Decimal => ListNumberStyle::Decimal,
                    ast::ListStyle::LetterUpper => ListNumberStyle::UpperAlpha,
                    ast::ListStyle::LetterLower => ListNumberStyle::LowerAlpha,
                    ast::ListStyle::RomanUpper => ListNumberStyle::UpperRoman,
                    ast::ListStyle::RomanLower => ListNumberStyle::LowerRoman,
                };
                let delim = match a.delim {
                    ast::ListDelim::RightPeriod => ListNumberDelim::Period,
                    ast::ListDelim::RightParen => ListNumberDelim::OneParen,
                    ast::ListDelim::LeftRightParen => ListNumberDelim::TwoParens,
                };
                let items = items.iter().map(|i| self.item(i, *tight)).collect::<Result<_>>()?;
                Block::OrderedList(ListAttributes(a.start, style, delim), items)
            }
            DBlock::BulletList(tight, items) => {
                Block::BulletList(items.iter().map(|i| self.item(i, *tight)).collect::<Result<_>>()?)
            }
            DBlock::TaskList(tight, items) => {
                let mut out = Vec::new();
                for (done, item) in items {
                    let mut v = self.blocks(item)?;
                    let mark = Inline::Str(if *done { "[X]" } else { "[ ]" }.into());
                    if let Some(Block::Para(x)) = v.first_mut() {
                        x.splice(0..0, [mark, Inline::Space]);
                    } else {
                        v.insert(0, Block::Para(vec![mark]));
                    }
                    if *tight {
                        tighten(&mut v);
                    }
                    out.push(v);
                }
                Block::BulletList(out)
            }
            DBlock::DefinitionList(tight, items) => {
                let mut out = Vec::new();
                for (term, def) in items {
                    out.push((self.inlines(term)?, vec![self.item(def, *tight)?]));
                }
                Block::DefinitionList(out)
            }
            DBlock::ThematicBreak => Block::HorizontalRule,
            DBlock::Table(caption, rows) => return self.table(attr, caption.as_ref(), rows),
            DBlock::RawBlock(f, s) => Block::RawBlock(f.clone(), s.clone()),
        };
        Ok(match wrapper(attr) {
            Some(attr) => Block::Div(attr, vec![x]),
            None => x,
        })
    }

    fn table(&mut self, attr: Attr, caption: Option<&'a ast::Blocks>, rows: &'a [Vec<ast::Cell>]) -> Result<Block> {
        let align = |a: ast::Align| match a {
            ast::Align::Left => Alignment::AlignLeft,
            ast::Align::Right => Alignment::AlignRight,
            ast::Align::Center => Alignment::AlignCenter,
            ast::Align::Default => Alignment::AlignDefault,
        };
        let caption = match caption {
            Some(bs) => self.item(bs, true)?,
            None => Vec::new(),
        };
        let tight = caption.iter().all(|b| matches!(b, Block::Plain(_)));
        let specs = rows
            .first()
            .map_or(Vec::new(), |r| r.iter().map(|c| ColSpec(align(c.align), ColWidth::ColWidthDefault)).collect());
        let mut converted = Vec::new();
        for r in rows {
            let mut cells = Vec::new();
            for c in r {
                let mut content = vec![Block::Para(self.inlines(&c.content)?)];
                if tight {
                    tighten(&mut content);
                }
                cells.push(builder::cell(align(c.align), 1, 1, content));
            }
            converted.push((r.first().is_some_and(|c| c.head), builder::row(cells)));
        }
        let mut rest = converted.into_iter().peekable();
        let head = rest.next_if(|(h, _)| *h).map_or_else(|| builder::row(Vec::new()), |(_, r)| r);
        let mut bodies: Vec<TableBody> = Vec::new();
        for (h, r) in rest {
            match bodies.last_mut() {
                Some(b) if !h => b.3.push(r),
                Some(b) if b.3.is_empty() => b.2.push(r),
                _ => bodies.push(if h {
                    TableBody(Attr::empty(), 0, vec![r], Vec::new())
                } else {
                    TableBody(Attr::empty(), 0, Vec::new(), vec![r])
                }),
            }
        }
        Ok(Block::Table(
            attr,
            Caption(None, caption),
            specs,
            TableHead(Attr::empty(), vec![head]),
            bodies,
            TableFoot(Attr::empty(), Vec::new()),
        ))
    }
}
