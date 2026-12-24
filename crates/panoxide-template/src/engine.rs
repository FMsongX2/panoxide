//! Template evaluation.
//!
//! Ported from doctemplates 0.12 (`Text.DocTemplates.Internal`).
//! Copyright (C) 2009-2019 John MacFarlane. License: BSD-3-Clause
//! (see `licenses/doctemplates.txt`).

use indexmap::IndexMap;
use panoxide_layout::{self as layout, literal, Doc};
use serde_json::Value;

/// A compiled template.
#[derive(Debug, Clone, PartialEq)]
pub enum Template {
    Interpolate(Variable),
    Conditional(Variable, Box<Template>, Box<Template>),
    Iterate(Variable, Box<Template>, Box<Template>),
    /// Content whose lines are indented to the column where it starts.
    Nested(Box<Template>),
    Partial(Vec<Pipe>, Box<Template>),
    Literal(Doc),
    Concat(Vec<Template>),
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub parts: Vec<String>,
    pub pipes: Vec<Pipe>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pipe {
    Pairs,
    Uppercase,
    Lowercase,
    Length,
    Reverse,
    First,
    Last,
    Rest,
    AllButLast,
    Chomp,
    Alpha,
    Roman,
    NoWrap,
    /// Alignment, width, left and right border.
    Block(Align, usize, String, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Values of template variables, in insertion order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Context(pub IndexMap<String, Val>);

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Simple(Doc),
    List(Vec<Val>),
    Map(Context),
    Bool(bool),
    Null,
}

impl Context {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&Val> {
        self.0.get(key)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Sets a field, replacing any earlier value (pandoc's `resetField`).
    pub fn set(&mut self, key: &str, v: impl Into<Val>) {
        self.0.insert(key.to_string(), v.into());
    }

    /// Sets a field unless it is already defined (pandoc's `defField`).
    pub fn define(&mut self, key: &str, v: impl Into<Val>) {
        if !self.0.contains_key(key) {
            self.set(key, v);
        }
    }

    /// Text of a simple field.
    pub fn text(&self, key: &str) -> Option<String> {
        match self.get(key) {
            Some(Val::Simple(d)) => Some(d.render(None)),
            _ => None,
        }
    }
}

impl<K: Into<String>, V: Into<Val>> FromIterator<(K, V)> for Context {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Context(iter.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }
}

impl From<Doc> for Val {
    fn from(d: Doc) -> Val {
        Val::Simple(d)
    }
}
impl From<&str> for Val {
    fn from(s: &str) -> Val {
        Val::Simple(literal(s))
    }
}
impl From<String> for Val {
    fn from(s: String) -> Val {
        Val::Simple(s.into())
    }
}
impl From<bool> for Val {
    fn from(b: bool) -> Val {
        Val::Bool(b)
    }
}
impl From<Context> for Val {
    fn from(c: Context) -> Val {
        Val::Map(c)
    }
}
impl<T: Into<Val>> From<Vec<T>> for Val {
    fn from(v: Vec<T>) -> Val {
        Val::List(v.into_iter().map(Into::into).collect())
    }
}
impl From<&Value> for Val {
    fn from(v: &Value) -> Val {
        match v {
            Value::Null => Val::Null,
            Value::Bool(b) => Val::Bool(*b),
            Value::Number(n) => match n.as_f64() {
                Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => (f as i64).to_string().into(),
                _ => n.to_string().into(),
            },
            Value::String(s) => s.as_str().into(),
            Value::Array(a) => Val::List(a.iter().map(Into::into).collect()),
            Value::Object(o) => Val::Map(o.iter().map(|(k, v)| (k.as_str(), Val::from(v))).collect()),
        }
    }
}

impl Val {
    pub fn to_json(&self) -> Value {
        match self {
            Val::Simple(d) => Value::String(d.render(None)),
            Val::List(l) => l.iter().map(Val::to_json).collect(),
            Val::Map(c) => c.0.iter().map(|(k, v)| (k.clone(), v.to_json())).collect(),
            Val::Bool(b) => Value::Bool(*b),
            Val::Null => Value::Null,
        }
    }

    fn map_docs(self, f: &dyn Fn(Doc) -> Doc) -> Val {
        match self {
            Val::Simple(d) => Val::Simple(f(d)),
            Val::List(v) => Val::List(v.into_iter().map(|x| x.map_docs(f)).collect()),
            Val::Map(c) => Val::Map(Context(c.0.into_iter().map(|(k, v)| (k, v.map_docs(f))).collect())),
            v => v,
        }
    }
}

/// Changes the text of a document without touching its structure.
fn map_text(d: Doc, f: &dyn Fn(&str) -> String) -> Doc {
    let inner = |d: Box<Doc>| Box::new(map_text(*d, f));
    match d {
        Doc::Text(_, s) => {
            let s = f(&s);
            Doc::Text(layout::real_length(&s), s)
        }
        Doc::VFill(n, s) => Doc::VFill(n, f(&s)),
        Doc::Block(n, mut lines) => {
            lines.iter_mut().flatten().for_each(|r| r.text = f(&r.text));
            Doc::Block(n, lines)
        }
        Doc::Prefixed(p, d) => Doc::Prefixed(p, inner(d)),
        Doc::BeforeNonBlank(d) => Doc::BeforeNonBlank(inner(d)),
        Doc::Flush(d) => Doc::Flush(inner(d)),
        Doc::Styled(s, d) => Doc::Styled(s, inner(d)),
        Doc::Linked(l, d) => Doc::Linked(l, inner(d)),
        Doc::Concat(v) => Doc::Concat(v.into_iter().map(|d| map_text(d, f)).collect()),
        d => d,
    }
}

/// Lowercase roman numeral for `0 <= n < 4000`.
fn roman(mut n: usize) -> Option<String> {
    const DIGITS: &[(usize, &str)] = &[
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    if n >= 4000 {
        return None;
    }
    let mut s = String::new();
    for &(v, d) in DIGITS {
        while n >= v {
            s.push_str(d);
            n -= v;
        }
    }
    Some(s)
}

fn number(d: &Doc) -> Option<usize> {
    let s = d.render(None);
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
}

impl Pipe {
    fn apply(&self, v: Val) -> Val {
        match (self, v) {
            (Pipe::Length, v) => {
                let n = match &v {
                    Val::Simple(d) => d.render(None).chars().count(),
                    Val::List(l) => l.len(),
                    Val::Map(c) => c.0.len(),
                    Val::Bool(_) | Val::Null => 0,
                };
                n.to_string().into()
            }
            (Pipe::Uppercase, v) => v.map_docs(&|d| map_text(d, &str::to_uppercase)),
            (Pipe::Lowercase, v) => v.map_docs(&|d| map_text(d, &str::to_lowercase)),
            (Pipe::Pairs, Val::Map(c)) => Val::List(c.0.into_iter().map(|(k, v)| pair(k, v)).collect()),
            (Pipe::Pairs, Val::List(l)) => {
                Val::List(l.into_iter().enumerate().map(|(i, v)| pair((i + 1).to_string(), v)).collect())
            }
            (Pipe::First, Val::List(l)) if !l.is_empty() => l.into_iter().next().unwrap(),
            (Pipe::Last, Val::List(mut l)) if !l.is_empty() => l.pop().unwrap(),
            (Pipe::Rest, Val::List(mut l)) if !l.is_empty() => {
                l.remove(0);
                Val::List(l)
            }
            (Pipe::AllButLast, Val::List(mut l)) if !l.is_empty() => {
                l.pop();
                Val::List(l)
            }
            (Pipe::Reverse, Val::List(mut l)) => {
                l.reverse();
                Val::List(l)
            }
            (Pipe::Reverse, Val::Simple(d)) => d.render(None).chars().rev().collect::<String>().into(),
            (Pipe::Chomp, v) => v.map_docs(&Doc::chomp),
            (Pipe::NoWrap, v) => v.map_docs(&layout::nowrap),
            (Pipe::Alpha, v) => v.map_docs(&|d| match number(&d) {
                Some(n) if n > 0 => layout::char((b'a' + ((n - 1) % 26) as u8) as char),
                _ => d,
            }),
            (Pipe::Roman, v) => v.map_docs(&|d| match number(&d).and_then(roman) {
                Some(s) => s.into(),
                None => d,
            }),
            (Pipe::Block(align, width, left, right), Val::Simple(d)) => {
                block(*align, *width, left, right, d)
            }
            (Pipe::Block(align, width, left, right), Val::Null) => block(*align, *width, left, right, Doc::Empty),
            (_, v) => v,
        }
    }
}

fn pair(k: String, v: Val) -> Val {
    Val::Map([("key", Val::from(k)), ("value", v)].into_iter().collect())
}

fn block(align: Align, width: usize, left: &str, right: &str, d: Doc) -> Val {
    let border = |s: &str| if s.is_empty() { Doc::Empty } else { layout::vfill(s) };
    let body = match align {
        Align::Left => layout::lblock(width, d),
        Align::Center => layout::cblock(width, d),
        Align::Right => layout::rblock(width, d),
    };
    Val::Simple(border(left) + body + border(right))
}

/// Variable bindings: the context plus the loop variables shadowing it.
struct Scope<'a> {
    ctx: &'a Context,
    /// Loop variable path and its current value, innermost last.
    bound: Vec<(&'a [String], Val)>,
}

impl<'a> Scope<'a> {
    fn lookup(&self, v: &Variable) -> Val {
        let x = self.resolve(&v.parts, self.bound.len()).unwrap_or(Val::Null);
        v.pipes.iter().fold(x, |x, p| p.apply(x))
    }

    /// Value at `path`, seen with the first `depth` bindings in effect.
    fn resolve(&self, path: &[String], depth: usize) -> Option<Val> {
        for (var, val) in self.bound[..depth].iter().rev() {
            if path[0] == "it" {
                return descend(val, &path[1..]).cloned();
            }
            if path.len() >= var.len() && path[..var.len()] == **var {
                return descend(val, &path[var.len()..]).cloned();
            }
        }
        let first = self.ctx.0.get(&path[0])?;
        let mut v = descend(first, &path[1..])?.clone();
        // A loop over `a.b` also changes what `a` contains.
        for (var, val) in &self.bound[..depth] {
            if var.len() > path.len() && var[..path.len()] == *path {
                replace(&mut v, &var[path.len()..], val);
            }
        }
        Some(v)
    }
}

fn descend<'v>(mut v: &'v Val, path: &[String]) -> Option<&'v Val> {
    for p in path {
        match v {
            Val::Map(c) => v = c.0.get(p)?,
            _ => return None,
        }
    }
    Some(v)
}

fn replace(v: &mut Val, path: &[String], new: &Val) {
    match (v, path) {
        (v, []) => *v = new.clone(),
        (Val::Map(c), [p, rest @ ..]) => {
            if let Some(x) = c.0.get_mut(p) {
                replace(x, rest, new);
            }
        }
        _ => {}
    }
}

/// Whether a value counts as true, and its rendering.
fn resolve(v: Val) -> (bool, Doc) {
    match v {
        Val::List(l) => l.into_iter().map(resolve).fold((false, Doc::Empty), |(t, d), (t2, d2)| (t || t2, d + d2)),
        Val::Simple(d) if d.is_empty() => (false, Doc::Empty),
        Val::Simple(d) => (true, d.remove_final_newline()),
        Val::Map(_) | Val::Bool(true) => (true, literal("true")),
        Val::Bool(false) => (false, literal("false")),
        Val::Null => (false, Doc::Empty),
    }
}

impl Template {
    /// Renders the template to a document; the caller chooses the line width.
    pub fn render(&self, ctx: &Context) -> Doc {
        let mut scope = Scope { ctx, bound: Vec::new() };
        self.eval(&mut scope, &mut 0)
    }

    fn eval<'a>(&'a self, scope: &mut Scope<'a>, column: &mut usize) -> Doc {
        match self {
            Template::Empty => Doc::Empty,
            Template::Literal(d) => {
                *column = d.update_column(*column);
                d.clone()
            }
            Template::Interpolate(v) => {
                let d = resolve(scope.lookup(v)).1;
                *column = d.update_column(*column);
                d
            }
            Template::Conditional(v, then, otherwise) => {
                if resolve(scope.lookup(v)).0 { then } else { otherwise }.eval(scope, column)
            }
            Template::Iterate(v, body, sep) => {
                let items = match scope.lookup(v) {
                    Val::Null => Vec::new(),
                    Val::List(l) => l,
                    v => vec![v],
                };
                let mut docs = Vec::with_capacity(items.len());
                for item in items {
                    scope.bound.push((&v.parts, item));
                    docs.push(body.eval(scope, column));
                    scope.bound.pop();
                }
                let sep = sep.eval(scope, column);
                let mut out = Doc::Empty;
                for (i, d) in docs.into_iter().enumerate() {
                    if i > 0 {
                        out += sep.clone();
                    }
                    out += d;
                }
                out
            }
            Template::Nested(t) => {
                let n = *column;
                layout::nest(n, t.eval(scope, column))
            }
            Template::Partial(pipes, t) => {
                let d = t.eval(scope, column);
                match pipes.iter().fold(Val::Simple(d), |v, p| p.apply(v)) {
                    Val::Simple(d) => d,
                    _ => Doc::Empty,
                }
            }
            Template::Concat(ts) => {
                let mut out = Doc::Empty;
                for t in ts {
                    out += t.eval(scope, column);
                }
                out
            }
        }
    }
}
