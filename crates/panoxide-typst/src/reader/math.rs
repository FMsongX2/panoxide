//! Conversion of math elements to TeX.

use super::mathclass::math_class;
use super::convert::width_in_em;
use super::value::*;
use panoxide_core::ast::MathType;
use panoxide_math::{exprs_to_tex, Align, Class, Exp, Fence, FracKind, Style};

const MAX_DEPTH: usize = 200;

/// The TeX of a math element; `None` for an equation without the field saying
/// whether it is a display.
pub fn to_tex(e: &Elt) -> Res<Option<(MathType, String)>> {
    let mut depth = 0;
    if &*e.name != "math.equation" {
        let exps = element(e, &mut depth)?;
        return Ok(Some((MathType::InlineMath, exprs_to_tex(MathType::InlineMath, &exps))));
    }
    let kind = match e.get("block") {
        Some(Val::Bool(true)) => MathType::DisplayMath,
        Some(Val::Bool(false)) => MathType::InlineMath,
        _ => return Ok(None),
    };
    let exps = field(e, "body", &mut depth)?;
    let tex = exprs_to_tex(kind, &exps);
    Ok(Some((kind, tex)))
}

/// The expressions of a field holding content. Anything else counts as empty.
fn field(e: &Elt, name: &str, depth: &mut usize) -> Res<Vec<Exp>> {
    match e.get(name) {
        Some(v) => value(v, depth),
        None => Ok(Vec::new()),
    }
}

fn value(v: &Val, depth: &mut usize) -> Res<Vec<Exp>> {
    match v {
        Val::Content(cs) => rows(cs, depth),
        Val::Array(a) => {
            let mut all = Vec::new();
            for v in a.iter() {
                all.extend(value(v, depth)?);
            }
            Ok(all)
        }
        _ => Ok(Vec::new()),
    }
}

fn boxed(e: &Elt, name: &str, depth: &mut usize) -> Res<Box<Exp>> {
    Ok(Box::new(Exp::from_vec(field(e, name, depth)?)))
}

fn is_named(c: &Content, name: &str) -> bool {
    matches!(c, Content::Elt(e) if &*e.name == name)
}

/// Content that may have several lines or alignment points.
fn rows(cs: &[Content], depth: &mut usize) -> Res<Vec<Exp>> {
    *depth += 1;
    if *depth > MAX_DEPTH {
        return Err(Fault::Unsupported("typst math nested too deeply".into()));
    }
    let out = if cs.iter().any(|c| is_named(c, "linebreak") || is_named(c, "math.alignpoint")) {
        let mut table = Vec::new();
        for line in cs.split(|c| is_named(c, "linebreak")) {
            let cells = line.split(|c| is_named(c, "math.alignpoint"));
            table.push(cells.map(|c| exps(c, depth)).collect::<Res<Vec<_>>>()?);
        }
        if table.len() > 1 && matches!(table.last().map(Vec::as_slice), Some([c]) if c.is_empty()) {
            table.pop();
        }
        if let [row] = table.as_mut_slice() {
            if let [cell] = row.as_mut_slice() {
                let cell = std::mem::take(cell);
                *depth -= 1;
                return Ok(cell);
            }
        }
        let width = table.iter().map(Vec::len).max().unwrap_or(0);
        let aligns = [Align::Right, Align::Left].into_iter().cycle().take(width).collect();
        vec![Exp::Array(aligns, table)]
    } else {
        exps(cs, depth)?
    };
    *depth -= 1;
    Ok(out)
}

fn exps(cs: &[Content], depth: &mut usize) -> Res<Vec<Exp>> {
    let mut out = Vec::with_capacity(cs.len());
    for c in cs {
        match c {
            Content::Txt(t) => text(t, &mut out),
            Content::Elt(e) => out.extend(element(e, depth)?),
            Content::Lab(_) => {}
        }
    }
    Ok(out)
}

fn text(t: &str, out: &mut Vec<Exp>) {
    let mut chars = t.chars();
    let (Some(c), rest) = (chars.next(), chars.next()) else { return };
    out.push(if t.chars().any(|c| c.is_ascii_digit()) {
        Exp::Num(t.into())
    } else if rest.is_some() {
        Exp::Text(Style::Normal, t.into())
    } else if c.is_alphabetic() {
        Exp::Ident(t.into())
    } else {
        symbol(c)
    });
}

fn symbol(c: char) -> Exp {
    let em = match c {
        ' ' => 4.0 / 18.0,
        '\u{2003}' => 1.0,
        '\u{2009}' => 3.0 / 18.0,
        '\u{205f}' => return Exp::Sym(Class::Ord, "\u{2005}".into()),
        _ => return Exp::Sym(class(c), c.into()),
    };
    Exp::Space(em)
}

fn class(c: char) -> Class {
    if matches!(c, '/' | '\\' | '⋯' | '⊥' | '∴' | '∵') {
        return Class::Ord;
    }
    match math_class(c) {
        b'L' => Class::Op,
        b'B' | b'V' => Class::Bin,
        b'R' => Class::Rel,
        b'O' => Class::Open,
        b'C' => Class::Close,
        b'P' => Class::Punct,
        _ => Class::Ord,
    }
}

/// A string argument, which in math arrives as content.
fn plain(v: Option<&Val>) -> Option<String> {
    match v? {
        Val::Str(s) => Some(s.to_string()),
        Val::Symbol(s) => Some(s.default.to_string()),
        v @ Val::Content(_) => v.to_text().ok().map(|s| s.to_string()),
        _ => None,
    }
}

fn styled(style: Style, e: &Elt, depth: &mut usize) -> Res<Exp> {
    Ok(Exp::Styled(style, field(e, "body", depth)?))
}

fn limits(base: Exp, under: Option<Box<Exp>>, over: Option<Box<Exp>>) -> Exp {
    Exp::Limits { movable: false, base: Box::new(base), under, over }
}

fn mark(class: Class, s: &str) -> Option<Box<Exp>> {
    Some(Box::new(Exp::Sym(class, s.into())))
}

fn fenced(open: &str, close: &str, body: Vec<Exp>) -> Exp {
    let mut body: Vec<Fence> = body.into_iter().map(Fence::Exp).collect();
    if body.is_empty() && open == "{" {
        // Braces stay stretchy without anything in them.
        body.push(Fence::Exp(Exp::Sym(Class::Ord, String::new())));
    }
    Exp::Fenced { open: open.into(), close: close.into(), body }
}

fn matrix(e: &Elt, default: (&str, &str), align: Align, depth: &mut usize) -> Res<Exp> {
    let cells = |v: &Val, depth: &mut usize| match v {
        Val::Array(a) => a.iter().map(|v| value(v, depth)).collect::<Res<Vec<_>>>(),
        v => Ok(vec![value(v, depth)?]),
    };
    let mut table = Vec::new();
    if let Some(Val::Array(a)) = e.get("rows").or_else(|| e.get("children")) {
        for r in a.iter() {
            table.push(cells(r, depth)?);
        }
    }
    let width = table.iter().map(Vec::len).max().unwrap_or(0);
    let array = Exp::Array(vec![align; width], table);
    let (open, close) = match plain(e.get("delim")).as_deref() {
        Some("(") => ("(", ")"),
        Some("[") => ("[", "]"),
        Some("{") => ("{", "}"),
        Some("|") => ("|", "|"),
        Some("||" | "‖") => ("∥", "∥"),
        _ => default,
    };
    Ok(fenced(open, close, vec![array]))
}

fn element(e: &Elt, depth: &mut usize) -> Res<Vec<Exp>> {
    Ok(vec![match &*e.name {
        "math.frac" => Exp::Frac(FracKind::Normal, boxed(e, "num", depth)?, boxed(e, "denom", depth)?),
        "math.binom" => {
            let lower = match e.get("lower") {
                Some(Val::Array(a)) => a.first().map_or(Ok(vec![]), |v| value(v, depth))?,
                Some(v) => value(v, depth)?,
                None => vec![],
            };
            let upper = boxed(e, "upper", depth)?;
            fenced("(", ")", vec![Exp::Frac(FracKind::NoBar, upper, Box::new(Exp::from_vec(lower)))])
        }
        "math.sqrt" => Exp::Sqrt(boxed(e, "radicand", depth)?),
        "math.root" => match e.get("index") {
            Some(Val::None) | None => Exp::Sqrt(boxed(e, "radicand", depth)?),
            _ => Exp::Root(boxed(e, "index", depth)?, boxed(e, "radicand", depth)?),
        },
        "math.accent" => {
            let base = Exp::from_vec(field(e, "base", depth)?);
            let accent = plain(e.get("accent")).unwrap_or_default();
            let mark = match accent.as_str() {
                "∼" => "\u{303}",
                "⋅" => "\u{307}",
                "¨" => "\u{308}",
                s => s,
            };
            // This one has no command of its own.
            if mark == "ˇ" {
                return Ok(vec![limits(base, None, Some(Box::new(Exp::Ident(mark.into()))))]);
            }
            limits(base, None, self::mark(Class::Accent, mark))
        }
        "math.attach" => return attach(e, depth),
        "math.op" => {
            let name = e.get("text").and_then(|v| v.to_text().ok()).map(|t| t.to_string());
            Exp::Func(name.unwrap_or_default())
        }
        "math.lr" => {
            // Commas in the argument have split it.
            let mut body = Vec::new();
            match e.get("body") {
                Some(Val::Array(parts)) => {
                    for (i, part) in parts.iter().enumerate() {
                        if i > 0 {
                            body.push(symbol(','));
                        }
                        body.extend(value(part, depth)?);
                    }
                }
                _ => body = field(e, "body", depth)?,
            }
            // Delimiters are stretched; either of them may be missing.
            let is_bar = |s: &str| matches!(s, "|" | "‖");
            let open = match body.first() {
                Some(Exp::Sym(c, s)) if *c == Class::Open || is_bar(s) => s.clone(),
                _ => String::new(),
            };
            if !open.is_empty() {
                body.remove(0);
            }
            let close = match body.last() {
                Some(Exp::Sym(c, s)) if *c == Class::Close || is_bar(s) => s.clone(),
                _ => String::new(),
            };
            if !close.is_empty() {
                body.pop();
            }
            fenced(&open, &close, body)
        }
        "math.abs" => fenced("|", "|", vec![*boxed(e, "body", depth)?]),
        "math.norm" => fenced("‖", "‖", vec![*boxed(e, "body", depth)?]),
        "math.floor" => fenced("⌊", "⌋", vec![*boxed(e, "body", depth)?]),
        "math.ceil" => fenced("⌈", "⌉", vec![*boxed(e, "body", depth)?]),
        "math.round" => fenced("⌊", "⌉", vec![*boxed(e, "body", depth)?]),
        "math.bold" => styled(Style::BoldRoman, e, depth)?,
        "math.italic" => styled(Style::Italic, e, depth)?,
        "math.upright" | "math.serif" => styled(Style::Normal, e, depth)?,
        "math.sans" => styled(Style::Sans, e, depth)?,
        "math.mono" => styled(Style::Mono, e, depth)?,
        "math.bb" => styled(Style::DoubleStruck, e, depth)?,
        "math.cal" => styled(Style::Script, e, depth)?,
        "math.frak" => styled(Style::Fraktur, e, depth)?,
        "math.overline" => limits(*boxed(e, "body", depth)?, None, mark(Class::Over, "¯")),
        "math.underline" => limits(*boxed(e, "body", depth)?, mark(Class::Under, "_"), None),
        "math.overbrace" | "math.overbracket" => {
            let c = if &*e.name == "math.overbrace" { "⏞" } else { "⎴" };
            let inner = limits(*boxed(e, "body", depth)?, None, mark(Class::Over, c));
            match e.get("annotation") {
                Some(Val::Content(_)) => limits(inner, None, Some(boxed(e, "annotation", depth)?)),
                _ => inner,
            }
        }
        "math.underbrace" | "math.underbracket" => {
            let c = if &*e.name == "math.underbrace" { "⏟" } else { "⎵" };
            let inner = limits(*boxed(e, "body", depth)?, mark(Class::Under, c), None);
            match e.get("annotation") {
                Some(Val::Content(_)) => limits(inner, Some(boxed(e, "annotation", depth)?), None),
                _ => inner,
            }
        }
        "math.overparen" => limits(*boxed(e, "body", depth)?, None, mark(Class::Accent, "⏜")),
        "math.underparen" => limits(*boxed(e, "body", depth)?, mark(Class::Accent, "⏝"), None),
        "math.mat" => matrix(e, ("(", ")"), Align::Center, depth)?,
        "math.vec" => matrix(e, ("(", ")"), Align::Center, depth)?,
        "math.cases" => {
            let mut table = Vec::new();
            if let Some(Val::Array(a)) = e.get("children") {
                for v in a.iter() {
                    let Val::Content(cs) = v else { continue };
                    let cells = cs.split(|c| is_named(c, "math.alignpoint"));
                    table.push(cells.map(|c| rows(c, depth)).collect::<Res<Vec<_>>>()?);
                }
            }
            let open = plain(e.get("delim")).unwrap_or_else(|| "{".into());
            fenced(&open, "", vec![Exp::Array(vec![Align::Left, Align::Left], table)])
        }
        "h" => Exp::Space(width_in_em(e)),
        "math.display" | "math.inline" | "math.script" | "math.sscript" => *boxed(e, "content", depth)?,
        "math.alignpoint" | "linebreak" => return Ok(vec![]),
        name if name.starts_with("math.") => *boxed(e, "body", depth)?,
        _ => return field(e, "body", depth),
    }])
}

fn attach(e: &Elt, depth: &mut usize) -> Res<Vec<Exp>> {
    let mut part = |name: &str| -> Res<Option<Box<Exp>>> {
        match e.get(name) {
            Some(Val::None) | None => Ok(None),
            Some(v) => Ok(Some(Box::new(Exp::from_vec(value(v, depth)?)))),
        }
    };
    let (b, t, bl, tl, br, tr) = (part("b")?, part("t")?, part("bl")?, part("tl")?, part("br")?, part("tr")?);
    let base_elt = match e.get("base") {
        Some(Val::Content(cs)) => match cs.as_slice() {
            [Content::Elt(e)] => Some(e.clone()),
            _ => None,
        },
        _ => None,
    };
    let base = Exp::from_vec(field(e, "base", depth)?);
    let limit = match base_elt.as_deref() {
        Some(e) if &*e.name == "math.limits" => true,
        Some(e) if &*e.name == "math.op" => matches!(e.get("limits"), Some(Val::Bool(true))),
        Some(_) => false,
        None => matches!(&base, Exp::Sym(Class::Rel, _)),
    };
    let mut out = Vec::new();
    if bl.is_some() || tl.is_some() {
        out.push(Exp::Scripts { base: Box::new(Exp::Group(vec![])), sub: bl, sup: tl });
    }
    let scripts = |base: Exp, sub: Option<Box<Exp>>, sup: Option<Box<Exp>>| {
        if sub.is_none() && sup.is_none() {
            base
        } else {
            Exp::Scripts { base: Box::new(base), sub, sup }
        }
    };
    let inner = if limit && (b.is_some() || t.is_some()) { limits(base, b, t) } else { scripts(base, b, t) };
    out.push(scripts(inner, br, tr));
    Ok(out)
}
