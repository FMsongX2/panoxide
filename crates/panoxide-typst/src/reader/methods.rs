//! Methods and fields of values.
//!
//! Ported from typst-hs 0.12 (module `Typst.Methods`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::datetime;
use super::eval::Env;
use super::func::{func, Func, Kind};
use super::regex::{Match, Re};
use super::syntax::{Expr, Ident};
use super::value::*;
use num_rational::BigRational;
use std::rc::Rc;

const DICT: &[&str] = &["len", "at", "insert", "keys", "values", "pairs", "remove", "map", "filter"];
const COLOR: &[&str] = &["darken", "lighten", "negate"];
const STRING: &[&str] = &[
    "len",
    "rev",
    "first",
    "last",
    "at",
    "slice",
    "clusters",
    "codepoints",
    "contains",
    "starts-with",
    "ends-with",
    "find",
    "position",
    "match",
    "matches",
    "replace",
    "trim",
    "split",
];
const COUNTER: &[&str] = &["display", "step", "update"];
const ARRAY: &[&str] = &[
    "len",
    "first",
    "last",
    "at",
    "push",
    "pop",
    "slice",
    "split",
    "intersperse",
    "dedup",
    "insert",
    "remove",
    "contains",
    "find",
    "position",
    "filter",
    "map",
    "flatten",
    "enumerate",
    "fold",
    "reduce",
    "any",
    "all",
    "rev",
    "join",
    "sorted",
    "zip",
    "to-dict",
    "windows",
    "sum",
    "product",
];
const SELECTOR: &[&str] = &["or", "and", "before", "after"];
const ARGS: &[&str] = &["pos", "at", "named", "map", "filter"];
const DATETIME: &[&str] = &["year", "month", "day", "weekday", "hour", "minute", "second", "display"];

/// The method or field `name` of `v`; `None` when there is none.
pub fn get(v: &Val, name: &Ident, e: &Rc<Expr>) -> Option<Val> {
    let methods: &[&str] = match v {
        Val::Dict(d) => {
            if !DICT.contains(&&**name) {
                return d.get(name).cloned();
            }
            DICT
        }
        Val::Color(_) => COLOR,
        Val::Stroke(s) => {
            return Some(match &**name {
                "paint" => s.paint.clone().map_or(Val::Auto, Val::Color),
                "thickness" => s.thickness.clone().map_or(Val::Auto, Val::Length),
                "cap" => s.cap.clone().map_or(Val::Auto, Val::Str),
                "join" => s.join.clone().map_or(Val::Auto, Val::Str),
                "miter-limit" => s.miter_limit.map_or(Val::Auto, Val::Float),
                _ => return None,
            })
        }
        Val::Str(_) => STRING,
        Val::Counter(_) => COUNTER,
        Val::Content(cs) => match &**name {
            "func" | "has" | "at" | "fields" => return Some(method(v, name, e)),
            "location" => return None,
            "text" => return content_text(cs),
            _ => {
                if let [Content::Elt(elt)] = cs.as_slice() {
                    if let Some(v) = elt.get(name) {
                        return Some(v.clone());
                    }
                }
                let children = || Val::array(cs.iter().map(|c| Val::content(vec![c.clone()])).collect());
                return (&**name == "children").then(children);
            }
        },
        Val::TermItem(t, d) => {
            return match &**name {
                "term" => Some(Val::Content(t.clone())),
                "description" => Some(Val::Content(d.clone())),
                _ => None,
            }
        }
        Val::Version(_) => &["at"],
        Val::Array(_) => ARRAY,
        Val::Func(_) => &["with", "where"],
        Val::Selector(_) => SELECTOR,
        Val::Args(_) => ARGS,
        Val::DateTime(..) => DATETIME,
        _ => &[],
    };
    methods.contains(&&**name).then(|| method(v, name, e))
}

fn method(v: &Val, name: &Ident, e: &Rc<Expr>) -> Val {
    func(Kind::Method(v.clone(), name.clone(), e.clone()))
}

fn content_text(cs: &[Content]) -> Option<Val> {
    match cs {
        [Content::Txt(t)] => Some(Val::Str(t.clone())),
        [Content::Elt(e)] => {
            if &*e.name == "text" && e.fields.len() == 1 {
                if let Some(Val::Content(b)) = e.get("body") {
                    if let [Content::Txt(t)] = b.as_slice() {
                        return Some(Val::Str(t.clone()));
                    }
                }
            }
            e.get("text").cloned()
        }
        _ => None,
    }
}

/// Calls method `name` of `v`; `e` is the expression mutating methods update.
pub fn call(env: &mut Env, v: &Val, name: &str, e: &Rc<Expr>, args: &Args) -> Res<Val> {
    match v {
        Val::Dict(d) => dict(env, d, name, e, args),
        Val::Color(c) => color(c, name, args),
        Val::Str(s) => string(env, s, name, args),
        Val::Counter(c) => counter(env, c, name, args),
        Val::Content(cs) => content(env, cs, name, args),
        Val::Version(xs) => {
            let i = args.nth(1).to_isize()?;
            Ok(Val::Int(xs.get(i.max(0) as usize).copied().unwrap_or(0)))
        }
        Val::Array(a) => array(env, a, name, e, args),
        Val::Func(f) => function(f, name, args),
        Val::Selector(s) => {
            let Val::Selector(other) = args.nth(1) else { return fail("argument is not a selector") };
            let (a, b) = (other, s.clone());
            Ok(Val::Selector(Rc::new(match name {
                "or" => Selector::Or(a, b),
                "and" => Selector::And(a, b),
                "before" => Selector::Before(a, b),
                _ => Selector::After(a, b),
            })))
        }
        Val::Args(a) => arguments(env, a, name, args),
        Val::DateTime(d, t) => date_time(*d, *t, name, args),
        _ => fail(format!("{} does not have a method {name}", v.ty().name())),
    }
}

fn apply(env: &mut Env, f: &Rc<Func>, args: Vec<Val>) -> Res<Val> {
    env.call(f, Args::positional(args))
}

fn test(env: &mut Env, f: &Rc<Func>, v: &Val) -> Res<bool> {
    match apply(env, f, vec![v.clone()])? {
        Val::Bool(b) => Ok(b),
        _ => fail("function does not return a boolean"),
    }
}

fn text_arg(args: &Args, n: usize) -> Res<Rc<str>> {
    args.nth(n).to_text()
}

fn int(n: usize) -> Val {
    Val::Int(n as i128)
}

fn strings<'a>(it: impl Iterator<Item = &'a str>) -> Val {
    Val::array(it.map(Val::from).collect())
}

/// The named argument, unless missing or `none`.
fn option<'a>(args: &'a Args, k: &str) -> Option<&'a Val> {
    args.named(k).filter(|v| !matches!(v, Val::None))
}

fn dict(env: &mut Env, d: &Rc<Dict>, name: &str, e: &Rc<Expr>, args: &Args) -> Res<Val> {
    Ok(match name {
        "len" => int(d.len()),
        "at" => {
            let k = text_arg(args, 1)?;
            d.get(&k).or(args.named("default")).cloned().unwrap_or(Val::None)
        }
        "insert" => {
            let k = text_arg(args, 1)?;
            let mut d = d.clone();
            Rc::make_mut(&mut d).insert(k, args.nth(2));
            env.update(e, Val::Dict(d))?;
            Val::None
        }
        "keys" => Val::array(d.keys().map(|k| Val::Str(k.clone())).collect()),
        "values" => Val::array(d.values().cloned().collect()),
        "pairs" => Val::array(d.iter().map(|(k, v)| Val::array(vec![Val::Str(k.clone()), v.clone()])).collect()),
        "remove" => {
            let k = text_arg(args, 1)?;
            let mut d = d.clone();
            match Rc::make_mut(&mut d).shift_remove(&k) {
                None => Val::None,
                Some(old) => {
                    env.update(e, Val::Dict(d))?;
                    old
                }
            }
        }
        "map" => {
            let f = args.nth(1).to_func()?;
            Val::Dict(Rc::new(map_dict(env, d, &f)?))
        }
        _ => {
            let f = args.nth(1).to_func()?;
            Val::Dict(Rc::new(filter_dict(env, d, &f)?))
        }
    })
}

fn map_dict(env: &mut Env, d: &Dict, f: &Rc<Func>) -> Res<Dict> {
    d.iter().map(|(k, v)| Ok((k.clone(), apply(env, f, vec![v.clone()])?))).collect()
}

fn filter_dict(env: &mut Env, d: &Dict, f: &Rc<Func>) -> Res<Dict> {
    let mut out = Dict::new();
    for (k, v) in d {
        if test(env, f, v)? {
            out.insert(k.clone(), v.clone());
        }
    }
    Ok(out)
}

fn color(c: &Color, name: &str, args: &Args) -> Res<Val> {
    let one = one();
    let n = if name == "negate" { one.clone() } else { args.nth(1).to_ratio()? };
    let f = |x: &BigRational| -> BigRational {
        match name {
            "darken" => x * (&one - &n),
            "lighten" => x + (&one - x) * &n,
            _ => &one - x,
        }
    };
    let c = match c {
        Color::Rgb([r, g, b, o]) => Color::Rgb([f(r), f(g), f(b), o.clone()]),
        Color::Cmyk([c, m, y, k]) if name == "negate" => Color::Cmyk([f(c), f(m), f(y), k.clone()]),
        Color::Cmyk([c, m, y, k]) => Color::Cmyk([f(c), f(m), f(y), f(k)]),
        Color::Luma(x) => Color::Luma(f(x)),
    };
    Ok(Val::Color(Rc::new(c)))
}

fn chars_before(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

/// Characters `from..to` of a string; out-of-range indices are clamped.
fn char_slice(s: &str, from: isize, to: isize) -> &str {
    let (from, to) = (from.max(0) as usize, to.max(0) as usize);
    if to <= from {
        return "";
    }
    let at = |n: usize| s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
    &s[at(from)..at(to)]
}

fn groups(s: &str, m: &Match) -> Val {
    strings(m.groups.iter().map(|g| g.map_or("", |(a, b)| &s[a..b])))
}

fn match_dict(s: &str, m: &Match) -> Val {
    let start = chars_before(s, m.start);
    let text = &s[m.start..m.end];
    let mut d = Dict::new();
    d.insert("start".into(), int(start));
    d.insert("end".into(), int(start + text.chars().count()));
    d.insert("text".into(), Val::from(text));
    d.insert("captures".into(), groups(s, m));
    Val::Dict(Rc::new(d))
}

/// Resolves an index counted from the end when negative.
fn position(v: &Val, len: usize) -> Res<isize> {
    let i = v.to_isize()?;
    Ok(if i < 0 { i.saturating_add(len as isize) } else { i })
}

/// Start and end of a `slice` call.
fn slice_bounds(args: &Args, len: usize) -> Res<(isize, isize)> {
    let start = position(&args.nth(1), len)?;
    let end = match position(&args.nth(2), len) {
        Ok(e) => e,
        Err(_) => match option(args, "count").and_then(|c| c.to_isize().ok()) {
            Some(n) => start.saturating_add(n),
            None => len as isize,
        },
    };
    Ok((start, end))
}

fn first_or_last<T>(args: &Args, it: Option<T>, f: impl Fn(T) -> Val) -> Res<Val> {
    match it {
        Some(x) => Ok(f(x)),
        None => match option(args, "default") {
            Some(d) => Ok(d.clone()),
            None => fail("empty string or array"),
        },
    }
}

fn replace(s: &str, re: &Re, count: usize, mut f: impl FnMut(&Match) -> Res<Rc<str>>) -> Res<Val> {
    let mut out = String::new();
    let mut at = 0;
    for m in re.find_all(s).iter().take(count) {
        out.push_str(&s[at..m.start]);
        out.push_str(&f(m)?);
        at = m.end;
    }
    out.push_str(&s[at..]);
    Ok(Val::string(out))
}

fn string(env: &mut Env, s: &Rc<str>, name: &str, args: &Args) -> Res<Val> {
    let char_str = |c: char| Val::from(&*c.encode_utf8(&mut [0; 4]));
    Ok(match name {
        "len" => int(s.chars().count()),
        "rev" => Val::string(s.chars().rev().collect()),
        "first" => first_or_last(args, s.chars().next(), char_str)?,
        "last" => first_or_last(args, s.chars().next_back(), char_str)?,
        "at" => {
            let i = position(&args.nth(1), s.chars().count())?.max(0);
            Val::from(char_slice(s, i, i.saturating_add(1)))
        }
        "slice" => {
            let (start, end) = slice_bounds(args, s.chars().count())?;
            Val::from(char_slice(s, start, end))
        }
        "clusters" | "codepoints" => Val::array(s.chars().map(char_str).collect()),
        "contains" => Val::Bool(args.nth(1).to_regex()?.is_match(s)),
        "starts-with" => Val::Bool(Re::new(&format!("^{}", args.nth(1).to_regex()?.source))?.is_match(s)),
        "ends-with" => Val::Bool(Re::new(&format!("{}$", args.nth(1).to_regex()?.source))?.is_match(s)),
        "find" => match args.nth(1).to_regex()?.find_at(s, 0) {
            Some(m) => Val::from(&s[m.start..m.end]),
            None => Val::from(""),
        },
        "position" => match args.nth(1).to_regex()?.find_at(s, 0) {
            Some(m) => int(chars_before(s, m.start)),
            None => Val::Int(-1),
        },
        "match" => match args.nth(1).to_regex()?.find_at(s, 0) {
            Some(m) if m.end > m.start => match_dict(s, &m),
            _ => Val::None,
        },
        "matches" => {
            let re = args.nth(1).to_regex()?;
            Val::array(re.find_all(s).iter().map(|m| match_dict(s, m)).collect())
        }
        "replace" => {
            let re = args.nth(1).to_regex()?;
            let count = option(args, "count").and_then(|c| c.to_isize().ok());
            let count = count.map_or(usize::MAX, |c| c.max(0) as usize);
            match args.nth(2) {
                Val::Str(r) => replace(s, &re, count, |_| Ok(r.clone()))?,
                Val::Symbol(r) => replace(s, &re, count, |_| Ok(r.default.clone()))?,
                Val::Func(f) => replace(s, &re, count, |m| match env.call_pure(&f, vec![match_dict(s, m)]) {
                    Ok(Val::Str(r)) => Ok(r),
                    Err(e @ Fault::Unsupported(_)) => Err(e),
                    _ => Ok("".into()),
                })?,
                _ => return fail("replacement must be string or function"),
            }
        }
        "trim" => {
            let mut patt = match args.nth(1).to_regex() {
                Ok(r) => r.source.to_string(),
                Err(_) => Re::new("[[:space:]]*")?.source.to_string(),
            };
            if args.named("repeat").map_or(Ok(true), Val::to_bool)? {
                patt = format!("({patt})*");
            }
            let re = match option(args, "at") {
                None => format!("(^{patt})|({patt}$)"),
                Some(Val::Alignment(Some(Horiz::Start), _)) => format!("^{patt}"),
                Some(Val::Alignment(Some(Horiz::End), _)) => format!("{patt}$"),
                Some(_) => return fail("'at' expected either 'start' or 'end'"),
            };
            replace(s, &Re::new(&re)?, usize::MAX, |_| Ok("".into()))?
        }
        "split" => match args.nth(1) {
            Val::Str(p) if p.is_empty() => {
                let mut out = vec![Val::from("")];
                out.extend(s.chars().map(char_str));
                out.push(Val::from(""));
                Val::array(out)
            }
            Val::Str(p) => strings(s.split(&*p)),
            Val::Regex(re) => {
                let mut out = Vec::new();
                let mut at = 0;
                for m in re.find_all(s) {
                    out.push(&s[at..m.start]);
                    at = m.end;
                    if at == s.len() {
                        break;
                    }
                }
                out.push(&s[at..]);
                strings(out.into_iter())
            }
            _ => strings(s.split(super::chars::is_space).filter(|w| !w.is_empty())),
        },
        _ => return fail(format!("String does not have a method {name}")),
    })
}

fn counter(env: &mut Env, c: &Counter, name: &str, args: &Args) -> Res<Val> {
    let now = env.counter(c);
    match (name, now) {
        ("step", n) => {
            if let Some(n) = n {
                env.set_counter(c, n + 1, false);
            }
            Ok(Val::None)
        }
        (_, None) => fail("counter not defined"),
        ("display", Some(n)) => Ok(Val::Int(n)),
        (_, Some(n)) => {
            let v = match args.nth(1) {
                Val::Func(f) => env.call_pure(&f, vec![Val::Int(n)])?,
                v => v,
            };
            env.set_counter(c, v.to_int()?, false);
            Ok(Val::None)
        }
    }
}

fn content(env: &mut Env, cs: &Cs, name: &str, args: &Args) -> Res<Val> {
    let elt = match cs.as_slice() {
        [Content::Elt(e)] => Some(e),
        _ => None,
    };
    match name {
        "func" => match (elt, cs.as_slice()) {
            (Some(e), _) => {
                let mut parts = e.name.split('.');
                let mut v = env.lookup(parts.next().unwrap_or(""))?;
                for p in parts {
                    v = match &v {
                        Val::Module(m, names) => match names.get(p) {
                            Some(v) => v.clone(),
                            None => return fail(format!("Module {m} does not contain {p}")),
                        },
                        _ => return fail(format!("{} is not in a module", e.name)),
                    };
                }
                Ok(v)
            }
            (None, [Content::Txt(_)]) => env.lookup("text"),
            _ => Ok(func(Kind::Concat)),
        },
        "has" => {
            let field = text_arg(args, 1)?;
            Ok(Val::Bool(cs.iter().any(|c| matches!(c, Content::Elt(e) if e.fields.contains_key(&*field)))))
        }
        "at" => {
            if args.pos.is_empty() {
                return fail("Not enough arguments");
            }
            let field = text_arg(args, 1)?;
            let default = || args.named("default").cloned().unwrap_or(Val::None);
            Ok(elt.and_then(|e| e.get(&field)).cloned().unwrap_or_else(default))
        }
        _ => {
            let fields = match cs.first() {
                Some(Content::Elt(e)) => e.fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                _ => Dict::new(),
            };
            Ok(Val::Dict(Rc::new(fields)))
        }
    }
}

fn accumulate(a: &[Val], args: &Args, op: impl Fn(&Val, &Val) -> Option<Val>) -> Res<Val> {
    let Some((first, rest)) = a.split_first() else {
        return match option(args, "default") {
            Some(d) => Ok(d.clone()),
            None => fail("empty array with no default value"),
        };
    };
    Ok(rest.iter().try_fold(first.clone(), |acc, x| op(&acc, x)).unwrap_or(Val::None))
}

fn array(env: &mut Env, a: &Rc<Vec<Val>>, name: &str, e: &Rc<Expr>, args: &Args) -> Res<Val> {
    let index = |v: Val| position(&v, a.len());
    let inside = |i: isize| usize::try_from(i).ok().filter(|i| *i < a.len());
    let callback = || args.nth(1).to_func();
    Ok(match name {
        "len" => int(a.len()),
        "first" => first_or_last(args, a.first(), Val::clone)?,
        "last" => first_or_last(args, a.last(), Val::clone)?,
        "at" => {
            let i = index(args.nth(1))?;
            inside(i).map(|i| &a[i]).or(args.named("default")).cloned().unwrap_or(Val::None)
        }
        "push" => {
            let mut a = a.clone();
            Rc::make_mut(&mut a).push(args.nth(1));
            env.update(e, Val::Array(a))?;
            Val::None
        }
        "pop" => {
            let mut a = a.clone();
            let Some(last) = Rc::make_mut(&mut a).pop() else { return fail("empty array") };
            env.update(e, Val::Array(a))?;
            last
        }
        "slice" => {
            let (start, end) = slice_bounds(args, a.len())?;
            if a.len() < end.max(0) as usize {
                return fail("array contains insufficient elements for slice");
            }
            if end < start {
                Val::array(Vec::new())
            } else if start < 0 {
                return fail("slice start out of bounds");
            } else {
                Val::array(a[start as usize..end as usize].to_vec())
            }
        }
        "split" => {
            let sep = args.nth(1);
            let mut parts: Vec<Val> = a.split(|x| *x == sep).map(|p| Val::array(p.to_vec())).collect();
            if matches!(parts.last(), Some(Val::Array(p)) if p.is_empty()) {
                parts.pop();
            }
            Val::array(parts)
        }
        "intersperse" => {
            let mut out = Vec::with_capacity(a.len() * 2);
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(args.nth(1));
                }
                out.push(x.clone());
            }
            Val::array(out)
        }
        "dedup" => {
            let mut out: Vec<Val> = Vec::new();
            for x in a.iter() {
                if !out.contains(x) {
                    out.push(x.clone());
                }
            }
            Val::array(out)
        }
        "insert" => {
            let Some(i) = inside(index(args.nth(1))?) else {
                return fail("insert position out of bounds in array");
            };
            let mut a = a.clone();
            Rc::make_mut(&mut a).insert(i, args.nth(2));
            env.update(e, Val::Array(a))?;
            Val::None
        }
        "remove" => {
            let Some(i) = inside(index(args.nth(1))?) else {
                return fail("remove position out of bounds in array");
            };
            let mut a = a.clone();
            let old = Rc::make_mut(&mut a).remove(i);
            env.update(e, Val::Array(a))?;
            old
        }
        "contains" => Val::Bool(a.contains(&args.nth(1))),
        "find" | "position" => {
            let f = callback()?;
            for (i, x) in a.iter().enumerate() {
                if test(env, &f, x)? {
                    return Ok(if name == "find" { x.clone() } else { int(i) });
                }
            }
            Val::None
        }
        "filter" => {
            let f = callback()?;
            let mut out = Vec::new();
            for x in a.iter() {
                if test(env, &f, x)? {
                    out.push(x.clone());
                }
            }
            Val::array(out)
        }
        "map" => {
            let f = callback()?;
            Val::array(a.iter().map(|x| apply(env, &f, vec![x.clone()])).collect::<Res<_>>()?)
        }
        // Sic: only one level, and other elements are dropped.
        "flatten" => Val::array(
            a.iter()
                .filter_map(|x| match x {
                    Val::Array(x) => Some(x.iter().cloned()),
                    _ => None,
                })
                .flatten()
                .collect(),
        ),
        "enumerate" => Val::array(a.iter().enumerate().map(|(i, x)| Val::array(vec![int(i), x.clone()])).collect()),
        "fold" => {
            let f = args.nth(2).to_func()?;
            a.iter().try_fold(args.nth(1), |acc, x| apply(env, &f, vec![acc, x.clone()]))?
        }
        "reduce" => {
            let f = callback()?;
            match a.split_first() {
                None => Val::None,
                Some((x, xs)) => xs.iter().try_fold(x.clone(), |acc, x| apply(env, &f, vec![acc, x.clone()]))?,
            }
        }
        "any" | "all" => {
            let f = callback()?;
            let results = a.iter().map(|x| test(env, &f, x)).collect::<Res<Vec<_>>>()?;
            Val::Bool(if name == "any" { results.contains(&true) } else { !results.contains(&false) })
        }
        "rev" => Val::array(a.iter().rev().cloned().collect()),
        "join" => {
            let sep = args.nth(1);
            let last = args.named("last").unwrap_or(&sep);
            let mut out = Val::None;
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out = join(out, if i + 1 == a.len() { last.clone() } else { sep.clone() });
                }
                out = join(out, x.clone());
            }
            out
        }
        "sorted" => match option(args, "key") {
            Some(Val::Func(f)) => {
                let keyed: Vec<(Val, Val)> =
                    a.iter().map(|x| Ok((apply(env, f, vec![x.clone()])?, x.clone()))).collect::<Res<_>>()?;
                Val::array(sort_by(&keyed, &|x, y| order(&x.0, &y.0)).into_iter().map(|(_, x)| x).collect())
            }
            _ => Val::array(sort_by(a, &order)),
        },
        "zip" => {
            let mut columns = vec![Val::Array(a.clone())];
            columns.extend(args.pos.iter().cloned());
            let row = |i: usize| -> Option<Val> {
                let cells = columns.iter().map(|c| match c {
                    Val::Array(c) => c.get(i).cloned(),
                    _ => None,
                });
                cells.collect::<Option<Vec<_>>>().map(Val::array)
            };
            Val::array((0..a.len()).filter_map(row).collect())
        }
        "to-dict" => {
            let mut out = Dict::new();
            for x in a.iter() {
                match x {
                    Val::Array(p) if p.len() == 2 => out.insert(p[0].to_text()?, p[1].clone()),
                    _ => return fail("vector has wrong shape"),
                };
            }
            Val::Dict(Rc::new(out))
        }
        "windows" => {
            let n = args.nth(1).to_isize()?.max(0) as usize;
            if n == 0 {
                Val::array(vec![Val::array(Vec::new()); a.len() + 1])
            } else {
                Val::array(a.windows(n).map(|w| Val::array(w.to_vec())).collect())
            }
        }
        "sum" => accumulate(a, args, plus)?,
        "product" => accumulate(a, args, times)?,
        _ => return fail(format!("Array does not have a method {name}")),
    })
}

fn function(f: &Rc<Func>, name: &str, args: &Args) -> Res<Val> {
    if name == "with" {
        let kind = Kind::With(f.clone(), Rc::new(args.clone()));
        return Ok(Val::Func(Rc::new(Func { name: f.name.clone(), scope: f.scope.clone(), kind })));
    }
    match &f.name {
        None => fail("function is not an element function"),
        Some(n) => {
            let fields = args.named.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            Ok(Val::Selector(Rc::new(Selector::Element(n.clone(), fields))))
        }
    }
}

fn arguments(env: &mut Env, a: &Rc<Args>, name: &str, args: &Args) -> Res<Val> {
    match name {
        "pos" => Ok(Val::array(a.pos.clone())),
        "named" => Ok(Val::Dict(Rc::new(a.named.clone()))),
        "at" => {
            let default = || args.named("default").cloned().unwrap_or(Val::None);
            Ok(match args.nth(1) {
                Val::Int(i) if i < 0 => return fail("negative index"),
                Val::Int(i) => a.pos.get(i as usize).cloned().unwrap_or_else(default),
                Val::Str(k) => a.named.get(&k).cloned().unwrap_or_else(default),
                _ => default(),
            })
        }
        _ => {
            let f = args.nth(1).to_func()?;
            let (pos, named) = if name == "map" {
                let pos = a.pos.iter().map(|v| apply(env, &f, vec![v.clone()])).collect::<Res<_>>()?;
                (pos, map_dict(env, &a.named, &f)?)
            } else {
                let mut pos = Vec::new();
                for v in &a.pos {
                    if test(env, &f, v)? {
                        pos.push(v.clone());
                    }
                }
                (pos, filter_dict(env, &a.named, &f)?)
            };
            Ok(Val::Args(Rc::new(Args { pos, named })))
        }
    }
}

fn date_time(date: Option<i64>, time: Option<i64>, name: &str, args: &Args) -> Res<Val> {
    let civil = date.map(datetime::civil);
    let part = |n: Option<i64>| Ok(n.map_or(Val::None, |n| Val::Int(n as i128)));
    match name {
        "year" => part(civil.map(|c| c.0)),
        "month" => part(civil.map(|c| c.1)),
        "day" => part(civil.map(|c| c.2)),
        "weekday" => part(date.map(datetime::weekday)),
        "hour" => part(time.map(|t| t / 3600)),
        "minute" => part(time.map(|t| t / 60 % 60)),
        "second" => part(time.map(|t| t % 60)),
        _ => {
            let format = args.nth(1).to_text().ok();
            Ok(Val::string(datetime::display(date, time, format.as_deref())?))
        }
    }
}

/// Applies a numbering pattern to a number.
pub fn format_number(pattern: &str, n: i128) -> String {
    let mut out = String::new();
    let cycle = |cs: &[char]| cs[((n - 1) % cs.len() as i128) as usize];
    let letter = |first: u8| (first + ((n - 1) % 26) as u8) as char;
    for c in pattern.chars() {
        match c {
            '1' if n >= 0 => out.push_str(&n.to_string()),
            'a' if n >= 1 => out.push(letter(b'a')),
            'A' if n >= 1 => out.push(letter(b'A')),
            'i' if n >= 1 => out.push_str(&roman(n).to_lowercase()),
            'I' if n >= 1 => out.push_str(&roman(n)),
            'い' | 'イ' | 'א' if n >= 1 => out.push_str(&n.to_string()),
            '*' if n >= 1 => out.push(cycle(&['*', '†', '‡', '§', '¶', '‖'])),
            '*' => out.push('-'),
            c => out.push(c),
        }
    }
    out
}

fn roman(mut n: i128) -> String {
    const PARTS: [(i128, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if n >= 4000 {
        return "?".into();
    }
    let mut out = String::new();
    for (value, s) in PARTS {
        while n >= value {
            out.push_str(s);
            n -= value;
        }
    }
    out
}
