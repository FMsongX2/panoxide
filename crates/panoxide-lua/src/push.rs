//! Pushing Rust values to Lua.
//!
//! Ported from hslua-marshalling 2.3.2 (HsLua.Marshalling.Push).
//! Copyright © 2020-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::lua::*;

extern "C-unwind" {
    fn luaopen_list(l: *mut lua_State) -> std::ffi::c_int;
    fn lualist_newmetatable(l: *mut lua_State, name: *const std::ffi::c_char) -> std::ffi::c_int;
}

/// Pushes a plain sequence table.
pub fn push_seq<T>(l: Lua, xs: &[T], f: impl Fn(Lua, &T) -> LuaResult<()>) -> LuaResult<()> {
    l.need(6)?;
    l.new_table(xs.len(), 0);
    for (n, x) in xs.iter().enumerate() {
        f(l, x)?;
        l.raw_seti(-2, n as i64 + 1);
    }
    Ok(())
}

/// Pushes a sequence with the `List` metatable.
pub fn push_list<T>(l: Lua, xs: &[T], f: impl Fn(Lua, &T) -> LuaResult<()>) -> LuaResult<()> {
    push_seq(l, xs, f)?;
    // Creates the metatable when the module has not been opened yet.
    new_list_metatable(l, c"List", |_| {});
    l.set_metatable(-2);
    Ok(())
}

/// Pushes the metatable of a list type; `setup` runs when it was just created.
pub fn new_list_metatable(l: Lua, name: &std::ffi::CStr, setup: impl FnOnce(Lua)) {
    // SAFETY: only raises on memory exhaustion.
    if unsafe { lualist_newmetatable(l.0, name.as_ptr()) } != 0 {
        setup(l);
    }
}

/// Opens the `pandoc.List` module and pushes it.
pub fn push_list_module(l: Lua) -> LuaResult<()> {
    l.push_c(luaopen_list, 0);
    l.pcall(0, 1)
}

#[allow(clippy::ptr_arg)] // the item type of lists of strings
pub fn push_text(l: Lua, s: &String) -> LuaResult<()> {
    l.push_str(s);
    Ok(())
}

pub fn push_pair<A, B>(
    l: Lua,
    (a, b): (&A, &B),
    fa: impl Fn(Lua, &A) -> LuaResult<()>,
    fb: impl Fn(Lua, &B) -> LuaResult<()>,
) -> LuaResult<()> {
    l.need(4)?;
    l.new_table(2, 0);
    fa(l, a)?;
    l.raw_seti(-2, 1);
    fb(l, b)?;
    l.raw_seti(-2, 2);
    Ok(())
}

/// Pushes a table with string keys.
pub fn push_map<'a, V: 'a>(
    l: Lua,
    m: impl IntoIterator<Item = (&'a String, &'a V)>,
    f: impl Fn(Lua, &V) -> LuaResult<()>,
) -> LuaResult<()> {
    l.need(6)?;
    l.new_table(0, 0);
    for (k, v) in m {
        l.push_str(k);
        f(l, v)?;
        l.raw_set(-3);
    }
    Ok(())
}
