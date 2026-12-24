//! Conversion of AST values between Rust and Lua.
//!
//! Ported from pandoc-lua-marshal 0.4 (Text.Pandoc.Lua.Marshal.*).
//! Copyright © 2021-2026 Albert Krewinkel. License: MIT, see licenses/pandoc-lua-marshal.txt.
//! Document traversal is not part of the port; see [`crate::walk`].

mod attr;
mod block;
mod citation;
mod content;
mod filter;
mod inline;
mod meta;
mod simple_table;
mod table;

pub use attr::*;
pub use block::*;
pub use citation::*;
pub use filter::*;
pub use inline::*;
pub use meta::*;
pub use simple_table::*;
pub use table::*;

use crate::lua::*;
use crate::peek::*;
use panoxide_core::ast::*;
use std::ffi::c_int;

pub const ALIGNMENTS: &[(&str, Alignment)] = &[
    ("AlignLeft", Alignment::AlignLeft),
    ("AlignRight", Alignment::AlignRight),
    ("AlignCenter", Alignment::AlignCenter),
    ("AlignDefault", Alignment::AlignDefault),
];
pub const MATH_TYPES: &[(&str, MathType)] =
    &[("DisplayMath", MathType::DisplayMath), ("InlineMath", MathType::InlineMath)];
pub const QUOTE_TYPES: &[(&str, QuoteType)] =
    &[("SingleQuote", QuoteType::SingleQuote), ("DoubleQuote", QuoteType::DoubleQuote)];
pub const CITATION_MODES: &[(&str, CitationMode)] = &[
    ("AuthorInText", CitationMode::AuthorInText),
    ("SuppressAuthor", CitationMode::SuppressAuthor),
    ("NormalCitation", CitationMode::NormalCitation),
];
pub const LIST_STYLES: &[(&str, ListNumberStyle)] = &[
    ("DefaultStyle", ListNumberStyle::DefaultStyle),
    ("Example", ListNumberStyle::Example),
    ("Decimal", ListNumberStyle::Decimal),
    ("LowerRoman", ListNumberStyle::LowerRoman),
    ("UpperRoman", ListNumberStyle::UpperRoman),
    ("LowerAlpha", ListNumberStyle::LowerAlpha),
    ("UpperAlpha", ListNumberStyle::UpperAlpha),
];
pub const LIST_DELIMS: &[(&str, ListNumberDelim)] = &[
    ("DefaultDelim", ListNumberDelim::DefaultDelim),
    ("Period", ListNumberDelim::Period),
    ("OneParen", ListNumberDelim::OneParen),
    ("TwoParens", ListNumberDelim::TwoParens),
];

/// Pushes the constructor name of a plain enumeration value.
pub fn push_enum(l: Lua, x: &impl std::fmt::Debug) -> LuaResult<c_int> {
    l.push_str(&format!("{x:?}"));
    Ok(1)
}

/// Pushes `x` through `f` and reports one result.
pub(crate) fn one<T: ?Sized>(l: Lua, x: &T, f: impl FnOnce(Lua, &T) -> LuaResult<()>) -> LuaResult<c_int> {
    f(l, x).map(|_| 1)
}

/// Pushes the JSON encoding of a value.
pub(crate) fn push_json<T: serde::Serialize + ?Sized>(l: Lua, x: &T) -> LuaResult<c_int> {
    let b = serde_json::to_vec(x).map_err(|e| LuaError::msg(e.to_string()))?;
    l.push_bytes(&b);
    Ok(1)
}

pub fn peek_alignment(l: Lua, i: c_int) -> Peek<Alignment> {
    peek_enum(l, i, ALIGNMENTS)
}
