//! A pretty-printing library for text documents with reflowable text,
//! indentation, line prefixes and side-by-side blocks.
//!
//! Ported from doclayout 0.6.1 (`Text.DocLayout`).
//! Copyright (C) 2010-2019 John MacFarlane. License: BSD-3-Clause
//! (see `licenses/doclayout.txt`).
//!
//! ```
//! use panoxide_layout::{literal, nest, space, Doc};
//! let d = literal("- ") + nest(2, literal("some") + space() + literal("words"));
//! assert_eq!(d.render(Some(7)), "- some\n  words");
//! ```

mod font;
mod render;
mod tables;
mod width;

pub use font::{Color, StyleReq};
pub use width::{char_width, real_length};

use font::{Run, Shape, Underline};
use std::ops::{Add, AddAssign};

/// A line of rendered text with font attributes.
pub(crate) type Line = Vec<Run>;

/// A document, including the structure relevant for layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Doc {
    #[default]
    Empty,
    /// Text of a known width without newlines.
    Text(usize, String),
    /// A fixed-width block of rendered lines.
    Block(usize, #[doc(hidden)] Vec<Vec<Run>>),
    /// A border that expands to the height of the adjacent blocks.
    VFill(usize, String),
    /// A document whose lines all start with a prefix.
    Prefixed(String, Box<Doc>),
    /// Rendered only when followed by something nonblank.
    BeforeNonBlank(Box<Doc>),
    /// Laid out flush with the left margin, ignoring prefixes.
    Flush(Box<Doc>),
    /// A space or a line break, depending on the available width.
    BreakingSpace,
    /// Text printed only at the start of a line.
    AfterBreak(String),
    /// A newline unless already at the start of a line.
    CarriageReturn,
    NewLine,
    /// At least this many blank lines.
    BlankLines(usize),
    /// Two or more nonempty, non-`Concat` documents in sequence.
    Concat(Vec<Doc>),
    Styled(StyleReq, Box<Doc>),
    /// A hyperlink (visible only in ANSI output).
    Linked(String, Box<Doc>),
}

impl AddAssign for Doc {
    fn add_assign(&mut self, rhs: Doc) {
        match (&mut *self, rhs) {
            (_, Doc::Empty) => {}
            (Doc::Empty, r) => *self = r,
            (Doc::Concat(a), Doc::Concat(b)) => a.extend(b),
            (Doc::Concat(a), r) => a.push(r),
            (_, Doc::Concat(mut b)) => {
                b.insert(0, std::mem::take(self));
                *self = Doc::Concat(b);
            }
            (_, r) => *self = Doc::Concat(vec![std::mem::take(self), r]),
        }
    }
}

impl Add for Doc {
    type Output = Doc;
    fn add(mut self, rhs: Doc) -> Doc {
        self += rhs;
        self
    }
}

impl Add<&str> for Doc {
    type Output = Doc;
    fn add(self, rhs: &str) -> Doc {
        self + literal(rhs)
    }
}

impl AddAssign<&str> for Doc {
    fn add_assign(&mut self, rhs: &str) {
        *self += literal(rhs);
    }
}

impl From<&str> for Doc {
    fn from(s: &str) -> Doc {
        literal(s)
    }
}

impl From<String> for Doc {
    fn from(s: String) -> Doc {
        if s.is_empty() {
            Doc::Empty
        } else if s.contains('\n') {
            literal(&s)
        } else {
            Doc::Text(real_length(&s), s)
        }
    }
}

impl std::iter::Sum for Doc {
    fn sum<I: Iterator<Item = Doc>>(iter: I) -> Doc {
        hcat(iter)
    }
}

impl FromIterator<Doc> for Doc {
    fn from_iter<I: IntoIterator<Item = Doc>>(iter: I) -> Doc {
        hcat(iter)
    }
}

/// Text; newlines in it become [`Doc::NewLine`].
pub fn literal(s: &str) -> Doc {
    let mut out = Doc::Empty;
    for (i, part) in s.split('\n').enumerate() {
        if i > 0 {
            out += Doc::NewLine;
        }
        if !part.is_empty() {
            out += Doc::Text(real_length(part), part.to_string());
        }
    }
    out
}

/// A single character.
pub fn char(c: char) -> Doc {
    literal(c.encode_utf8(&mut [0; 4]))
}

/// A breaking (reflowable) space.
pub fn space() -> Doc {
    Doc::BreakingSpace
}

/// A newline unless already at the beginning of a line.
pub fn cr() -> Doc {
    Doc::CarriageReturn
}

/// One blank line unless one exists already.
pub fn blankline() -> Doc {
    Doc::BlankLines(1)
}

/// At least `n` blank lines.
pub fn blanklines(n: usize) -> Doc {
    Doc::BlankLines(n)
}

/// Uses `prefix` for every line of `doc` (except the first, if not at the
/// beginning of a line). Trailing blanks of the prefix are omitted on empty lines.
pub fn prefixed(prefix: &str, doc: Doc) -> Doc {
    if doc.is_empty() {
        Doc::Empty
    } else {
        Doc::Prefixed(prefix.to_string(), Box::new(doc))
    }
}

/// Makes `doc` flush against the left margin.
pub fn flush(doc: Doc) -> Doc {
    if doc.is_empty() {
        Doc::Empty
    } else {
        Doc::Flush(Box::new(doc))
    }
}

/// Indents `doc` by `n` spaces.
pub fn nest(n: usize, doc: Doc) -> Doc {
    prefixed(&" ".repeat(n), doc)
}

/// Prints `start`, then `doc` with every line but the first indented by `n`.
pub fn hang(n: usize, start: Doc, doc: Doc) -> Doc {
    start + nest(n, doc)
}

/// Includes `doc` only if nonblank content follows.
pub fn before_non_blank(doc: Doc) -> Doc {
    Doc::BeforeNonBlank(Box::new(doc))
}

/// Makes `doc` non-reflowable.
pub fn nowrap(doc: Doc) -> Doc {
    match doc {
        Doc::BreakingSpace => Doc::Text(1, " ".into()),
        Doc::Concat(v) => Doc::Concat(v.into_iter().map(nowrap).collect()),
        Doc::Styled(s, d) => Doc::Styled(s, Box::new(nowrap(*d))),
        Doc::Linked(l, d) => Doc::Linked(l, Box::new(nowrap(*d))),
        Doc::Prefixed(p, d) => Doc::Prefixed(p, Box::new(nowrap(*d))),
        Doc::BeforeNonBlank(d) => Doc::BeforeNonBlank(Box::new(nowrap(*d))),
        Doc::Flush(d) => Doc::Flush(Box::new(nowrap(*d))),
        d => d,
    }
}

/// Text printed only if it comes at the beginning of a line, e.g. to escape a
/// line-initial `.` in roff.
pub fn after_break(s: &str) -> Doc {
    Doc::AfterBreak(s.to_string())
}

/// Concatenates documents.
pub fn hcat(docs: impl IntoIterator<Item = Doc>) -> Doc {
    let mut out = Doc::Empty;
    for d in docs {
        out += d;
    }
    out
}

fn join(docs: impl IntoIterator<Item = Doc>, sep: Doc) -> Doc {
    let mut out = Doc::Empty;
    for d in docs {
        if d.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out += sep.clone();
        }
        out += d;
    }
    out
}

/// Concatenates with breakable spaces between nonempty documents.
pub fn hsep(docs: impl IntoIterator<Item = Doc>) -> Doc {
    join(docs, Doc::BreakingSpace)
}

/// Puts nonempty documents above one another.
pub fn vcat(docs: impl IntoIterator<Item = Doc>) -> Doc {
    join(docs, Doc::CarriageReturn)
}

/// Puts nonempty documents above one another with blank lines between.
pub fn vsep(docs: impl IntoIterator<Item = Doc>) -> Doc {
    join(docs, Doc::BlankLines(1))
}

/// Encloses `doc` between two delimiters.
pub fn inside(open: &str, close: &str, doc: Doc) -> Doc {
    literal(open) + doc + literal(close)
}

pub fn braces(doc: Doc) -> Doc {
    inside("{", "}", doc)
}

pub fn brackets(doc: Doc) -> Doc {
    inside("[", "]", doc)
}

pub fn parens(doc: Doc) -> Doc {
    inside("(", ")", doc)
}

pub fn quotes(doc: Doc) -> Doc {
    inside("'", "'", doc)
}

pub fn double_quotes(doc: Doc) -> Doc {
    inside("\"", "\"", doc)
}

fn styled(s: StyleReq, doc: Doc) -> Doc {
    if doc.is_empty() {
        Doc::Empty
    } else {
        Doc::Styled(s, Box::new(doc))
    }
}

pub fn bold(doc: Doc) -> Doc {
    styled(StyleReq::Bold(true), doc)
}

pub fn italic(doc: Doc) -> Doc {
    styled(StyleReq::Shape(Shape::Italic), doc)
}

pub fn underlined(doc: Doc) -> Doc {
    styled(StyleReq::Underline(Underline::Single), doc)
}

pub fn strikeout(doc: Doc) -> Doc {
    styled(StyleReq::Strikeout(true), doc)
}

/// Sets the foreground color.
pub fn fg(color: Color, doc: Doc) -> Doc {
    styled(StyleReq::Foreground(Some(color)), doc)
}

/// Sets the background color.
pub fn bg(color: Color, doc: Doc) -> Doc {
    styled(StyleReq::Background(Some(color)), doc)
}

/// Makes `doc` a hyperlink in ANSI output.
pub fn link(target: &str, doc: Doc) -> Doc {
    Doc::Linked(target.to_string(), Box::new(doc))
}

/// A border that expands to the height of the block it is placed next to.
pub fn vfill(s: &str) -> Doc {
    Doc::VFill(real_length(s), s.to_string())
}

/// A block `width` characters wide, aligned left.
pub fn lblock(width: usize, doc: Doc) -> Doc {
    render::block(width, doc, |_, _| 0)
}

/// Like [`lblock`] but aligned right.
pub fn rblock(width: usize, doc: Doc) -> Doc {
    render::block(width, doc, |w, len| w.saturating_sub(len))
}

/// Like [`lblock`] but centered.
pub fn cblock(width: usize, doc: Doc) -> Doc {
    render::block(width, doc, |w, len| w.saturating_sub(len) / 2)
}

impl Doc {
    pub fn empty() -> Doc {
        Doc::Empty
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Doc::Empty)
    }

    /// `self`, a breakable space, `other`; no space if either is empty.
    pub fn beside(self, other: Doc) -> Doc {
        hsep([self, other])
    }

    /// Puts `self` above `other`.
    pub fn above(self, other: Doc) -> Doc {
        vcat([self, other])
    }

    /// Puts `self` above `other` with a blank line between.
    pub fn above_blank(self, other: Doc) -> Doc {
        vsep([self, other])
    }

    /// Removes leading blank lines.
    pub fn nestle(self) -> Doc {
        match self {
            Doc::BlankLines(_) | Doc::NewLine => Doc::Empty,
            Doc::Concat(mut v) => {
                let blank = |d: &Doc| matches!(d, Doc::BlankLines(_) | Doc::NewLine | Doc::CarriageReturn);
                let n = v[..v.len() - 1].iter().take_while(|d| blank(d)).count();
                v.drain(..n);
                if v.len() == 1 {
                    v.pop().unwrap().nestle()
                } else {
                    Doc::Concat(v)
                }
            }
            d => d,
        }
    }

    /// Removes trailing blank space.
    pub fn chomp(self) -> Doc {
        match self {
            Doc::BlankLines(_) | Doc::NewLine | Doc::CarriageReturn | Doc::BreakingSpace => Doc::Empty,
            Doc::Prefixed(p, d) => Doc::Prefixed(p, Box::new(d.chomp())),
            Doc::Concat(mut v) => {
                while let Some(last) = v.pop() {
                    let last = last.chomp();
                    if !last.is_empty() {
                        v.push(last);
                        break;
                    }
                }
                Doc::from_parts(v)
            }
            d => d,
        }
    }

    /// Drops one final newline or carriage return.
    pub fn remove_final_newline(self) -> Doc {
        match self {
            Doc::NewLine | Doc::CarriageReturn => Doc::Empty,
            Doc::Concat(mut v) => {
                if matches!(v.last(), Some(Doc::NewLine | Doc::CarriageReturn)) {
                    v.pop();
                }
                Doc::from_parts(v)
            }
            d => d,
        }
    }

    fn from_parts(mut v: Vec<Doc>) -> Doc {
        match v.len() {
            0 => Doc::Empty,
            1 => v.pop().unwrap(),
            _ => Doc::Concat(v),
        }
    }

    /// Renders as plain text, reflowing to `width` columns if given.
    pub fn render(&self, width: Option<usize>) -> String {
        render::plain(self, width)
    }

    /// Renders with ANSI escapes for styles and links.
    pub fn render_ansi(&self, width: Option<usize>) -> String {
        render::ansi(self, width)
    }

    /// Width of the widest line without reflowing.
    pub fn offset(&self) -> usize {
        let (l, c) = self.measure(&|_| false, 0, (0, 0));
        l.max(c)
    }

    /// Minimal width when reflowed at every breakable space.
    pub fn min_offset(&self) -> usize {
        let (l, c) = self.measure(&|c| c > 0, 0, (0, 0));
        l.max(c)
    }

    /// Column after laying out this document from column `k` without wrapping.
    pub fn update_column(&self, k: usize) -> usize {
        self.measure(&|_| false, 0, (0, k)).1
    }

    /// Number of lines when rendered without reflowing.
    pub fn height(&self) -> usize {
        self.render(None).split('\n').count()
    }

    /// Longest finished line and current column; `pfx` is the width of the line prefix.
    fn measure(&self, brk: &dyn Fn(usize) -> bool, pfx: usize, (l, c): (usize, usize)) -> (usize, usize) {
        match self {
            Doc::Text(n, _) | Doc::Block(n, _) | Doc::VFill(n, _) => (l, c + n),
            Doc::Empty | Doc::BeforeNonBlank(_) => (l, c),
            Doc::Styled(_, d) | Doc::Linked(_, d) => d.measure(brk, pfx, (l, c)),
            Doc::CarriageReturn | Doc::NewLine | Doc::BlankLines(_) => (l.max(c), pfx),
            Doc::Prefixed(t, d) => {
                let inner = pfx + real_length(t);
                d.measure(brk, inner, (l, if c <= pfx { inner } else { c }))
            }
            Doc::Flush(d) => d.measure(brk, 0, (l, c)),
            Doc::BreakingSpace if brk(c) => (l.max(c), pfx),
            Doc::BreakingSpace => (l, c + 1),
            Doc::AfterBreak(t) if c == pfx => (l, c + real_length(t)),
            Doc::AfterBreak(_) => (l, c),
            Doc::Concat(v) => {
                let mut st = (l, c);
                for (i, d) in v.iter().enumerate() {
                    st = match d {
                        Doc::BeforeNonBlank(inner) => match v.get(i + 1) {
                            Some(next) if next.is_nonblank() => inner.measure(brk, pfx, st),
                            _ => st,
                        },
                        d => d.measure(brk, pfx, st),
                    };
                }
                st
            }
        }
    }

    fn is_nonblank(&self) -> bool {
        match self {
            Doc::Text(..) => true,
            Doc::BeforeNonBlank(d) | Doc::Flush(d) => d.is_nonblank(),
            Doc::Concat(v) => v[0].is_nonblank(),
            _ => false,
        }
    }
}
