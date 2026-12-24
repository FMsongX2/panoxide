//! The document as read from the XML, before conversion to pandoc's AST.

use crate::fields::Field;
use crate::numbering::ItemLevel;
use crate::styles::{NumRef, RunProps, VertAlign};
use panoxide_core::ast::Alignment;

/// Author and date of a tracked change.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub author: String,
    pub date: Option<String>,
}

#[derive(Debug)]
pub enum Body {
    Par(Par),
    Table(TableSource),
    /// A table or picture with the caption paragraph next to it.
    Captioned(Box<Body>, Par),
    Rule,
}

#[derive(Debug, Default)]
pub struct Par {
    pub style: ParProps,
    pub parts: Vec<Part>,
}

/// How a paragraph relates to lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ListRole {
    #[default]
    None,
    Item(ItemLevel),
    /// Numbered with a list that does not exist: more text of the item before.
    Continuation(NumRef),
}

/// What matters about a paragraph's style and direct formatting.
#[derive(Debug, Clone, Default)]
pub struct ParProps {
    /// Name of the paragraph's own style.
    pub name: Option<String>,
    pub heading: Option<(i64, bool)>,
    pub quote: bool,
    /// Indented more than its style.
    pub indented: bool,
    pub code: bool,
    pub compact: bool,
    pub caption: bool,
    /// A caption for what follows, not for what precedes.
    pub keep_next: bool,
    pub list: ListRole,
    pub drop_cap: bool,
    /// A bottom border, drawn as a horizontal rule after the paragraph.
    pub rule: bool,
    /// The paragraph mark was inserted.
    pub inserted: Option<Change>,
    /// The paragraph mark was deleted.
    pub deleted: Option<Change>,
    pub align: Option<Alignment>,
}

#[derive(Debug)]
pub enum Part {
    Run(RunStyle, Vec<Piece>),
    Inserted(Change, Vec<Part>),
    Deleted(Change, Vec<Part>),
    CommentStart {
        id: String,
        author: String,
        date: Option<String>,
        body: Vec<Body>,
    },
    CommentEnd(String),
    Bookmark(String),
    Link {
        url: String,
        tooltip: String,
        parts: Vec<Part>,
    },
    Image {
        path: String,
        title: String,
        alt: String,
        size: Option<(f64, f64)>,
    },
    /// OMML source of a formula.
    Math {
        display: bool,
        omml: String,
    },
    Field(Field, Vec<Part>),
    Note(Vec<Body>),
    /// Something that is not shown but separates its neighbours.
    Nothing,
}

/// Text and special characters of a run.
#[derive(Debug)]
pub enum Piece {
    Text(String),
    Tab,
    Break,
}

/// Effective formatting of a run.
#[derive(Debug, Default)]
pub struct RunStyle {
    pub bold: bool,
    pub italic: bool,
    pub small_caps: bool,
    pub strike: bool,
    /// Text direction, if it is not that of the paragraph.
    pub dir: Option<&'static str>,
    pub underline: bool,
    pub highlight: bool,
    pub vert_align: Option<VertAlign>,
    pub verbatim: bool,
    /// Name of the character style.
    pub name: Option<String>,
}

impl RunStyle {
    /// `bidi` is whether the paragraph is written from right to left.
    pub fn new(p: &RunProps, bidi: bool, name: Option<String>, verbatim: bool) -> Self {
        let on = |v: Option<bool>| v == Some(true);
        let complex = on(p.rtl) || on(p.complex_script);
        RunStyle {
            bold: on(if complex { p.bold_cs } else { p.bold }),
            italic: on(if complex { p.italic_cs } else { p.italic }),
            small_caps: on(p.small_caps),
            strike: on(p.strike) || on(p.double_strike),
            dir: match p.rtl {
                Some(true) => Some("rtl"),
                Some(false) if bidi => Some("ltr"),
                _ => None,
            },
            underline: on(p.underline),
            highlight: on(p.highlight),
            vert_align: p.vert_align,
            verbatim,
            name,
        }
    }
}

#[derive(Debug)]
pub struct TableSource {
    /// Style id.
    pub style: Option<String>,
    pub title: String,
    /// Column widths in twips.
    pub grid: Vec<Option<i64>>,
    /// Number of columns; without a grid it depends on the first row.
    pub columns: usize,
    /// Alignment and number of the columns below the first cell, the only one
    /// that decides on column alignment.
    pub first_columns: (Alignment, usize),
    pub head: Vec<Vec<CellSource>>,
    pub body: Vec<Vec<CellSource>>,
}

#[derive(Debug)]
pub struct CellSource {
    pub row_span: i64,
    pub col_span: i64,
    pub body: Vec<Body>,
}

impl CellSource {
    /// Alignment of the first paragraph, unless it is a heading or list item.
    pub fn align(&self) -> Alignment {
        cell_align(&self.body)
    }
}

pub fn cell_align(body: &[Body]) -> Alignment {
    match body.first() {
        Some(Body::Par(p)) if p.style.heading.is_none() && p.style.list == ListRole::None => {
            p.style.align.unwrap_or(Alignment::AlignDefault)
        }
        _ => Alignment::AlignDefault,
    }
}
