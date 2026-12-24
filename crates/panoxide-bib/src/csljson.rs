// Ported from citeproc 0.14.1 (Haskell), module Citeproc.CslJson.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Rich text in CSL JSON: a small HTML-like markup inside JSON strings.

use crate::case::{is_word_break, CaseState, CaseTransform, TextCase};
use crate::lang::Lang;
use crate::markup::superscript_char;
use crate::output::*;

/// Formatting applied to a [`CslNode::Fmt`] node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CslFmt {
    Quoted,
    Italic,
    Normal,
    Bold,
    Underline,
    NoDecoration,
    SmallCaps,
    Baseline,
    Sup,
    Sub,
    NoCase,
    Div(String),
    Link(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CslNode {
    Text(String),
    Fmt(CslFmt, CslJson),
}

/// A sequence of formatted pieces.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CslJson(pub Vec<CslNode>);

impl CslJson {
    fn wrap(self, f: CslFmt) -> Self {
        CslJson(vec![CslNode::Fmt(f, self)])
    }

    fn first_text(&mut self) -> Option<&mut String> {
        self.0.iter_mut().find_map(|n| match n {
            CslNode::Text(t) => Some(t),
            CslNode::Fmt(_, x) => x.first_text(),
        })
    }

    fn push_text(&self, out: &mut String) {
        for n in &self.0 {
            match n {
                CslNode::Text(t) => out.push_str(t),
                CslNode::Fmt(_, x) => x.push_text(out),
            }
        }
    }

    fn transform_case(&mut self, ct: &mut CaseTransform, level: usize) {
        let n = self.0.len();
        for i in 0..n {
            match &mut self.0[i] {
                CslNode::Text(t) => *t = ct.text(t),
                CslNode::Fmt(
                    CslFmt::Quoted | CslFmt::Italic | CslFmt::Normal | CslFmt::Bold | CslFmt::Underline,
                    x,
                ) => x.transform_case(ct, level + 1),
                CslNode::Fmt(_, x) => {
                    ct.advance(&x.to_text());
                }
            }
            if level == 0
                && i + 1 < n
                && matches!(ct.state, CaseState::AfterWordEnd | CaseState::StartSentence | CaseState::Start)
                && !self.0[i + 1..].iter().any(has_word_break)
            {
                ct.state = CaseState::BeforeLastWord;
            }
        }
    }

    fn quotes(self, q: &Quotes, outer: bool) -> CslJson {
        let mut out = Vec::with_capacity(self.0.len());
        for n in self.0 {
            match n {
                CslNode::Fmt(CslFmt::Quoted, x) => {
                    let (open, close) = if outer { &q.outer } else { &q.inner };
                    out.push(CslNode::Text(open.clone()));
                    out.extend(x.quotes(q, !outer).0);
                    out.push(CslNode::Text(close.clone()));
                }
                CslNode::Fmt(f, x) if !matches!(f, CslFmt::Link(_)) => {
                    out.push(CslNode::Fmt(f, x.quotes(q, outer)))
                }
                n => out.push(n),
            }
        }
        CslJson(out)
    }
}

fn has_word_break(n: &CslNode) -> bool {
    match n {
        CslNode::Text(t) => t.contains(is_word_break),
        CslNode::Fmt(_, x) => x.0.iter().any(has_word_break),
    }
}

impl CiteprocOutput for CslJson {
    fn is_blank(&self) -> bool {
        self.0.iter().all(|n| matches!(n, CslNode::Text(t) if t.is_empty()))
    }
    fn to_text(&self) -> String {
        let mut s = String::new();
        self.push_text(&mut s);
        s
    }
    fn from_text(t: &str) -> Self {
        CslJson(if t.is_empty() { vec![] } else { vec![CslNode::Text(t.to_string())] })
    }
    fn append(&mut self, other: Self) {
        self.0.extend(other.0);
    }
    fn drop_text_while(&mut self, f: &dyn Fn(char) -> bool) {
        if let Some(t) = self.first_text() {
            *t = t.trim_start_matches(f).to_string();
        }
    }
    fn drop_text_while_end(&mut self, f: &dyn Fn(char) -> bool) {
        match self.0.last_mut() {
            Some(CslNode::Text(t)) => *t = t.trim_end_matches(f).to_string(),
            Some(CslNode::Fmt(_, x)) => x.drop_text_while_end(f),
            None => {}
        }
    }
    fn font_variant(self, v: FontVariant) -> Self {
        match v {
            FontVariant::Normal => self,
            FontVariant::SmallCaps => self.wrap(CslFmt::SmallCaps),
        }
    }
    fn font_style(self, v: FontStyle) -> Self {
        match v {
            FontStyle::Normal => self.wrap(CslFmt::Normal),
            FontStyle::Italic | FontStyle::Oblique => self.wrap(CslFmt::Italic),
        }
    }
    fn font_weight(self, v: FontWeight) -> Self {
        match v {
            FontWeight::Normal | FontWeight::Light => self,
            FontWeight::Bold => self.wrap(CslFmt::Bold),
        }
    }
    fn text_decoration(self, v: TextDecoration) -> Self {
        self.wrap(match v {
            TextDecoration::None => CslFmt::NoDecoration,
            TextDecoration::Underline => CslFmt::Underline,
        })
    }
    fn vertical_align(self, v: VerticalAlign) -> Self {
        self.wrap(match v {
            VerticalAlign::Baseline => CslFmt::Baseline,
            VerticalAlign::Sup => CslFmt::Sup,
            VerticalAlign::Sub => CslFmt::Sub,
        })
    }
    fn text_case(mut self, lang: Option<&Lang>, case: TextCase) -> Self {
        if case == TextCase::PreserveCase {
            return self.wrap(CslFmt::NoCase);
        }
        self.transform_case(&mut CaseTransform::new(lang, case), 0);
        self
    }
    fn display(self, d: Display) -> Self {
        let class = match d {
            Display::Block => "block",
            Display::LeftMargin => "left-margin",
            Display::RightInline => "right-inline",
            Display::Indent => "indent",
        };
        self.wrap(CslFmt::Div(class.into()))
    }
    fn quoted(self) -> Self {
        self.wrap(CslFmt::Quoted)
    }
    fn move_punctuation_inside_quotes(self) -> Self {
        // Built back to front: each quoted piece looks at the already processed text after it.
        let mut rev: Vec<CslNode> = Vec::with_capacity(self.0.len());
        for n in self.0.into_iter().rev() {
            match n {
                CslNode::Fmt(CslFmt::Quoted, mut x) => {
                    if let Some(CslNode::Text(t)) = rev.last_mut() {
                        if t.starts_with(['.', ',']) {
                            x.0.push(CslNode::Text(t.remove(0).to_string()));
                        }
                    }
                    rev.push(CslNode::Fmt(CslFmt::Quoted, x.move_punctuation_inside_quotes()));
                }
                CslNode::Fmt(f, x) => rev.push(CslNode::Fmt(f, x.move_punctuation_inside_quotes())),
                n => rev.push(n),
            }
        }
        rev.reverse();
        CslJson(rev)
    }
    fn in_note(self) -> Self {
        self
    }
    fn map_text(&mut self, f: &dyn Fn(&str) -> String) {
        for n in &mut self.0 {
            match n {
                CslNode::Text(t) => *t = f(t),
                CslNode::Fmt(_, x) => x.map_text(f),
            }
        }
    }
    fn hyperlink(self, url: &str) -> Self {
        self.wrap(CslFmt::Link(url.to_string()))
    }
    fn localize_quotes(self, quotes: &Quotes) -> Self {
        self.quotes(quotes, true)
    }
}

/// Which formats are currently off, so that nested formatting flips back.
#[derive(Clone, Copy)]
struct RenderContext {
    outer_quotes: bool,
    italics: bool,
    bold: bool,
    small_caps: bool,
}

/// Renders to the HTML-like markup. `escape` turns `<`, `>` and `&` into entities.
pub fn render_csl_json(escape: bool, quotes: &Quotes, x: &CslJson) -> String {
    let mut out = String::new();
    let ctx = RenderContext { outer_quotes: true, italics: true, bold: true, small_caps: true };
    render(escape, quotes, ctx, x, &mut out);
    out
}

fn render(escape: bool, q: &Quotes, ctx: RenderContext, x: &CslJson, out: &mut String) {
    let wrap = |out: &mut String, open: &str, ctx: RenderContext, x: &CslJson, close: &str| {
        out.push_str(open);
        render(escape, q, ctx, x, out);
        out.push_str(close);
    };
    for n in &x.0 {
        let (f, x) = match n {
            CslNode::Text(t) => {
                let mut cs = t.chars();
                match (cs.next().and_then(superscript_char), cs.next()) {
                    (Some(sup), None) => {
                        out.push_str("<sup>");
                        out.push_str(sup);
                        out.push_str("</sup>");
                    }
                    _ if escape => {
                        for c in t.chars() {
                            match c {
                                '<' => out.push_str("&#60;"),
                                '>' => out.push_str("&#62;"),
                                '&' => out.push_str("&#38;"),
                                c => out.push(c),
                            }
                        }
                    }
                    _ => out.push_str(t),
                }
                continue;
            }
            CslNode::Fmt(f, x) => (f, x),
        };
        match f {
            CslFmt::Quoted => {
                let (open, close) = if ctx.outer_quotes { &q.outer } else { &q.inner };
                wrap(out, open, RenderContext { outer_quotes: !ctx.outer_quotes, ..ctx }, x, close);
            }
            CslFmt::Normal if ctx.italics => render(escape, q, ctx, x, out),
            CslFmt::Normal => wrap(out, "<span style=\"font-style:normal;\">", ctx, x, "</span>"),
            CslFmt::Italic if ctx.italics => {
                wrap(out, "<i>", RenderContext { italics: false, ..ctx }, x, "</i>")
            }
            CslFmt::Italic => {
                let c = RenderContext { italics: true, ..ctx };
                wrap(out, "<span style=\"font-style:normal;\">", c, x, "</span>")
            }
            CslFmt::Bold if ctx.bold => wrap(out, "<b>", RenderContext { bold: false, ..ctx }, x, "</b>"),
            CslFmt::Bold => {
                let c = RenderContext { bold: true, ..ctx };
                wrap(out, "<span style=\"font-weight:normal;\">", c, x, "</span>")
            }
            CslFmt::Underline => wrap(out, "<u>", ctx, x, "</u>"),
            CslFmt::NoDecoration => {
                let mut open = String::from("<span style=\"");
                for (on, css) in [
                    (ctx.small_caps, "font-variant:normal;"),
                    (ctx.bold, "font-weight:normal;"),
                    (ctx.italics, "font-style:normal;"),
                ] {
                    if !on {
                        open.push_str(css);
                    }
                }
                open.push_str("\">");
                wrap(out, &open, ctx, x, "</span>")
            }
            CslFmt::SmallCaps => {
                let open = if ctx.small_caps {
                    "<span style=\"font-variant:small-caps;\">"
                } else {
                    "<span style=\"font-variant:normal;\">"
                };
                wrap(out, open, RenderContext { small_caps: !ctx.small_caps, ..ctx }, x, "</span>")
            }
            CslFmt::Sup => wrap(out, "<sup>", ctx, x, "</sup>"),
            CslFmt::Sub => wrap(out, "<sub>", ctx, x, "</sub>"),
            CslFmt::Baseline => wrap(out, "<span class=\"baseline\">", ctx, x, "</span>"),
            CslFmt::Div(t) => wrap(out, &format!("<div class=\"csl-{t}\">"), ctx, x, "</div>"),
            CslFmt::Link(t) => wrap(out, &format!("<a href=\"{t}\">"), ctx, x, "</a>"),
            CslFmt::NoCase => render(escape, q, ctx, x, out),
        }
    }
}
