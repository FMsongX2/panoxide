//! `pandoc.types`: `Version` and `Sources`.
//!
//! `Version` is ported from hslua-module-version 1.2.0.1 (HsLua.Module.Version).
//! Copyright © 2019-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::push::*;
use crate::userdata::*;
use std::ffi::c_int;
use std::sync::LazyLock;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(pub Vec<i64>);

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parts: Vec<String> = self.0.iter().map(i64::to_string).collect();
        f.write_str(&parts.join("."))
    }
}

fn parse_version(s: &str) -> Option<Version> {
    let (numbers, tags) = s.split_at(s.find('-').unwrap_or(s.len()));
    let tags_ok = tags.is_empty() || tags[1..].split('-').all(|t| !t.is_empty() && t.chars().all(char::is_alphanumeric));
    let digits = |p: &str| (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten();
    numbers.split('.').map(digits).collect::<Option<Vec<i64>>>().filter(|_| tags_ok).map(Version)
}

pub fn peek_version(l: Lua, i: c_int) -> Peek<Version> {
    retrieving(
        "Version",
        match l.ty(i) {
            LUA_TUSERDATA => peek_ud(l, i),
            LUA_TSTRING => {
                let s = peek_text(l, i)?;
                match parse_version(&s) {
                    Some(v) => Ok(v),
                    None => fail(format!("could not parse as Version: {s}")),
                }
            }
            LUA_TNUMBER => peek_int(l, i).map(|n| Version(vec![n])),
            LUA_TTABLE => peek_list(l, i, peek_int).map(Version),
            _ => fail("could not peek Version"),
        },
    )
}

fn must_be_at_least(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "must_be_at_least");
    let actual = a.req(1, "self", peek_version)?;
    let expected = a.req(2, "reference", peek_version)?;
    let msg = a.opt(3, "msg", peek_text)?;
    if expected <= actual {
        return Ok(0);
    }
    l.global("string");
    l.raw_field(-1, "format");
    l.push_str(msg.as_deref().unwrap_or("expected version %s or newer, got %s"));
    l.push_str(&expected.to_string());
    l.push_str(&actual.to_string());
    l.pcall(3, 1)?;
    Err(LuaError::Value(Ref::take(l)))
}

static MUST_BE_AT_LEAST: Func = Func::new("must_be_at_least", must_be_at_least);

fn compare(l: Lua, f: fn(&Version, &Version) -> bool) -> LuaResult<c_int> {
    let a = Args::new(l, "");
    let x = a.req(1, "v1", peek_version)?;
    let y = a.req(2, "v2", peek_version)?;
    l.push_bool(f(&x, &y));
    Ok(1)
}

fn self_mut<'a>(l: Lua) -> LuaResult<&'a mut Version> {
    match to_boxed(l, 1, Version::ty().name) {
        Some(v) => Ok(v),
        None => Args::new(l, "").req(1, "version", |l, i| mismatch(l, "Version", i)),
    }
}

impl UserData for Version {
    fn ty() -> &'static UdType<Version> {
        static T: LazyLock<UdType<Version>> = LazyLock::new(|| {
            UdType::<Version>::new(c"Version")
                .op("__eq", |l| eq_op(l, peek_version))
                .op("__le", |l| compare(l, |a, b| a <= b))
                .op("__lt", |l| compare(l, |a, b| a < b))
                .op("__len", |l| {
                    l.push_int(self_mut(l)?.0.len() as i64);
                    Ok(1)
                })
                .op("__index", |l| {
                    let v = self_mut(l)?;
                    if l.is_integer(2) {
                        let n = l.to_integer(2).unwrap_or(0);
                        match usize::try_from(n - 1).ok().and_then(|n| v.0.get(n)) {
                            Some(n) => l.push_int(*n),
                            None => l.push_nil(),
                        }
                    } else if l.ty(2) == LUA_TSTRING && l.to_string_lossy(2).as_deref() == Some("must_be_at_least") {
                        l.push_func(&MUST_BE_AT_LEAST);
                    } else {
                        l.push_nil();
                    }
                    Ok(1)
                })
                .op("__newindex", |l| {
                    let v = self_mut(l)?;
                    match l.to_integer(2).and_then(|n| usize::try_from(n - 1).ok()) {
                        Some(n) if n < v.0.len() => v.0[n] = force(peek_int(l, 3))?,
                        Some(n) if n == v.0.len() => v.0.push(force(peek_int(l, 3))?),
                        _ => return Err(LuaError::Str("Cannot set unknown property.".into())),
                    }
                    Ok(0)
                })
                .op("__pairs", |l| {
                    let items: Vec<(i64, i64)> = (1..).zip(self_mut(l)?.0.iter().copied()).collect();
                    push_iterator(l, items, |l, (i, n)| {
                        l.push_int(i);
                        l.push_int(n);
                        Ok(2)
                    })
                })
                .op("__tostring", |l| {
                    l.push_str(&self_mut(l)?.to_string());
                    Ok(1)
                })
        });
        &T
    }
}

/// One input file with its name and text (bytes, since readers may be binary).
#[derive(Clone, PartialEq, Debug)]
pub struct Source {
    pub name: String,
    pub text: Vec<u8>,
}

impl UserData for Source {
    fn ty() -> &'static UdType<Source> {
        static T: LazyLock<UdType<Source>> = LazyLock::new(|| {
            UdType::<Source>::new(c"Source")
                .op("__tostring", |l| {
                    l.push_bytes(&Args::new(l, "").req(1, "source", peek_ud::<Source>)?.text);
                    Ok(1)
                })
                .readonly("name", |l, s| {
                    l.push_str(&s.name);
                    Ok(1)
                })
                .readonly("text", |l, s| {
                    l.push_bytes(&s.text);
                    Ok(1)
                })
        });
        &T
    }
}

pub fn push_sources(l: Lua, sources: &[Source]) -> LuaResult<()> {
    push_seq(l, sources, |l, s| push_ud(l, s.clone()))?;
    new_list_metatable(l, c"Sources", |l| {
        l.push_fn(|l| {
            let s = force(peek_sources(l, 1))?;
            l.push_bytes(&s.iter().flat_map(|s| s.text.iter().copied()).collect::<Vec<u8>>());
            Ok(1)
        });
        l.raw_set_field(-2, "__tostring");
    });
    l.set_metatable(-2);
    Ok(())
}

pub fn peek_sources(l: Lua, i: c_int) -> Peek<Vec<Source>> {
    let source = |l: Lua, i: c_int| {
        let p = peek_ud::<Source>(l, i);
        let p = or_else(p, || peek_bytes(l, i).map(|text| Source { name: String::new(), text }));
        let p = or_else(p, || {
            if l.ty(i) != LUA_TTABLE {
                return mismatch(l, "table", i);
            }
            let (name, mut text) = if l.raw_len(i) >= 2 {
                peek_pair(l, i, peek_text, peek_bytes)?
            } else {
                (peek_field(l, i, "name", peek_text)?, peek_field(l, i, "text", peek_bytes)?)
            };
            text.push(b'\n');
            Ok(Source { name, text })
        });
        or_else(p, || fail("all choices failed"))
    };
    if !matches!(l.ty(i), LUA_TSTRING | LUA_TNUMBER | LUA_TTABLE) {
        return raise_mismatch(l, "table", i);
    }
    let p = peek_bytes(l, i).map(|text| vec![Source { name: String::new(), text }]);
    or_else(p, || peek_list(l, i, source))
}

pub static FUNCTIONS: &[Func] = &[
    Func::new("Sources", |l| {
        push_sources(l, &Args::new(l, "Sources").req(1, "srcs", peek_sources)?).map(|_| 1)
    }),
    Func::new("Version", |l| {
        push_ud(l, Args::new(l, "Version").req(1, "version_specifier", peek_version)?).map(|_| 1)
    }),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}
