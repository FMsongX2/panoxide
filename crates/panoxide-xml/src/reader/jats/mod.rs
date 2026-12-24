//! Reader for JATS articles and BITS books.

mod blocks;
mod inlines;
mod metadata;
mod references;

use panoxide_core::ast::*;
use panoxide_core::xml::{parse_nodes, Element};
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use std::collections::{HashMap, HashSet};

/// Reads `jats`.
pub fn read_jats(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let nodes = parse_nodes(&input.text(), opts, false)?;
    let mut reader = Reader { collecting: true, resolve_notes: true, ..Reader::default() };
    let mut blocks = reader.blocks(&nodes);
    if reader.late_notes {
        let notes = std::mem::take(&mut reader.notes);
        reader = Reader { notes, resolve_notes: true, ..Reader::default() };
        blocks = reader.blocks(&nodes);
    }
    if reader.bad_level {
        return Err(Error::Other(1, "pandoc: Prelude.read: no parse".to_string()));
    }
    Ok(Pandoc::new(reader.meta, blocks))
}

/// Reads `bits`, which JATS includes.
pub fn read_bits(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read_jats(input, opts, env)
}

#[derive(Default)]
struct Reader<'a> {
    /// Footnotes in the groups that were read, by identifier.
    notes: HashMap<&'a str, Vec<Block>>,
    /// Whether notes are still being collected. Groups count where they are
    /// read as blocks, so it takes reading the document to find them all.
    collecting: bool,
    /// Identifiers of notes looked up so far.
    wanted_notes: HashSet<&'a str>,
    /// Whether a note was collected after it had been looked up.
    late_notes: bool,
    /// Whether references to notes are replaced by the notes.
    resolve_notes: bool,
    /// Nesting depth of sections.
    level: i64,
    /// Whether a book has begun, whose sections are one level deeper.
    in_book: bool,
    /// Whether captions belong to the figure being read.
    in_figure: bool,
    /// Whether the next level of quotation uses single quotes.
    single_quotes: bool,
    /// Whether a `display-as` attribute was not a number.
    bad_level: bool,
    meta: Meta,
}

impl<'a> Reader<'a> {
    fn collect_notes(&mut self, group: &'a Element) {
        if !self.collecting {
            return;
        }
        for note in group.children("fn") {
            let id = note.attr_or_empty("id");
            self.late_notes |= self.wanted_notes.contains(id);
            // References in notes are not resolved, so that notes cannot nest.
            let resolve_notes = std::mem::replace(&mut self.resolve_notes, false);
            let body = self.blocks(&note.nodes);
            self.resolve_notes = resolve_notes;
            self.notes.insert(id, body);
        }
    }
}

/// The identifier of a reference; pandoc's writer puts `ref-` in front.
fn reference_id(id: &str) -> String {
    id.strip_prefix("ref-").unwrap_or(id).to_string()
}

fn id_attr(e: &Element) -> Attr {
    Attr(e.attr_or_empty("id").to_string(), Vec::new(), Vec::new())
}
