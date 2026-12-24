//! The `calc` module.
//!
//! Ported from typst-hs 0.12 (module `Typst.Module.Calc`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::func::{native, Native};
use super::value::*;
use num_traits::ToPrimitive;

fn float(args: &Args, n: usize) -> Res<f64> {
    args.nth(n).to_f64()
}

fn int(args: &Args, n: usize) -> Res<i128> {
    args.nth(n).to_int()
}

/// Rounds half to even.
fn round_even(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        2.0 * (x / 2.0).round()
    } else {
        r
    }
}

fn product(from: i128, to: i128) -> Res<i128> {
    let mut p: i128 = 1;
    for i in from..=to {
        p = match p.checked_mul(i) {
            Some(p) => p,
            None => return overflow(),
        };
        if p == 0 {
            break;
        }
    }
    Ok(p)
}

fn parity(args: &Args, rem: i128) -> Res<Val> {
    match args.nth(1) {
        Val::Int(i) => Ok(Val::Bool(i.rem_euclid(2) == rem)),
        _ => fail("integer argument required"),
    }
}

fn extremum(args: &Args, want: std::cmp::Ordering) -> Res<Val> {
    let mut vs = args.pos.iter();
    let Some(mut best) = vs.next() else { return fail("one or more arguments required") };
    for v in vs {
        // Of equal values the last is the maximum and the first the minimum.
        let o = order(v, best);
        if o == want || (o.is_eq() && want.is_gt()) {
            best = v;
        }
    }
    Ok(best.clone())
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Error function: series for small arguments, continued fraction for large ones.
fn erf(x: f64) -> f64 {
    let a = x.abs();
    if a > 6.0 {
        return x.signum();
    }
    if a < 2.5 {
        let (mut term, mut sum, mut n) = (x, x, 0.0);
        while term.abs() > 1e-17 * sum.abs() {
            n += 1.0;
            term *= -x * x / n;
            sum += term / (2.0 * n + 1.0);
        }
        return sum * std::f64::consts::FRAC_2_SQRT_PI;
    }
    let mut f = 0.0;
    for k in (1..=80).rev() {
        f = k as f64 / 2.0 / (a + f);
    }
    let erfc = (-a * a).exp() / (a + f) / std::f64::consts::PI.sqrt();
    x.signum() * (1.0 - erfc)
}

macro_rules! unary {
    ($wrap:ident, $f:expr) => {
        |_, a| Ok(Val::$wrap($f(float(a, 1)?)))
    };
}

const FUNCTIONS: &[(&str, Native)] = &[
    ("abs", |_, a| {
        let v = a.nth(1);
        Ok(if v.to_f64()? < 0.0 { negate(&v).unwrap_or(v) } else { v })
    }),
    ("binom", |_, a| {
        let (n, k) = (int(a, 1)?, int(a, 2)?);
        let (num, den) = (product(1 + n - k, n)?, product(1, k)?);
        if den == 0 {
            return fail("division by zero");
        }
        Ok(Val::Int(num.div_euclid(den)))
    }),
    ("ceil", |_, a| Ok(Val::Int(float_to_int(float(a, 1)?.ceil())?))),
    ("clamp", |_, a| {
        let (v, min, max) = (a.nth(1), a.nth(2), a.nth(3));
        Ok(if order(&v, &min).is_lt() {
            min
        } else if order(&v, &max).is_gt() {
            max
        } else {
            v
        })
    }),
    ("even", |_, a| parity(a, 0)),
    ("odd", |_, a| parity(a, 1)),
    ("fact", |_, a| match a.nth(1) {
        Val::Int(i) if i >= 0 => Ok(Val::Int(product(1, i)?)),
        _ => fail("fact requires a non-negative integer argument"),
    }),
    ("floor", |_, a| Ok(Val::Int(float_to_int(float(a, 1)?.floor())?))),
    ("fract", |_, a| match a.nth(1) {
        Val::Int(_) => Ok(Val::Int(0)),
        Val::Float(x) => Ok(Val::Float(x - x.trunc())),
        _ => fail("fract requires integer or float argument"),
    }),
    ("gcd", |_, a| Ok(Val::Int(gcd(int(a, 1)?, int(a, 2)?)))),
    ("lcm", |_, a| {
        let (x, y) = (int(a, 1)?, int(a, 2)?);
        if x == 0 || y == 0 {
            return Ok(Val::Int(0));
        }
        match (x / gcd(x, y)).checked_mul(y) {
            Some(n) => Ok(Val::Int(n.abs())),
            None => overflow(),
        }
    }),
    ("log", |_, a| {
        let base = a.named("base").map_or(Ok(10.0), Val::to_f64)?;
        let n = float(a, 1)?;
        if n <= 0.0 {
            return fail("value must be strictly positive");
        }
        if base == 0.0 {
            return fail("base may not be 0");
        }
        Ok(Val::Float(n.ln() / base.ln()))
    }),
    ("max", |_, a| extremum(a, std::cmp::Ordering::Greater)),
    ("min", |_, a| extremum(a, std::cmp::Ordering::Less)),
    ("norm", |_, a| {
        let p = a.named("p").map_or(Ok(2.0), Val::to_f64)?;
        let vs: Vec<f64> = a
            .pos
            .iter()
            .filter_map(|v| match v {
                Val::Float(x) => Some(*x),
                Val::Int(i) => Some(*i as f64),
                _ => None,
            })
            .collect();
        if vs.is_empty() {
            return fail("norm requires one or more argument");
        }
        Ok(Val::Float(vs.iter().fold(0.0, |s, x| s + x.abs().powf(p)).powf(1.0 / p)))
    }),
    ("perm", |_, a| {
        let (b, n) = (int(a, 1)?, int(a, 2)?);
        if n > b {
            return Ok(Val::Int(0));
        }
        match product(1, b)?.checked_div(product(1, b - n)?) {
            Some(x) => Ok(Val::Int(x)),
            None => fail("division by zero"),
        }
    }),
    ("pow", |_, a| {
        let (base, ex) = (a.nth(1), a.nth(2));
        if let (Val::Int(x), Val::Int(y)) = (&base, &ex) {
            if *y >= 0 {
                return match u32::try_from(*y).ok().and_then(|y| x.checked_pow(y)) {
                    Some(n) => Ok(Val::Int(n)),
                    None => overflow(),
                };
            }
        }
        let (base, ex) = (base.to_f64()?, ex.to_int()?);
        // Repeated squaring, inverting at the end for negative exponents.
        let (mut result, mut square, mut n) = (1.0, base, ex.unsigned_abs());
        while n > 0 {
            if n & 1 == 1 {
                result *= square;
            }
            square *= square;
            n >>= 1;
        }
        Ok(Val::Float(if ex < 0 { 1.0 / result } else { result }))
    }),
    ("quo", |_, a| match int(a, 1)?.checked_div(int(a, 2)?) {
        Some(n) => Ok(Val::Int(n)),
        None => fail("division by zero"),
    }),
    ("rem", |_, a| {
        // The fraction is that of the exact or the floating point value.
        let (int, frac) = match a.nth(1) {
            Val::Int(i) => (i, 0.0),
            v => {
                let x = v.to_f64()?;
                (float_to_int(x.trunc())?, x.fract())
            }
        };
        match int.checked_rem(a.nth(2).to_int()?) {
            Some(r) if frac == 0.0 => Ok(Val::Int(r)),
            Some(r) => Ok(Val::Float(r as f64 + frac)),
            None => fail("division by zero"),
        }
    }),
    ("round", |_, a| {
        let x = float(a, 1)?;
        let digits = a.named("digits").map_or(Ok(0), Val::to_int)?;
        if digits <= 0 {
            return Ok(Val::Int(float_to_int(round_even(x))?));
        }
        let scale = 10f64.powi(digits.to_i32().unwrap_or(i32::MAX));
        Ok(Val::Float(round_even(x * scale) / scale))
    }),
    ("trunc", |_, a| Ok(Val::Int(float_to_int(float(a, 1)?.trunc())?))),
    ("sqrt", |_, a| {
        let x = float(a, 1)?;
        if x < 0.0 {
            return fail("can't take square root of negative number");
        }
        Ok(Val::Float(x.sqrt()))
    }),
    ("exp", unary!(Float, f64::exp)),
    ("ln", unary!(Float, f64::ln)),
    ("cos", unary!(Float, f64::cos)),
    ("cosh", unary!(Float, f64::cosh)),
    ("sin", unary!(Float, f64::sin)),
    ("sinh", unary!(Float, f64::sinh)),
    ("tan", unary!(Float, f64::tan)),
    ("tanh", unary!(Float, f64::tanh)),
    ("acos", unary!(Angle, f64::acos)),
    ("asin", unary!(Angle, f64::asin)),
    ("atan", unary!(Angle, f64::atan)),
    ("atan2", |_, a| Ok(Val::Angle(float(a, 1)?.atan2(float(a, 2)?)))),
    ("asinh", unary!(Float, f64::asinh)),
    ("acosh", |_, a| {
        let x = float(a, 1)?;
        if x < 1.0 {
            return fail("value must be greater than or equal to 1");
        }
        Ok(Val::Float(x.acosh()))
    }),
    ("atanh", |_, a| {
        let x = float(a, 1)?;
        if x <= -1.0 || x >= 1.0 {
            return fail("value must be strictly between -1 and 1");
        }
        Ok(Val::Float(x.atanh()))
    }),
    ("erf", unary!(Float, erf)),
];

pub fn module() -> Map {
    let mut m: Map = FUNCTIONS.iter().map(|(k, f)| ((*k).into(), native(*f))).collect();
    m.insert("e".into(), Val::Float(std::f64::consts::E));
    m.insert("pi".into(), Val::Float(std::f64::consts::PI));
    m.insert("tau".into(), Val::Float(std::f64::consts::TAU));
    m
}
