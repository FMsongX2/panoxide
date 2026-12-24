//! The standard, `sym`, `emoji`, `html` and `math` modules.
//!
//! Ported from typst-hs 0.12 (modules `Typst.Module.Standard`,
//! `Typst.Module.Math` and `Typst.Util`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.
//! Symbol data from typst-symbols 0.3.
//! Copyright (c) 2023 John MacFarlane. MIT; see licenses/typst-symbols.txt.

use super::constructors::date_time;
use super::eval::Env;
use super::func::*;
use super::value::*;
use super::{calc, files};
use num_bigint::BigInt;
use num_rational::BigRational;
use std::rc::Rc;

fn symbol_module(data: &str) -> Map {
    let mut out: std::collections::BTreeMap<&str, Symbol> = Default::default();
    for line in data.lines() {
        let mut f = line.split('\t');
        let (Some(name), Some(accent), Some(text)) = (f.next(), f.next(), f.next()) else { continue };
        let mut parts = name.split('.');
        let key = parts.next().unwrap_or("");
        let text: Rc<str> = text.into();
        let symbol = out.entry(key).or_insert_with(|| Symbol {
            default: text.clone(),
            accent: accent == "1",
            variants: Vec::new(),
        });
        symbol.variants.push((parts.map(Rc::from).collect(), text));
        // The first variant with the fewest modifiers is shown.
        if let Some((_, t)) = symbol.variants.iter().min_by_key(|(names, _)| names.len()) {
            symbol.default = t.clone();
        }
    }
    out.into_iter().map(|(k, v)| (k.into(), Val::Symbol(Rc::new(v)))).collect()
}

fn text_op(name: &str, limits: bool) -> Val {
    Val::content(vec![elt("math.op", [("text", Val::from(name)), ("limits", Val::Bool(limits))])])
}

fn strip_module(name: &str) -> &str {
    name.split_once('.').map_or(name, |(_, n)| n)
}

fn math_module() -> Map {
    let mut m: Map =
        MATH_ELEMENTS.iter().map(|s| (strip_module(s.name).into(), element(s, Map::new()))).collect();
    m.insert(
        "mat".into(),
        Val::Func(Rc::new(Func { name: Some("mat".into()), scope: Rc::default(), kind: Kind::Matrix })),
    );
    for name in ["limsup", "liminf", "det", "gcd", "inf", "lim", "max", "min", "Pr", "sup", "id", "im", "tr"] {
        m.entry(name.into()).or_insert_with(|| text_op(name, true));
    }
    for name in [
        "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "csch", "ctg", "coth", "csc", "deg", "dim", "exp",
        "hom", "mod", "ker", "lcm", "lg", "ln", "log", "sec", "sech", "sin", "sinc", "sinh", "tan", "tg", "tanh",
    ] {
        m.entry(name.into()).or_insert_with(|| text_op(name, false));
    }
    for (name, space) in [
        ("thin", "\u{2009}"),
        ("thick", "\u{2005}"),
        ("med", "\u{205f}"),
        ("quad", "\u{2003}"),
        ("wide", "\u{2003}\u{2003}"),
    ] {
        m.insert(name.into(), Val::content(vec![txt(space)]));
    }
    for (name, letter) in [("dif", "d"), ("Dif", "D")] {
        let s = Symbol { default: letter.into(), accent: false, variants: Vec::new() };
        m.insert(name.into(), Val::Symbol(Rc::new(s)));
    }
    m
}

/// Names visible in equations in addition to the standard ones.
pub fn math_scope() -> Map {
    let mut m = symbol_module(include_str!("data/symbols.tsv"));
    m.extend(math_module());
    m
}

/// Default of a settable element field, as seen by show rules.
pub fn element_default(name: &str, field: &str) -> Option<Val> {
    let length = |x, u| Val::length(Length::Exact(x, u));
    Some(match (name, field) {
        ("list" | "enum" | "terms", "tight") => Val::Bool(true),
        ("list" | "enum" | "terms", "indent") => length(0.0, LUnit::Pt),
        ("list" | "enum" | "terms", "spacing") => Val::Auto,
        ("list" | "enum", "body-indent") => length(0.5, LUnit::Em),
        ("list", "marker") => {
            Val::array(["\u{2022}", "\u{2023}", "\u{2013}"].map(|m| Val::content(vec![txt(m)])).to_vec())
        }
        ("enum", "numbering") => Val::from("1."),
        ("enum", "start") => Val::Auto,
        ("enum", "full" | "reversed") => Val::Bool(false),
        ("enum", "number-align") => Val::Alignment(Some(Horiz::End), Some(Vert::Top)),
        ("terms", "separator") => {
            Val::content(vec![elt("h", [("amount", length(0.6, LUnit::Em)), ("weak", Val::Bool(true))])])
        }
        ("terms", "hanging-indent") => length(2.0, LUnit::Em),
        _ => return None,
    })
}

pub fn standard_module(inputs: &[(String, String)]) -> Map {
    let mut m = Map::new();
    // Parents come first, so scoped elements can be added to them.
    for spec in STANDARD_ELEMENTS.iter().filter(|s| !s.name.contains('.')) {
        let prefix = format!("{}.", spec.name);
        let scope = STANDARD_ELEMENTS
            .iter()
            .filter_map(|s| Some((s.name.strip_prefix(&prefix)?.into(), element(s, Map::new()))))
            .collect();
        m.insert(spec.name.into(), element(spec, scope));
    }
    let html = HTML_ELEMENTS.iter().map(|s| (strip_module(s.name).into(), element(s, Map::new()))).collect();
    for (name, module) in [
        ("math", math_module()),
        ("sym", symbol_module(include_str!("data/symbols.tsv"))),
        ("emoji", symbol_module(include_str!("data/emojis.tsv"))),
        ("calc", calc::module()),
        ("html", html),
    ] {
        m.insert(name.into(), Val::Module(name.into(), Rc::new(module)));
    }
    for (name, t) in [
        ("array", Type::Array),
        ("bool", Type::Bool),
        ("content", Type::Content),
        ("dictionary", Type::Dict),
        ("int", Type::Int),
        ("float", Type::Float),
        ("regex", Type::Regex),
        ("length", Type::Length),
        ("alignment", Type::Alignment),
        ("color", Type::Color),
        ("stroke", Type::Stroke),
        ("symbol", Type::Symbol),
        ("str", Type::Str),
        ("label", Type::Label),
        ("version", Type::Version),
        ("bytes", Type::Bytes),
        ("path", Type::Path),
    ] {
        m.insert(name.into(), Val::Type(t));
    }
    for (name, rgb) in [
        ("red", 0xff4136),
        ("blue", 0x0074d9),
        ("black", 0),
        ("gray", 0xaaaaaa),
        ("silver", 0xdddddd),
        ("white", 0xffffff),
        ("navy", 0x001f3f),
        ("aqua", 0x7fdbff),
        ("teal", 0x39cccc),
        ("eastern", 0x239dad),
        ("purple", 0xb10dc9),
        ("fuchsia", 0xf012be),
        ("maroon", 0x85144b),
        ("yellow", 0xffdc00),
        ("orange", 0xff851b),
        ("olive", 0x3d9970),
        ("green", 0x2ecc40),
        ("lime", 0x01ff70),
    ] {
        let part = |shift: i64| part_of_255((rgb >> shift) & 0xff);
        m.insert(name.into(), Val::Color(Rc::new(Color::Rgb([part(16), part(8), part(0), one()]))));
    }
    for d in ["ltr", "rtl", "ttb", "btt"] {
        m.insert(d.into(), Val::Direction(d));
    }
    for (name, h) in [
        ("start", Horiz::Start),
        ("end", Horiz::End),
        ("left", Horiz::Left),
        ("center", Horiz::Center),
        ("right", Horiz::Right),
    ] {
        m.insert(name.into(), Val::Alignment(Some(h), None));
    }
    for (name, v) in [("top", Vert::Top), ("horizon", Vert::Horizon), ("bottom", Vert::Bottom)] {
        m.insert(name.into(), Val::Alignment(None, Some(v)));
    }
    m.extend(FUNCTIONS.iter().map(|(k, f)| ((*k).into(), native(*f))));
    m.insert(
        "assert".into(),
        native_with_scope(
            |_, a| {
                if !a.nth(1).to_bool()? {
                    let msg = a.named("message").map(Val::to_text).transpose()?;
                    return fail(msg.as_deref().unwrap_or("Assertion failed"));
                }
                Ok(Val::None)
            },
            Map::from([
                ("eq".into(), native(|_, a| assert_equal(a, true))),
                ("ne".into(), native(|_, a| assert_equal(a, false))),
            ]),
        ),
    );
    let today = native(|_, _| {
        let secs = panoxide_core::time::now();
        Ok(Val::DateTime(Some(secs / 86_400), Some(secs % 86_400)))
    });
    m.insert("datetime".into(), native_with_scope(date_time, Map::from([("today".into(), today)])));
    let std = Val::Module("std".into(), Rc::new(m.clone()));
    let mut sys_inputs = Dict::from([("typst-hs-version".into(), Val::from("0.12"))]);
    sys_inputs.extend(inputs.iter().map(|(k, v)| (k.as_str().into(), Val::from(v.as_str()))));
    let sys = Map::from([
        ("version".into(), Val::Version(Rc::new(vec![0, 14, 0]))),
        ("inputs".into(), Val::Dict(Rc::new(sys_inputs))),
    ]);
    m.insert("sys".into(), Val::Module("sys".into(), Rc::new(sys)));
    m.insert("std".into(), std);
    m
}

fn assert_equal(a: &Args, want: bool) -> Res<Val> {
    if compare(&a.nth(1), &a.nth(2)).is_some_and(|o| o.is_eq()) != want {
        return fail("Assertion failed");
    }
    Ok(Val::None)
}

fn part_of_255(n: i64) -> BigRational {
    BigRational::new(BigInt::from(n), BigInt::from(255))
}

fn color(c: Color) -> Res<Val> {
    Ok(Val::Color(Rc::new(c)))
}

fn hex_color(v: &Val) -> Res<Val> {
    let Val::Str(s) = v else { return fail("expected string") };
    let s: Vec<char> = s.trim_start_matches('#').chars().collect();
    let size = match s.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return fail("hex string must be 3, 4, 6, or 8 digits"),
    };
    let mut parts = Vec::with_capacity(4);
    for c in s.chunks(size) {
        match i64::from_str_radix(&c.iter().collect::<String>(), 16) {
            Ok(n) if n >= 0 => parts.push(part_of_255(n)),
            _ => return fail("could not read string as hex color"),
        }
    }
    let mut parts = parts.into_iter();
    let mut next = || parts.next().unwrap_or_else(one);
    color(Color::Rgb([next(), next(), next(), next()]))
}

fn range(a: &Args) -> Res<Val> {
    let first = a.nth(1).to_int()?;
    let second = a.nth(2).to_int().ok();
    let step = a.named("step").map_or(Ok(1), Val::to_int)?;
    let inclusive = a.named("inclusive").map_or(Ok(false), Val::to_bool)?;
    let (start, last) = match second {
        None => (0, if inclusive { first } else { first - 1 }),
        Some(end) if inclusive => (first, end),
        Some(end) => (first, if first < end { end - 1 } else { end + 1 }),
    };
    let empty = if step >= 0 { start > last } else { start < last };
    if empty {
        return Ok(Val::array(Vec::new()));
    }
    if step == 0 || (last - start) / step > 10_000_000 {
        return Err(Fault::Unsupported("typst range is too long".into()));
    }
    Ok(Val::array((0..=(last - start) / step).map(|i| Val::Int(start + i * step)).collect()))
}

/// Applies a case mapping to strings; content is marked for conversion later.
fn change_case(env: &mut Env, a: &Args, name: &'static str, f: fn(char, &mut String)) -> Res<Val> {
    match a.nth(1) {
        Val::Str(s) => {
            let mut out = String::with_capacity(s.len());
            s.chars().for_each(|c| f(c, &mut out));
            Ok(Val::string(out))
        }
        v @ Val::Content(_) => {
            let fields = Map::from([("text".into(), v)]);
            let e = Elt { name: name.into(), pos: Some(env.pos()), fields };
            Ok(Val::content(vec![Content::Elt(Rc::new(e))]))
        }
        _ => fail("argument must be string or content"),
    }
}

fn file_arg(env: &Env, a: &Args) -> Res<Vec<u8>> {
    match a.nth(1) {
        Val::Path(p) => env.read_file(&p),
        Val::Str(p) => env.read_file(&env.resolve(&p)),
        v => fail(format!("expected string or path, got {}", v.ty().name())),
    }
}

fn file_or_bytes(env: &Env, a: &Args) -> Res<Vec<u8>> {
    match a.nth(1) {
        Val::Bytes(b) => Ok((*b).clone()),
        _ => file_arg(env, a),
    }
}

fn utf8(b: Vec<u8>) -> Res<String> {
    String::from_utf8(b).or_else(|_| fail("invalid UTF-8 in file"))
}

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do \
    eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, \
    quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. \
    Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat \
    nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui \
    officia deserunt mollit anim id est laborum.";

const FUNCTIONS: &[(&str, Native)] = &[
    ("lower", |env, a| change_case(env, a, "lower", |c, s| s.extend(c.to_lowercase()))),
    ("upper", |env, a| change_case(env, a, "upper", |c, s| s.extend(c.to_uppercase()))),
    ("measure", |_, _| {
        let em = Val::length(Length::Exact(1.0, LUnit::Em));
        Ok(Val::Dict(Rc::new(Dict::from([("width".into(), em.clone()), ("height".into(), em)]))))
    }),
    ("style", |env, a| {
        let f = a.nth(1).to_func()?;
        env.call_pure(&f, vec![Val::Styles])
    }),
    ("panic", |_, a| {
        let msgs: Vec<String> = a.pos.iter().map(|v| repr(v) + "\n").collect();
        fail(format!("panicked with: {}", msgs.concat()))
    }),
    ("repr", |_, a| Ok(Val::string(repr(&a.nth(1))))),
    ("type", |_, a| Ok(Val::Type(a.nth(1).ty()))),
    ("cmyk", |_, a| {
        let part = |n| a.nth(n).to_ratio();
        color(Color::Cmyk([part(1)?, part(2)?, part(3)?, part(4)?]))
    }),
    ("luma", |_, a| color(Color::Luma(a.nth(1).to_ratio()?))),
    ("rgb", |_, a| {
        let part = |n| match a.nth(n) {
            Val::Ratio(r) => Some((*r).clone()),
            Val::Int(i) => Some(BigRational::new(BigInt::from(i), BigInt::from(255))),
            _ => None,
        };
        match (part(1), part(2), part(3)) {
            (Some(r), Some(g), Some(b)) => color(Color::Rgb([r, g, b, part(4).unwrap_or_else(one)])),
            _ => hex_color(&a.nth(1)),
        }
    }),
    ("counter", |env, a| {
        let c = a.nth(1).to_counter()?;
        if env.counter(&c).is_none() {
            env.set_counter(&c, 0, true);
        }
        Ok(Val::Counter(Rc::new(c)))
    }),
    ("range", |_, a| range(a)),
    ("lorem", |_, a| {
        let n = a.nth(1).to_isize()?.max(0) as usize;
        if n > 10_000_000 {
            return Err(Fault::Unsupported("lorem text is too long".into()));
        }
        let mut out = String::new();
        for w in LOREM.split(' ').filter(|w| !w.is_empty()).cycle().take(n) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(w);
        }
        Ok(Val::string(out))
    }),
    ("eval", |env, a| {
        let code = a.nth(1).to_text()?;
        env.eval_string(&code)
    }),
    ("csv", |env, a| files::load_csv(&utf8(file_arg(env, a)?)?)),
    ("json", |env, a| files::load_json(&file_or_bytes(env, a)?)),
    ("yaml", |env, a| files::load_yaml(&utf8(file_or_bytes(env, a)?)?)),
    ("toml", |env, a| files::load_toml(&utf8(file_or_bytes(env, a)?)?)),
    ("xml", |env, a| files::load_xml(&utf8(file_or_bytes(env, a)?)?)),
    ("read", |env, a| {
        let bytes = file_arg(env, a)?;
        match a.named("encoding") {
            Some(Val::None) => Ok(Val::Bytes(Rc::new(bytes))),
            _ => Ok(Val::string(utf8(bytes)?)),
        }
    }),
];
