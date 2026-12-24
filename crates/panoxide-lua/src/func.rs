//! Functions exposed to Lua, with the metadata used in messages and documentation.
//!
//! Modelled on hslua-packaging 2.4.1 (HsLua.Packaging.Function).
//! Copyright © 2020-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use crate::lua::*;
use crate::peek::*;
use std::ffi::c_int;

/// A named function.
pub struct Func {
    pub name: &'static str,
    pub call: LuaFn,
}

impl Func {
    pub const fn new(name: &'static str, call: LuaFn) -> Func {
        Func { name, call }
    }
}

/// Access to the arguments of a function call; failures name the parameter and the function.
#[derive(Clone, Copy)]
pub struct Args {
    pub l: Lua,
    name: &'static str,
}

impl Args {
    pub fn new(l: Lua, name: &'static str) -> Args {
        Args { l, name }
    }

    fn check<T>(&self, param: &str, p: Peek<T>) -> LuaResult<T> {
        p.map_err(|e| {
            let e = retrieving::<T>(format!("function argument {param}"), Err(e));
            match retrieving(format!("arguments for function {}", self.name), e) {
                Err(e) => e.argument(),
                Ok(_) => unreachable!(),
            }
        })
    }

    pub fn req<T>(&self, i: c_int, param: &str, f: impl Fn(Lua, c_int) -> Peek<T>) -> LuaResult<T> {
        self.check(param, f(self.l, i))
    }

    pub fn opt<T>(&self, i: c_int, param: &str, f: impl Fn(Lua, c_int) -> Peek<T>) -> LuaResult<Option<T>> {
        if self.l.is_none_or_nil(i) {
            return Ok(None);
        }
        self.check(param, f(self.l, i)).map(Some)
    }
}
