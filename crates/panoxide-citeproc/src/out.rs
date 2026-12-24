// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Types (Output and rendering).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Intermediate output of the evaluator and its rendering to formatted text.

use crate::types::*;
use panoxide_bib::case::TextCase;
use panoxide_bib::lang::Lang;
use panoxide_bib::markup::parse_csl_json;
use panoxide_bib::model::{Date, Name, Variable};
use panoxide_bib::output::*;
use panoxide_bib::unicode::*;
use std::rc::Rc;

/// Evaluated piece of a citation or bibliography entry.
#[derive(Debug, Clone, PartialEq)]
pub enum Out<O> {
    Formatted(Formatting, Vec<Out<O>>),
    Linked(String, Vec<Out<O>>),
    InNote(Box<Out<O>>),
    Literal(O),
    Tagged(Tag, Box<Out<O>>),
    Null,
}

/// What a piece of output stands for; needed for disambiguation, collapsing and linking.
#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Term(Rc<Term>),
    CitationNumber(i64),
    CitationLabel,
    Title,
    Item(CitationItemType, Str),
    Name(Rc<Name>),
    Names(Variable, Rc<NamesFormat>, Rc<Vec<Name>>),
    Date(Rc<Date>),
    YearSuffix(i64),
    Locator,
    Prefix,
    Suffix,
}

impl<O: CiteprocOutput> Out<O> {
    pub fn is_null(&self) -> bool {
        matches!(self, Out::Null)
    }

    pub fn text(t: &str) -> Self {
        Out::Literal(O::from_text(t))
    }

    pub fn tagged(tag: Tag, x: Out<O>) -> Self {
        Out::Tagged(tag, Box::new(x))
    }

    /// Drops null pieces; no node is added around a single unformatted piece.
    pub fn formatted(f: Formatting, mut xs: Vec<Out<O>>) -> Self {
        xs.retain(|x| !x.is_null());
        match xs.len() {
            0 => Out::Null,
            1 if f.is_default() => xs.remove(0),
            _ => Out::Formatted(f, xs),
        }
    }

    pub fn grouped(xs: Vec<Out<O>>) -> Self {
        Out::formatted(Formatting::default(), xs)
    }

    fn children(&self) -> &[Out<O>] {
        match self {
            Out::Formatted(_, xs) | Out::Linked(_, xs) => xs,
            Out::InNote(x) | Out::Tagged(_, x) => std::slice::from_ref(x),
            Out::Literal(_) | Out::Null => &[],
        }
    }

    /// Visits all nodes in document order, parents first. Stops when `f` returns false.
    pub fn visit<'a>(&'a self, f: &mut dyn FnMut(&'a Out<O>) -> bool) -> bool {
        f(self) && self.children().iter().all(|x| x.visit(f))
    }

    pub fn find<'a, T>(&'a self, mut f: impl FnMut(&'a Out<O>) -> Option<T>) -> Option<T> {
        let mut found = None;
        self.visit(&mut |x| {
            found = f(x);
            found.is_none()
        });
        found
    }

    pub fn collect<'a, T>(&'a self, mut f: impl FnMut(&'a Out<O>) -> Option<T>) -> Vec<T> {
        let mut v = Vec::new();
        self.visit(&mut |x| {
            v.extend(f(x));
            true
        });
        v
    }

    /// Rewrites all nodes, children first.
    pub fn transform(self, f: &mut dyn FnMut(Out<O>) -> Out<O>) -> Out<O> {
        let mapped = match self {
            Out::Formatted(fmt, xs) => Out::Formatted(fmt, xs.into_iter().map(|x| x.transform(f)).collect()),
            Out::Linked(u, xs) => Out::Linked(u, xs.into_iter().map(|x| x.transform(f)).collect()),
            Out::InNote(x) => Out::InNote(Box::new(x.transform(f))),
            Out::Tagged(t, x) => Out::Tagged(t, Box::new(x.transform(f))),
            x => x,
        };
        f(mapped)
    }

    /// First element tagged as names: the "author" of the cite.
    pub fn authors(&self) -> Out<O> {
        self.find(|x| matches!(x, Out::Tagged(Tag::Names(..), _)).then(|| x.clone())).unwrap_or(Out::Null)
    }

    /// Text without formatting; pieces are separated by spaces.
    pub fn to_text(&self) -> String {
        match self {
            Out::Null => String::new(),
            Out::Literal(x) => x.to_text(),
            Out::Tagged(_, x) | Out::InNote(x) => x.to_text(),
            Out::Formatted(_, xs) | Out::Linked(_, xs) => {
                let mut s = String::new();
                for (i, x) in xs.iter().enumerate() {
                    if i > 0 {
                        s.push(' ');
                    }
                    s.push_str(&x.to_text());
                }
                s
            }
        }
    }
}

/// Link target for the kinds of identifiers a reference can have.
pub fn identifier_url(variable: &str, value: &str) -> String {
    let prefix = match variable {
        "doi" => "https://doi.org/",
        "pmcid" => "https://www.ncbi.nlm.nih.gov/pmc/articles/",
        "pmid" => "https://www.ncbi.nlm.nih.gov/pubmed/",
        _ => "https://",
    };
    if value.is_empty() || value.contains("://") {
        value.to_string()
    } else {
        format!("{prefix}{value}")
    }
}

/// Turns [`Out`] into formatted text.
pub struct Renderer<'a> {
    pub options: CiteprocOptions,
    pub quotes: Quotes,
    pub lang: Option<&'a Lang>,
}

impl<'a> Renderer<'a> {
    pub fn new(options: CiteprocOptions, locale: &'a Locale) -> Self {
        Renderer { options, quotes: locale.quotes(), lang: locale.language.as_ref() }
    }

    pub fn render<O: CiteprocOutput>(&self, x: &Out<O>) -> O {
        match x {
            Out::Null => O::default(),
            Out::Literal(x) => x.clone(),
            Out::Tagged(Tag::Item(type_, id), x)
                if self.options.link_citations && *type_ != CitationItemType::AuthorOnly =>
            {
                self.render(x).hyperlink(&format!("#ref-{id}"))
            }
            // Keeps names starting with a lowercase letter from being capitalized in footnotes.
            Out::Tagged(Tag::Names(_, _, ns), x) if ns.iter().any(has_nonstandard_case) => {
                self.render(x).text_case(None, TextCase::PreserveCase)
            }
            Out::Tagged(_, x) => self.render(x),
            Out::Formatted(f, xs) => {
                if let ([Out::Linked(url, ys)], true) = (&xs[..], self.options.link_bibliography) {
                    // A prefix such as https://doi.org/ that completes the target belongs in the link.
                    let anchor: String = ys.iter().map(Out::to_text).collect();
                    if url.strip_suffix(anchor.as_str()) == Some(f.prefix.as_deref().unwrap_or("")) {
                        return self.render(&Out::Linked(url.clone(), vec![Out::Formatted(f.clone(), ys.clone())]));
                    }
                }
                self.format(f, self.join(xs, f.delimiter.as_deref()))
            }
            Out::Linked(url, xs) => {
                let x = self.fix_punct(xs.iter().map(|x| self.render(x)).collect());
                if self.options.link_bibliography {
                    x.hyperlink(url)
                } else {
                    x
                }
            }
            Out::InNote(x) => {
                let mut x = self.render(x);
                x.drop_text_while(&|c| matches!(c, ',' | ';' | '.' | ':'));
                x.drop_text_while(&is_space);
                x.in_note()
            }
        }
    }

    fn join<O: CiteprocOutput>(&self, xs: &[Out<O>], delimiter: Option<&str>) -> O {
        let empty = O::default();
        let mut ys: Vec<O> = xs.iter().map(|x| self.render(x)).filter(|x| *x != empty).collect();
        if let Some(d) = delimiter {
            let d = O::from_text(d);
            let mut out = Vec::with_capacity(ys.len() * 2);
            for (i, y) in ys.into_iter().enumerate() {
                if i > 0 && !y.to_text().starts_with([',', ';', '.']) {
                    out.push(d.clone());
                }
                out.push(y);
            }
            ys = out;
        }
        self.fix_punct(ys)
    }

    pub fn format<O: CiteprocOutput>(&self, f: &Formatting, mut x: O) -> O {
        if x.is_blank() {
            return O::default();
        }
        if f.strip_periods {
            x.map_text(&|t| t.replace('.', ""));
        }
        if f.affixes_inside {
            x = self.affixes(f, x);
        }
        if let Some(v) = f.font_style {
            x = x.font_style(v);
        }
        if let Some(v) = f.text_case {
            x = x.text_case(f.lang.as_deref(), v);
        }
        if let Some(v) = f.font_variant {
            x = x.font_variant(v);
        }
        if let Some(v) = f.font_weight {
            x = x.font_weight(v);
        }
        if let Some(v) = f.text_decoration {
            x = x.text_decoration(v);
        }
        if let Some(v) = f.vertical_align {
            x = x.vertical_align(v);
        }
        if f.quotes {
            x = x.quoted();
        }
        if !f.affixes_inside {
            x = self.affixes(f, x);
        }
        if let Some(v) = f.display {
            x = x.display(v);
        }
        x
    }

    fn affixes<O: CiteprocOutput>(&self, f: &Formatting, mut x: O) -> O {
        if let Some(s) = &f.suffix {
            x = self.fix_punct(vec![x, parse_csl_json(&self.quotes, self.lang, s)]);
        }
        if let Some(p) = &f.prefix {
            x = self.fix_punct(vec![parse_csl_json(&self.quotes, self.lang, p), x]);
        }
        x
    }

    /// Concatenates, removing duplicate punctuation where two pieces meet.
    fn fix_punct<O: CiteprocOutput>(&self, xs: Vec<O>) -> O {
        let mut it = xs.into_iter();
        let mut done: Vec<O> = Vec::new();
        let mut x = match it.next() {
            Some(x) => x,
            None => return O::default(),
        };
        for mut y in it {
            loop {
                let start = y.to_text().chars().next().unwrap_or('\u{FFFD}');
                let text = x.to_text();
                let last = text.chars().next_back().unwrap_or('\u{FFFD}');
                let end = if start == '.' { terminal_before_quote(&text).unwrap_or(last) } else { last };
                match resolve(end, start) {
                    Keep::Both => {}
                    Keep::First => {
                        let mut trimmed = y.clone();
                        trimmed.drop_text_while(&|c| c == start);
                        if trimmed != y {
                            y = trimmed;
                            continue;
                        }
                    }
                    Keep::Second => {
                        let mut trimmed = x.clone();
                        trimmed.drop_text_while_end(&|c| c == end);
                        if trimmed != x {
                            x = trimmed;
                            continue;
                        }
                    }
                }
                break;
            }
            done.push(std::mem::replace(&mut x, y));
        }
        done.push(x);
        O::concat(done)
    }
}

enum Keep {
    First,
    Second,
    Both,
}

fn resolve(end: char, start: char) -> Keep {
    match (end, start) {
        ('!', '.' | ':' | '!') | ('?', '.' | ':' | '?') | (':', '.' | ':') | (';', ':' | '.' | ';') => Keep::First,
        ('.', '.') | (',', ',') => Keep::First,
        (':' | ';', '!' | '?') | (' ', ' ' | ',' | '.') => Keep::Second,
        _ => Keep::Both,
    }
}

/// Last character before a closing quotation mark at the end of the text.
fn terminal_before_quote(t: &str) -> Option<char> {
    let quote = |c: char| c == '"' || c == '\'' || is_final_quote(c);
    let trimmed = t.trim_end_matches(is_space);
    trimmed.chars().next_back().filter(|c| quote(*c))?;
    trimmed.trim_end_matches(|c| is_space(c) || quote(c)).chars().next_back()
}

fn has_nonstandard_case(n: &Name) -> bool {
    let lower = |s: &Option<String>| s.as_deref().and_then(|s| s.chars().find(|c| is_letter(*c))).is_some_and(is_lower);
    lower(&n.given) || lower(&n.family) || lower(&n.literal)
}
