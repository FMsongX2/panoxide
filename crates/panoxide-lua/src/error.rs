//! `PandocError` objects: errors raised by panoxide functions called from Lua.

use crate::lua::*;
use crate::userdata::{push_boxed, to_boxed};
use panoxide_core::Error;

const NAME: &std::ffi::CStr = c"PandocError";

pub fn push_pandoc_error(l: Lua, e: Error) {
    push_boxed(l, e, 0);
    if l.new_metatable(NAME) {
        crate::userdata::set_gc::<Error>(l);
        l.push_fn(|l| {
            let s = to_boxed::<Error>(l, 1, NAME).map(|e| e.to_string()).unwrap_or_default();
            l.push_str(&s);
            Ok(1)
        });
        l.raw_set_field(-2, "__tostring");
    }
    l.set_metatable(-2);
}

/// The error at `i`, if it is a `PandocError` object.
pub fn to_pandoc_error(l: Lua, i: std::ffi::c_int) -> Option<Error> {
    to_boxed::<Error>(l, i, NAME).cloned()
}
