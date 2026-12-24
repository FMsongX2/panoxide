//! Table parts and captions.

use super::*;
use crate::func::Args;
use crate::push::*;
use crate::show::Show;
use crate::userdata::*;
use std::sync::LazyLock;

pub fn push_colspec(l: Lua, c: &ColSpec) -> LuaResult<()> {
    push_pair(
        l,
        (&c.0, &c.1),
        |l, a| push_enum(l, a).map(|_| ()),
        |l, w| {
            match w {
                ColWidth::ColWidth(w) => l.push_num(*w),
                ColWidth::ColWidthDefault => l.push_nil(),
            }
            Ok(())
        },
    )
}

pub fn peek_colspec(l: Lua, i: c_int) -> Peek<ColSpec> {
    let width = |l, i| {
        let w = optional(peek_float(l, i))?;
        Ok(w.map_or(ColWidth::ColWidthDefault, ColWidth::ColWidth))
    };
    peek_pair(l, i, peek_alignment, width).map(|(a, w)| ColSpec(a, w))
}

/// Operations shared by all table parts.
fn part<T: UserData + PartialEq + Show + serde::Serialize>(name: &'static std::ffi::CStr) -> UdType<T> {
    UdType::<T>::new(name)
        .op("__eq", |l| eq_op(l, peek_ud::<T>))
        .op("__tostring", |l| {
            l.push_str(&Args::new(l, "").req(1, "self", peek_ud::<T>)?.show_string());
            Ok(1)
        })
        .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_ud::<T>)?))
}

fn clone_method<T: UserData>(l: Lua) -> LuaResult<c_int> {
    push_ud(l, Args::new(l, "clone").req(1, "self", peek_ud::<T>)?).map(|_| 1)
}

macro_rules! part_prop {
    ($t:expr, $name:literal, $field:tt, $push:expr, $peek:expr) => {
        $t.prop(
            $name,
            |l, x| one(l, &x.$field, $push),
            |l, i, mut x| {
                x.$field = force($peek(l, i))?;
                Ok(x)
            },
        )
    };
}

fn push_int(l: Lua, n: &i64) -> LuaResult<()> {
    l.push_int(*n);
    Ok(())
}

#[allow(clippy::ptr_arg)] // passed to functions that expect the exact field type
fn push_rows(l: Lua, rows: &Vec<Row>) -> LuaResult<()> {
    push_list(l, rows, |l, r| push_ud(l, r.clone()))
}

fn peek_rows(l: Lua, i: c_int) -> Peek<Vec<Row>> {
    peek_list(l, i, peek_row_fuzzy)
}

fn peek_cells(l: Lua, i: c_int) -> Peek<Vec<Cell>> {
    peek_list(l, i, peek_cell_fuzzy)
}

impl UserData for Cell {
    fn ty() -> &'static UdType<Cell> {
        static T: LazyLock<UdType<Cell>> = LazyLock::new(|| {
            let t = part::<Cell>(c"Cell");
            let t = part_prop!(t, "attr", 0, push_attr, peek_attr);
            let t = part_prop!(t, "alignment", 1, |l, a| push_enum(l, a).map(|_| ()), peek_alignment);
            let t = part_prop!(t, "row_span", 2, push_int, peek_int);
            let t = part_prop!(t, "col_span", 3, push_int, peek_int);
            let t = part_prop!(t, "contents", 4, |l, b| push_blocks(l, b), peek_blocks_fuzzy);
            t.alias("content", &["contents"]).attr_aliases().method("walk", |l| {
                let a = Args::new(l, "walk");
                let x = a.req(1, "self", peek_ud::<Cell>)?;
                let f = a.req(2, "lua_filter", peek_filter)?;
                push_ud(l, crate::walk::walk_cell(l, &f, x)?).map(|_| 1)
            })
        });
        &T
    }
}

pub fn peek_cell_fuzzy(l: Lua, i: c_int) -> Peek<Cell> {
    match l.ty(i) {
        LUA_TUSERDATA => peek_ud(l, i),
        LUA_TTABLE => Ok(Cell(
            peek_field(l, i, "attr", peek_attr)?,
            peek_field(l, i, "alignment", peek_alignment)?,
            peek_field(l, i, "row_span", peek_int)?,
            peek_field(l, i, "col_span", peek_int)?,
            peek_field(l, i, "contents", peek_blocks_fuzzy)?,
        )),
        _ => mismatch(l, "Cell or table", i),
    }
}

impl UserData for Row {
    fn ty() -> &'static UdType<Row> {
        static T: LazyLock<UdType<Row>> = LazyLock::new(|| {
            let t = part::<Row>(c"Row");
            let t = part_prop!(t, "attr", 0, push_attr, peek_attr);
            let t = part_prop!(t, "cells", 1, |l, c| push_list(l, c, |l, c| push_ud(l, c.clone())), peek_cells);
            t.attr_aliases().method("clone", clone_method::<Row>).method("walk", |l| {
                let a = Args::new(l, "walk");
                let x = a.req(1, "self", peek_ud::<Row>)?;
                let f = a.req(2, "lua_filter", peek_filter)?;
                push_ud(l, crate::walk::walk_row(l, &f, x)?).map(|_| 1)
            })
        });
        &T
    }
}

pub fn peek_row_fuzzy(l: Lua, i: c_int) -> Peek<Row> {
    match l.ty(i) {
        LUA_TUSERDATA => peek_ud(l, i),
        LUA_TTABLE => {
            let p = peek_pair(l, i, peek_attr, peek_cells).map(|(a, c)| Row(a, c));
            or_else(p, || peek_cells(l, i).map(|c| Row(Attr::empty(), c)))
        }
        _ => mismatch(l, "Row or table", i),
    }
}

impl UserData for TableHead {
    fn ty() -> &'static UdType<TableHead> {
        static T: LazyLock<UdType<TableHead>> = LazyLock::new(|| {
            let t = part::<TableHead>(c"TableHead");
            let t = part_prop!(t, "attr", 0, push_attr, peek_attr);
            let t = part_prop!(t, "rows", 1, push_rows, peek_rows);
            t.attr_aliases().method("clone", clone_method::<TableHead>)
        });
        &T
    }
}

impl UserData for TableFoot {
    fn ty() -> &'static UdType<TableFoot> {
        static T: LazyLock<UdType<TableFoot>> = LazyLock::new(|| {
            let t = part::<TableFoot>(c"TableFoot");
            let t = part_prop!(t, "attr", 0, push_attr, peek_attr);
            let t = part_prop!(t, "rows", 1, push_rows, peek_rows);
            t.attr_aliases().method("clone", clone_method::<TableFoot>)
        });
        &T
    }
}

impl UserData for TableBody {
    fn ty() -> &'static UdType<TableBody> {
        static T: LazyLock<UdType<TableBody>> = LazyLock::new(|| {
            let t = part::<TableBody>(c"TableBody");
            let t = part_prop!(t, "attr", 0, push_attr, peek_attr);
            let t = part_prop!(t, "row_head_columns", 1, push_int, peek_int);
            let t = part_prop!(t, "head", 2, push_rows, peek_rows);
            let t = part_prop!(t, "body", 3, push_rows, peek_rows);
            t.attr_aliases().method("clone", clone_method::<TableBody>)
        });
        &T
    }
}

pub fn push_table_body(l: Lua, b: &TableBody) -> LuaResult<()> {
    push_ud(l, b.clone())
}

pub fn peek_table_body_fuzzy(l: Lua, i: c_int) -> Peek<TableBody> {
    let table = || {
        let attr = peek_field(l, i, "attr", peek_attr)?;
        let body = peek_field(l, i, "body", peek_rows)?;
        let head = peek_field(l, i, "head", peek_rows)?;
        let rhc = peek_field(l, i, "row_head_columns", peek_int)?;
        Ok(TableBody(attr, rhc, head, body))
    };
    retrieving(
        "TableBody",
        match l.ty(i) {
            LUA_TUSERDATA => peek_ud(l, i),
            LUA_TTABLE => table(),
            _ => mismatch(l, "Cell or table", i),
        },
    )
}

/// A list of table bodies, or a single one.
pub fn peek_table_bodies(l: Lua, i: c_int) -> Peek<Vec<TableBody>> {
    let p = peek_table_body_fuzzy(l, i).map(|b| vec![b]);
    let p = or_else(p, || peek_list(l, i, peek_table_body_fuzzy));
    or_else(p, || fail("all choices failed"))
}

impl UserData for Caption {
    fn ty() -> &'static UdType<Caption> {
        static T: LazyLock<UdType<Caption>> = LazyLock::new(|| {
            part::<Caption>(c"Caption")
                .prop(
                    "short",
                    |l, c| match &c.0 {
                        Some(s) => one(l, s, |l, s| push_inlines(l, s)),
                        None => {
                            l.push_nil();
                            Ok(1)
                        }
                    },
                    |l, i, mut c| {
                        c.0 = force(peek_nil_or(l, i, peek_inlines_fuzzy))?;
                        Ok(c)
                    },
                )
                .prop(
                    "long",
                    |l, c| one(l, &c.1, |l, b| push_blocks(l, b)),
                    |l, i, mut c| {
                        c.1 = force(peek_blocks_fuzzy(l, i))?;
                        Ok(c)
                    },
                )
                .method("clone", |l| push_ud(l, Args::new(l, "clone").req(1, "capt", peek_ud::<Caption>)?).map(|_| 1))
        });
        &T
    }
}

pub fn push_caption(l: Lua, c: &Caption) -> LuaResult<()> {
    push_ud(l, c.clone())
}

pub fn peek_caption_fuzzy(l: Lua, i: c_int) -> Peek<Caption> {
    let table = || {
        if l.ty(i) != LUA_TTABLE {
            return mismatch(l, "table", i);
        }
        let short = optional(peek_field(l, i, "short", peek_inlines_fuzzy))?;
        let long = peek_field(l, i, "long", peek_blocks_fuzzy)?;
        Ok(Caption(short, long))
    };
    let p = or_else(peek_ud::<Caption>(l, i), table);
    let p = or_else(p, || peek_blocks_fuzzy(l, i).map(|b| Caption(None, b)));
    retrieving("Caption", or_else(p, || mismatch(l, "Caption, list of Blocks, or compatible element", i)))
}

pub fn caption_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "Caption");
    let long = a.opt(1, "long", peek_blocks_fuzzy)?.unwrap_or_default();
    let short = a.opt(2, "short", peek_inlines_fuzzy)?;
    push_ud(l, Caption(short, long)).map(|_| 1)
}

pub fn cell_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "Cell");
    let b = a.req(1, "blocks", peek_blocks_fuzzy)?;
    let align = a.opt(2, "align", peek_alignment)?.unwrap_or(Alignment::AlignDefault);
    let rs = a.opt(3, "rowspan", peek_int)?.unwrap_or(1);
    let cs = a.opt(4, "colspan", peek_int)?.unwrap_or(1);
    let attr = a.opt(5, "attr", peek_attr)?.unwrap_or_default();
    push_ud(l, Cell(attr, align, rs, cs, b)).map(|_| 1)
}

pub fn row_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "Row");
    let cells = a.opt(1, "cells", peek_cells)?.unwrap_or_default();
    let attr = a.opt(2, "attr", peek_attr)?.unwrap_or_default();
    push_ud(l, Row(attr, cells)).map(|_| 1)
}

pub fn table_head_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "TableHead");
    let rows = a.opt(1, "rows", peek_rows)?.unwrap_or_default();
    let attr = a.opt(2, "attr", peek_attr)?.unwrap_or_default();
    push_ud(l, TableHead(attr, rows)).map(|_| 1)
}

pub fn table_foot_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "TableFoot");
    let rows = a.opt(1, "rows", peek_rows)?.unwrap_or_default();
    let attr = a.opt(2, "attr", peek_attr)?.unwrap_or_default();
    push_ud(l, TableFoot(attr, rows)).map(|_| 1)
}

pub fn table_body_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "TableBody");
    let body = a.opt(1, "body", peek_rows)?.unwrap_or_default();
    let head = a.opt(2, "head", peek_rows)?.unwrap_or_default();
    let rhc = a.opt(3, "row_head_columns", peek_int)?.unwrap_or(0);
    let attr = a.opt(4, "attr", peek_attr)?.unwrap_or_default();
    push_ud(l, TableBody(attr, rhc, head, body)).map(|_| 1)
}
