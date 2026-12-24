//! `pandoc.layout`
//!
//! Ported from hslua-module-doclayout 1.2.1.1 (HsLua.Module.DocLayout).
//! Copyright © 2020-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::template::{peek_doc, push_doc};
use panoxide_layout as pl;
use panoxide_layout::{Color, Doc};
use std::ffi::c_int;

fn unary(l: Lua, name: &'static str, f: fn(Doc) -> Doc) -> LuaResult<c_int> {
    push_doc(l, f(Args::new(l, name).req(1, "doc", peek_doc)?)).map(|_| 1)
}

fn natural(l: Lua, i: c_int) -> Peek<usize> {
    peek_int(l, i).map(|n| usize::try_from(n).unwrap_or(0))
}

fn block(l: Lua, name: &'static str, f: fn(usize, Doc) -> Doc) -> LuaResult<c_int> {
    let a = Args::new(l, name);
    let d = a.req(1, "doc", peek_doc)?;
    push_doc(l, f(a.req(2, "width", natural)?, d)).map(|_| 1)
}

fn number(l: Lua, name: &'static str, f: fn(&Doc) -> usize) -> LuaResult<c_int> {
    l.push_int(f(&Args::new(l, name).req(1, "doc", peek_doc)?) as i64);
    Ok(1)
}

fn colored(l: Lua, name: &'static str, f: fn(Color, Doc) -> Doc) -> LuaResult<c_int> {
    let a = Args::new(l, name);
    let d = a.req(1, "doc", peek_doc)?;
    let c = a.req(2, "color", |l, i| {
        let s = peek_text(l, i)?;
        Ok(match s.as_str() {
            "black" => Color::Black,
            "red" => Color::Red,
            "green" => Color::Green,
            "yellow" => Color::Yellow,
            "blue" => Color::Blue,
            "magenta" => Color::Magenta,
            "cyan" => Color::Cyan,
            "white" => Color::White,
            _ => return fail(format!("Unknown color: {s}")),
        })
    })?;
    push_doc(l, f(c, d)).map(|_| 1)
}

pub static FUNCTIONS: &[Func] = &[
    Func::new("after_break", |l| {
        push_doc(l, pl::after_break(&Args::new(l, "after_break").req(1, "text", peek_text)?)).map(|_| 1)
    }),
    Func::new("before_non_blank", |l| unary(l, "before_non_blank", pl::before_non_blank)),
    Func::new("blanklines", |l| {
        push_doc(l, pl::blanklines(Args::new(l, "blanklines").req(1, "n", natural)?)).map(|_| 1)
    }),
    Func::new("braces", |l| unary(l, "braces", pl::braces)),
    Func::new("brackets", |l| unary(l, "brackets", pl::brackets)),
    Func::new("cblock", |l| block(l, "cblock", pl::cblock)),
    Func::new("chomp", |l| unary(l, "chomp", Doc::chomp)),
    Func::new("concat", |l| {
        let a = Args::new(l, "concat");
        let docs = a.req(1, "docs", |l, i| peek_list(l, i, peek_doc))?;
        let sep = a.opt(2, "sep", peek_doc)?.unwrap_or_default();
        let mut out = Doc::Empty;
        for (i, d) in docs.into_iter().enumerate() {
            if i > 0 {
                out += sep.clone();
            }
            out += d;
        }
        push_doc(l, out).map(|_| 1)
    }),
    Func::new("double_quotes", |l| unary(l, "double_quotes", pl::double_quotes)),
    Func::new("flush", |l| unary(l, "flush", pl::flush)),
    Func::new("hang", |l| {
        let a = Args::new(l, "hang");
        let d = a.req(1, "doc", peek_doc)?;
        let n = a.req(2, "ind", natural)?;
        push_doc(l, pl::hang(n, a.req(3, "start", peek_doc)?, d)).map(|_| 1)
    }),
    Func::new("inside", |l| {
        let a = Args::new(l, "inside");
        let d = a.req(1, "contents", peek_doc)?;
        let start = a.req(2, "start", peek_doc)?;
        push_doc(l, start + d + a.req(3, "end", peek_doc)?).map(|_| 1)
    }),
    Func::new("lblock", |l| block(l, "lblock", pl::lblock)),
    Func::new("literal", |l| push_doc(l, pl::literal(&Args::new(l, "literal").req(1, "text", peek_text)?)).map(|_| 1)),
    Func::new("nest", |l| {
        let a = Args::new(l, "nest");
        let d = a.req(1, "doc", peek_doc)?;
        push_doc(l, pl::nest(a.req(2, "ind", natural)?, d)).map(|_| 1)
    }),
    Func::new("nestle", |l| unary(l, "nestle", Doc::nestle)),
    Func::new("nowrap", |l| unary(l, "nowrap", pl::nowrap)),
    Func::new("parens", |l| unary(l, "parens", pl::parens)),
    Func::new("prefixed", |l| {
        let a = Args::new(l, "prefixed");
        let d = a.req(1, "doc", peek_doc)?;
        push_doc(l, pl::prefixed(&a.req(2, "prefix", peek_text)?, d)).map(|_| 1)
    }),
    Func::new("quotes", |l| unary(l, "quotes", pl::quotes)),
    Func::new("rblock", |l| block(l, "rblock", pl::rblock)),
    Func::new("vfill", |l| push_doc(l, pl::vfill(&Args::new(l, "vfill").req(1, "border", peek_text)?)).map(|_| 1)),
    Func::new("render", |l| {
        let a = Args::new(l, "render");
        let d = a.req(1, "doc", peek_doc)?;
        let width = a.opt(2, "colwidth", natural)?;
        let ansi = a.opt(3, "style", |l, i| match peek_text(l, i)?.as_str() {
            "ansi" | "ANSI" => Ok(true),
            "plain" => Ok(false),
            s => fail(format!("Unknown rendering style: {s}")),
        })?;
        l.push_str(&if ansi == Some(true) { d.render_ansi(width) } else { d.render(width) });
        Ok(1)
    }),
    Func::new("is_empty", |l| {
        l.push_bool(Args::new(l, "is_empty").req(1, "doc", peek_doc)?.is_empty());
        Ok(1)
    }),
    Func::new("height", |l| number(l, "height", Doc::height)),
    Func::new("min_offset", |l| number(l, "min_offset", Doc::min_offset)),
    Func::new("offset", |l| number(l, "offset", Doc::offset)),
    Func::new("real_length", |l| {
        l.push_int(pl::real_length(&Args::new(l, "real_length").req(1, "str", peek_text)?) as i64);
        Ok(1)
    }),
    Func::new("update_column", |l| {
        let a = Args::new(l, "update_column");
        let d = a.req(1, "doc", peek_doc)?;
        l.push_int(d.update_column(a.req(2, "i", natural)?) as i64);
        Ok(1)
    }),
    Func::new("bold", |l| unary(l, "bold", pl::bold)),
    Func::new("italic", |l| unary(l, "italic", pl::italic)),
    Func::new("underlined", |l| unary(l, "underlined", pl::underlined)),
    Func::new("strikeout", |l| unary(l, "strikeout", pl::strikeout)),
    Func::new("fg", |l| colored(l, "fg", pl::fg)),
    Func::new("bg", |l| colored(l, "bg", pl::bg)),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    for (name, d) in [("blankline", pl::blankline()), ("cr", pl::cr()), ("empty", Doc::Empty), ("space", pl::space())] {
        push_doc(l, d)?;
        l.raw_set_field(-2, name);
    }
    Ok(())
}
