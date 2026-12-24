//! Bottom-up traversal of the AST, like pandoc-types' `walk`.

use panoxide_ast::*;

/// A mutable visitor. Override `inline`/`block` to transform nodes after
/// their children have been visited; override `inlines`/`blocks` to work on
/// whole lists.
pub trait Visitor {
    fn inline(&mut self, _i: &mut Inline) {}
    fn block(&mut self, _b: &mut Block) {}
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        for i in v.iter_mut() {
            walk_inline(self, i);
        }
    }
    fn blocks(&mut self, v: &mut Vec<Block>) {
        for b in v.iter_mut() {
            walk_block(self, b);
        }
    }
}

pub fn walk_doc<V: Visitor + ?Sized>(v: &mut V, doc: &mut Pandoc) {
    for val in doc.meta.values_mut() {
        walk_meta(v, val);
    }
    v.blocks(&mut doc.blocks);
}

pub fn walk_meta<V: Visitor + ?Sized>(v: &mut V, m: &mut MetaValue) {
    match m {
        MetaValue::MetaMap(map) => map.values_mut().for_each(|x| walk_meta(v, x)),
        MetaValue::MetaList(l) => l.iter_mut().for_each(|x| walk_meta(v, x)),
        MetaValue::MetaInlines(i) => v.inlines(i),
        MetaValue::MetaBlocks(b) => v.blocks(b),
        MetaValue::MetaBool(_) | MetaValue::MetaString(_) => {}
    }
}

fn walk_caption<V: Visitor + ?Sized>(v: &mut V, c: &mut Caption) {
    if let Some(s) = &mut c.0 {
        v.inlines(s);
    }
    v.blocks(&mut c.1);
}

fn walk_rows<V: Visitor + ?Sized>(v: &mut V, rows: &mut [Row]) {
    for Row(_, cells) in rows {
        for Cell(_, _, _, _, bs) in cells {
            v.blocks(bs);
        }
    }
}

pub fn walk_block<V: Visitor + ?Sized>(v: &mut V, b: &mut Block) {
    match b {
        Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => v.inlines(i),
        Block::LineBlock(ls) => ls.iter_mut().for_each(|l| v.inlines(l)),
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        Block::BlockQuote(bs) | Block::Div(_, bs) => v.blocks(bs),
        Block::OrderedList(_, items) | Block::BulletList(items) => {
            items.iter_mut().for_each(|it| v.blocks(it))
        }
        Block::DefinitionList(items) => {
            for (t, ds) in items {
                v.inlines(t);
                ds.iter_mut().for_each(|d| v.blocks(d));
            }
        }
        Block::Table(_, cap, _, TableHead(_, hrows), bodies, TableFoot(_, frows)) => {
            walk_caption(v, cap);
            walk_rows(v, hrows);
            for TableBody(_, _, h, r) in bodies {
                walk_rows(v, h);
                walk_rows(v, r);
            }
            walk_rows(v, frows);
        }
        Block::Figure(_, cap, bs) => {
            walk_caption(v, cap);
            v.blocks(bs);
        }
    }
    v.block(b);
}

pub fn walk_inline<V: Visitor + ?Sized>(v: &mut V, i: &mut Inline) {
    match i {
        Inline::Emph(x)
        | Inline::Underline(x)
        | Inline::Strong(x)
        | Inline::Strikeout(x)
        | Inline::Superscript(x)
        | Inline::Subscript(x)
        | Inline::SmallCaps(x)
        | Inline::Quoted(_, x)
        | Inline::Link(_, x, _)
        | Inline::Image(_, x, _)
        | Inline::Span(_, x) => v.inlines(x),
        Inline::Cite(cs, x) => {
            for c in cs {
                v.inlines(&mut c.prefix);
                v.inlines(&mut c.suffix);
            }
            v.inlines(x);
        }
        Inline::Note(bs) => v.blocks(bs),
        Inline::Str(_)
        | Inline::Code(..)
        | Inline::Space
        | Inline::SoftBreak
        | Inline::LineBreak
        | Inline::Math(..)
        | Inline::RawInline(..) => {}
    }
    v.inline(i);
}

/// Calls `f` on every inline, bottom-up.
pub fn map_inlines(doc: &mut Pandoc, f: impl FnMut(&mut Inline)) {
    struct F<G>(G);
    impl<G: FnMut(&mut Inline)> Visitor for F<G> {
        fn inline(&mut self, i: &mut Inline) {
            (self.0)(i)
        }
    }
    walk_doc(&mut F(f), doc);
}

/// Calls `f` on every block, bottom-up.
pub fn map_blocks(doc: &mut Pandoc, f: impl FnMut(&mut Block)) {
    struct F<G>(G);
    impl<G: FnMut(&mut Block)> Visitor for F<G> {
        fn block(&mut self, b: &mut Block) {
            (self.0)(b)
        }
    }
    walk_doc(&mut F(f), doc);
}
