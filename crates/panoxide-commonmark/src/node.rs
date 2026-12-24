//! The tree of blocks under construction.

use crate::attributes::Attributes;
use crate::tokens::{Pos, Tok};
use panoxide_core::ast::{Alignment, ListNumberDelim, ListNumberStyle};

#[derive(Debug)]
pub struct Node<'a> {
    pub kind: Kind<'a>,
    /// Text content; every line but possibly the last ends with a line ending.
    pub toks: Vec<Tok<'a>>,
    /// Number of lines in `toks`.
    pub lines: usize,
    /// Where the block starts on each of its lines (only with `sourcepos`).
    pub start: Vec<Pos>,
    /// Line numbers of blank lines directly in this block.
    pub blanks: Vec<u32>,
    pub attrs: Attributes,
    pub children: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    pub fn new(kind: Kind<'a>) -> Self {
        Node {
            kind,
            toks: Vec::new(),
            lines: 0,
            start: Vec::new(),
            blanks: Vec::new(),
            attrs: Vec::new(),
            children: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Bullet(char),
    Ordered(i64, ListNumberStyle, ListNumberDelim),
}

#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub marker: Marker,
    /// Checkbox state of a task list item.
    pub task: Option<bool>,
    pub indent: u32,
    pub blanks_inside: bool,
    pub blanks_at_end: bool,
}

#[derive(Debug)]
pub struct Table<'a> {
    pub aligns: Vec<Alignment>,
    pub header: Vec<Vec<Tok<'a>>>,
    pub rows: Vec<Vec<Vec<Tok<'a>>>>,
    /// Number of cells given explicitly in `rows`.
    pub cells: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Fence {
    pub ch: char,
    pub len: usize,
    pub indent: u32,
}

#[derive(Debug)]
pub enum Kind<'a> {
    Document,
    Paragraph,
    /// A paragraph in a tight list.
    Plain,
    /// Link reference definitions taken from a paragraph.
    Definitions,
    IndentedCode,
    FencedCode {
        fence: Fence,
        info: String,
        attrs: Attributes,
    },
    RawFenced {
        fence: Fence,
        format: String,
    },
    BlockQuote,
    Alert(&'static str),
    AtxHeading(i64),
    SetextHeading(i64),
    ThematicBreak,
    List {
        marker: Marker,
        task: bool,
        tight: bool,
    },
    ListItem(Item),
    /// Condition that ends the block (1 to 7), or 0 when it has ended.
    RawHtml(u8),
    Attributes(Attributes),
    FencedDiv {
        fence: Fence,
        attrs: Attributes,
    },
    Footnote {
        label: String,
    },
    DefinitionList,
    DefinitionItem {
        tight: bool,
    },
    Definition {
        indent: u32,
    },
    Table(Box<Table<'a>>),
}

impl Kind<'_> {
    pub fn is_paragraph(&self) -> bool {
        matches!(self, Kind::Paragraph | Kind::Plain)
    }

    pub fn is_heading(&self) -> bool {
        matches!(self, Kind::AtxHeading(_) | Kind::SetextHeading(_))
    }

    /// Whether lines of text belong to this block itself.
    pub fn contains_lines(&self) -> bool {
        matches!(
            self,
            Kind::Paragraph
                | Kind::Plain
                | Kind::IndentedCode
                | Kind::FencedCode { .. }
                | Kind::RawFenced { .. }
                | Kind::SetextHeading(_)
                | Kind::RawHtml(_)
        )
    }

    pub fn can_contain(&self, child: &Kind) -> bool {
        match self {
            Kind::Document
            | Kind::BlockQuote
            | Kind::Alert(_)
            | Kind::ListItem(_)
            | Kind::FencedDiv { .. }
            | Kind::Footnote { .. }
            | Kind::Definition { .. } => true,
            Kind::List { task, .. } => {
                matches!(child, Kind::ListItem(item) if item.task.is_some() == *task)
            }
            Kind::DefinitionList => matches!(child, Kind::DefinitionItem { .. }),
            Kind::DefinitionItem { .. } => matches!(child, Kind::Definition { .. }),
            _ => false,
        }
    }
}
