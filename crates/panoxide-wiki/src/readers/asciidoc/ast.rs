// Ported from asciidoc 0.1.1.1, modules AsciiDoc.AST and AsciiDoc.Generic (https://hackage.haskell.org/package/asciidoc).
// Copyright (c) 2025, John MacFarlane. BSD-3-Clause license; the text is in
// licenses/asciidoc.txt.

//! The AsciiDoc syntax tree and traversals.

use std::collections::BTreeMap;

/// Positional and named attributes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attr {
    pub positional: Vec<String>,
    pub named: BTreeMap<String, String>,
}

impl Attr {
    pub fn named(key: &str, value: &str) -> Self {
        Attr { positional: Vec::new(), named: BTreeMap::from([(key.to_string(), value.to_string())]) }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.named.get(key).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.positional.is_empty() && self.named.is_empty()
    }

    /// Adds `other`, whose values win; roles and options accumulate.
    pub fn combine(mut self, other: Attr) -> Attr {
        self.positional.extend(other.positional);
        for (k, v) in other.named {
            let v = match (k.as_str(), self.named.get(&k)) {
                ("role", Some(old)) => format!("{old} {v}"),
                ("options", Some(old)) => format!("{old},{v}"),
                _ => v,
            };
            self.named.insert(k, v);
        }
        self
    }
}

#[derive(Debug, Default)]
pub struct Document {
    pub meta: Meta,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Default)]
pub struct Meta {
    pub title: Vec<Inline>,
    pub authors: Vec<(String, Option<String>)>,
    pub revision: Option<Revision>,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug)]
pub struct Revision {
    pub version: String,
    pub date: Option<String>,
    pub remark: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub attr: Attr,
    pub title: Option<Vec<Inline>>,
    pub x: BlockType,
}

impl Block {
    pub fn plain(x: BlockType) -> Self {
        Block { attr: Attr::default(), title: None, x }
    }
}

/// Text and callout numbers of a source line.
pub type SourceLine = (String, Vec<i64>);

#[derive(Debug, Clone, PartialEq)]
pub enum BlockType {
    Section(i64, Vec<Inline>, Vec<Block>),
    DiscreteHeading(i64, Vec<Inline>),
    Paragraph(Vec<Inline>),
    Literal(String),
    Listing(Option<String>, Vec<SourceLine>),
    IncludeListing(Option<String>, String),
    Example(Vec<Block>),
    /// Attribution and content; verses are quotes, too.
    Quote(Option<String>, Vec<Block>),
    Sidebar(Vec<Block>),
    Open(Vec<Block>),
    Passthrough(String),
    Math(String),
    List(ListType, Vec<(Option<bool>, Vec<Block>)>),
    DefinitionList(Vec<(Vec<Inline>, Vec<Block>)>),
    Table(Table),
    Image(Target),
    /// Audio or video.
    Media(String),
    Toc,
    Admonition(Admonition, Vec<Block>),
    PageBreak,
    ThematicBreak,
    /// Path and, once it was read, the content.
    Include(String, Option<Vec<Block>>),
}

/// Image location, alternative text, width and height.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub url: String,
    pub alt: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Admonition {
    Note,
    Tip,
    Important,
    Caution,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ListType {
    Bullet,
    Ordered(Option<i64>),
    Callout,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CellStyle {
    AsciiDoc,
    Default,
    Emphasis,
    Literal,
    Header,
    Monospace,
    Strong,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ColumnSpec {
    pub align: Option<Align>,
    pub width: Option<i64>,
    pub style: Option<CellStyle>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub content: Vec<Block>,
    pub align: Option<Align>,
    pub colspan: i64,
    pub rowspan: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub specs: Vec<ColumnSpec>,
    pub head: Vec<Vec<Cell>>,
    pub body: Vec<Vec<Cell>>,
    pub foot: Vec<Vec<Cell>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Inline {
    pub attr: Attr,
    pub x: InlineType,
}

impl Inline {
    pub fn plain(x: InlineType) -> Self {
        Inline { attr: Attr::default(), x }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum InlineType {
    Str(String),
    HardBreak,
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Monospace(Vec<Inline>),
    Superscript(Vec<Inline>),
    Subscript(Vec<Inline>),
    Highlight(Vec<Inline>),
    DoubleQuoted(Vec<Inline>),
    SingleQuoted(Vec<Inline>),
    Math(String),
    Icon(String),
    Button(String),
    Kbd(Vec<String>),
    Menu(Vec<String>),
    Link(String, Vec<Inline>),
    Image(Target),
    Footnote(Option<String>, Vec<Inline>),
    /// Name and label.
    Anchor(String, Vec<Inline>),
    CrossReference(String, Option<Vec<Inline>>),
    AttributeReference(String),
    Span(Vec<Inline>),
    /// Index terms; shown in the text if there is just one and the flag is set.
    IndexEntry(bool, Vec<String>),
    /// Name and formatted value.
    Counter(String, String),
    Passthrough(String),
}

impl InlineType {
    pub fn children(&self) -> Option<&Vec<Inline>> {
        use InlineType::*;
        match self {
            Bold(v)
            | Italic(v)
            | Monospace(v)
            | Superscript(v)
            | Subscript(v)
            | Highlight(v)
            | DoubleQuoted(v)
            | SingleQuoted(v)
            | Link(_, v)
            | Footnote(_, v)
            | Anchor(_, v)
            | CrossReference(_, Some(v))
            | Span(v) => Some(v),
            _ => None,
        }
    }

    fn children_mut(&mut self) -> Option<&mut Vec<Inline>> {
        use InlineType::*;
        match self {
            Bold(v)
            | Italic(v)
            | Monospace(v)
            | Superscript(v)
            | Subscript(v)
            | Highlight(v)
            | DoubleQuoted(v)
            | SingleQuoted(v)
            | Link(_, v)
            | Footnote(_, v)
            | Anchor(_, v)
            | CrossReference(_, Some(v))
            | Span(v) => Some(v),
            _ => None,
        }
    }
}

/// Visits inlines, parents first.
pub fn visit_inlines<'a>(ils: &'a [Inline], f: &mut impl FnMut(&'a Inline)) {
    for i in ils {
        f(i);
        if let Some(v) = i.x.children() {
            visit_inlines(v, f);
        }
    }
}

/// Rewrites inlines, children first.
pub fn map_inlines(ils: &mut [Inline], f: &mut impl FnMut(&mut Inline)) {
    for i in ils {
        if let Some(v) = i.x.children_mut() {
            map_inlines(v, f);
        }
        f(i);
    }
}

/// The parts of a block that contain others.
pub enum Part<'a> {
    Inlines(&'a mut Vec<Inline>),
    Blocks(&'a mut Vec<Block>),
}

/// Calls `f` with the direct contents of a block, in document order.
pub fn block_parts(b: &mut Block, f: &mut dyn FnMut(Part)) {
    if let Some(t) = &mut b.title {
        f(Part::Inlines(t));
    }
    match &mut b.x {
        BlockType::Section(_, ils, bs) => {
            f(Part::Inlines(ils));
            f(Part::Blocks(bs));
        }
        BlockType::DiscreteHeading(_, ils) | BlockType::Paragraph(ils) => f(Part::Inlines(ils)),
        BlockType::Example(bs)
        | BlockType::Quote(_, bs)
        | BlockType::Sidebar(bs)
        | BlockType::Open(bs)
        | BlockType::Admonition(_, bs)
        | BlockType::Include(_, Some(bs)) => f(Part::Blocks(bs)),
        BlockType::List(_, items) => items.iter_mut().for_each(|(_, bs)| f(Part::Blocks(bs))),
        BlockType::DefinitionList(items) => items.iter_mut().for_each(|(t, bs)| {
            f(Part::Inlines(t));
            f(Part::Blocks(bs));
        }),
        BlockType::Table(t) => {
            for c in t.head.iter_mut().chain(&mut t.body).chain(&mut t.foot).flatten() {
                f(Part::Blocks(&mut c.content));
            }
        }
        _ => {}
    }
}

/// Rewrites every inline of the blocks, children first.
pub fn map_block_inlines(bs: &mut [Block], f: &mut impl FnMut(&mut Inline)) {
    for b in bs {
        block_parts(b, &mut |part| match part {
            Part::Inlines(ils) => map_inlines(ils, f),
            Part::Blocks(bs) => map_block_inlines_dyn(bs, f),
        });
    }
}

fn map_block_inlines_dyn(bs: &mut [Block], f: &mut dyn FnMut(&mut Inline)) {
    map_block_inlines(bs, &mut |i| f(i));
}
