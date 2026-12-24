//! Searches in the document tree.

use panoxide_core::ast::*;

#[derive(Clone, Copy)]
pub enum Node<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
}

/// Whether `f` holds for any node, visited in document order until it does.
pub fn any_block<'a>(bs: &'a [Block], f: &mut dyn FnMut(Node<'a>) -> bool) -> bool {
    bs.iter().any(|b| f(Node::Block(b)) || in_block(b, f))
}

pub fn any_inline<'a>(v: &'a [Inline], f: &mut dyn FnMut(Node<'a>) -> bool) -> bool {
    v.iter().any(|i| {
        f(Node::Inline(i))
            || match i {
                Inline::Emph(v)
                | Inline::Underline(v)
                | Inline::Strong(v)
                | Inline::Strikeout(v)
                | Inline::Superscript(v)
                | Inline::Subscript(v)
                | Inline::SmallCaps(v)
                | Inline::Quoted(_, v)
                | Inline::Link(_, v, _)
                | Inline::Image(_, v, _)
                | Inline::Span(_, v) => any_inline(v, f),
                Inline::Cite(cs, v) => {
                    cs.iter().any(|c| any_inline(&c.prefix, f) || any_inline(&c.suffix, f)) || any_inline(v, f)
                }
                Inline::Note(bs) => any_block(bs, f),
                _ => false,
            }
    })
}

fn in_block<'a>(b: &'a Block, f: &mut dyn FnMut(Node<'a>) -> bool) -> bool {
    match b {
        Block::Plain(v) | Block::Para(v) | Block::Header(_, _, v) => any_inline(v, f),
        Block::LineBlock(ls) => ls.iter().any(|l| any_inline(l, f)),
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => false,
        Block::BlockQuote(bs) | Block::Div(_, bs) => any_block(bs, f),
        Block::OrderedList(_, items) | Block::BulletList(items) => items.iter().any(|i| any_block(i, f)),
        Block::DefinitionList(items) => {
            items.iter().any(|(t, ds)| any_inline(t, f) || ds.iter().any(|d| any_block(d, f)))
        }
        Block::Figure(_, c, bs) => in_caption(c, f) || any_block(bs, f),
        Block::Table(_, c, _, head, bodies, foot) => {
            in_caption(c, f)
                || in_rows(&head.1, f)
                || bodies.iter().any(|b| in_rows(&b.2, f) || in_rows(&b.3, f))
                || in_rows(&foot.1, f)
        }
    }
}

fn in_caption<'a>(Caption(short, long): &'a Caption, f: &mut dyn FnMut(Node<'a>) -> bool) -> bool {
    short.as_ref().is_some_and(|s| any_inline(s, f)) || any_block(long, f)
}

fn in_rows<'a>(rows: &'a [Row], f: &mut dyn FnMut(Node<'a>) -> bool) -> bool {
    rows.iter().flat_map(|r| &r.1).any(|c| any_block(&c.4, f))
}
