//! The different kinds of element contents.

use super::*;
use crate::push::*;

pub enum Content {
    Blocks(Vec<Block>),
    Inlines(Vec<Inline>),
    Lines(Vec<Vec<Inline>>),
    DefItems(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    ListItems(Vec<Vec<Block>>),
}

impl Content {
    fn description(&self) -> &'static str {
        match self {
            Content::Blocks(_) => "list of Block items",
            Content::Inlines(_) => "list of Inline items",
            Content::Lines(_) => "list of Inline lists (i.e., a list of lines)",
            Content::DefItems(_) => "list of definition items items",
            Content::ListItems(_) => "list items (i.e., list of list of Block elements)",
        }
    }
    pub fn unexpected<T>(&self, wanted: &str) -> LuaResult<T> {
        Err(LuaError::msg(format!("expected {wanted}, got {}", self.description())))
    }
    pub fn inlines(self) -> LuaResult<Vec<Inline>> {
        match self {
            Content::Inlines(x) => Ok(x),
            c => c.unexpected("Inlines"),
        }
    }
}

#[allow(clippy::ptr_arg)] // passed to functions that expect the exact field type
pub fn push_items(l: Lua, items: &Vec<Vec<Block>>) -> LuaResult<()> {
    push_list(l, items, |l, b| push_blocks(l, b))
}

pub fn push_definition_items(l: Lua, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) -> LuaResult<()> {
    push_list(l, items, |l, (t, d)| push_pair(l, (t, d), |l, t| push_inlines(l, t), push_items))
}

pub fn peek_content(l: Lua, i: c_int) -> Peek<Content> {
    let p = peek_inlines_fuzzy(l, i).map(Content::Inlines);
    let p = or_else(p, || peek_list(l, i, peek_inlines_fuzzy).map(Content::Lines));
    let p = or_else(p, || peek_blocks_fuzzy(l, i).map(Content::Blocks));
    let p = or_else(p, || peek_list(l, i, peek_blocks_fuzzy).map(Content::ListItems));
    or_else(p, || peek_list(l, i, peek_definition_item).map(Content::DefItems))
}

pub fn peek_definition_item(l: Lua, i: c_int) -> Peek<(Vec<Inline>, Vec<Vec<Block>>)> {
    peek_pair(l, i, peek_inlines_fuzzy, |l, i| {
        let p = peek_list(l, i, peek_blocks_fuzzy);
        let p = or_else(p, || peek_blocks_fuzzy(l, i).map(|b| vec![b]));
        or_else(p, || fail("all choices failed"))
    })
}
