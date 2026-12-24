//! `Pandoc:normalize()`: merges adjacent inlines and completes table rows.

use panoxide_core::ast::*;
use panoxide_core::builder;
use panoxide_core::walk::{walk_block, walk_doc, walk_inline, Visitor};

struct Normalizer;

impl Visitor for Normalizer {
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        for i in v.iter_mut() {
            walk_inline(self, i);
        }
        let mut out = Vec::with_capacity(v.len());
        for i in v.drain(..) {
            builder::push_inline(&mut out, i);
        }
        *v = out;
    }
    fn blocks(&mut self, v: &mut Vec<Block>) {
        for b in v.iter_mut() {
            walk_block(self, b);
        }
    }
    fn block(&mut self, b: &mut Block) {
        if let Block::Table(..) = b {
            if let Block::Table(a, c, s, h, bs, f) = std::mem::replace(b, Block::HorizontalRule) {
                *b = builder::table(a, c, s, h, bs, f);
            }
        }
    }
}

pub fn normalize(d: &mut Pandoc) {
    walk_doc(&mut Normalizer, d);
}
