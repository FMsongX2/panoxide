// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Types (CiteprocOutput).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Operations a rich-text type must provide to be used by the citation processor.

use crate::case::TextCase;
use crate::lang::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontVariant {
    Normal,
    SmallCaps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontWeight {
    Normal,
    Bold,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDecoration {
    None,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    Baseline,
    Sup,
    Sub,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    LeftMargin,
    RightInline,
    Indent,
}

/// Localized quotation marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quotes {
    pub outer: (String, String),
    pub inner: (String, String),
}

impl Default for Quotes {
    fn default() -> Self {
        Quotes {
            outer: ("\u{201C}".into(), "\u{201D}".into()),
            inner: ("\u{2018}".into(), "\u{2019}".into()),
        }
    }
}

/// Formatted text. `append` is the monoid operation and may merge adjacent nodes.
pub trait CiteprocOutput: Clone + PartialEq + Default + std::fmt::Debug {
    fn is_blank(&self) -> bool;
    fn to_text(&self) -> String;
    fn from_text(t: &str) -> Self;
    fn append(&mut self, other: Self);
    /// Drops matching characters at the start.
    fn drop_text_while(&mut self, f: &dyn Fn(char) -> bool);
    /// Drops matching characters at the end.
    fn drop_text_while_end(&mut self, f: &dyn Fn(char) -> bool);
    fn font_variant(self, v: FontVariant) -> Self;
    fn font_style(self, v: FontStyle) -> Self;
    fn font_weight(self, v: FontWeight) -> Self;
    fn text_decoration(self, v: TextDecoration) -> Self;
    fn vertical_align(self, v: VerticalAlign) -> Self;
    fn text_case(self, lang: Option<&Lang>, case: TextCase) -> Self;
    fn display(self, d: Display) -> Self;
    fn quoted(self) -> Self;
    fn move_punctuation_inside_quotes(self) -> Self;
    fn in_note(self) -> Self;
    fn map_text(&mut self, f: &dyn Fn(&str) -> String);
    fn hyperlink(self, url: &str) -> Self;
    fn localize_quotes(self, quotes: &Quotes) -> Self;

    fn concat(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut it = parts.into_iter();
        let mut out = it.next().unwrap_or_default();
        for p in it {
            out.append(p);
        }
        out
    }
}
