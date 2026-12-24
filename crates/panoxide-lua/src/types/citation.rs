//! `Citation` and `ListAttributes`.

use super::*;
use crate::func::Args;
use crate::push::*;
use crate::show::Show;
use crate::userdata::*;
use std::sync::LazyLock;

pub fn push_citation(l: Lua, c: &Citation) -> LuaResult<()> {
    push_ud(l, c.clone())
}

pub fn peek_citation(l: Lua, i: c_int) -> Peek<Citation> {
    peek_ud(l, i)
}

impl UserData for Citation {
    fn ty() -> &'static UdType<Citation> {
        static T: LazyLock<UdType<Citation>> = LazyLock::new(|| {
            UdType::<Citation>::new(c"Citation")
                .op("__eq", |l| eq_op(l, peek_citation))
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "citation", peek_citation)?.show_string());
                    Ok(1)
                })
                .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_citation)?))
                .prop(
                    "id",
                    |l, c| one(l, &c.id, push_text),
                    |l, i, mut c| {
                        c.id = force(peek_text(l, i))?;
                        Ok(c)
                    },
                )
                .prop(
                    "mode",
                    |l, c| push_enum(l, &c.mode),
                    |l, i, mut c| {
                        c.mode = force(peek_enum(l, i, CITATION_MODES))?;
                        Ok(c)
                    },
                )
                .prop(
                    "prefix",
                    |l, c| one(l, &c.prefix, |l, x| push_inlines(l, x)),
                    |l, i, mut c| {
                        c.prefix = force(peek_inlines_fuzzy(l, i))?;
                        Ok(c)
                    },
                )
                .prop(
                    "suffix",
                    |l, c| one(l, &c.suffix, |l, x| push_inlines(l, x)),
                    |l, i, mut c| {
                        c.suffix = force(peek_inlines_fuzzy(l, i))?;
                        Ok(c)
                    },
                )
                .prop(
                    "note_num",
                    |l, c| {
                        l.push_int(c.note_num);
                        Ok(1)
                    },
                    |l, i, mut c| {
                        c.note_num = force(peek_int(l, i))?;
                        Ok(c)
                    },
                )
                .prop(
                    "hash",
                    |l, c| {
                        l.push_int(c.hash);
                        Ok(1)
                    },
                    |l, i, mut c| {
                        c.hash = force(peek_int(l, i))?;
                        Ok(c)
                    },
                )
                .method("clone", |l| push_ud(l, Args::new(l, "clone").req(1, "obj", peek_citation)?).map(|_| 1))
        });
        &T
    }
}

pub fn citation_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "Citation");
    let c = Citation {
        id: a.req(1, "id", peek_text)?,
        mode: a.req(2, "mode", |l, i| peek_enum(l, i, CITATION_MODES))?,
        prefix: a.opt(3, "prefix", peek_inlines_fuzzy)?.unwrap_or_default(),
        suffix: a.opt(4, "suffix", peek_inlines_fuzzy)?.unwrap_or_default(),
        note_num: a.opt(5, "note_num", peek_int)?.unwrap_or(0),
        hash: a.opt(6, "hash", peek_int)?.unwrap_or(0),
    };
    push_ud(l, c).map(|_| 1)
}

fn peek_style(l: Lua, i: c_int) -> Peek<ListNumberStyle> {
    peek_enum(l, i, LIST_STYLES)
}

fn peek_delim(l: Lua, i: c_int) -> Peek<ListNumberDelim> {
    peek_enum(l, i, LIST_DELIMS)
}

pub fn peek_list_attributes(l: Lua, i: c_int) -> Peek<ListAttributes> {
    let triple = || {
        if l.ty(i) != LUA_TTABLE {
            return mismatch(l, "table", i);
        }
        let i = l.abs(i);
        l.need(4)?;
        let top = l.top();
        for n in 1..=3 {
            l.raw_geti(i, n);
        }
        let r = (|| Ok(ListAttributes(peek_int(l, top + 1)?, peek_style(l, top + 2)?, peek_delim(l, top + 3)?)))();
        l.set_top(top);
        r
    };
    let p = or_else(peek_ud(l, i), triple);
    retrieving("ListAttributes", or_else(p, || fail("all choices failed")))
}

impl UserData for ListAttributes {
    fn ty() -> &'static UdType<ListAttributes> {
        static T: LazyLock<UdType<ListAttributes>> = LazyLock::new(|| {
            UdType::<ListAttributes>::new(c"ListAttributes")
                .op("__eq", |l| eq_op(l, peek_list_attributes))
                .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_ud::<ListAttributes>)?))
                .prop(
                    "start",
                    |l, a| {
                        l.push_int(a.0);
                        Ok(1)
                    },
                    |l, i, mut a| {
                        a.0 = force(peek_int(l, i))?;
                        Ok(a)
                    },
                )
                .prop(
                    "style",
                    |l, a| push_enum(l, &a.1),
                    |l, i, mut a| {
                        a.1 = force(peek_style(l, i))?;
                        Ok(a)
                    },
                )
                .prop(
                    "delimiter",
                    |l, a| push_enum(l, &a.2),
                    |l, i, mut a| {
                        a.2 = force(peek_delim(l, i))?;
                        Ok(a)
                    },
                )
                .method("clone", |l| {
                    push_ud(l, Args::new(l, "clone").req(1, "a", peek_ud::<ListAttributes>)?).map(|_| 1)
                })
        });
        &T
    }
}

pub fn list_attributes_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "ListAttributes");
    let start = a.opt(1, "start", peek_int)?.unwrap_or(1);
    let style = a.opt(2, "style", peek_style)?.unwrap_or(ListNumberStyle::DefaultStyle);
    let delim = a.opt(3, "delimiter", peek_delim)?.unwrap_or(ListNumberDelim::DefaultDelim);
    push_ud(l, ListAttributes(start, style, delim)).map(|_| 1)
}
