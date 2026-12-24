//! `Block` elements and `Blocks` lists.

use super::content::*;
use super::inline::{field_prop, peek_metamethod};
use super::*;
use crate::func::{Args, Func};
use crate::push::*;
use crate::show::Show;
use crate::userdata::*;
use std::sync::LazyLock;

pub fn push_block(l: Lua, x: &Block) -> LuaResult<()> {
    push_ud(l, x.clone())
}

pub fn peek_block(l: Lua, i: c_int) -> Peek<Block> {
    peek_ud(l, i)
}

pub fn push_blocks(l: Lua, xs: &[Block]) -> LuaResult<()> {
    push_seq(l, xs, push_block)?;
    new_list_metatable(l, c"Blocks", |l| {
        l.push_fn(|l| {
            let a = Args::new(l, "");
            let x = a.req(1, "self", peek_blocks_fuzzy)?;
            let f = a.req(2, "lua_filter", peek_filter)?;
            push_blocks(l, &crate::walk::walk_blocks(l, &f, x)?).map(|_| 1)
        });
        l.raw_set_field(-2, "walk");
        l.push_fn(|l| push_blocks(l, &Args::new(l, "").req(1, "self", peek_blocks_fuzzy)?).map(|_| 1));
        l.raw_set_field(-2, "clone");
        l.push_fn(|l| {
            l.push_str(&Args::new(l, "").req(1, "self", peek_blocks_fuzzy)?.show_string());
            Ok(1)
        });
        l.raw_set_field(-2, "__tostring");
        l.push_fn(|l| push_json(l, &Args::new(l, "").req(1, "self", peek_blocks_fuzzy)?));
        l.raw_set_field(-2, "__tojson");
    });
    l.set_metatable(-2);
    Ok(())
}

fn peek_block_metamethod(l: Lua, i: c_int) -> Peek<Block> {
    peek_metamethod(l, i, c"__toblock", peek_block)
}

pub fn peek_block_fuzzy(l: Lua, i: c_int) -> Peek<Block> {
    let p = peek_block(l, i);
    let p = or_else(p, || peek_block_metamethod(l, i));
    let p = or_else(p, || peek_inlines_fuzzy(l, i).map(Block::Plain));
    or_else(p, || mismatch(l, "Block or list of Inlines", i))
}

pub fn peek_blocks_fuzzy(l: Lua, i: c_int) -> Peek<Vec<Block>> {
    let p = peek_block_metamethod(l, i).map(|b| vec![b]);
    let p = or_else(p, || peek_list(l, i, peek_block_fuzzy));
    let p = or_else(p, || peek_block_fuzzy(l, i).map(|b| vec![b]));
    or_else(p, || mismatch(l, "Block, list of Blocks, or compatible element", i))
}

/// Constructor name of a block.
pub fn block_tag(x: &Block) -> &'static str {
    use Block::*;
    match x {
        Plain(_) => "Plain",
        Para(_) => "Para",
        LineBlock(_) => "LineBlock",
        CodeBlock(..) => "CodeBlock",
        RawBlock(..) => "RawBlock",
        BlockQuote(_) => "BlockQuote",
        OrderedList(..) => "OrderedList",
        BulletList(_) => "BulletList",
        DefinitionList(_) => "DefinitionList",
        Header(..) => "Header",
        HorizontalRule => "HorizontalRule",
        Table(..) => "Table",
        Figure(..) => "Figure",
        Div(..) => "Div",
    }
}

fn get_content(l: Lua, x: &Block) -> LuaResult<c_int> {
    use Block::*;
    match x {
        Para(i) | Plain(i) | Header(_, _, i) => one(l, i, |l, i| push_inlines(l, i)),
        BlockQuote(b) | Div(_, b) | Figure(_, _, b) => one(l, b, |l, b| push_blocks(l, b)),
        LineBlock(x) => push_list(l, x, |l, i| push_inlines(l, i)).map(|_| 1),
        BulletList(x) | OrderedList(_, x) => one(l, x, push_items),
        DefinitionList(x) => push_definition_items(l, x).map(|_| 1),
        _ => Ok(0),
    }
}

fn set_content(l: Lua, at: c_int, mut x: Block) -> LuaResult<Block> {
    use Block::*;
    let c = force(peek_content(l, at))?;
    match &mut x {
        Para(i) | Plain(i) | Header(_, _, i) => *i = c.inlines()?,
        BlockQuote(b) | Div(_, b) | Figure(_, _, b) => {
            *b = match c {
                Content::Blocks(b) => b,
                Content::Inlines(i) if i.is_empty() => vec![],
                Content::Inlines(i) => vec![Plain(i)],
                c => return c.unexpected("Blocks"),
            }
        }
        LineBlock(x) => {
            *x = match c {
                Content::Lines(x) => x,
                c => return c.unexpected("list of lines (Inlines)"),
            }
        }
        BulletList(x) | OrderedList(_, x) => {
            *x = match c {
                Content::Blocks(b) => b.into_iter().map(|b| vec![b]).collect(),
                Content::Lines(i) => i.into_iter().map(|i| vec![Plain(i)]).collect(),
                Content::ListItems(x) => x,
                c => return c.unexpected("list of items"),
            }
        }
        DefinitionList(x) => {
            *x = match c {
                Content::DefItems(x) => x,
                c => return c.unexpected("definition items"),
            }
        }
        _ => return unavailable("content"),
    }
    Ok(x)
}

impl UserData for Block {
    fn ty() -> &'static UdType<Block> {
        static T: LazyLock<UdType<Block>> = LazyLock::new(|| {
            let t = UdType::<Block>::new(c"Block")
                .op("__eq", |l| eq_op(l, peek_block_fuzzy))
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "self", peek_block)?.show_string());
                    Ok(1)
                })
                .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_block)?))
                .prop("content", get_content, set_content);
            let t = field_prop!(t, "attr", Block::CodeBlock(a, _) | Block::Div(a, _) | Block::Figure(a, ..)
                | Block::Header(_, a, _) | Block::Table(a, ..) => a, push_attr, peek_attr);
            let t = field_prop!(t, "bodies", Block::Table(_, _, _, _, b, _) => b,
                |l, b| push_list(l, b, push_table_body), peek_table_bodies);
            let t = field_prop!(t, "caption", Block::Figure(_, c, _) | Block::Table(_, c, ..) => c,
                push_caption, peek_caption_fuzzy);
            let t = field_prop!(t, "colspecs", Block::Table(_, _, c, ..) => c,
                |l, c| push_list(l, c, push_colspec), |l, i| peek_list(l, i, peek_colspec));
            let t = field_prop!(t, "foot", Block::Table(_, _, _, _, _, f) => f,
                |l, f| push_ud(l, f.clone()), peek_ud::<TableFoot>);
            let t = field_prop!(t, "format", Block::RawBlock(f, _) => f, push_text, peek_text);
            let t = field_prop!(t, "head", Block::Table(_, _, _, h, ..) => h,
                |l, h| push_ud(l, h.clone()), peek_ud::<TableHead>);
            let t = field_prop!(t, "level", Block::Header(n, ..) => n, |l, n| { l.push_int(*n); Ok(()) }, peek_int);
            let t = field_prop!(t, "listAttributes", Block::OrderedList(a, _) => a,
                |l, a| push_ud(l, a.clone()), peek_list_attributes);
            let t = field_prop!(t, "text", Block::CodeBlock(_, s) | Block::RawBlock(_, s) => s, push_text, peek_text);
            t.readonly("tag", |l, x| {
                l.push_str(block_tag(x));
                Ok(1)
            })
            .alias("t", &["tag"])
            .alias("c", &["content"])
            .attr_aliases()
            .alias("start", &["listAttributes", "start"])
            .alias("style", &["listAttributes", "style"])
            .alias("delimiter", &["listAttributes", "delimiter"])
            .method("clone", |l| push_ud(l, Args::new(l, "clone").req(1, "block", peek_block)?).map(|_| 1))
            .method("show", |l| {
                l.push_str(&Args::new(l, "show").req(1, "self", peek_block)?.show_string());
                Ok(1)
            })
            .method("walk", |l| {
                let a = Args::new(l, "walk");
                let x = a.req(1, "self", peek_block)?;
                let f = a.req(2, "lua_filter", peek_filter)?;
                push_ud(l, crate::walk::walk_block(l, &f, x)?).map(|_| 1)
            })
        });
        &T
    }
}

fn peek_items_fuzzy(l: Lua, i: c_int) -> Peek<Vec<Vec<Block>>> {
    or_else(peek_list(l, i, peek_blocks_fuzzy), || peek_blocks_fuzzy(l, i).map(|b| vec![b]))
}

pub static BLOCK_CONSTRUCTORS: &[Func] = &[
    Func::new("BlockQuote", |l| {
        let b = Args::new(l, "BlockQuote").req(1, "content", peek_blocks_fuzzy)?;
        push_ud(l, Block::BlockQuote(b)).map(|_| 1)
    }),
    Func::new("BulletList", |l| {
        let x = Args::new(l, "BulletList").req(1, "items", peek_items_fuzzy)?;
        push_ud(l, Block::BulletList(x)).map(|_| 1)
    }),
    Func::new("CodeBlock", |l| {
        let a = Args::new(l, "CodeBlock");
        let s = a.req(1, "text", peek_text)?;
        let attr = a.opt(2, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Block::CodeBlock(attr, s)).map(|_| 1)
    }),
    Func::new("DefinitionList", |l| {
        let x = Args::new(l, "DefinitionList").req(1, "content", |l, i| {
            let p = peek_list(l, i, peek_definition_item);
            let p = or_else(p, || peek_definition_item(l, i).map(|x| vec![x]));
            or_else(p, || fail("all choices failed"))
        })?;
        push_ud(l, Block::DefinitionList(x)).map(|_| 1)
    }),
    Func::new("Div", |l| {
        let a = Args::new(l, "Div");
        let b = a.req(1, "content", peek_blocks_fuzzy)?;
        let attr = a.opt(2, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Block::Div(attr, b)).map(|_| 1)
    }),
    Func::new("Figure", |l| {
        let a = Args::new(l, "Figure");
        let b = a.req(1, "content", peek_blocks_fuzzy)?;
        let c = a.opt(2, "caption", peek_caption_fuzzy)?.unwrap_or_default();
        let attr = a.opt(3, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Block::Figure(attr, c, b)).map(|_| 1)
    }),
    Func::new("Header", |l| {
        let a = Args::new(l, "Header");
        let n = a.req(1, "level", peek_int)?;
        let x = a.req(2, "content", peek_inlines_fuzzy)?;
        let attr = a.opt(3, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Block::Header(n, attr, x)).map(|_| 1)
    }),
    Func::new("HorizontalRule", |l| push_ud(l, Block::HorizontalRule).map(|_| 1)),
    Func::new("LineBlock", |l| {
        let x = Args::new(l, "LineBlock").req(1, "content", |l, i| peek_list(l, i, peek_inlines_fuzzy))?;
        push_ud(l, Block::LineBlock(x)).map(|_| 1)
    }),
    Func::new("OrderedList", |l| {
        let a = Args::new(l, "OrderedList");
        let x = a.req(1, "items", peek_items_fuzzy)?;
        let la = a.opt(2, "listAttributes", peek_list_attributes)?;
        let la = la.unwrap_or(ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim));
        push_ud(l, Block::OrderedList(la, x)).map(|_| 1)
    }),
    Func::new("Para", |l| {
        let x = Args::new(l, "Para").req(1, "content", peek_inlines_fuzzy)?;
        push_ud(l, Block::Para(x)).map(|_| 1)
    }),
    Func::new("Plain", |l| {
        let x = Args::new(l, "Plain").req(1, "content", peek_inlines_fuzzy)?;
        push_ud(l, Block::Plain(x)).map(|_| 1)
    }),
    Func::new("RawBlock", |l| {
        let a = Args::new(l, "RawBlock");
        let f = a.req(1, "format", peek_text)?;
        let s = a.req(2, "text", peek_text)?;
        push_ud(l, Block::RawBlock(f, s)).map(|_| 1)
    }),
    Func::new("Table", |l| {
        let a = Args::new(l, "Table");
        let c = a.req(1, "caption", peek_caption_fuzzy)?;
        let s = a.req(2, "colspecs", |l, i| peek_list(l, i, peek_colspec))?;
        let h = a.req(3, "head", peek_ud::<TableHead>)?;
        let b = a.req(4, "bodies", peek_table_bodies)?;
        let f = a.req(5, "foot", peek_ud::<TableFoot>)?;
        let attr = a.opt(6, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Block::Table(attr, c, s, h, b, f)).map(|_| 1)
    }),
];
