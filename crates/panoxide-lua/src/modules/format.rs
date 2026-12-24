//! `pandoc.format`

use crate::ctx::host;
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::push::{push_list, push_text};
use panoxide_core::ext::{format_info, Extensions, FormatInfo};
use std::ffi::c_int;

/// Extension defaults and support; unknown formats get the fallback every simple format has.
fn info(name: &str) -> FormatInfo {
    format_info(name).or_else(|| format_info("json")).expect("json is a known format")
}

fn push_extensions(l: Lua, e: Extensions) -> LuaResult<c_int> {
    push_list(l, &crate::options::extension_names(e), push_text).map(|_| 1)
}

pub static FUNCTIONS: &[Func] = &[
    Func::new("all_extensions", |l| {
        let f = Args::new(l, "all_extensions").req(1, "format", peek_text)?;
        push_extensions(l, info(&f).supported_extensions)
    }),
    Func::new("default_extensions", |l| {
        let f = Args::new(l, "default_extensions").req(1, "format", peek_text)?;
        push_extensions(l, info(&f).default_extensions)
    }),
    Func::new("extensions", |l| {
        let f = info(&Args::new(l, "extensions").req(1, "format", peek_text)?);
        l.new_table(0, 16);
        for e in f.supported_extensions.iter() {
            l.push_bool(f.default_extensions.has(e));
            l.raw_set_field(-2, e.name());
        }
        Ok(1)
    }),
    Func::new("from_path", |l| {
        let paths = Args::new(l, "from_path")
            .req(1, "path", |l, i| or_else(peek_text(l, i).map(|p| vec![p]), || peek_list(l, i, peek_text)))?;
        match (host()?.format_from_paths)(&paths) {
            Some(f) => l.push_str(&f),
            None => l.push_nil(),
        }
        Ok(1)
    }),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}
