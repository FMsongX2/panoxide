//! Metadata values and whole documents.

use super::*;
use crate::func::{Args, Func};
use crate::push::*;
use crate::show::{show_double, Show};
use crate::userdata::*;
use std::sync::LazyLock;

pub fn push_meta_value(l: Lua, m: &MetaValue) -> LuaResult<()> {
    match m {
        MetaValue::MetaBlocks(b) => push_blocks(l, b),
        MetaValue::MetaInlines(i) => push_inlines(l, i),
        MetaValue::MetaList(x) => push_list(l, x, push_meta_value),
        MetaValue::MetaMap(m) => push_map(l, m, push_meta_value),
        MetaValue::MetaBool(b) => {
            l.push_bool(*b);
            Ok(())
        }
        MetaValue::MetaString(s) => push_text(l, s),
    }
}

pub fn peek_meta_value(l: Lua, i: c_int) -> Peek<MetaValue> {
    use MetaValue::*;
    let list = |l, i| peek_list(l, i, peek_meta_value).map(MetaList);
    let table = || match l.get_metafield(i, c"__name") {
        LUA_TSTRING => {
            let name = l.to_string_lossy(-1).unwrap_or_default();
            l.pop(1);
            Ok(name)
        }
        LUA_TNIL => Ok(String::new()),
        _ => {
            l.pop(1);
            Ok(String::new())
        }
    };
    let plain_table = || {
        if l.raw_len(i) == 0 {
            return peek_map(l, i, peek_meta_value).map(MetaMap);
        }
        let p = peek_list(l, i, peek_inline).map(MetaInlines);
        let p = or_else(p, || peek_list(l, i, peek_block).map(MetaBlocks));
        or_else(p, || list(l, i))
    };
    retrieving(
        "MetaValue",
        match l.ty(i) {
            LUA_TBOOLEAN => Ok(MetaBool(l.to_bool(i))),
            LUA_TSTRING => peek_text(l, i).map(MetaString),
            LUA_TNUMBER if l.is_integer(i) => peek_int(l, i).map(|n| MetaString(n.to_string())),
            LUA_TNUMBER => peek_float(l, i).map(|n| MetaString(show_double(n))),
            LUA_TUSERDATA => or_else(peek_inline(l, i).map(|x| MetaInlines(vec![x])), || {
                peek_block(l, i).map(|x| MetaBlocks(vec![x]))
            }),
            LUA_TTABLE => table().and_then(|name: String| match name.as_str() {
                "Inlines" => peek_inlines_fuzzy(l, i).map(MetaInlines),
                "Blocks" => peek_blocks_fuzzy(l, i).map(MetaBlocks),
                "List" => list(l, i),
                _ => plain_table(),
            }),
            _ => fail("could not get meta value"),
        },
    )
}

pub fn push_meta(l: Lua, m: &Meta) -> LuaResult<()> {
    push_map(l, m, push_meta_value)?;
    l.new_metatable(c"Meta");
    l.set_metatable(-2);
    Ok(())
}

pub fn peek_meta(l: Lua, i: c_int) -> Peek<Meta> {
    retrieving("Meta", peek_map(l, i, peek_meta_value))
}

pub static META_CONSTRUCTORS: &[Func] = &[
    Func::new("MetaBlocks", |l| {
        push_blocks(l, &Args::new(l, "MetaBlocks").req(1, "content", peek_blocks_fuzzy)?).map(|_| 1)
    }),
    Func::new("MetaBool", |l| {
        l.push_bool(Args::new(l, "MetaBool").req(1, "bool", peek_bool)?);
        Ok(1)
    }),
    Func::new("MetaInlines", |l| {
        push_inlines(l, &Args::new(l, "MetaInlines").req(1, "inlines", peek_inlines_fuzzy)?).map(|_| 1)
    }),
    Func::new("MetaList", |l| {
        let x = Args::new(l, "MetaList").req(1, "values", |l, i| peek_list(l, i, peek_meta_value))?;
        push_list(l, &x, push_meta_value).map(|_| 1)
    }),
    Func::new("MetaMap", |l| {
        let m = Args::new(l, "MetaMap").req(1, "key_value_map", |l, i| peek_map(l, i, peek_meta_value))?;
        push_map(l, &m, push_meta_value).map(|_| 1)
    }),
    Func::new("MetaString", |l| {
        l.push_str(&Args::new(l, "MetaString").req(1, "s", peek_text)?);
        Ok(1)
    }),
];

pub fn push_pandoc(l: Lua, d: &Pandoc) -> LuaResult<()> {
    push_ud(l, d.clone())
}

pub fn peek_pandoc(l: Lua, i: c_int) -> Peek<Pandoc> {
    retrieving("Pandoc", peek_ud(l, i))
}

impl UserData for Pandoc {
    fn ty() -> &'static UdType<Pandoc> {
        static T: LazyLock<UdType<Pandoc>> = LazyLock::new(|| {
            UdType::<Pandoc>::new(c"Pandoc")
                .op("__concat", |l| {
                    let a = Args::new(l, "");
                    let mut x = a.req(1, "a", peek_pandoc)?;
                    let y = a.req(2, "b", peek_pandoc)?;
                    // Metadata of the second document wins, as in pandoc-types.
                    x.meta.extend(y.meta);
                    x.blocks.extend(y.blocks);
                    push_ud(l, x).map(|_| 1)
                })
                .op("__eq", |l| eq_op(l, peek_pandoc))
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "doc", peek_pandoc)?.show_string());
                    Ok(1)
                })
                .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_ud::<Pandoc>)?))
                .prop(
                    "blocks",
                    |l, d| one(l, &d.blocks, |l, b| push_blocks(l, b)),
                    |l, i, mut d| {
                        d.blocks = force(peek_blocks_fuzzy(l, i))?;
                        Ok(d)
                    },
                )
                .prop(
                    "meta",
                    |l, d| one(l, &d.meta, push_meta),
                    |l, i, mut d| {
                        d.meta = force(peek_meta(l, i))?;
                        Ok(d)
                    },
                )
                .method("clone", |l| push_ud(l, Args::new(l, "clone").req(1, "doc", peek_pandoc)?).map(|_| 1))
                .method("normalize", |l| {
                    let mut d = Args::new(l, "normalize").req(1, "self", peek_ud::<Pandoc>)?;
                    crate::normalize::normalize(&mut d);
                    push_ud(l, d).map(|_| 1)
                })
                .method("walk", |l| {
                    let a = Args::new(l, "walk");
                    let x = a.req(1, "self", peek_pandoc)?;
                    let f = a.req(2, "lua_filter", peek_filter)?;
                    push_ud(l, crate::walk::walk_pandoc(l, &f, x)?).map(|_| 1)
                })
        });
        &T
    }
}

pub fn pandoc_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "Pandoc");
    let blocks = a.req(1, "blocks", peek_blocks_fuzzy)?;
    let meta = a.opt(2, "meta", peek_meta)?.unwrap_or_default();
    push_ud(l, Pandoc::new(meta, blocks)).map(|_| 1)
}
