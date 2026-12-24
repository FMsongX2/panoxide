//! Slides and shapes, independent of the reference presentation.

use panoxide_core::ast::{Alignment, ListAttributes, MathType};

/// Where a run of text links to.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Url(String),
    /// The slide with the heading of this identifier.
    Anchor(String),
    /// The slide with the footnotes.
    Endnotes,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunProps {
    /// Font size in hundredths of a point.
    pub size: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub small_caps: bool,
    /// Offset in thousandths of a percent.
    pub baseline: Option<i32>,
    pub code: bool,
    /// `RRGGBB`.
    pub color: Option<String>,
    pub link: Option<Link>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParaElem {
    Run(RunProps, String),
    Break,
    Math(MathType, String),
    Raw(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bullet {
    None,
    /// The bullet of the reference presentation.
    Inherit,
    Number(ListAttributes2),
}

/// Numbering of an ordered list; `Copy` so that every item can carry it.
pub type ListAttributes2 = (i64, panoxide_core::ast::ListNumberStyle, panoxide_core::ast::ListNumberDelim);

pub fn numbering(a: &ListAttributes) -> Bullet {
    Bullet::Number((a.0, a.1, a.2))
}

/// How a paragraph is indented; lengths come from the reference presentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Margin {
    Zero,
    /// As the reference presentation has it for the level.
    Inherit,
    /// Aligned with the text of the enclosing list item.
    ListItem,
    /// Hanging indent for a number.
    Hanging,
    Quote,
    Code,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParaProps {
    pub level: usize,
    pub margin: Margin,
    pub align: Option<Alignment>,
    pub space_before: bool,
    pub bullet: Bullet,
    /// Shown one at a time.
    pub incremental: bool,
}

impl Default for ParaProps {
    fn default() -> Self {
        ParaProps {
            level: 0,
            margin: Margin::Zero,
            align: None,
            space_before: false,
            bullet: Bullet::None,
            incremental: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    pub props: ParaProps,
    pub elems: Vec<ParaElem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub src: String,
    pub title: String,
    pub caption: Vec<ParaElem>,
    pub link: Option<Link>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableShape {
    pub caption: Vec<ParaElem>,
    /// Relative widths; all zero when unspecified.
    pub widths: Vec<f64>,
    /// Whether there are header rows, even if they are empty.
    pub has_head: bool,
    pub header: Vec<Vec<Paragraph>>,
    pub rows: Vec<Vec<Vec<Paragraph>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Text(Vec<Paragraph>),
    Picture(Picture),
    Table(TableShape),
    Raw(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Layout {
    /// The title slide made from the metadata.
    Metadata {
        title: Vec<ParaElem>,
        subtitle: Vec<ParaElem>,
        authors: Vec<Vec<ParaElem>>,
        date: Vec<ParaElem>,
    },
    Section(Vec<ParaElem>),
    Content {
        title: Vec<ParaElem>,
        shapes: Vec<Shape>,
    },
    /// Text beside a picture.
    Captioned {
        title: Vec<ParaElem>,
        text: Vec<Shape>,
        content: Vec<Shape>,
    },
    TwoContent {
        title: Vec<ParaElem>,
        columns: [Vec<Shape>; 2],
    },
    /// Two columns with text above other content.
    Comparison {
        title: Vec<ParaElem>,
        columns: [[Vec<Shape>; 2]; 2],
    },
    Blank,
}

/// Calls `f` on the contents of every paragraph of some shapes.
fn shape_texts(shapes: &mut [Shape], f: &mut dyn FnMut(&mut Vec<ParaElem>)) {
    for s in shapes {
        match s {
            Shape::Text(ps) => ps.iter_mut().for_each(|p| f(&mut p.elems)),
            Shape::Picture(p) => f(&mut p.caption),
            Shape::Table(t) => {
                let cells = t.header.iter_mut().chain(t.rows.iter_mut().flatten());
                cells.flatten().for_each(|p| f(&mut p.elems));
                f(&mut t.caption);
            }
            Shape::Raw(_) => {}
        }
    }
}

impl Layout {
    /// Calls `f` on the contents of every paragraph.
    pub fn each_text(&mut self, f: &mut dyn FnMut(&mut Vec<ParaElem>)) {
        match self {
            Layout::Metadata { title, subtitle, authors, date } => {
                f(title);
                f(subtitle);
                authors.iter_mut().for_each(&mut *f);
                f(date);
            }
            Layout::Section(title) => f(title),
            Layout::Content { title, shapes } => {
                f(title);
                shape_texts(shapes, f);
            }
            Layout::Captioned { title, text, content } => {
                f(title);
                shape_texts(text, f);
                shape_texts(content, f);
            }
            Layout::TwoContent { title, columns } => {
                f(title);
                columns.iter_mut().for_each(|c| shape_texts(c, f));
            }
            Layout::Comparison { title, columns } => {
                f(title);
                columns.iter_mut().flatten().for_each(|c| shape_texts(c, f));
            }
            Layout::Blank => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slide {
    pub layout: Layout,
    pub background: Option<String>,
    /// Speaker notes.
    pub notes: Vec<Paragraph>,
}
