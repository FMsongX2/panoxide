//! Reading Lua values.
//!
//! Ported from hslua-marshalling 2.3.2 (HsLua.Marshalling.Peek, Peekers).
//! Copyright © 2020-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::lua::*;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::c_int;

/// Failure to read a value.
#[derive(Debug)]
pub enum PeekError {
    /// The value has the wrong shape; alternatives may still accept it.
    Mismatch { msg: String, context: Vec<Cow<'static, str>> },
    /// A Lua error that must be passed on.
    Raise(LuaError),
}

pub type Peek<T> = Result<T, PeekError>;
/// Reads the value at a stack index, leaving the stack unchanged.
pub type Peeker<T> = fn(Lua, c_int) -> Peek<T>;

impl From<LuaError> for PeekError {
    fn from(e: LuaError) -> Self {
        PeekError::Raise(e)
    }
}

/// A type error that no enclosing peeker handles or adds context to.
pub fn raise_mismatch<T>(l: Lua, expected: &str, i: c_int) -> Peek<T> {
    Err(PeekError::Raise(LuaError::Str(mismatch_message(l, expected, i))))
}

pub fn fail<T>(msg: impl Into<String>) -> Peek<T> {
    Err(PeekError::Mismatch { msg: msg.into(), context: Vec::new() })
}

impl PeekError {
    fn format(msg: String, context: Vec<Cow<'static, str>>) -> String {
        let mut s = msg;
        for c in context {
            s.push_str("\n\twhile ");
            s.push_str(&c);
        }
        s
    }
    /// The error as hslua's `forcePeek` raises it.
    pub fn force(self) -> LuaError {
        match self {
            PeekError::Mismatch { msg, context } => LuaError::msg(Self::format(msg, context)),
            PeekError::Raise(e) => e,
        }
    }
    /// The error as a failed argument check raises it.
    pub fn argument(self) -> LuaError {
        match self {
            PeekError::Mismatch { msg, context } => LuaError::Str(Self::format(msg, context)),
            PeekError::Raise(e) => e,
        }
    }
}

/// Turns a peek failure into a Lua error.
pub fn force<T>(p: Peek<T>) -> LuaResult<T> {
    p.map_err(PeekError::force)
}

/// Adds `while retrieving <what>` to a failure.
pub fn retrieving<T>(what: impl Into<Cow<'static, str>>, p: Peek<T>) -> Peek<T> {
    p.map_err(|e| match e {
        PeekError::Mismatch { msg, mut context } => {
            let what: Cow<'static, str> = what.into();
            context.push(format!("retrieving {what}").into());
            PeekError::Mismatch { msg, context }
        }
        other => other,
    })
}

/// Tries `f` when `p` is a mismatch.
pub fn or_else<T>(p: Peek<T>, f: impl FnOnce() -> Peek<T>) -> Peek<T> {
    match p {
        Err(PeekError::Mismatch { .. }) => f(),
        r => r,
    }
}

/// `Some` on success, `None` on a mismatch.
pub fn optional<T>(p: Peek<T>) -> Peek<Option<T>> {
    match p {
        Ok(x) => Ok(Some(x)),
        Err(PeekError::Mismatch { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Text from Lua bytes; every byte that is not part of valid UTF-8 becomes U+FFFD.
pub fn decode(b: Vec<u8>) -> String {
    String::from_utf8(b).unwrap_or_else(|e| {
        let mut rest = e.as_bytes();
        let mut out = String::with_capacity(rest.len() + 8);
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    return out;
                }
                Err(e) => {
                    let (valid, bad) = rest.split_at(e.valid_up_to());
                    out.push_str(&String::from_utf8_lossy(valid));
                    out.push('\u{FFFD}');
                    rest = &bad[1..];
                }
            }
        }
    })
}

/// `<expected> expected, got <actual type name>`
pub fn mismatch_message(l: Lua, expected: &str, i: c_int) -> String {
    let i = if i < 0 && i > LUA_REGISTRYINDEX { l.abs(i) } else { i };
    let actual = match l.get_metafield(i, c"__name") {
        LUA_TNIL => l.type_name(l.ty(i)).to_string(),
        LUA_TSTRING => {
            let s = l.to_string_lossy(-1).unwrap_or_default();
            l.pop(1);
            s
        }
        _ => {
            l.pop(1);
            l.type_name(l.ty(i)).to_string()
        }
    };
    format!("{expected} expected, got {actual}")
}

pub fn mismatch<T>(l: Lua, expected: &str, i: c_int) -> Peek<T> {
    fail(mismatch_message(l, expected, i))
}

pub fn peek_bool(l: Lua, i: c_int) -> Peek<bool> {
    Ok(l.to_bool(i))
}

pub fn peek_bytes(l: Lua, i: c_int) -> Peek<Vec<u8>> {
    match l.ty(i) {
        LUA_TSTRING | LUA_TNUMBER => match l.to_bytes(i) {
            Some(b) => Ok(b),
            None => mismatch(l, "string", i),
        },
        _ => mismatch(l, "string", i),
    }
}

pub fn peek_text(l: Lua, i: c_int) -> Peek<String> {
    peek_bytes(l, i).map(decode)
}

/// Parses text the way Haskell's `Read` instances for numbers do: surrounding
/// whitespace and parentheses are allowed.
fn read_number_text(s: &str) -> &str {
    let mut s = s.trim();
    while let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        s = inner.trim();
    }
    s
}

pub fn read_int(s: &str) -> Option<i64> {
    let s = read_number_text(s);
    let (neg, digits) = match s.strip_prefix('-') {
        Some(r) => (true, r.trim_start()),
        None => (false, s),
    };
    let n = match digits.get(..2).map(str::to_ascii_lowercase).as_deref() {
        Some("0x") => i64::from_str_radix(&digits[2..], 16).ok()?,
        Some("0o") => i64::from_str_radix(&digits[2..], 8).ok()?,
        Some("0b") => i64::from_str_radix(&digits[2..], 2).ok()?,
        _ if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => digits.parse().ok()?,
        _ => return None,
    };
    Some(if neg { -n } else { n })
}

pub fn read_float(s: &str) -> Option<f64> {
    let t = read_number_text(s);
    if let Some(n) = read_int(t) {
        return Some(n as f64);
    }
    let body = t.strip_prefix('-').unwrap_or(t);
    match body {
        "NaN" => return Some(f64::NAN),
        "Infinity" => return Some(if t.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY }),
        _ => {}
    }
    // Digits are required on both sides of the decimal point.
    let first = body.bytes().next()?.is_ascii_digit();
    let dot_ok = body
        .find('.')
        .is_none_or(|p| body.as_bytes().get(p + 1).is_some_and(|b| b.is_ascii_digit()));
    (first && dot_ok).then(|| t.parse().ok()).flatten()
}

pub fn peek_int(l: Lua, i: c_int) -> Peek<i64> {
    let r = match l.ty(i) {
        LUA_TNUMBER => l.to_integer(i),
        LUA_TSTRING => l.to_string_lossy(i).and_then(|s| read_int(&s)),
        _ => None,
    };
    match r {
        Some(n) => Ok(n),
        None => mismatch(l, "Integral", i),
    }
}

pub fn peek_float(l: Lua, i: c_int) -> Peek<f64> {
    let r = match l.ty(i) {
        LUA_TSTRING => l.to_string_lossy(i).and_then(|s| read_float(&s)),
        _ => l.to_number(i),
    };
    match r {
        Some(n) => Ok(n),
        None => mismatch(l, "RealFloat", i),
    }
}

/// Reads a constructor name of an enumeration, like Haskell's `Read`.
pub fn peek_enum<T: Copy>(l: Lua, i: c_int, names: &[(&str, T)]) -> Peek<T> {
    let s = peek_text(l, i)?;
    let key = read_number_text(&s);
    match names.iter().find(|(n, _)| *n == key) {
        Some((_, v)) => Ok(*v),
        None => fail(format!("Could not read: {s}")),
    }
}

pub fn peek_list<T>(l: Lua, i: c_int, f: impl Fn(Lua, c_int) -> Peek<T>) -> Peek<Vec<T>> {
    retrieving("list", peek_sequence(l, i, f))
}

fn peek_sequence<T>(l: Lua, i: c_int, f: impl Fn(Lua, c_int) -> Peek<T>) -> Peek<Vec<T>> {
    if l.ty(i) != LUA_TTABLE {
        return mismatch(l, "table", i);
    }
    let i = l.abs(i);
    l.need(4)?;
    let len = l.raw_len(i) as i64;
    let mut out = Vec::with_capacity(len.min(1 << 16) as usize);
    for n in 1..=len {
        l.raw_geti(i, n);
        let r = f(l, l.top());
        l.pop(1);
        match r {
            Ok(x) => out.push(x),
            Err(e) => return retrieving(format!("index {n}"), Err(e)),
        }
    }
    Ok(out)
}

pub fn peek_pairs<K, V>(
    l: Lua,
    i: c_int,
    key: impl Fn(Lua, c_int) -> Peek<K>,
    value: impl Fn(Lua, c_int) -> Peek<V>,
) -> Peek<Vec<(K, V)>> {
    if l.ty(i) != LUA_TTABLE {
        return mismatch(l, "table", i);
    }
    let i = l.abs(i);
    l.need(5)?;
    let top = l.top();
    let mut out = Vec::new();
    l.push_nil();
    while l.next(i) {
        let r = retrieving("key", key(l, top + 1))
            .and_then(|k| retrieving("value", value(l, top + 2)).map(|v| (k, v)));
        match r {
            Ok(kv) => out.push(kv),
            Err(e) => {
                l.set_top(top);
                return retrieving("key-value pair", Err(e));
            }
        }
        l.pop(1);
    }
    l.set_top(top);
    Ok(out)
}

pub fn peek_map<V>(l: Lua, i: c_int, value: impl Fn(Lua, c_int) -> Peek<V>) -> Peek<BTreeMap<String, V>> {
    retrieving("Map", peek_pairs(l, i, peek_text, value)).map(|v| v.into_iter().collect())
}

/// Reads `t[name]` without metamethods.
pub fn peek_field<T>(l: Lua, i: c_int, name: &str, f: impl Fn(Lua, c_int) -> Peek<T>) -> Peek<T> {
    l.need(3)?;
    l.raw_field(i, name);
    let r = f(l, l.top());
    l.pop(1);
    retrieving_with(|| format!("raw field '{name}'"), r)
}

/// Reads `t[n]` without metamethods.
pub fn peek_index<T>(l: Lua, i: c_int, n: i64, f: impl Fn(Lua, c_int) -> Peek<T>) -> Peek<T> {
    l.need(3)?;
    l.raw_geti(i, n);
    let r = f(l, l.top());
    l.pop(1);
    retrieving_with(|| format!("raw index '{n}'"), r)
}

fn retrieving_with<T>(what: impl FnOnce() -> String, p: Peek<T>) -> Peek<T> {
    match p {
        Ok(x) => Ok(x),
        Err(e) => retrieving(what(), Err(e)),
    }
}

pub fn peek_nil_or<T>(l: Lua, i: c_int, f: impl Fn(Lua, c_int) -> Peek<T>) -> Peek<Option<T>> {
    if l.ty(i) == LUA_TNIL {
        Ok(None)
    } else {
        f(l, i).map(Some)
    }
}

pub fn peek_pair<A, B>(
    l: Lua,
    i: c_int,
    a: impl Fn(Lua, c_int) -> Peek<A>,
    b: impl Fn(Lua, c_int) -> Peek<B>,
) -> Peek<(A, B)> {
    // hslua indexes the value without checking its type first.
    if l.ty(i) != LUA_TTABLE {
        return mismatch(l, "table", i);
    }
    let i = l.abs(i);
    l.need(4)?;
    let top = l.top();
    l.raw_geti(i, 1);
    let r = a(l, top + 1).and_then(|x| {
        l.raw_geti(i, 2);
        b(l, top + 2).map(|y| (x, y))
    });
    l.set_top(top);
    r
}
