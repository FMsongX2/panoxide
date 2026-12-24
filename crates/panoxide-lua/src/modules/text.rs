//! `pandoc.text`
//!
//! Ported from hslua-module-text 1.2.0 (HsLua.Module.Text).
//! Copyright © 2017–2024 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use std::ffi::c_int;

pub static FUNCTIONS: &[Func] = &[
    Func::new("fromencoding", |l| {
        let a = Args::new(l, "fromencoding");
        let s = a.req(1, "s", peek_bytes)?;
        let enc = a.opt(2, "encoding", peek_text)?;
        l.push_str(&decode_as(&s, enc.as_deref())?);
        Ok(1)
    }),
    Func::new("len", |l| {
        let s = Args::new(l, "len").req(1, "s", peek_text)?;
        l.push_int(s.chars().count() as i64);
        Ok(1)
    }),
    Func::new("lower", |l| map_text(l, "lower", |s| s.chars().flat_map(char::to_lowercase).collect())),
    Func::new("reverse", |l| map_text(l, "reverse", |s| s.chars().rev().collect())),
    Func::new("sub", |l| {
        let a = Args::new(l, "sub");
        let s = a.req(1, "s", peek_text)?;
        let i = a.req(2, "i", peek_int)?;
        let j = a.opt(3, "j", peek_int)?.unwrap_or(-1);
        let len = s.chars().count() as i64;
        let start = if i >= 0 { i - 1 } else { len + i }.max(0);
        let from_end = if j < 0 { -j - 1 } else { len - j }.max(0);
        let n = (len - from_end - start).max(0);
        l.push_str(&s.chars().skip(start as usize).take(n as usize).collect::<String>());
        Ok(1)
    }),
    Func::new("subscript", |l| script(l, "subscript", SUBSCRIPTS)),
    Func::new("superscript", |l| script(l, "superscript", SUPERSCRIPTS)),
    Func::new("toencoding", |l| {
        let a = Args::new(l, "toencoding");
        let s = a.req(1, "s", peek_text)?;
        let enc = a.opt(2, "enc", peek_text)?;
        l.push_bytes(&encode_as(&s, enc.as_deref())?);
        Ok(1)
    }),
    Func::new("upper", |l| map_text(l, "upper", |s| s.to_uppercase())),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}

fn map_text(l: Lua, name: &'static str, f: fn(&str) -> String) -> LuaResult<c_int> {
    l.push_str(&f(&Args::new(l, name).req(1, "s", peek_text)?));
    Ok(1)
}

const SUPERSCRIPTS: &[(char, char)] = &[
    ('1', '¹'),
    ('2', '²'),
    ('3', '³'),
    ('+', '⁺'),
    ('-', '⁻'),
    ('\u{2212}', '⁻'),
    ('=', '⁼'),
    ('(', '⁽'),
    (')', '⁾'),
    ('0', '⁰'),
    ('4', '⁴'),
    ('5', '⁵'),
    ('6', '⁶'),
    ('7', '⁷'),
    ('8', '⁸'),
    ('9', '⁹'),
];
const SUBSCRIPTS: &[(char, char)] = &[
    ('+', '₊'),
    ('-', '₋'),
    ('=', '₌'),
    ('(', '₍'),
    (')', '₎'),
    ('0', '₀'),
    ('1', '₁'),
    ('2', '₂'),
    ('3', '₃'),
    ('4', '₄'),
    ('5', '₅'),
    ('6', '₆'),
    ('7', '₇'),
    ('8', '₈'),
    ('9', '₉'),
];

fn script(l: Lua, name: &'static str, map: &[(char, char)]) -> LuaResult<c_int> {
    let s = Args::new(l, name).req(1, "input", peek_text)?;
    let r: Option<String> = s.chars().map(|c| map.iter().find(|m| m.0 == c).map(|m| m.1)).collect();
    match r {
        Some(r) => l.push_str(&r),
        None => l.push_nil(),
    }
    Ok(1)
}

enum Encoding {
    Utf8,
    Latin1,
    Ascii,
    Utf16(bool),
    Utf32(bool),
}

fn encoding(name: Option<&str>) -> LuaResult<Encoding> {
    let Some(name) = name else { return Ok(Encoding::Utf8) };
    Ok(match name.to_ascii_uppercase().replace(['-', '_'], "").as_str() {
        "UTF8" => Encoding::Utf8,
        "LATIN1" | "ISO88591" => Encoding::Latin1,
        "ASCII" | "USASCII" => Encoding::Ascii,
        "UTF16" | "UTF16BE" => Encoding::Utf16(true),
        "UTF16LE" => Encoding::Utf16(false),
        "UTF32" | "UTF32BE" => Encoding::Utf32(true),
        "UTF32LE" => Encoding::Utf32(false),
        _ => {
            return Err(LuaError::msg(format!("mkTextEncoding: invalid argument (unknown encoding:{name})")));
        }
    })
}

fn decode_as(b: &[u8], enc: Option<&str>) -> LuaResult<String> {
    let bad = || LuaError::msg("recoverDecode: invalid argument (cannot decode byte sequence)");
    let u16s = |big: bool| {
        b.chunks(2).map(move |c| match (c, big) {
            ([a, b], true) => u16::from_be_bytes([*a, *b]),
            ([a, b], false) => u16::from_le_bytes([*a, *b]),
            _ => 0xd800,
        })
    };
    match encoding(enc)? {
        Encoding::Utf8 => String::from_utf8(b.to_vec()).map_err(|_| bad()),
        Encoding::Latin1 => Ok(b.iter().map(|&c| c as char).collect()),
        Encoding::Ascii if b.is_ascii() => Ok(b.iter().map(|&c| c as char).collect()),
        Encoding::Ascii => Err(bad()),
        Encoding::Utf16(big) => char::decode_utf16(u16s(big)).collect::<Result<_, _>>().map_err(|_| bad()),
        Encoding::Utf32(big) => b
            .chunks(4)
            .map(|c| {
                let a: [u8; 4] = c.try_into().ok()?;
                char::from_u32(if big { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) })
            })
            .collect::<Option<_>>()
            .ok_or_else(bad),
    }
}

fn encode_as(s: &str, enc: Option<&str>) -> LuaResult<Vec<u8>> {
    let bad = || LuaError::msg("recoverEncode: invalid argument (cannot encode character)");
    Ok(match encoding(enc)? {
        Encoding::Utf8 => s.as_bytes().to_vec(),
        Encoding::Latin1 => s.chars().map(|c| u8::try_from(c as u32).map_err(|_| bad())).collect::<LuaResult<_>>()?,
        Encoding::Ascii if s.is_ascii() => s.as_bytes().to_vec(),
        Encoding::Ascii => return Err(bad()),
        Encoding::Utf16(big) => {
            s.encode_utf16().flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect()
        }
        Encoding::Utf32(big) => {
            s.chars().map(|c| c as u32).flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect()
        }
    })
}
