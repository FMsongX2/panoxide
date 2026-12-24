//! Final pass over the document: puts footnotes in place.

use crate::link::{NOTE_NUM_PLACEHOLDER, NOTE_PLACEHOLDER};
use crate::state::State;
use panoxide_core::ast::*;
use panoxide_core::walk::{walk_doc, walk_inline, Visitor};
use std::collections::HashMap;

/// Builds the document from the parsed blocks and metadata.
pub fn document(st: &mut State) -> Pandoc {
    let mut doc = Pandoc::new(std::mem::take(&mut st.meta), std::mem::take(&mut st.blocks));
    walk_doc(&mut Notes(&st.notes), &mut doc);
    doc
}

/// All warnings, in the order pandoc gives them.
pub fn warnings(st: State) -> Vec<String> {
    let mut out = st.warnings;
    for (label, at) in &st.note_positions {
        if !st.used_notes.contains(label) {
            out.push(format!("Note with key '{label}' defined at {at} but not used."));
        }
    }
    out.extend(st.duplicates);
    out
}

struct Notes<'a>(&'a HashMap<String, Vec<Block>>);

impl Visitor for Notes<'_> {
    fn inline(&mut self, i: &mut Inline) {
        let Inline::Note(blocks) = i else { return };
        let [Block::RawBlock(format, label)] = blocks.as_slice() else { return };
        let Some(number) = format.strip_prefix(NOTE_PLACEHOLDER).and_then(|n| n.parse().ok()) else { return };
        *blocks = self.0.get(label).cloned().unwrap_or_default();
        let mut cites = CiteNumbers(number);
        cites.blocks(blocks);
    }
}

/// Sets the note number of the citations in a footnote.
struct CiteNumbers(i64);

impl Visitor for CiteNumbers {
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        for i in v {
            walk_inline(self, i);
        }
    }
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Cite(cites, _) = i {
            for c in cites.iter_mut().filter(|c| c.note_num == NOTE_NUM_PLACEHOLDER) {
                c.note_num = self.0;
            }
        }
    }
}
