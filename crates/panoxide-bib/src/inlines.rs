// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Pandoc.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! The pandoc AST's inlines as citation processor output.

use crate::case::{is_word_break, CaseState, CaseTransform, TextCase};
use crate::lang::Lang;
use crate::output::*;
use crate::unicode::is_alphanum;
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, text};
use panoxide_core::walk::{walk_inline, Visitor};

pub type Inlines = Vec<Inline>;

/// Text content: footnotes skipped, quotes as curly quotes, `<br` as a space.
pub fn to_text_into(ils: &[Inline], s: &mut String) {
    use Inline::*;
    for i in ils {
        match i {
            Str(t) | Code(_, t) | Math(_, t) => s.push_str(t),
            Space | SoftBreak | LineBreak => s.push(' '),
            RawInline(f, t) if f == "html" && t.starts_with("<br") => s.push(' '),
            Quoted(q, v) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote => ('\u{2018}', '\u{2019}'),
                    QuoteType::DoubleQuote => ('\u{201C}', '\u{201D}'),
                };
                s.push(open);
                to_text_into(v, s);
                s.push(close);
            }
            Cite(cs, v) => {
                for c in cs {
                    to_text_into(&c.prefix, s);
                    to_text_into(&c.suffix, s);
                }
                to_text_into(v, s);
            }
            RawInline(..) | Note(_) => {}
            i => to_text_into(children(i).unwrap_or(&[]), s),
        }
    }
}

/// Direct inline children of a container element.
pub fn children(i: &Inline) -> Option<&[Inline]> {
    use Inline::*;
    match i {
        Emph(x)
        | Underline(x)
        | Strong(x)
        | Strikeout(x)
        | Superscript(x)
        | Subscript(x)
        | SmallCaps(x)
        | Quoted(_, x)
        | Cite(_, x)
        | Link(_, x, _)
        | Image(_, x, _)
        | Span(_, x) => Some(x),
        _ => None,
    }
}

pub fn children_mut(i: &mut Inline) -> Option<&mut Inlines> {
    use Inline::*;
    match i {
        Emph(x)
        | Underline(x)
        | Strong(x)
        | Strikeout(x)
        | Superscript(x)
        | Subscript(x)
        | SmallCaps(x)
        | Quoted(_, x)
        | Cite(_, x)
        | Link(_, x, _)
        | Image(_, x, _)
        | Span(_, x) => Some(x),
        _ => None,
    }
}

pub fn class_attr(class: &str) -> Attr {
    Attr(String::new(), vec![class.to_string()], vec![])
}

fn span(class: &str, x: Inlines) -> Inlines {
    vec![Inline::Span(class_attr(class), x)]
}

fn is_plain_class(a: &Attr, class: &str) -> bool {
    a.0.is_empty() && a.2.is_empty() && a.1.len() == 1 && a.1[0] == class
}

/// Removes empty `Str`s at every level.
pub fn remove_empty_strs(ils: &mut Inlines) {
    struct V;
    impl Visitor for V {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            v.iter_mut().for_each(|i| walk_inline(self, i));
            v.retain(|i| !matches!(i, Inline::Str(s) if s.is_empty()));
        }
    }
    V.inlines(ils);
}

struct DropStart<'a> {
    f: &'a dyn Fn(char) -> bool,
    at_start: bool,
}

impl Visitor for DropStart<'_> {
    fn inline(&mut self, i: &mut Inline) {
        if !self.at_start {
            return;
        }
        match i {
            Inline::Str(t) => {
                *t = t.trim_start_matches(self.f).to_string();
                self.at_start = t.is_empty();
            }
            Inline::Space | Inline::SoftBreak => {
                if (self.f)(' ') {
                    *i = Inline::Str(String::new());
                } else {
                    self.at_start = false;
                    *i = Inline::Space;
                }
            }
            _ => {}
        }
    }
}

fn drop_end(ils: &mut [Inline], f: &dyn Fn(char) -> bool, at_end: &mut bool) {
    for i in ils.iter_mut().rev() {
        if !*at_end {
            return;
        }
        match i {
            Inline::Str(t) => {
                *t = t.trim_end_matches(f).to_string();
                *at_end = t.is_empty();
            }
            Inline::Space | Inline::SoftBreak => {
                if f(' ') {
                    *i = Inline::Str(String::new());
                } else {
                    *at_end = false;
                }
            }
            i => {
                if let Some(x) = children_mut(i) {
                    drop_end(x, f, at_end);
                }
            }
        }
    }
}

fn transform_case(ct: &mut CaseTransform, ils: &mut [Inline]) {
    for i in ils {
        match i {
            Inline::Str(t) => *t = ct.text(t),
            Inline::Space => {
                ct.advance(" ");
            }
            Inline::SmallCaps(x) | Inline::Superscript(x) | Inline::Subscript(x) => {
                ct.advance(&strs(x));
            }
            Inline::Span(attr, x) if attr.1.iter().any(|c| c == "nocase") => {
                if ct.state == CaseState::AfterWordChar && attr.1.len() == 1 {
                    *attr = Attr::empty();
                }
                ct.advance(&strs(x));
            }
            i => {
                if let Some(x) = children_mut(i) {
                    transform_case(ct, x);
                }
            }
        }
    }
}

/// Concatenated `Str` contents.
fn strs(ils: &[Inline]) -> String {
    fn go(ils: &[Inline], s: &mut String) {
        for i in ils {
            match i {
                Inline::Str(t) => s.push_str(t),
                i => go(children(i).unwrap_or(&[]), s),
            }
        }
    }
    let mut s = String::new();
    go(ils, &mut s);
    s
}

fn convert_quotes(ils: &mut Inlines, q: &Quotes, outer: bool) {
    for i in ils {
        match i {
            Inline::Span(a, x) if is_plain_class(a, "csl-quoted") => {
                convert_quotes(x, q, !outer);
                let (open, close) = if outer { &q.outer } else { &q.inner };
                x.insert(0, Inline::Str(open.clone()));
                x.push(Inline::Str(close.clone()));
            }
            i => {
                if let Some(x) = children_mut(i) {
                    convert_quotes(x, q, outer);
                }
            }
        }
    }
}

fn ends_with_punct(ils: &[Inline]) -> bool {
    if ils.is_empty() {
        return false;
    }
    let mut s = String::new();
    to_text_into(ils, &mut s);
    s.chars().next_back().is_none_or(|c| ".,;:!?".contains(c))
}

/// Moves a period or comma after a quotation into it, in one list.
fn move_punct(ils: &mut Inlines) {
    let mut out: Inlines = Vec::with_capacity(ils.len());
    let mut it = std::mem::take(ils).into_iter().peekable();
    while let Some(mut i) = it.next() {
        let quoted = match &mut i {
            Inline::Span(a, x) if is_plain_class(a, "csl-quoted") => Some(x),
            Inline::Quoted(_, x) => Some(x),
            _ => None,
        };
        let mut rest = None;
        if let (Some(x), Some(Inline::Str(t))) = (quoted, it.peek_mut()) {
            if t.starts_with(['.', ',']) {
                let c = t.remove(0);
                if !ends_with_punct(x) {
                    x.push(Inline::Str(c.to_string()));
                }
                let t = std::mem::take(t);
                it.next();
                rest = (!t.is_empty()).then_some(Inline::Str(t));
            }
        }
        out.push(i);
        out.extend(rest);
    }
    *ils = out;
}

impl CiteprocOutput for Inlines {
    fn is_blank(&self) -> bool {
        self.is_empty()
    }
    fn to_text(&self) -> String {
        let mut s = String::new();
        to_text_into(self, &mut s);
        s
    }
    fn from_text(t: &str) -> Self {
        text(t)
    }
    fn append(&mut self, other: Self) {
        append_inlines(self, other);
    }
    fn drop_text_while(&mut self, f: &dyn Fn(char) -> bool) {
        DropStart { f, at_start: true }.inlines(self);
        remove_empty_strs(self);
    }
    fn drop_text_while_end(&mut self, f: &dyn Fn(char) -> bool) {
        drop_end(self, f, &mut true);
        remove_empty_strs(self);
    }
    fn font_variant(self, v: FontVariant) -> Self {
        match v {
            FontVariant::Normal => self,
            FontVariant::SmallCaps => vec![Inline::SmallCaps(self)],
        }
    }
    fn font_style(self, v: FontStyle) -> Self {
        match v {
            FontStyle::Normal => self,
            FontStyle::Italic | FontStyle::Oblique => vec![Inline::Emph(self)],
        }
    }
    fn font_weight(self, v: FontWeight) -> Self {
        match v {
            FontWeight::Normal | FontWeight::Light => self,
            FontWeight::Bold => vec![Inline::Strong(self)],
        }
    }
    fn text_decoration(self, v: TextDecoration) -> Self {
        match v {
            TextDecoration::None => span("nodecoration", self),
            TextDecoration::Underline => vec![Inline::Underline(self)],
        }
    }
    fn vertical_align(self, v: VerticalAlign) -> Self {
        match v {
            VerticalAlign::Baseline => self,
            VerticalAlign::Sup => vec![Inline::Superscript(self)],
            VerticalAlign::Sub => vec![Inline::Subscript(self)],
        }
    }
    fn text_case(mut self, lang: Option<&Lang>, case: TextCase) -> Self {
        if case == TextCase::PreserveCase {
            return span("nocase", self);
        }
        let mut ct = CaseTransform::new(lang, case);
        let n = self.len();
        let last_word = n > 1 && matches!(self.last(), Some(Inline::Str(t)) if !t.contains(is_word_break));
        if last_word {
            transform_case(&mut ct, &mut self[..n - 1]);
            if matches!(ct.state, CaseState::AfterWordEnd | CaseState::StartSentence | CaseState::Start) {
                ct.state = CaseState::BeforeLastWord;
            }
            transform_case(&mut ct, &mut self[n - 1..]);
        } else {
            transform_case(&mut ct, &mut self);
        }
        self
    }
    fn display(self, d: Display) -> Self {
        span(
            match d {
                Display::Block => "csl-block",
                Display::LeftMargin => "csl-left-margin",
                Display::RightInline => "csl-right-inline",
                Display::Indent => "csl-indent",
            },
            self,
        )
    }
    fn quoted(self) -> Self {
        span("csl-quoted", self)
    }
    fn move_punctuation_inside_quotes(mut self) -> Self {
        struct V;
        impl Visitor for V {
            fn inlines(&mut self, v: &mut Vec<Inline>) {
                v.iter_mut().for_each(|i| walk_inline(self, i));
                move_punct(v);
            }
        }
        V.inlines(&mut self);
        move_punct(&mut self);
        self
    }
    fn in_note(self) -> Self {
        span("csl-note", self)
    }
    fn map_text(&mut self, f: &dyn Fn(&str) -> String) {
        struct V<'a>(&'a dyn Fn(&str) -> String);
        impl Visitor for V<'_> {
            fn inline(&mut self, i: &mut Inline) {
                if let Inline::Str(t) = i {
                    *t = (self.0)(t);
                }
            }
        }
        V(f).inlines(self);
    }
    fn hyperlink(self, url: &str) -> Self {
        vec![Inline::Link(Attr::empty(), self, Target(url.to_string(), String::new()))]
    }
    fn localize_quotes(mut self, quotes: &Quotes) -> Self {
        convert_quotes(&mut self, quotes, true);
        self
    }
}

/// True when the text has at least one letter or digit.
pub fn has_alphanum(ils: &[Inline]) -> bool {
    let mut s = String::new();
    to_text_into(ils, &mut s);
    s.contains(is_alphanum)
}
