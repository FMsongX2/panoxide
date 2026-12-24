//! Grouping of a flat block list into nested section `Div`s.

use panoxide_core::ast::{Attr, Block, Caption, Inline};
use std::iter::Peekable;
use std::vec::IntoIter;

/// Title of the headings inserted for slides that have none.
pub const EMPTY_SLIDE_TITLE: &str = "\0";

#[derive(Debug, Clone, Default)]
pub struct SectionOptions {
    /// Add `number` attributes to headings and sections.
    pub number_sections: bool,
    /// Numbers of the headings before the document, level by level. Unless all
    /// are zero, numbers count from level 1 even if the document has no such heading.
    pub number_offset: Vec<i64>,
    /// Shift heading levels so that the top level is this one.
    pub base_level: Option<i64>,
    /// Start a new section at this level for every horizontal rule and for
    /// content before the first heading. (`pandoc.structure.make_sections`
    /// passes [`slide_level`] here when it is called with level 0.)
    pub slide_level: Option<i64>,
}

/// Wraps every heading and what belongs to it in a `Div` of class `section`,
/// like `pandoc.structure.make_sections`.
///
/// The section takes over the identifier of its heading and copies its classes
/// and attributes. A `Div` that starts with a heading and contains nothing
/// outside of that heading's section is merged with it. With
/// `number_sections`, numbered headings get a `number` attribute.
pub fn make_sections(opts: &SectionOptions, mut blocks: Vec<Block>) -> Vec<Block> {
    if let Some(level) = opts.slide_level {
        blocks = split_slides(level, blocks);
    }
    let top = min_level(&blocks).unwrap_or(1);
    let shift = opts.base_level.map_or(0, |base| base - top);
    let top = if opts.number_offset.iter().any(|&n| n != 0) { 1 } else { top };
    let mut s = Sectioner { opts, top, shift, numbers: opts.number_offset.clone() };
    s.sections(&mut blocks.into_iter().peekable(), None)
}

/// The default slide level: the smallest level of a heading directly followed
/// by content instead of another heading, at most 6.
pub fn slide_level(blocks: &[Block]) -> i64 {
    fn visit(blocks: &[Block], mut level: i64) -> i64 {
        let mut nested = level;
        let mut it = blocks.iter().peekable();
        while let Some(b) = it.next() {
            match b {
                // Content that lowers the level is skipped, even a `Div` with headings.
                Block::Header(l, ..) if *l < level => {
                    if it.next_if(|b| !matches!(b, Block::Header(..) | Block::HorizontalRule)).is_some() {
                        level = *l;
                    }
                }
                Block::Div(_, bs) => nested = nested.min(visit(bs, level)),
                _ => {}
            }
        }
        level.min(nested)
    }
    visit(blocks, 6)
}

/// Replaces horizontal rules by untitled headings and adds one before leading content.
fn split_slides(level: i64, blocks: Vec<Block>) -> Vec<Block> {
    let title = || Block::Header(level, Attr::empty(), vec![Inline::Str(EMPTY_SLIDE_TITLE.into())]);
    let mut out = Vec::with_capacity(blocks.len() + 1);
    let titled = match blocks.first() {
        Some(Block::HorizontalRule) => true,
        Some(Block::Header(l, ..)) => *l <= level,
        Some(Block::Div(_, bs)) => matches!(bs.first(), Some(Block::Header(l, ..)) if *l <= level),
        _ => false,
    };
    if !titled {
        out.push(title());
    }
    let mut it = blocks.into_iter().peekable();
    while let Some(b) = it.next() {
        match b {
            Block::HorizontalRule => {
                if !matches!(it.peek(), Some(Block::Header(l, ..)) if *l == level) {
                    out.push(title());
                }
            }
            b => out.push(b),
        }
    }
    out
}

/// Level of a heading, or of the heading a `Div` starts with.
fn top_level(b: &Block) -> Option<i64> {
    match b {
        Block::Header(l, ..) => Some(*l),
        Block::Div(_, bs) => bs.first().and_then(top_level),
        _ => None,
    }
}

/// Smallest level of any heading, including those nested in lists, tables and notes.
fn min_level(blocks: &[Block]) -> Option<i64> {
    let mut min = None;
    query_headings(blocks, &mut |l| min = Some(min.map_or(l, |m: i64| m.min(l))));
    min
}

fn query_headings(blocks: &[Block], f: &mut dyn FnMut(i64)) {
    for b in blocks {
        match b {
            Block::Header(level, _, title) => {
                f(*level);
                query_notes(title, f);
            }
            Block::Plain(v) | Block::Para(v) => query_notes(v, f),
            Block::LineBlock(lines) => lines.iter().for_each(|l| query_notes(l, f)),
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
            Block::BlockQuote(bs) | Block::Div(_, bs) => query_headings(bs, f),
            Block::OrderedList(_, items) | Block::BulletList(items) => items.iter().for_each(|i| query_headings(i, f)),
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    query_notes(term, f);
                    defs.iter().for_each(|d| query_headings(d, f));
                }
            }
            Block::Figure(_, caption, bs) => {
                query_caption(caption, f);
                query_headings(bs, f);
            }
            Block::Table(_, caption, _, head, bodies, foot) => {
                query_caption(caption, f);
                let bodies = bodies.iter().flat_map(|b| b.2.iter().chain(&b.3));
                for cell in head.1.iter().chain(bodies).chain(&foot.1).flat_map(|r| &r.1) {
                    query_headings(&cell.4, f);
                }
            }
        }
    }
}

fn query_caption(Caption(short, long): &Caption, f: &mut dyn FnMut(i64)) {
    query_notes(short.as_deref().unwrap_or_default(), f);
    query_headings(long, f);
}

fn query_notes(inlines: &[Inline], f: &mut dyn FnMut(i64)) {
    for i in inlines {
        match i {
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
            | Inline::Span(_, v) => query_notes(v, f),
            Inline::Cite(citations, v) => {
                for c in citations {
                    query_notes(&c.prefix, f);
                    query_notes(&c.suffix, f);
                }
                query_notes(v, f);
            }
            Inline::Note(bs) => query_headings(bs, f),
            Inline::Str(_)
            | Inline::Code(..)
            | Inline::Space
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::Math(..)
            | Inline::RawInline(..) => {}
        }
    }
}

struct Sectioner<'a> {
    opts: &'a SectionOptions,
    /// Heading level counted by the first component of numbers.
    top: i64,
    shift: i64,
    /// Number of the last numbered heading.
    numbers: Vec<i64>,
}

impl Sectioner<'_> {
    /// Sections of the blocks before the next heading of level `end` or above.
    fn sections(&mut self, it: &mut Peekable<IntoIter<Block>>, end: Option<i64>) -> Vec<Block> {
        let mut out = Vec::new();
        while let Some(b) = it.next_if(|b| !matches!((top_level(b), end), (Some(l), Some(e)) if l <= e)) {
            out.push(match b {
                Block::Header(level, Attr(id, classes, mut kvs), title) => {
                    self.number(level, &classes, &mut kvs);
                    let mut contents = self.sections(it, Some(level));
                    let mut section_classes = Vec::with_capacity(classes.len() + 1);
                    section_classes.push("section".to_string());
                    section_classes.extend(classes.iter().cloned());
                    let attr = Attr(String::new(), classes, kvs.clone());
                    contents.insert(0, Block::Header(level + self.shift, attr, title));
                    Block::Div(Attr(id, section_classes, kvs), contents)
                }
                Block::Div(attr, bs) => {
                    // Classes with a meaning of their own are not mixed with those of sections.
                    let has = |c: &str| attr.1.iter().any(|x| x == c);
                    let separate = !has("section") && ["cell", "column", "columns", "fragment"].into_iter().any(has);
                    let mergeable = !separate && matches!(bs.first(), Some(Block::Header(..)));
                    let mut inner = self.sections(&mut bs.into_iter().peekable(), None);
                    match inner.as_mut_slice() {
                        [Block::Div(section, contents)] if mergeable => {
                            merge(attr, std::mem::take(section), std::mem::take(contents))
                        }
                        _ => Block::Div(attr, inner),
                    }
                }
                b => b,
            });
        }
        out
    }

    fn number(&mut self, level: i64, classes: &[String], kvs: &mut Vec<(String, String)>) {
        if classes.iter().any(|c| c == "unnumbered") {
            return;
        }
        // A slide without a title in a numbered presentation, see `slide_level`.
        if level < 1 && self.top == 1 {
            if self.opts.number_sections && !kvs.iter().any(|(k, _)| k == "number") {
                kvs.insert(0, ("number".into(), String::new()));
            }
            return;
        }
        let depth = (level - self.top + 1).max(1) as usize;
        self.numbers.resize(depth, 0);
        self.numbers[depth - 1] += 1;
        if self.opts.number_sections && !kvs.iter().any(|(k, _)| k == "number") {
            let parts: Vec<String> = self.numbers.iter().map(i64::to_string).collect();
            kvs.insert(0, ("number".into(), parts.join(".")));
        }
    }
}

/// Merges a `Div` with the only section in it. If both have an identifier,
/// the one of the section moves back to its heading.
fn merge(outer: Attr, section: Attr, mut contents: Vec<Block>) -> Block {
    let Attr(mut id, classes, mut kvs) = outer;
    let Attr(section_id, section_classes, section_kvs) = section;
    if id.is_empty() {
        id = section_id;
    } else if let Some(Block::Header(_, attr, _)) = contents.first_mut() {
        if section_id != id {
            attr.0 = section_id;
        }
    }
    let mut merged = Vec::with_capacity(section_classes.len() + classes.len());
    for c in section_classes.into_iter().chain(classes) {
        if !merged.contains(&c) {
            merged.push(c);
        }
    }
    // Values of the section win, then the last one of the outer `Div`.
    let mut i = 0;
    while i < kvs.len() {
        if kvs[i + 1..].iter().chain(&section_kvs).any(|(k, _)| *k == kvs[i].0) {
            kvs.remove(i);
        } else {
            i += 1;
        }
    }
    kvs.extend(section_kvs);
    Block::Div(Attr(id, merged, kvs), contents)
}
