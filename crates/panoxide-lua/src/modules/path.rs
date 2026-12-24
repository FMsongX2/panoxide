//! `pandoc.path`
//!
//! Ported from hslua-module-path 1.2.0 (HsLua.Module.Path).
//! Copyright © 2021-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::filepath as fp;
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::push::{push_seq, push_text};
use std::ffi::c_int;

pub static FUNCTIONS: &[Func] = &[
    Func::new("directory", |l| text(l, "directory", fp::directory)),
    Func::new("exists", exists),
    Func::new("filename", |l| text(l, "filename", |p| fp::filename(p).to_string())),
    Func::new("is_absolute", |l| {
        l.push_bool(fp::is_absolute(&filepath(l, "is_absolute")?));
        Ok(1)
    }),
    Func::new("is_relative", |l| {
        l.push_bool(!fp::is_absolute(&filepath(l, "is_relative")?));
        Ok(1)
    }),
    Func::new("join", |l| {
        let parts = Args::new(l, "join").req(1, "filepaths", |l, i| peek_list(l, i, peek_text))?;
        l.push_str(&fp::join(&parts));
        Ok(1)
    }),
    Func::new("make_relative", |l| {
        let a = Args::new(l, "make_relative");
        let path = a.req(1, "path", peek_text)?;
        let root = a.req(2, "root", peek_text)?;
        let unsafe_ = a.opt(3, "unsafe", peek_bool)?.unwrap_or(false);
        l.push_str(&if unsafe_ { fp::make_relative_unsafe(&root, &path) } else { fp::make_relative(&root, &path) });
        Ok(1)
    }),
    Func::new("normalize", |l| text(l, "normalize", fp::normalise)),
    Func::new("split", |l| push_seq(l, &fp::split_directories(&filepath(l, "split")?), push_text).map(|_| 1)),
    Func::new("split_extension", |l| {
        let p = filepath(l, "split_extension")?;
        let (a, b) = fp::split_extension(&p);
        l.push_str(a);
        l.push_str(b);
        Ok(2)
    }),
    Func::new("split_search_path", |l| {
        let p = Args::new(l, "split_search_path").req(1, "search_path", peek_text)?;
        push_seq(l, &fp::split_search_path(&p), push_text).map(|_| 1)
    }),
    Func::new("treat_strings_as_paths", treat_strings_as_paths),
];

static ADD: Func = Func::new("add_extension", |l| {
    let a = Args::new(l, "add_extension");
    let p = a.req(1, "filepath", peek_text)?;
    l.push_str(&fp::add_extension(&p, &a.req(2, "extension", peek_text)?));
    Ok(1)
});
static DIV: Func = Func::new("combine", |l| {
    let a = Args::new(l, "combine");
    let p = a.req(1, "filepath", peek_text)?;
    l.push_str(&fp::combine(&p, &a.req(2, "filepath", peek_text)?));
    Ok(1)
});

fn filepath(l: Lua, name: &'static str) -> LuaResult<String> {
    Args::new(l, name).req(1, "filepath", peek_text)
}

fn text(l: Lua, name: &'static str, f: fn(&str) -> String) -> LuaResult<c_int> {
    l.push_str(&f(&filepath(l, name)?));
    Ok(1)
}

fn exists(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "exists");
    let p = a.req(1, "path", peek_text)?;
    let t = a.opt(2, "type", peek_text)?.map(|t| t.to_lowercase());
    let p = std::path::Path::new(&p);
    let r = match t.as_deref() {
        None => p.exists(),
        Some("directory") => p.is_dir(),
        Some("file") => p.exists() && !p.is_dir(),
        Some("symlink") => p.exists() && p.is_symlink(),
        Some(t) => return Err(LuaError::msg(format!("Unsupported filesystem object type: {t}"))),
    };
    l.push_bool(r);
    Ok(1)
}

fn treat_strings_as_paths(l: Lua) -> LuaResult<c_int> {
    l.push_str("");
    l.get_metatable(-1);
    l.push_func(&ADD);
    l.raw_set_field(-2, "__add");
    l.push_func(&DIV);
    l.raw_set_field(-2, "__div");
    l.global("string");
    for f in FUNCTIONS {
        let method = matches!(
            f.name,
            "directory"
                | "filename"
                | "is_absolute"
                | "is_relative"
                | "normalize"
                | "split"
                | "split_extension"
                | "split_search_path"
        );
        if method {
            l.push_func(f);
            l.raw_set_field(-2, f.name);
        }
    }
    Ok(0)
}

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    l.push_str("/");
    l.raw_set_field(-2, "separator");
    l.push_str(":");
    l.raw_set_field(-2, "search_path_separator");
    Ok(())
}
