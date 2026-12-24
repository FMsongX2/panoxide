// Ported from asciidoc 0.1.1.1, module AsciiDoc.Parse (https://hackage.haskell.org/package/asciidoc).
// Copyright (c) 2025, John MacFarlane. BSD-3-Clause license; the text is in
// licenses/asciidoc.txt.

//! Parser state and basic parsers.

use super::ast::SourceLine;
use crate::readers::common::parser::{guard, Fail, P as Cursor, R};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    Section(i64),
    /// Marker character and level.
    List(char, usize),
    /// Fence character and length.
    Delimited(char, usize),
}

/// Kind of a counter (first letter of an alphabetic one) and its value.
type Counter = (Option<char>, i64);

/// Position, fence and context of delimited blocks known not to be closed.
type Unclosed = Rc<RefCell<HashSet<(usize, char, Vec<Context>)>>>;

#[derive(Clone)]
pub struct State {
    pub counters: Rc<BTreeMap<String, Counter>>,
    pub attributes: Rc<BTreeMap<String, String>>,
    /// Enclosing constructs, the innermost last.
    pub contexts: Rc<Vec<Context>>,
    pub hard_breaks: bool,
    /// Path of the file being parsed.
    pub path: Rc<str>,
    pub unclosed: Unclosed,
}

pub type P<'a> = Cursor<'a, State>;

impl State {
    pub fn new(path: &str) -> Self {
        State {
            counters: Rc::default(),
            attributes: Rc::new(BTreeMap::from([("sectids".to_string(), String::new())])),
            contexts: Rc::default(),
            hard_breaks: false,
            path: path.into(),
            unclosed: Rc::default(),
        }
    }

    /// State for parsing text cut out of the document.
    pub fn nested(&self) -> Self {
        State { unclosed: Rc::default(), ..self.clone() }
    }

    /// Takes over what a nested parse has changed.
    pub fn adopt(&mut self, nested: State) {
        self.counters = nested.counters;
        self.attributes = nested.attributes;
    }

    pub fn context(&self) -> Option<Context> {
        self.contexts.last().copied()
    }

    pub fn in_list(&self) -> bool {
        matches!(self.context(), Some(Context::List(..)))
    }
}

pub fn eat(p: &mut P, lit: &str) -> R<()> {
    guard(p.eat(lit))
}

pub fn with_context<'a, T>(p: &mut P<'a>, c: Context, f: impl FnOnce(&mut P<'a>) -> R<T>) -> R<T> {
    let outer = p.st.contexts.clone();
    Rc::make_mut(&mut p.st.contexts).push(c);
    let r = f(p);
    p.st.contexts = outer;
    r
}

pub fn with_hard_breaks<'a, T>(p: &mut P<'a>, on: bool, f: impl FnOnce(&mut P<'a>) -> R<T>) -> R<T> {
    let outer = p.st.hard_breaks;
    p.st.hard_breaks |= on;
    let r = f(p);
    p.st.hard_breaks = outer;
    r
}

pub fn decimal(p: &mut P) -> R<i64> {
    let s = p.take_while(|c| c.is_ascii_digit());
    guard(!s.is_empty())?;
    Ok(s.bytes().fold(0i64, |n, b| n.wrapping_mul(10).wrapping_add(i64::from(b - b'0'))))
}

pub fn attribute_name<'a>(p: &mut P<'a>) -> R<&'a str> {
    let start = p.pos;
    p.eat_if(|c| c.is_ascii_alphanumeric() || c == '_').ok_or(Fail)?;
    p.take_while(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    Ok(&p.s[start..p.pos])
}

pub fn line_comment(p: &mut P) -> R<()> {
    guard(p.eat("// ") || p.eat("//\t"))?;
    p.line();
    Ok(())
}

pub fn blank_line(p: &mut P) -> R<()> {
    p.attempt(|p| {
        p.skip_spaces();
        p.attempt(line_comment).or_else(|_| eat(p, "\n"))
    })
}

pub fn skip_blank_lines(p: &mut P) {
    if p.st.in_list() {
        while p
            .attempt(|p| {
                eat(p, "+")?;
                blank_line(p)
            })
            .is_ok()
        {}
    } else {
        while blank_line(p).is_ok() {}
    }
}

/// Splits callouts off the ends of source lines and numbers the automatic
/// ones.
pub fn source_lines(lines: Vec<&str>) -> Vec<SourceLine> {
    let mut next = 1;
    lines
        .into_iter()
        .map(|l| {
            let mut text = l;
            let mut found = Vec::new();
            while let Some(i) = text.rfind('<') {
                let rest = &text[i + 1..];
                let n = rest.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
                if rest[n..].trim() != ">" {
                    break;
                }
                let number = match &rest[..n] {
                    "." => None,
                    ds if !ds.is_empty() && ds.bytes().all(|b| b.is_ascii_digit()) => Some(ds.parse().unwrap_or(0)),
                    _ => break,
                };
                found.push(number);
                text = text[..i].trim_end();
            }
            let callouts = found
                .into_iter()
                .rev()
                .map(|c| {
                    let n = c.unwrap_or(next);
                    next = n + 1;
                    n
                })
                .collect();
            (text.to_string(), callouts)
        })
        .collect()
}
