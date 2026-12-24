//! Pieces of inline content before links and emphasis are resolved, ported
//! from commonmark 0.3.1, `Commonmark.Inlines`. Copyright John MacFarlane (c)
//! 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::attributes::{add_to_inlines, Attributes};
use crate::inlines::Context;
use crate::syntax::Syntax;
use crate::tokens::{Pos, Tok, Ty};
use panoxide_core::ast::{Inline, QuoteType};
use panoxide_core::builder::append_inlines;
use std::fmt::Write;

/// Everything that handles the AST recurses into nested inlines, so their
/// depth is limited.
pub const MAX_DEPTH: usize = 5000;

#[derive(Debug)]
pub enum ChunkKind {
    /// A run of delimiter characters.
    Delim {
        ch: char,
        can_open: bool,
        can_close: bool,
        len: usize,
    },
    Parsed(Vec<Inline>),
    /// Attributes for the preceding chunk.
    Attributes(Attributes),
}

/// A chunk covers the tokens `start..end`. `pos` is the token where it
/// started before parts of it were used up as delimiters.
#[derive(Debug)]
pub struct Chunk {
    pub kind: ChunkKind,
    pub pos: usize,
    pub start: usize,
    pub end: usize,
    /// How deeply formatting and links are nested in the chunk.
    pub depth: usize,
}

type Wrap = fn(Vec<Inline>) -> Inline;

/// How a delimiter character formats the text between two runs of it.
#[derive(Debug, Clone, Copy)]
pub struct Format {
    pub intraword: bool,
    pub ignore_punctuation: bool,
    pub single: Option<Wrap>,
    pub double: Option<Wrap>,
    pub unmatched: char,
}

impl Syntax {
    pub fn format(&self, ch: char) -> Option<Format> {
        let format = |intraword, ignore_punctuation, single, double, unmatched| {
            Some(Format { intraword, ignore_punctuation, single, double, unmatched })
        };
        match ch {
            '*' => format(true, false, Some(Inline::Emph as Wrap), Some(Inline::Strong as Wrap), ch),
            '_' => format(false, false, Some(Inline::Emph as Wrap), Some(Inline::Strong as Wrap), ch),
            '~' if self.strikeout || self.subscript => format(
                true,
                true,
                self.subscript.then_some(Inline::Subscript as Wrap),
                self.strikeout.then_some(Inline::Strikeout as Wrap),
                ch,
            ),
            '^' if self.superscript => format(true, true, Some(Inline::Superscript as Wrap), None, ch),
            '\'' if self.smart => {
                format(false, false, Some((|x| Inline::Quoted(QuoteType::SingleQuote, x)) as Wrap), None, '’')
            }
            '"' if self.smart => {
                format(false, false, Some((|x| Inline::Quoted(QuoteType::DoubleQuote, x)) as Wrap), None, '“')
            }
            _ => None,
        }
    }

    pub fn is_delimiter(&self, ch: char) -> bool {
        matches!(ch, '[' | ']' | ')' | '!') || self.format(ch).is_some()
    }
}

/// Concatenates chunks; delimiters left over become text.
pub fn un_chunk(ctx: Context, toks: &[Tok], chunks: Vec<Chunk>) -> Vec<Inline> {
    let (syn, names) = (ctx.syn, ctx.names);
    if chunks.iter().any(|c| c.depth > MAX_DEPTH) {
        ctx.too_deep.set(true);
        return Vec::new();
    }
    let mut out = Vec::new();
    // Chunk whose attributes, if any, come next.
    let mut held: Vec<Inline> = Vec::new();
    for chunk in chunks {
        match chunk.kind {
            ChunkKind::Attributes(attrs) => add_to_inlines(&attrs, &mut held),
            ChunkKind::Parsed(inlines) => append_inlines(&mut out, std::mem::replace(&mut held, inlines)),
            ChunkKind::Delim { ch, .. } => {
                let ch = syn.format(ch).map_or(ch, |f| f.unmatched);
                let n = chunk.end - chunk.start;
                let mut inlines = vec![Inline::Str(std::iter::repeat_n(ch, n).collect())];
                if syn.sourcepos {
                    let from = toks[chunk.pos].pos;
                    ranged(names, &[(from, Pos { col: from.col + n as u32, ..from })], &mut inlines);
                }
                append_inlines(&mut out, std::mem::replace(&mut held, inlines));
            }
        }
    }
    append_inlines(&mut out, held);
    out
}

/// Adds the source range as a `data-pos` attribute.
pub fn ranged(names: &[String], range: &[(Pos, Pos)], inlines: &mut [Inline]) {
    add_to_inlines(&[("data-pos".into(), show_range(names, range))], inlines);
}

pub fn show_range(names: &[String], range: &[(Pos, Pos)]) -> String {
    let mut out = String::new();
    let mut current = "";
    let name = |p: Pos| names.get(p.src as usize).map_or("", String::as_str);
    for (i, (from, to)) in range.iter().enumerate() {
        if i > 0 {
            out.push(';');
        }
        for (p, sep) in [(from, '-'), (to, ' ')] {
            if name(*p) != current {
                current = name(*p);
                let _ = write!(out, "{current}@");
            }
            let _ = write!(out, "{}:{}", p.line, p.col);
            if sep == '-' {
                out.push(sep);
            }
        }
    }
    out
}

/// Source ranges of `toks`, one per line, ending at `end`.
pub fn token_range(toks: &[Tok], end: Pos) -> Vec<(Pos, Pos)> {
    let Some(first) = toks.first() else { return Vec::new() };
    if first.pos.line == end.line {
        return vec![(first.pos, end)];
    }
    let mut out = Vec::new();
    // Start of the current range.
    let mut from: Option<Pos> = None;
    for (i, t) in toks.iter().enumerate() {
        if t.ty != Ty::LineEnd {
            from = from.or(Some(t.pos));
        } else if let Some(start) = from {
            // Lines continue the range when the next one starts in the first column.
            if toks.get(i + 1).is_none_or(|n| n.pos.col != 1) {
                out.push((start, t.pos));
                from = None;
            }
        }
    }
    out.extend(from.map(|start| (start, end)));
    out
}
