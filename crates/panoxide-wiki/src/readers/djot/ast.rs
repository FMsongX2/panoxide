// Ported from djot 0.1.4.3, module Djot.AST (https://hackage.haskell.org/package/djot).
// Copyright (c) 2023 John MacFarlane. MIT license; the text is in licenses/djot.txt.

//! The djot syntax tree.

use std::collections::{HashMap, HashSet};

/// Start line, start column, end line, end column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pos(pub usize, pub usize, pub usize, pub usize);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attr(pub Vec<(String, String)>);

impl Attr {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// `self <> other`: keys of `other` win, classes are joined.
    pub fn combine(self, other: Attr) -> Attr {
        if self.0.is_empty() {
            return other;
        }
        let mut kvs = other.0;
        for (k, v) in self.0.into_iter().rev() {
            match kvs.iter().position(|(k2, _)| *k2 == k) {
                None => kvs.insert(0, (k, v)),
                Some(i) if k == "class" => {
                    let v = format!("{v} {}", kvs[i].1);
                    kvs.retain(|(k2, _)| k2 != "class");
                    kvs.insert(0, (k, v));
                }
                Some(_) => {}
            }
        }
        Attr(kvs)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node<T> {
    pub pos: Option<Pos>,
    pub attr: Attr,
    pub x: T,
}

impl<T> Node<T> {
    pub fn new(x: T) -> Self {
        Node { pos: None, attr: Attr::default(), x }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Direct(String),
    Reference(String),
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Str(String),
    Emph(Inlines),
    Strong(Inlines),
    Highlight(Inlines),
    Insert(Inlines),
    Delete(Inlines),
    Superscript(Inlines),
    Subscript(Inlines),
    Verbatim(String),
    Symbol(String),
    Math(bool, String),
    Link(Inlines, Target),
    Image(Inlines, Target),
    Span(Inlines),
    FootnoteReference(String),
    UrlLink(String),
    EmailLink(String),
    RawInline(String, String),
    NonBreakingSpace,
    DoubleQuoted(Inlines),
    SingleQuoted(Inlines),
    SoftBreak,
    HardBreak,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Inlines(pub Vec<Node<Inline>>);

impl From<Inline> for Inlines {
    fn from(x: Inline) -> Self {
        Inlines(vec![Node::new(x)])
    }
}

fn join_pos(a: Option<Pos>, b: Option<Pos>) -> Option<Pos> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Pos(a.0, a.1, b.2, b.3)),
        (a, b) => a.or(b),
    }
}

/// Number of characters in `s`.
pub fn width(s: &str) -> usize {
    s.chars().count()
}

impl Inlines {
    pub fn str(s: &str) -> Self {
        Inline::Str(s.to_string()).into()
    }

    pub fn append(&mut self, other: Inlines) {
        let mut it = other.0.into_iter();
        if let Some(first) = it.next() {
            self.push(first);
            self.0.extend(it);
        }
    }

    pub fn push(&mut self, mut n: Node<Inline>) {
        let blank = |c: char| c == ' ' || c == '\t';
        let Some(last) = self.0.last_mut() else {
            self.0.push(n);
            return;
        };
        match (&mut last.x, &mut n.x) {
            (Inline::Str(s), Inline::Str(t)) => {
                if last.attr.0.is_empty() && !n.attr.0.is_empty() {
                    // The attribute applies to the whole word that ends here.
                    let cut = s.rfind(blank).map_or(0, |i| i + 1);
                    if cut < s.len() {
                        let word = s.split_off(cut);
                        let len = width(&word);
                        *t = word + t;
                        if let (Some(a), Some(b)) = (last.pos, n.pos) {
                            if cut > 0 {
                                last.pos = Some(Pos(a.0, a.1, a.2, a.3.saturating_sub(len)));
                                n.pos = Some(Pos(a.2, a.3.saturating_sub(len) + 1, b.2, b.3));
                            } else {
                                n.pos = Some(Pos(a.0, a.1, b.2, b.3));
                            }
                        } else if cut > 0 {
                            last.pos = None;
                            n.pos = None;
                        } else {
                            n.pos = join_pos(last.pos, n.pos);
                        }
                        if cut == 0 {
                            self.0.pop();
                        }
                        self.0.push(n);
                        return;
                    }
                }
                if last.attr == n.attr {
                    s.push_str(t);
                    last.pos = join_pos(last.pos, n.pos);
                } else {
                    self.0.push(n);
                }
            }
            (Inline::Str(s), Inline::HardBreak) => {
                s.truncate(s.trim_end_matches(blank).len());
                self.0.push(n);
            }
            _ => self.0.push(n),
        }
    }

    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        self.plain_text_into(&mut s);
        s
    }

    fn plain_text_into(&self, out: &mut String) {
        for n in &self.0 {
            match &n.x {
                Inline::Str(s) | Inline::Verbatim(s) | Inline::UrlLink(s) | Inline::EmailLink(s) => out.push_str(s),
                Inline::Emph(v)
                | Inline::Strong(v)
                | Inline::Highlight(v)
                | Inline::Insert(v)
                | Inline::Delete(v)
                | Inline::Superscript(v)
                | Inline::Subscript(v)
                | Inline::Span(v)
                | Inline::Link(v, _)
                | Inline::Image(v, _) => v.plain_text_into(out),
                Inline::SingleQuoted(v) => {
                    out.push('\u{2018}');
                    v.plain_text_into(out);
                    out.push('\u{2019}');
                }
                Inline::DoubleQuoted(v) => {
                    out.push('\u{201C}');
                    v.plain_text_into(out);
                    out.push('\u{201D}');
                }
                Inline::Math(display, s) => {
                    let d = if *display { "$$" } else { "$" };
                    out.push_str(d);
                    out.push_str(s);
                    out.push_str(d);
                }
                Inline::Symbol(s) => {
                    out.push(':');
                    out.push_str(s);
                    out.push(':');
                }
                Inline::RawInline(..) => {}
                Inline::FootnoteReference(s) => {
                    out.push('[');
                    out.push_str(s);
                    out.push(']');
                }
                Inline::SoftBreak | Inline::HardBreak => out.push('\n'),
                Inline::NonBreakingSpace => out.push('\u{a0}'),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ListStyle {
    Decimal,
    LetterUpper,
    LetterLower,
    RomanUpper,
    RomanLower,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ListDelim {
    RightPeriod,
    RightParen,
    LeftRightParen,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrderedAttr {
    pub style: ListStyle,
    pub delim: ListDelim,
    pub start: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
    Center,
    Default,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub head: bool,
    pub align: Align,
    pub content: Inlines,
}

pub type Blocks = Vec<Node<Block>>;

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Para(Inlines),
    Section(Blocks),
    Heading(usize, Inlines),
    BlockQuote(Blocks),
    CodeBlock(String, String),
    Div(Blocks),
    OrderedList(OrderedAttr, bool, Vec<Blocks>),
    BulletList(bool, Vec<Blocks>),
    TaskList(bool, Vec<(bool, Blocks)>),
    DefinitionList(bool, Vec<(Inlines, Blocks)>),
    ThematicBreak,
    Table(Option<Blocks>, Vec<Vec<Cell>>),
    RawBlock(String, String),
}

pub type ReferenceMap = HashMap<String, (String, Attr)>;

#[derive(Debug, Default)]
pub struct Doc {
    pub blocks: Blocks,
    pub footnotes: HashMap<String, Blocks>,
    pub references: ReferenceMap,
    pub auto_references: ReferenceMap,
    pub auto_identifiers: HashSet<String>,
}

/// Every whitespace character becomes one space.
pub fn normalize_label(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}
