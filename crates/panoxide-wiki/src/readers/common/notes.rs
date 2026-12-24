//! Notes that are defined apart from the places that refer to them.

use super::builder::Inlines;
use panoxide_core::ast::*;
use panoxide_core::walk::{walk_block, walk_doc, walk_inline, Visitor};
use std::collections::HashMap;

/// Marks a reference to a note until all notes have been read.
const FORMAT: &str = "wiki-note";

/// A reference to the note `marker`, to be replaced by [`resolve`].
pub fn reference(marker: &str) -> Inline {
    Inline::RawInline(FORMAT.into(), marker.to_string())
}

/// The marker if `i` was made by [`reference`].
pub fn marker(i: &Inline) -> Option<&String> {
    match i {
        Inline::RawInline(f, m) if f == FORMAT => Some(m),
        _ => None,
    }
}

/// Replaces references by the contents of the notes. Within a note its own
/// marker becomes text.
pub fn resolve(doc: &mut Pandoc, notes: &HashMap<&str, Vec<Block>>) {
    walk_doc(&mut Resolver { notes, open: Vec::new() }, doc);
}

struct Resolver<'a> {
    notes: &'a HashMap<&'a str, Vec<Block>>,
    /// Notes being inserted.
    open: Vec<String>,
}

impl Visitor for Resolver<'_> {
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        v.iter_mut().for_each(|i| walk_inline(self, i));
        if v.iter().all(|i| marker(i).is_none()) {
            return;
        }
        let mut out = Inlines::new();
        for i in std::mem::take(v) {
            let Some(m) = marker(&i) else {
                out.push(i);
                continue;
            };
            if self.open.contains(m) {
                out.push_str(m);
                continue;
            }
            let mut blocks = self.notes.get(m.as_str()).cloned().unwrap_or_default();
            self.open.push(m.clone());
            blocks.iter_mut().for_each(|b| walk_block(self, b));
            self.open.pop();
            out.push(Inline::Note(blocks));
        }
        *v = out.0;
    }
}
