//! Filter tables: element names mapped to functions.

use super::*;
use std::collections::BTreeMap;

/// Order in which the functions of a filter are applied to a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkingOrder {
    /// `traverse = 'typewise'`, the default.
    Typewise,
    /// `traverse = 'topdown'`.
    Topdown,
}

/// A filter table read from Lua.
#[derive(Debug)]
pub struct Filter {
    pub order: WalkingOrder,
    /// Functions by key: constructor names such as `Str` or `Para`, plus
    /// `Inline`, `Inlines`, `Block`, `Blocks`, `Meta` and `Pandoc`.
    pub functions: BTreeMap<&'static str, FilterFunction>,
}

/// A filter function, kept alive in the registry.
#[derive(Debug)]
pub struct FilterFunction(Ref);

impl FilterFunction {
    /// Pushes the function onto the stack.
    pub fn push(&self, l: Lua) {
        self.0.push(l)
    }
}

impl Filter {
    /// The function stored under exactly this name.
    pub fn get(&self, name: &str) -> Option<&FilterFunction> {
        self.functions.get(name)
    }
}

/// All keys with a meaning in filters.
pub const FILTER_KEYS: &[&str] = &[
    "Pandoc",
    "Meta",
    "Block",
    "Inline",
    "Blocks",
    "Inlines",
    "Str",
    "Emph",
    "Underline",
    "Strong",
    "Strikeout",
    "Superscript",
    "Subscript",
    "SmallCaps",
    "Quoted",
    "Cite",
    "Code",
    "Space",
    "SoftBreak",
    "LineBreak",
    "Math",
    "RawInline",
    "Link",
    "Image",
    "Note",
    "Span",
    "Plain",
    "Para",
    "LineBlock",
    "CodeBlock",
    "RawBlock",
    "BlockQuote",
    "OrderedList",
    "BulletList",
    "DefinitionList",
    "Header",
    "HorizontalRule",
    "Table",
    "Figure",
    "Div",
];

/// Reads a filter; fields that do not hold functions are ignored.
pub fn peek_filter(l: Lua, i: c_int) -> Peek<Filter> {
    if l.ty(i) == LUA_TNONE {
        return Ok(Filter { order: WalkingOrder::Typewise, functions: BTreeMap::new() });
    }
    let i = l.abs(i);
    l.get_field(i, "traverse")?;
    let topdown = l.ty(-1) == LUA_TSTRING && l.to_string_lossy(-1).as_deref() == Some("topdown");
    l.pop(1);
    let mut functions = BTreeMap::new();
    for key in FILTER_KEYS {
        if l.get_field(i, key)? == LUA_TFUNCTION {
            functions.insert(*key, FilterFunction(Ref::take(l)));
        } else {
            l.pop(1);
        }
    }
    Ok(Filter { order: if topdown { WalkingOrder::Topdown } else { WalkingOrder::Typewise }, functions })
}
