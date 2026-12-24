//! Turns the collected text of a paragraph into blocks and nests lists.

use super::tables::ListLevel;
use super::{Props, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text, trim_inlines};

/// A piece of a paragraph with uniform formatting.
#[derive(Clone)]
pub struct Segment {
    pub props: Props,
    pub kind: SegmentKind,
}

#[derive(Clone)]
pub enum SegmentKind {
    Text(String),
    Note(Vec<Block>),
    Image(Attr, &'static str, String),
}

impl Segment {
    fn is_line_break(&self) -> bool {
        matches!(&self.kind, SegmentKind::Text(t) if t == "\n")
    }

    /// Text whose formatting state is the default one but for a fixed-width font.
    fn is_plain_code(&self) -> bool {
        matches!(self.kind, SegmentKind::Text(_)) && self.props == Props { code: true, ..Props::default() }
    }

    fn is_blank(&self) -> bool {
        matches!(&self.kind, SegmentKind::Text(t) if t.chars().all(char::is_whitespace))
    }
}

struct OpenList {
    number: i64,
    level: i64,
    attrs: ListLevel,
    items: Vec<Vec<Block>>,
}

/// The open lists, outermost first; levels increase strictly.
#[derive(Default)]
pub struct Lists(Vec<OpenList>);

impl Lists {
    /// Closes lists at `level` and deeper; returns the outermost one if no list remains.
    pub fn close(&mut self, level: i64) -> Vec<Block> {
        while self.0.last().is_some_and(|l| l.level >= level) {
            let Some(l) = self.0.pop() else { break };
            let block = match l.attrs {
                None => Block::BulletList(l.items),
                Some((start, style)) => {
                    Block::OrderedList(ListAttributes(start, style, ListNumberDelim::Period), l.items)
                }
            };
            match self.0.last_mut().and_then(|p| p.items.last_mut()) {
                Some(item) => item.push(block),
                None => return vec![block],
            }
        }
        Vec::new()
    }

    /// Adds a paragraph to the list `number`; returns lists closed on the way.
    fn add(&mut self, number: i64, level: i64, attrs: ListLevel, new_item: bool, block: Block) -> Vec<Block> {
        if let Some(l) = self.0.last_mut().filter(|l| l.number == number && l.level == level) {
            l.attrs = attrs;
            match l.items.last_mut() {
                Some(item) if !new_item => item.push(block),
                _ => l.items.push(vec![block]),
            }
            return Vec::new();
        }
        let closed = self.close(level);
        self.0.push(OpenList { number, level, attrs, items: vec![vec![block]] });
        closed
    }
}

impl Reader<'_, '_> {
    /// Ends the current paragraph. Inside a table its blocks go to the current
    /// cell, otherwise they are returned.
    pub(super) fn flush_blocks(&mut self) -> Vec<Block> {
        let mut segments = std::mem::take(&mut self.segments);
        let new_item = std::mem::take(&mut self.new_item);
        // The paragraph is formatted according to the state at its start.
        let Some(first) = segments.first() else { return Vec::new() };
        let p = &first.props;
        let (list, list_level, outline) = (p.list, p.list_level.unwrap_or(0), p.outline);
        let table_level = if p.table_level > 0 { p.table_level } else { p.in_table as i64 };

        let mut blocks = if table_level == 0 { self.close_tables(0) } else { Vec::new() };
        if let Some(number) = list {
            let block = Block::Para(self.paragraph(segments));
            let attrs = self.list_tables.level(number, list_level);
            blocks.extend(self.lists.add(number, list_level, attrs, new_item || self.numbered, block));
        } else {
            blocks.extend(self.lists.close(0));
            if let Some(level) = outline {
                blocks.push(self.heading(level, segments));
            } else if segments.iter().all(Segment::is_plain_code) {
                let mut code = String::new();
                for s in &mut segments {
                    if let SegmentKind::Text(t) = &mut s.kind {
                        code.push_str(t);
                    }
                }
                blocks.push(Block::CodeBlock(Attr::empty(), code));
            } else if !segments.iter().all(Segment::is_blank) {
                blocks.push(Block::Para(self.paragraph(segments)));
            }
        }
        if table_level > 0 {
            self.table_at(table_level).pending.extend(blocks);
            return Vec::new();
        }
        blocks
    }

    /// Paragraph content without its last line break.
    fn paragraph(&self, segments: Vec<Segment>) -> Vec<Inline> {
        let mut inlines = self.inlines(segments);
        trim_inlines(&mut inlines);
        if inlines.last() == Some(&Inline::LineBreak) {
            inlines.pop();
        }
        inlines
    }

    /// Bold and italics that apply to a whole heading come from its style and are dropped.
    fn heading(&self, level: i64, mut segments: Vec<Segment>) -> Block {
        let all = |f: fn(&Props) -> bool| segments.iter().all(|s| f(&s.props));
        let (bold, italic) = (all(|p| p.bold), all(|p| p.italic));
        for s in &mut segments {
            s.props.bold &= !bold;
            s.props.italic &= !italic;
        }
        let mut inlines = self.inlines(segments);
        trim_inlines(&mut inlines);
        Block::Header(level + 1, Attr::empty(), inlines)
    }

    pub(super) fn inlines(&self, segments: Vec<Segment>) -> Vec<Inline> {
        let mut out = Vec::new();
        for s in segments {
            if s.is_line_break() {
                push_inline(&mut out, Inline::LineBreak);
                continue;
            }
            let p = s.props;
            if p.hidden {
                continue;
            }
            let mut v = match s.kind {
                SegmentKind::Note(blocks) => {
                    push_inline(&mut out, Inline::Note(blocks));
                    continue;
                }
                SegmentKind::Text(t) if p.code => vec![Inline::Code(Attr::empty(), t)],
                SegmentKind::Image(_, alt, _) if p.code => vec![Inline::Code(Attr::empty(), alt.into())],
                SegmentKind::Text(t) => text(&t),
                SegmentKind::Image(attr, alt, url) => {
                    vec![Inline::Image(attr, vec![Inline::Str(alt.into())], Target(url, String::new()))]
                }
            };
            if let Some(a) = p.anchor {
                v = vec![Inline::Span(Attr(a.to_string(), Vec::new(), Vec::new()), v)];
            }
            if let Some(url) = p.link {
                v = vec![Inline::Link(Attr::empty(), v, Target(url.to_string(), String::new()))];
            }
            type Wrapper = fn(Vec<Inline>) -> Inline;
            let wrappers: [(bool, Wrapper); 7] = [
                (p.underline, Inline::Underline),
                (p.small_caps, Inline::SmallCaps),
                (p.superscript, Inline::Superscript),
                (p.subscript, Inline::Subscript),
                (p.strike, Inline::Strikeout),
                (p.italic, Inline::Emph),
                (p.bold, Inline::Strong),
            ];
            for (_, wrap) in wrappers.into_iter().filter(|w| w.0) {
                v = vec![wrap(v)];
            }
            append_inlines(&mut out, v);
        }
        out
    }
}
