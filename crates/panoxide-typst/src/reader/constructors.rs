//! Constructors of the built-in types.
//!
//! Ported from typst-hs 0.12 (modules `Typst.Constructors` and
//! `Typst.Module.Standard`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::datetime;
use super::func::{native, native_with_scope};
use super::regex::Re;
use super::value::*;
use num_traits::ToPrimitive;
use std::rc::Rc;

pub fn constructor(t: Type) -> Option<Val> {
    Some(match t {
        Type::Float => native(|_, a| Ok(Val::Float(a.nth(1).to_f64()?))),
        Type::Int => native_with_scope(
            |_, a| {
                let v = a.nth(1);
                let base = base(a)?;
                match &v {
                    _ if base == 10 => Ok(Val::Int(v.to_int()?)),
                    Val::Str(s) if (2..=36).contains(&base) => match parse_in_base(base as u32, s) {
                        Some(n) => Ok(Val::Int(n)),
                        None => fail("invalid digits for the given base"),
                    },
                    Val::Str(_) => fail("base must be between 2 and 36"),
                    _ => fail("base is only supported when parsing strings"),
                }
            },
            [("min", i64::MIN), ("max", i64::MAX)].map(|(k, n)| (k.into(), Val::Int(n as i128))).into(),
        ),
        Type::Regex => native(|_, a| Ok(Val::Regex(Rc::new(Re::new(&a.nth(1).to_text()?)?)))),
        Type::Version => {
            native(|_, a| Ok(Val::Version(Rc::new(a.pos.iter().map(Val::to_int).collect::<Res<_>>()?))))
        }
        Type::Str => native_with_scope(
            |_, a| {
                let v = a.nth(1);
                let base = base(a)?;
                match &v {
                    Val::Int(n) if base != 10 => digits(*n, base).map(Val::string),
                    _ => Ok(v.to_text().map(Val::Str).unwrap_or_else(|_| Val::string(repr(&v)))),
                }
            },
            Map::from([
                (
                    "to-unicode".into(),
                    native(|_, a| {
                        let s = a.nth(1).to_text()?;
                        let mut cs = s.chars();
                        match (cs.next(), cs.next()) {
                            (Some(c), None) => Ok(Val::Int(c as i128)),
                            _ => fail("to-unicode expects a single character"),
                        }
                    }),
                ),
                (
                    "from-unicode".into(),
                    native(|_, a| match a.nth(1).to_int()?.to_u32().and_then(char::from_u32) {
                        Some(c) => Ok(Val::string(c.to_string())),
                        None => fail("invalid code point"),
                    }),
                ),
            ]),
        ),
        Type::Label => native(|_, a| Ok(Val::Label(a.nth(1).to_text()?))),
        Type::Stroke => native(stroke),
        Type::Symbol => native(|_, a| {
            let default = a.nth(1).to_text()?;
            let variant = |v: &Val| match v {
                Val::Array(p) => match p.as_slice() {
                    [Val::Str(k), Val::Str(v)] => Ok((k.split('.').map(Rc::from).collect(), v.clone())),
                    _ => fail("wrong type in symbol arguments"),
                },
                _ => fail("wrong type in symbol arguments"),
            };
            let variants = a.pos.iter().skip(1).map(variant).collect::<Res<_>>()?;
            Ok(Val::Symbol(Rc::new(Symbol { default, accent: false, variants })))
        }),
        Type::Dict => native(|_, a| match a.nth(1) {
            Val::Module(_, m) => {
                Ok(Val::Dict(Rc::new(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())))
            }
            _ => fail("dictionary constructor requires a module as argument"),
        }),
        Type::Path => native(|env, a| match a.nth(1) {
            v @ Val::Path(_) => Ok(v),
            Val::Str(p) => Ok(Val::Path(env.resolve(&p).into())),
            _ => fail("expected string or path"),
        }),
        Type::Bytes => native(|_, a| match a.nth(1) {
            Val::Str(s) => Ok(Val::Bytes(Rc::new(s.as_bytes().to_vec()))),
            Val::Array(xs) => {
                let byte = |v: &Val| match v {
                    Val::Int(i) => Some(*i as u8),
                    _ => None,
                };
                Ok(Val::Bytes(Rc::new(xs.iter().filter_map(byte).collect())))
            }
            _ => fail("bytes constructor requires a string or array as argument"),
        }),
        _ => return None,
    })
}

fn base(a: &Args) -> Res<i128> {
    a.named("base").map_or(Ok(10), Val::to_int)
}

fn parse_in_base(base: u32, s: &str) -> Option<i128> {
    let (neg, digits) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(base)) {
        return None;
    }
    let n = i128::from_str_radix(digits, base).ok()?;
    Some(if neg { -n } else { n })
}

fn digits(mut n: i128, base: i128) -> Res<String> {
    if base < 1 || (base == 1 && !(0..=100_000).contains(&n)) {
        return fail("Could not convert number to base");
    }
    let mut out = Vec::new();
    while n != 0 {
        if base == 1 {
            out.push('1');
            n -= 1;
            continue;
        }
        match u32::try_from(n % base).ok().and_then(|d| char::from_digit(d, 36)) {
            Some(d) => out.push(d.to_ascii_uppercase()),
            None => return fail("Could not convert number to base"),
        }
        n /= base;
    }
    Ok(out.iter().rev().collect())
}

/// Sets one stroke field; `auto` and `none` reset it.
fn set_stroke_field(s: &mut Stroke, k: &str, v: &Val) -> Res<()> {
    let v = match v {
        Val::Auto | Val::None => None,
        v => Some(v),
    };
    match k {
        "paint" => {
            s.paint = match v {
                None => None,
                Some(Val::Color(c)) => Some(c.clone()),
                _ => return fail("paint must be a color"),
            }
        }
        "thickness" => {
            s.thickness = match v {
                None => None,
                Some(Val::Length(l)) => Some(l.clone()),
                _ => return fail("thickness must be a length"),
            }
        }
        "cap" | "join" => {
            let t = match v {
                None => None,
                Some(Val::Str(t)) => Some(t.clone()),
                _ => return fail(format!("{k} must be a string")),
            };
            if k == "cap" {
                s.cap = t;
            } else {
                s.join = t;
            }
        }
        "miter-limit" => {
            s.miter_limit = match v {
                None => None,
                Some(v @ (Val::Float(_) | Val::Int(_) | Val::Ratio(_))) => Some(v.to_f64()?),
                _ => return fail("miter-limit must be a number"),
            }
        }
        // Other keys such as `dash` are ignored.
        _ => {}
    }
    Ok(())
}

fn stroke(_: &mut super::eval::Env, a: &Args) -> Res<Val> {
    let mut s = match a.nth(1) {
        Val::None => Stroke::default(),
        Val::Stroke(s) => (*s).clone(),
        Val::Color(c) => Stroke { paint: Some(c), ..Default::default() },
        Val::Length(l) => Stroke { thickness: Some(l), ..Default::default() },
        Val::Dict(d) => {
            let mut s = Stroke::default();
            for (k, v) in d.iter() {
                set_stroke_field(&mut s, k, v)?;
            }
            s
        }
        _ => return fail("expected stroke, color, length, or dictionary"),
    };
    for (k, v) in &a.named {
        set_stroke_field(&mut s, k, v)?;
    }
    Ok(Val::Stroke(Rc::new(s)))
}

/// `datetime(..)`: needs a complete date and/or a complete time.
pub fn date_time(_: &mut super::eval::Env, a: &Args) -> Res<Val> {
    let part = |k: &str| a.named(k).and_then(|v| v.to_int().ok()).and_then(|n| i64::try_from(n).ok());
    let date = match (part("year"), part("month"), part("day")) {
        (Some(y), Some(m), Some(d)) if (1..=12).contains(&m) && (1..=datetime::month_length(y, m)).contains(&d) => {
            Some(datetime::days(y, m, d))
        }
        _ => None,
    };
    let time = match (part("hour"), part("minute"), part("second")) {
        (Some(h), Some(m), Some(s)) => h.checked_mul(3600).and_then(|h| h.checked_add(m.checked_mul(60)?)?.checked_add(s)),
        _ => None,
    };
    Ok(Val::DateTime(date, time))
}
