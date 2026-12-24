//! State shared by all nested parsers of one document.

use crate::latex::Macros;
use panoxide_core::ast::{Attr, Block, Meta};
use panoxide_core::ext::Extension;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::{Error, ReaderOptions};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub struct LinkRef {
    pub url: String,
    pub title: String,
    pub attr: Attr,
}

/// Definitions that may be used before they appear. They are collected in a
/// first pass over the document and looked up in the second one.
#[derive(Debug, Default)]
pub struct Defs {
    /// Link reference definitions by normalized label.
    pub links: HashMap<String, LinkRef>,
    /// Labels of the defined footnotes.
    pub notes: HashSet<String>,
    /// Example list labels and their numbers.
    pub examples: HashMap<String, i64>,
    /// Identifiers of headings by normalized source text.
    pub headings: HashMap<String, String>,
    /// Automatic identifiers, before they are made unique, by source text.
    pub heading_ids: HashMap<String, String>,
}

pub struct State<'o> {
    pub opts: &'o ReaderOptions,
    /// Definitions found by the previous pass.
    pub known: Rc<Defs>,
    /// Definitions found by this pass.
    pub found: Defs,
    /// Whether this is the pass whose output is used.
    pub last_pass: bool,
    /// Contents of the footnotes defined so far.
    pub notes: HashMap<String, Vec<Block>>,
    pub used_notes: HashSet<String>,
    pub used_ids: UsedIdentifiers,
    /// Number of the most recent example list item.
    pub example_number: i64,
    /// Number of the most recent note or citation.
    pub note_number: i64,
    /// Inside a footnote or inline note.
    pub in_note: bool,
    /// Inside a footnote definition, whose number is not known yet.
    pub in_definition: bool,
    pub macros: Macros,
    /// Macro definitions are not to be recorded (in math).
    pub no_definitions: bool,
    /// Between `\makeatletter` and `\makeatother`.
    pub at_letter: bool,
    pub meta: Meta,
    pub blocks: Vec<Block>,
    /// Names of the input files and the lines where they start.
    pub sources: &'o [(String, usize)],
    /// Name of the source of a YAML value.
    pub chunk: Option<String>,
    pub warnings: Vec<String>,
    /// Warnings about repeated definitions, which come after the others.
    pub duplicates: Vec<String>,
    /// Labels and positions of the footnotes.
    pub note_positions: BTreeMap<String, String>,
    pub error: Option<Error>,
    /// Nesting depth of the current parser.
    pub depth: usize,
}

/// Nesting beyond this is treated as plain text, which bounds stack use.
pub const MAX_DEPTH: usize = 600;

impl<'o> State<'o> {
    pub fn new(opts: &'o ReaderOptions, known: Rc<Defs>, last_pass: bool) -> Self {
        State {
            opts,
            known,
            found: Defs::default(),
            last_pass,
            notes: HashMap::new(),
            used_notes: HashSet::new(),
            used_ids: UsedIdentifiers::new(),
            example_number: 0,
            note_number: 0,
            in_note: false,
            in_definition: false,
            macros: Macros::default(),
            no_definitions: false,
            at_letter: false,
            meta: Meta::new(),
            blocks: Vec::new(),
            sources: &[],
            chunk: None,
            warnings: Vec::new(),
            duplicates: Vec::new(),
            note_positions: BTreeMap::new(),
            error: None,
            depth: 0,
        }
    }

    pub fn has(&self, e: Extension) -> bool {
        self.opts.extensions.has(e)
    }

    /// The name of the input file with the given line of the whole text, and
    /// the line within it.
    pub fn source_of(&self, line: usize) -> (Option<String>, usize) {
        if let Some(c) = &self.chunk {
            return (Some(c.clone()), line);
        }
        let i = self.sources.partition_point(|s| s.1 <= line);
        match i.checked_sub(1).map(|i| &self.sources[i]) {
            Some((name, first)) => (Some(name.clone()), line - first + 1),
            None => (None, line),
        }
    }

    pub fn warn(&mut self, msg: impl Into<String>) {
        if self.last_pass {
            self.warnings.push(msg.into());
        }
    }
}

/// Normalizes a reference label: case-insensitive, whitespace collapsed.
pub fn normalize_label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&w.to_lowercase());
    }
    out
}
