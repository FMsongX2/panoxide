//! The `pandoc` module and its submodules.

mod documentation;
pub mod format;
pub mod layout;
pub mod mediabag;
pub mod misc;
pub mod pandoc;
pub mod path;
pub mod scaffolding;
pub mod structure;
pub mod system;
pub mod template;
pub mod text;
pub mod types;
pub mod utils;
pub mod zip;

use crate::func::Func;
use crate::lua::*;

/// Pushes a table of functions.
pub fn push_functions(l: Lua, fs: &'static [Func]) {
    l.new_table(0, fs.len());
    for f in fs {
        l.push_func(f);
        l.raw_set_field(-2, f.name);
    }
}

/// Stores the module on top of the stack in `package.loaded` and pops it.
fn set_loaded(l: Lua, name: &str) {
    l.raw_field(LUA_REGISTRYINDEX, "_LOADED");
    l.insert(-2);
    l.raw_set_field(-2, name);
    l.pop(1);
}

/// Opens every module and sets the globals `pandoc`, `lpeg` and `re`.
pub fn open_all(l: Lua) -> LuaResult<()> {
    crate::push::push_list_module(l)?;
    set_loaded(l, "pandoc.List");
    pandoc::push(l)?;
    l.raw_field(LUA_REGISTRYINDEX, "_LOADED");
    l.raw_field(-1, "pandoc.List");
    l.remove(-2);
    l.raw_set_field(-2, "List");
    type Push = fn(Lua) -> LuaResult<()>;
    let subs: &[(&str, Push)] = &[
        ("cli", misc::push_cli),
        ("format", format::push),
        ("image", misc::push_image),
        ("json", misc::push_json),
        ("layout", layout::push),
        ("log", misc::push_log),
        ("mediabag", mediabag::push),
        ("path", path::push),
        ("structure", structure::push),
        ("system", system::push),
        ("template", template::push),
        ("text", text::push),
        ("types", types::push),
        ("utils", utils::push),
        ("zip", zip::push),
    ];
    for (name, push) in subs {
        push(l)?;
        l.push_value(-1);
        set_loaded(l, &format!("pandoc.{name}"));
        if *name == "text" {
            l.push_value(-1);
            set_loaded(l, "text");
        }
        l.raw_set_field(-2, name);
    }
    l.push_value(-1);
    set_loaded(l, "pandoc");
    l.set_global("pandoc");
    scaffolding::open(l)?;
    open_lpeg(l)
}

extern "C-unwind" {
    fn luaopen_lpeg(l: *mut lua_State) -> std::ffi::c_int;
}

fn open_lpeg(l: Lua) -> LuaResult<()> {
    l.push_c(luaopen_lpeg, 0);
    l.pcall(0, 1)?;
    l.push_value(-1);
    set_loaded(l, "lpeg");
    l.set_global("lpeg");
    l.load(include_bytes!("../../vendor/lpeg/re.lua"), "=re")?;
    l.pcall(0, 1)?;
    l.push_value(-1);
    set_loaded(l, "re");
    l.set_global("re");
    Ok(())
}
