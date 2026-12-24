//! State of the writers and assembly of the output document.

use crate::references::References;
use panoxide_core::ast::{Attr, Block, Inline, Pandoc, Target};
use panoxide_core::ext::*;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::util::{auto_identifier, gfm_identifier};
use panoxide_core::{Env, Extension, Output, ReferenceLocation, Result, WriterOptions};
use panoxide_layout::{blankline, Doc};
use panoxide_template::finish;
use std::rc::Rc;

/// Families of formats that differ in more than their extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Markdown,
    Commonmark,
    Markua,
    Plain,
}

pub struct Note {
    pub blocks: Vec<Block>,
    /// State of the writer at the note's mark.
    pub uppercase: bool,
    pub in_heading: bool,
}

pub struct Writer<'a> {
    pub opts: &'a WriterOptions,
    pub env: &'a mut Env,
    pub variant: Variant,
    /// Notes whose text is still to be written, and the number of those written.
    pub notes: Vec<Rc<Note>>,
    pub notes_written: usize,
    /// Number of notes around the current block.
    note_depth: usize,
    pub references: References,
    /// Inside a link that something follows which would continue a shortcut reference.
    pub full_references: bool,
    /// Identifiers that a reader would generate for the headings so far.
    pub identifiers: UsedIdentifiers,
    /// Number of fenced divs written.
    pub divs: usize,
    /// Inside a list at any depth, where `Plain` is not a paragraph of its own.
    pub in_list: bool,
    pub in_heading: bool,
    /// At the start of a list item that may be a task.
    pub task: bool,
    /// Write letters in uppercase, for small capitals.
    pub uppercase: bool,
    /// Escape spaces, as superscripts and subscripts require.
    pub escape_spaces: bool,
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, variant: Variant) -> Result<Output> {
    let mut w = Writer {
        opts,
        env,
        variant,
        notes: Vec::new(),
        notes_written: 0,
        note_depth: 0,
        references: References::default(),
        full_references: false,
        identifiers: UsedIdentifiers::new(),
        divs: 0,
        in_list: false,
        in_heading: false,
        task: false,
        uppercase: false,
        escape_spaces: false,
    };
    let context = w.metadata(&doc.meta, &doc.blocks)?;
    let blocks = match doc.blocks.split_last() {
        // A bibliography at the end is generated again from the citations.
        Some((Block::Div(attr, _), rest)) if attr.0 == "refs" && w.has(CITATIONS) => rest,
        _ => &doc.blocks[..],
    };
    let body = w.body(blocks)?;
    let end = w.pending()?;
    finish(opts, env, body + end, context)
}

impl Writer<'_> {
    pub fn has(&self, e: Extension) -> bool {
        self.opts.extensions.has(e)
    }

    pub fn plain(&self) -> bool {
        self.variant == Variant::Plain
    }

    /// Whether raw HTML can stand for what the format cannot express.
    pub fn raw_html(&self) -> bool {
        self.has(RAW_HTML) && !matches!(self.variant, Variant::Plain | Variant::Markua)
    }

    /// Blocks of the document or of a note, with notes and link definitions in between.
    pub fn body(&mut self, blocks: &[Block]) -> Result<Doc> {
        match self.opts.reference_location {
            ReferenceLocation::EndOfBlock if self.note_depth == 0 => {
                let mut out = Doc::Empty;
                for i in 0..blocks.len() {
                    out += self.block_at(blocks, i)?;
                    out += self.pending()?;
                    out += self.separator(blocks, i);
                }
                Ok(out)
            }
            ReferenceLocation::EndOfSection if self.note_depth < 2 => {
                let mut out = Doc::Empty;
                for (i, b) in blocks.iter().enumerate() {
                    if matches!(b, Block::Header(..)) {
                        out += self.pending()?;
                    }
                    out += self.block_at(blocks, i)?;
                    out += self.separator(blocks, i);
                }
                Ok(out)
            }
            _ => self.blocks(blocks),
        }
    }

    /// Notes and link definitions collected since the last call.
    fn pending(&mut self) -> Result<Doc> {
        let mut out = Doc::Empty;
        if !self.notes.is_empty() {
            let notes = self.notes.clone();
            let first = self.notes_written + 1;
            self.note_depth += 1;
            for (i, note) in notes.iter().enumerate() {
                out += self.note(first + i, note)? + blankline();
            }
            self.note_depth -= 1;
            self.notes_written = first - 1 + notes.len();
            // Notes inside of notes get numbers, but their text is not written.
            self.notes.clear();
        }
        if !self.references.pending.is_empty() {
            out += self.link_definitions()? + blankline();
        }
        Ok(if out.is_empty() { out } else { blankline() + out })
    }

    /// The identifier a reader would give to a heading, if it generates any.
    pub fn generated_identifier(&mut self, title: &[Inline]) -> Option<String> {
        let ascii = self.has(ASCII_IDENTIFIERS);
        let id = if self.has(GFM_AUTO_IDENTIFIERS) {
            Some(gfm_identifier(title, ascii)).filter(|id| !id.is_empty()).unwrap_or_else(|| "section".into())
        } else if self.has(AUTO_IDENTIFIERS) {
            auto_identifier(title, ascii)
        } else {
            return None;
        };
        Some(self.identifiers.unique(&id))
    }

    /// Renders with the HTML writer.
    pub fn html(&mut self, blocks: Vec<Block>) -> Result<String> {
        let opts = WriterOptions {
            template: None,
            format: "html".into(),
            extensions: panoxide_core::ext::default_extensions("html"),
            setext_headers: false,
            ..self.opts.clone()
        };
        let doc = Pandoc::new(Default::default(), blocks);
        Ok(match panoxide_html::write_html(&doc, &opts, self.env)? {
            Output::Text(s) => s.trim_end_matches('\n').to_string(),
            Output::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
        })
    }
}

/// A link with nothing but a class that readers add to bare addresses.
pub fn is_plain_link(Attr(id, classes, kvs): &Attr) -> bool {
    id.is_empty()
        && kvs.is_empty()
        && matches!(classes.as_slice(), [] | [_])
        && classes.iter().all(|c| c == "uri" || c == "email")
}

/// Text of a link that consists of its address alone.
pub fn bare_address<'t>(text: &[Inline], Target(url, _): &'t Target) -> Option<&'t str> {
    let [Inline::Str(s)] = text else { return None };
    let address = url.strip_prefix("mailto:").unwrap_or(url);
    (s == address && (address.len() < url.len() || panoxide_core::uri::is_absolute_uri(url))).then_some(address)
}
