//! `pandoc.scaffolding`

use super::set_loaded;
use crate::lua::*;

/// Adds the module to the global `pandoc` table.
pub fn open(l: Lua) -> LuaResult<()> {
    l.global("pandoc");
    let pandoc = l.top();
    l.new_table(0, 1);
    l.load(include_bytes!("scaffolding.lua"), "=pandoc.scaffolding")?;
    l.push_value(pandoc);
    l.pcall(1, 1)?;
    for part in ["Block", "Inline"] {
        l.raw_field(-1, part);
        set_loaded(l, &format!("pandoc.scaffolding.Writer.{part}"));
    }
    l.push_value(-1);
    set_loaded(l, "pandoc.scaffolding.Writer");
    l.raw_set_field(-2, "Writer");
    l.push_value(-1);
    set_loaded(l, "pandoc.scaffolding");
    l.raw_set_field(pandoc, "scaffolding");
    l.set_top(pandoc - 1);
    Ok(())
}
