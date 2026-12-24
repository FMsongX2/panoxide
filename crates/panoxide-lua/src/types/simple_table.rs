//! `SimpleTable`, the pre-2.10 table structure.

use super::*;
use crate::func::Args;
use crate::push::*;
use crate::show::{record, Show};
use crate::userdata::*;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub struct SimpleTable {
    pub caption: Vec<Inline>,
    pub aligns: Vec<Alignment>,
    pub widths: Vec<f64>,
    pub headers: Vec<Vec<Block>>,
    pub rows: Vec<Vec<Vec<Block>>>,
}

impl Show for SimpleTable {
    fn show(&self, out: &mut String, atomic: bool) {
        record(
            out,
            atomic,
            "SimpleTable",
            &[
                ("simpleTableCaption", &self.caption),
                ("simpleTableAlignments", &self.aligns),
                ("simpleTableColumnWidths", &self.widths),
                ("simpleTableHeader", &self.headers),
                ("simpleTableBody", &self.rows),
            ],
        )
    }
}

#[allow(clippy::ptr_arg)] // the item type of a list of rows
fn push_row(l: Lua, r: &Vec<Vec<Block>>) -> LuaResult<()> {
    push_list(l, r, |l, b| push_blocks(l, b))
}

fn peek_row(l: Lua, i: c_int) -> Peek<Vec<Vec<Block>>> {
    peek_list(l, i, peek_blocks_fuzzy)
}

pub fn peek_simple_table(l: Lua, i: c_int) -> Peek<SimpleTable> {
    retrieving("SimpleTable", peek_ud(l, i))
}

impl UserData for SimpleTable {
    fn ty() -> &'static UdType<SimpleTable> {
        static T: LazyLock<UdType<SimpleTable>> = LazyLock::new(|| {
            UdType::<SimpleTable>::new(c"SimpleTable")
                .op("__eq", |l| eq_op(l, peek_simple_table))
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "self", peek_ud::<SimpleTable>)?.show_string());
                    Ok(1)
                })
                .prop(
                    "caption",
                    |l, t| one(l, &t.caption, |l, c| push_inlines(l, c)),
                    |l, i, mut t| {
                        t.caption = force(peek_inlines_fuzzy(l, i))?;
                        Ok(t)
                    },
                )
                .prop(
                    "aligns",
                    |l, t| push_list(l, &t.aligns, |l, a| push_enum(l, a).map(|_| ())).map(|_| 1),
                    |l, i, mut t| {
                        t.aligns = force(peek_list(l, i, peek_alignment))?;
                        Ok(t)
                    },
                )
                .prop(
                    "widths",
                    |l, t| {
                        push_list(l, &t.widths, |l, w| {
                            l.push_num(*w);
                            Ok(())
                        })
                        .map(|_| 1)
                    },
                    |l, i, mut t| {
                        t.widths = force(peek_list(l, i, peek_float))?;
                        Ok(t)
                    },
                )
                .prop(
                    "headers",
                    |l, t| one(l, &t.headers, push_row),
                    |l, i, mut t| {
                        t.headers = force(peek_row(l, i))?;
                        Ok(t)
                    },
                )
                .prop(
                    "rows",
                    |l, t| push_list(l, &t.rows, push_row).map(|_| 1),
                    |l, i, mut t| {
                        t.rows = force(peek_list(l, i, peek_row))?;
                        Ok(t)
                    },
                )
                .readonly("t", |l, _| {
                    l.push_str("SimpleTable");
                    Ok(1)
                })
                .alias("header", &["headers"])
        });
        &T
    }
}

pub fn simple_table_constructor(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "SimpleTable");
    let t = SimpleTable {
        caption: a.req(1, "caption", peek_inlines_fuzzy)?,
        aligns: a.req(2, "align", |l, i| peek_list(l, i, peek_alignment))?,
        widths: a.req(3, "widths", |l, i| peek_list(l, i, peek_float))?,
        headers: a.req(4, "header", peek_row)?,
        rows: a.req(5, "rows", |l, i| peek_list(l, i, peek_row))?,
    };
    push_ud(l, t).map(|_| 1)
}
