//! Finds the locator in the suffix of a citation, e.g. `p. 3` in `[@doe, p. 3 and more]`.

use crate::types::{Locale, TermForm};
use panoxide_bib::csljson::render_csl_json;
use panoxide_bib::meta::{inlines_to_csl_json, MathMarkup};
use panoxide_bib::output::{CiteprocOutput, Quotes};
use panoxide_bib::unicode::*;
use panoxide_core::ast::Inline;
use std::collections::HashMap;

/// Locator types whose terms are recognized; of ambiguous terms the first type counts.
const LABELS: &[&str] = &[
    "book",
    "chapter",
    "column",
    "figure",
    "folio",
    "issue",
    "line",
    "note",
    "opus",
    "page",
    "number-of-pages",
    "paragraph",
    "part",
    "section",
    "sub-verbo",
    "verse",
    "volume",
];

/// Locator types by their case-folded terms.
pub struct LocatorTerms(HashMap<String, &'static str>);

impl LocatorTerms {
    pub fn new(locale: &Locale) -> Self {
        let mut map = HashMap::new();
        for label in LABELS {
            for (term, text) in locale.terms.get(*label).into_iter().flatten() {
                if matches!(term.form, TermForm::Long | TermForm::Short | TermForm::Symbol) && !text.is_empty() {
                    map.entry(fold_case(text)).or_insert(*label);
                }
            }
        }
        LocatorTerms(map)
    }
}

/// Label, locator and the rest of a suffix.
#[derive(Debug, PartialEq)]
pub struct Locator {
    pub label: String,
    pub locator: String,
}

#[derive(Debug, Clone)]
enum Token {
    /// Text without punctuation or spaces.
    Word(String),
    Punct(char),
    Space(Inline),
    /// Formatted text, which is not looked into.
    Formatted(Inline, String),
    /// Something that cannot be part of a locator.
    Opaque(Inline),
}

impl Token {
    fn into_inline(self) -> Inline {
        match self {
            Token::Word(s) => Inline::Str(s),
            Token::Punct(c) => Inline::Str(c.to_string()),
            Token::Space(i) | Token::Formatted(i, _) | Token::Opaque(i) => i,
        }
    }
    fn is_punct(&self, c: char) -> bool {
        matches!(self, Token::Punct(d) if *d == c)
    }
    fn is_space(&self) -> bool {
        matches!(self, Token::Space(_))
    }
    /// Text as it appears in terms.
    fn push_text(&self, s: &mut String) {
        match self {
            Token::Word(t) | Token::Formatted(_, t) => s.push_str(t),
            Token::Punct(c) => s.push(*c),
            Token::Space(Inline::Str(t)) => s.push_str(t),
            Token::Space(_) => s.push(' '),
            Token::Opaque(_) => {}
        }
    }
}

fn tokenize(ils: &[Inline]) -> Vec<Token> {
    let mut out = Vec::new();
    for i in ils {
        match i {
            Inline::Str(t) => {
                let mut word = String::new();
                for c in t.chars() {
                    let punct = is_punctuation(c) && c != ':';
                    if !punct && c != '\u{a0}' {
                        word.push(c);
                        continue;
                    }
                    if !word.is_empty() {
                        out.push(Token::Word(std::mem::take(&mut word)));
                    }
                    out.push(if punct { Token::Punct(c) } else { Token::Space(Inline::Str(c.to_string())) });
                }
                if !word.is_empty() {
                    out.push(Token::Word(word));
                }
            }
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(Token::Space(i.clone())),
            Inline::Math(..) | Inline::RawInline(..) => out.push(Token::Opaque(i.clone())),
            i => out.push(Token::Formatted(i.clone(), vec![i.clone()].to_text())),
        }
    }
    out
}

/// Splits a suffix into a locator, if there is one, and the remaining suffix.
pub fn split_locator(terms: &LocatorTerms, suffix: &[Inline]) -> (Option<Locator>, Vec<Inline>) {
    let toks = tokenize(suffix);
    let mut pos = usize::from(toks.first().is_some_and(|t| t.is_punct(',')));
    pos += toks[pos..].iter().take_while(|t| t.is_space()).count();
    let found = if toks.get(pos).is_some_and(|t| t.is_punct('{')) {
        braced(terms, &toks, pos)
    } else {
        integrated(terms, &toks, pos)
    };
    match found {
        Some((loc, end)) => (loc, toks.into_iter().skip(end).map(Token::into_inline).collect()),
        None => (None, suffix.to_vec()),
    }
}

/// Terms at a position from the shortest to the longest: their types and where they end.
fn labels(terms: &LocatorTerms, toks: &[Token], pos: usize) -> Vec<(&'static str, usize)> {
    let mut text = String::new();
    let mut found = Vec::new();
    for (i, t) in toks.iter().enumerate().skip(pos) {
        if matches!(t, Token::Opaque(_)) || text.len() > 60 {
            break;
        }
        t.push_text(&mut text);
        if let Some(l) = terms.0.get(&fold_case(text.trim())) {
            if !t.is_space() {
                found.push((*l, i + 1));
            }
        }
    }
    found
}

/// Everything up to the matching brace. Empty braces prevent the search for a locator.
fn braced(terms: &LocatorTerms, toks: &[Token], pos: usize) -> Option<(Option<Locator>, usize)> {
    let end = matching_brace(toks, pos)?;
    let mut inner = &toks[pos + 1..end];
    while inner.first().is_some_and(Token::is_space) {
        inner = &inner[1..];
    }
    while inner.last().is_some_and(Token::is_space) {
        inner = &inner[..inner.len() - 1];
    }
    if inner.is_empty() {
        return Some((None, end + 1));
    }
    let (label, start) = labels(terms, inner, 0).pop().unwrap_or(match &inner[0] {
        Token::Word(w) if w.len() == 1 && w.as_bytes()[0].is_ascii_digit() => ("page", 0),
        _ => ("", 0),
    });
    let content: Vec<Inline> = inner[start..].iter().cloned().map(Token::into_inline).collect();
    let quotes = Quotes { outer: ("\"".into(), "\"".into()), inner: ("'".into(), "'".into()) };
    let markup = render_nocase(&quotes, &content);
    let locator = Locator { label: label.into(), locator: markup.trim().to_string() };
    Some((Some(locator), end + 1))
}

/// The brace closing the one at a position. Nested brackets can only hold a single word.
fn matching_brace(toks: &[Token], pos: usize) -> Option<usize> {
    let mut i = pos + 1;
    loop {
        match toks.get(i)? {
            Token::Punct('}') => return Some(i),
            Token::Punct(']') => return None,
            Token::Punct(c @ ('{' | '[')) => {
                let close = if *c == '{' { '}' } else { ']' };
                i += if toks.get(i + 1)?.is_punct(close) { 1 } else { 2 };
                if !toks.get(i)?.is_punct(close) {
                    return None;
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// CSL JSON markup, including spans protected from case changes.
fn render_nocase(quotes: &Quotes, ils: &[Inline]) -> String {
    ils.iter()
        .map(|i| match i {
            Inline::Span(a, x) if a.1.iter().any(|c| c == "nocase") => {
                format!("<span class=\"nocase\">{}</span>", render_nocase(quotes, x))
            }
            i => render_csl_json(false, quotes, &inlines_to_csl_json(std::slice::from_ref(i), MathMarkup::Bare)),
        })
        .collect()
}

/// A label followed by numbers, or numbers alone.
fn integrated(terms: &LocatorTerms, toks: &[Token], pos: usize) -> Option<(Option<Locator>, usize)> {
    let labels = labels(terms, toks, pos);
    if labels.is_empty() {
        return numbers(toks, "page", pos, false);
    }
    // In Czech, `s.v. 3` has the label `s.v.`, but `s.v.` alone is page v.
    labels.into_iter().rev().find_map(|(label, start)| numbers(toks, label, start, true))
}

fn numbers(toks: &[Token], label: &str, start: usize, labeled: bool) -> Option<(Option<Locator>, usize)> {
    let start = start + toks[start..].iter().take_while(|t| t.is_space()).count();
    let mut end = word(toks, start, labeled)?;
    loop {
        // Words are separated by a space, a comma, or both.
        let mut next = end;
        if toks.get(next).is_some_and(|t| t.is_punct(',')) {
            next += 1;
        }
        if toks.get(next).is_some_and(Token::is_space) {
            next += 1;
        }
        if next == end {
            break;
        }
        match word(toks, next, labeled) {
            Some(e) => end = e,
            None => break,
        }
    }
    let mut text = String::new();
    toks[start..end].iter().for_each(|t| t.push_text(&mut text));
    let locator = Locator { label: label.into(), locator: text.trim().replace('\u{a0}', " ") };
    Some((Some(locator), end))
}

/// End of a word that has a digit or, after a label, starts with a roman numeral.
fn word(toks: &[Token], start: usize, labeled: bool) -> Option<usize> {
    let mut i = start;
    let mut in_first_range_part = true;
    let mut ok = false;
    while let Some(t) = toks.get(i) {
        if let Token::Punct(c @ ('(' | '[' | '{')) = t {
            match bracketed(toks, i, *c) {
                Some(end) => {
                    ok |= toks[i..end].iter().any(|t| is_number(t, labeled && in_first_range_part));
                    i = end;
                    continue;
                }
                None => break,
            }
        }
        if !continues_word(toks, i) {
            break;
        }
        in_first_range_part &= !matches!(t, Token::Punct('-' | '\u{2013}'));
        let after_formatted = i > start && matches!(toks[i - 1], Token::Formatted(..));
        let roman = labeled && in_first_range_part && !after_formatted;
        ok |= is_number(t, roman);
        i += 1;
    }
    (ok && i > start).then_some(i)
}

/// Text, dashes, and periods that are followed by more of the word.
fn continues_word(toks: &[Token], i: usize) -> bool {
    match toks.get(i) {
        Some(Token::Word(_) | Token::Formatted(..) | Token::Punct('-' | '\u{2013}')) => true,
        Some(Token::Punct('.')) => {
            matches!(toks.get(i + 1), Some(Token::Word(_) | Token::Formatted(..) | Token::Punct('-' | '\u{2013}')))
        }
        _ => false,
    }
}

fn bracketed(toks: &[Token], start: usize, open: char) -> Option<usize> {
    let close = match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    };
    let mut i = start + 1;
    while continues_word(toks, i) {
        i += 1;
    }
    toks.get(i)?.is_punct(close).then_some(i + 1)
}

fn is_number(t: &Token, allow_roman: bool) -> bool {
    match t {
        Token::Word(s) => s.contains(|c: char| c.is_ascii_digit()) || (allow_roman && is_roman(s)),
        Token::Formatted(_, s) => s.contains(|c: char| c.is_ascii_digit()),
        _ => false,
    }
}

fn is_roman(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let mut rest = lower.as_str();
    for (digits, repeated) in [
        ("m", true),
        ("cm", false),
        ("d", false),
        ("cd", false),
        ("c", true),
        ("xc", false),
        ("l", false),
        ("xl", false),
        ("x", true),
        ("ix", false),
        ("v", false),
        ("iv", false),
        ("i", true),
    ] {
        while let Some(r) = rest.strip_prefix(digits) {
            rest = r;
            if !repeated {
                break;
            }
        }
    }
    rest.is_empty() && !s.is_empty()
}
