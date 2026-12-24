//! JSON values and Lua values.
//!
//! Ported from hslua-aeson 2.3.2.1 (HsLua.Aeson).
//! Copyright © 2017-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::lua::*;
use crate::peek::*;
use crate::push::push_seq;
use std::collections::BTreeMap;
use std::ffi::{c_int, CStr};

/// A JSON value; objects are kept sorted by key.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl From<serde_json::Value> for Json {
    fn from(v: serde_json::Value) -> Json {
        use serde_json::Value as V;
        match v {
            V::Null => Json::Null,
            V::Bool(b) => Json::Bool(b),
            V::Number(n) => Json::Num(n.as_f64().unwrap_or(0.0)),
            V::String(s) => Json::Str(s),
            V::Array(a) => Json::Array(a.into_iter().map(Json::from).collect()),
            V::Object(o) => Json::Object(o.into_iter().map(|(k, v)| (k, v.into())).collect()),
        }
    }
}

const ARRAY: &CStr = c"HsLua JSON array";
/// Registry name of the metatable of `pandoc.List`.
const LIST: &CStr = c"List";

pub fn push_json_value(l: Lua, v: &Json) -> LuaResult<()> {
    l.need(6)?;
    match v {
        Json::Null => l.push_light(std::ptr::null_mut()),
        Json::Bool(b) => l.push_bool(*b),
        // Negative zero does not survive in pandoc.
        Json::Num(n) => l.push_num(*n + 0.0),
        Json::Str(s) => l.push_str(s),
        Json::Array(a) => {
            push_seq(l, a, push_json_value)?;
            l.new_metatable(ARRAY);
            l.set_metatable(-2);
        }
        Json::Object(o) => {
            l.new_table(0, o.len());
            for (k, v) in o {
                l.push_str(k);
                push_json_value(l, v)?;
                l.raw_set(-3);
            }
        }
    }
    Ok(())
}

pub fn peek_json_value(l: Lua, i: c_int) -> Peek<Json> {
    let i = l.abs(i);
    match l.ty(i) {
        LUA_TBOOLEAN => Ok(Json::Bool(l.to_bool(i))),
        LUA_TNUMBER => peek_float(l, i).map(Json::Num),
        LUA_TSTRING => peek_text(l, i).map(Json::Str),
        LUA_TNIL => Ok(Json::Null),
        // SAFETY: only the pointer value is inspected.
        LUA_TLIGHTUSERDATA if unsafe { mlua_sys::lua_touserdata(l.0, i) }.is_null() => Ok(Json::Null),
        LUA_TLIGHTUSERDATA => mismatch(l, "null", i),
        LUA_TTABLE => or_else(peek_via_metamethod(l, i), || {
            l.need(4)?;
            let is_array = if l.get_metatable(i) {
                l.new_metatable(LIST);
                let r = l.raw_equal(-1, -2);
                l.pop(2);
                r
            } else {
                let t = l.raw_geti(i, 1);
                l.pop(1);
                t != LUA_TNIL
            };
            if is_array {
                retrieving("vector", peek_list(l, i, peek_json_value)).map(Json::Array)
            } else {
                peek_pairs(l, i, peek_text, peek_json_value).map(|kv| Json::Object(kv.into_iter().collect()))
            }
        }),
        _ => peek_via_metamethod(l, i),
    }
}

/// Uses the string returned by a `__tojson` metamethod.
fn peek_via_metamethod(l: Lua, i: c_int) -> Peek<Json> {
    l.need(4)?;
    if l.get_metafield(i, c"__tojson") == LUA_TNIL {
        return fail("Object does not have a `__tojson` metamethod.");
    }
    l.push_value(i);
    l.pcall(1, 1)?;
    let s = peek_bytes(l, l.top());
    l.pop(1);
    match serde_json::from_slice::<serde_json::Value>(&s?) {
        Ok(v) => Ok(v.into()),
        Err(_) => fail("Could not decode string"),
    }
}

/// Serializes like aeson: integral numbers without a fraction, sorted keys.
pub fn encode(v: &Json, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => encode_number(*n, out),
        Json::Str(s) => encode_string(s, out),
        Json::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                encode(x, out);
            }
            out.push(']');
        }
        Json::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                encode_string(k, out);
                out.push(':');
                encode(x, out);
            }
            out.push('}');
        }
    }
}

pub fn encode_number(n: f64, out: &mut String) {
    if n.is_finite() && n.fract() != 0.0 {
        out.push_str(&crate::show::show_double(n));
        return;
    }
    // Integers are written with the digits of the shortest representation,
    // infinities as the first power of two that is out of range.
    let s = if n.is_finite() { crate::show::shortest(n.abs()) } else { "1.797693134862316e308".into() };
    let (digits, exponent) = s.split_once('e').unwrap_or((&s, "0"));
    let start = out.len();
    if n < 0.0 {
        out.push('-');
    }
    out.extend(digits.chars().filter(|c| *c != '.'));
    let len = exponent.parse::<usize>().unwrap_or(0) + 1 + usize::from(n < 0.0);
    while out.len() - start < len {
        out.push('0');
    }
}

fn encode_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 32 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
