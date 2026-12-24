//! Applying Lua filters to documents and parts of documents.
//!
//! Written from the "Traversal order" and "walk" sections of
//! <https://pandoc.org/lua-filters.html> and from observing `pandoc lua`.
//!
//! Observed details that the documentation leaves open:
//!
//! - Results of `Inlines` and `Blocks` functions are read like those of element
//!   functions: single elements and strings are accepted.
//! - A second result of `false` cuts a topdown traversal even when the first
//!   result is nil. It has no effect in `Meta` and `Pandoc` functions.
//! - A topdown traversal continues in the children of the elements a function
//!   returned, without applying functions to those elements themselves.
//! - A topdown traversal applies `Pandoc` and `Meta` before anything else and
//!   visits metadata before the blocks.
//! - The `walk` methods never apply functions to the element itself, but do
//!   apply `Inlines` and `Blocks` to its contents.

use crate::lua::{Lua, LuaError, LuaResult, LUA_MULTRET, LUA_TBOOLEAN, LUA_TNIL};
use crate::peek::{force, Peek};
use crate::types::*;
use mlua_sys as ffi;
use panoxide_core::ast::{Block, Cell, Inline, Meta, Pandoc, Row};
use panoxide_core::walk::{self, Visitor};
use std::ffi::c_int;
use std::mem::MaybeUninit;

/// Applies a filter to a whole document.
pub fn walk_pandoc(l: Lua, filter: &Filter, mut doc: Pandoc) -> LuaResult<Pandoc> {
    match filter.order {
        WalkingOrder::Typewise => {
            typewise(l, filter, |v| walk::walk_doc(v, &mut doc))?;
            apply_meta(l, filter, &mut doc.meta)?;
            apply_pandoc(l, filter, &mut doc)?;
        }
        WalkingOrder::Topdown => {
            apply_pandoc(l, filter, &mut doc)?;
            apply_meta(l, filter, &mut doc.meta)?;
            topdown(l, filter, |v| walk::walk_doc(v, &mut doc))?;
        }
    }
    Ok(doc)
}

/// `Blocks:walk`
pub fn walk_blocks(l: Lua, filter: &Filter, mut blocks: Vec<Block>) -> LuaResult<Vec<Block>> {
    traverse(l, filter, |v| v.blocks(&mut blocks))?;
    Ok(blocks)
}

/// `Inlines:walk`
pub fn walk_inlines(l: Lua, filter: &Filter, mut inlines: Vec<Inline>) -> LuaResult<Vec<Inline>> {
    traverse(l, filter, |v| v.inlines(&mut inlines))?;
    Ok(inlines)
}

/// `Block:walk`
pub fn walk_block(l: Lua, filter: &Filter, mut block: Block) -> LuaResult<Block> {
    traverse(l, filter, |v| walk::walk_block(v, &mut block))?;
    Ok(block)
}

/// `Inline:walk`
pub fn walk_inline(l: Lua, filter: &Filter, mut inline: Inline) -> LuaResult<Inline> {
    traverse(l, filter, |v| walk::walk_inline(v, &mut inline))?;
    Ok(inline)
}

/// `Row:walk`
pub fn walk_row(l: Lua, filter: &Filter, mut row: Row) -> LuaResult<Row> {
    traverse(l, filter, |v| row.1.iter_mut().for_each(|cell| v.blocks(&mut cell.4)))?;
    Ok(row)
}

/// `Cell:walk`
pub fn walk_cell(l: Lua, filter: &Filter, mut cell: Cell) -> LuaResult<Cell> {
    traverse(l, filter, |v| v.blocks(&mut cell.4))?;
    Ok(cell)
}

fn traverse(l: Lua, filter: &Filter, visit: impl FnMut(&mut dyn Visitor)) -> LuaResult<()> {
    match filter.order {
        WalkingOrder::Typewise => typewise(l, filter, visit),
        WalkingOrder::Topdown => topdown(l, filter, visit),
    }
}

/// Runs `visit` once per kind of function in the filter.
fn typewise(l: Lua, filter: &Filter, mut visit: impl FnMut(&mut dyn Visitor)) -> LuaResult<()> {
    let kinds = Kinds::of(filter);
    for (present, pass) in [
        (kinds.inline, Pass::Inline),
        (kinds.inlines, Pass::Inlines),
        (kinds.block, Pass::Block),
        (kinds.blocks, Pass::Blocks),
    ] {
        if present {
            let mut v = Typewise { calls: Calls::new(l, filter), pass };
            visit(&mut v);
            v.calls.finish()?;
        }
    }
    Ok(())
}

fn topdown(l: Lua, filter: &Filter, mut visit: impl FnMut(&mut dyn Visitor)) -> LuaResult<()> {
    let kinds = Kinds::of(filter);
    if !(kinds.inline || kinds.inlines || kinds.block || kinds.blocks) {
        return Ok(());
    }
    let mut v = Topdown { calls: Calls::new(l, filter) };
    visit(&mut v);
    v.calls.finish()
}

fn apply_meta(l: Lua, filter: &Filter, meta: &mut Meta) -> LuaResult<()> {
    if let (Some(new), _) = call(l, filter.get("Meta"), |l| push_meta(l, meta), peek_meta)? {
        *meta = new;
    }
    Ok(())
}

fn apply_pandoc(l: Lua, filter: &Filter, doc: &mut Pandoc) -> LuaResult<()> {
    if let (Some(new), _) = call(l, filter.get("Pandoc"), |l| push_pandoc(l, doc), peek_pandoc)? {
        *doc = new;
    }
    Ok(())
}

/// The kinds of element functions a filter has.
#[derive(Default)]
struct Kinds {
    inline: bool,
    inlines: bool,
    block: bool,
    blocks: bool,
}

impl Kinds {
    fn of(filter: &Filter) -> Kinds {
        let mut kinds = Kinds::default();
        for key in filter.functions.keys() {
            match *key {
                "Inlines" => kinds.inlines = true,
                "Blocks" => kinds.blocks = true,
                "Meta" | "Pandoc" => {}
                "Block" | "Plain" | "Para" | "LineBlock" | "CodeBlock" | "RawBlock" | "BlockQuote" | "OrderedList"
                | "BulletList" | "DefinitionList" | "Header" | "HorizontalRule" | "Table" | "Figure" | "Div" => {
                    kinds.block = true
                }
                _ => kinds.inline = true,
            }
        }
        kinds
    }
}

/// Calls the functions of a filter. A failure is kept until the end of the
/// traversal; nothing is called after it.
struct Calls<'a> {
    l: Lua,
    filter: &'a Filter,
    error: Option<LuaError>,
}

/// The replacement of a value, if any, and whether to visit its children.
type Outcome<T> = (Option<Vec<T>>, bool);

impl<'a> Calls<'a> {
    fn new(l: Lua, filter: &'a Filter) -> Self {
        Calls { l, filter, error: None }
    }

    fn finish(self) -> LuaResult<()> {
        self.error.map_or(Ok(()), Err)
    }

    fn keep<T>(&mut self, r: LuaResult<Outcome<T>>) -> Outcome<T> {
        r.unwrap_or_else(|e| {
            self.error = Some(e);
            (None, false)
        })
    }

    fn inline(&mut self, x: &Inline) -> Outcome<Inline> {
        if self.error.is_some() {
            return (None, false);
        }
        let f = self.filter.get(inline_tag(x)).or_else(|| self.filter.get("Inline"));
        let r = call(self.l, f, |l| push_inline(l, x), peek_inlines_fuzzy);
        self.keep(r)
    }

    fn block(&mut self, x: &Block) -> Outcome<Block> {
        if self.error.is_some() {
            return (None, false);
        }
        let f = self.filter.get(block_tag(x)).or_else(|| self.filter.get("Block"));
        let r = call(self.l, f, |l| push_block(l, x), peek_blocks_fuzzy);
        self.keep(r)
    }

    /// Applies the `Inlines` function and reports whether to visit the elements.
    fn inlines(&mut self, xs: &mut Vec<Inline>) -> bool {
        if self.error.is_some() {
            return false;
        }
        let r = call(self.l, self.filter.get("Inlines"), |l| push_inlines(l, xs), peek_inlines_fuzzy);
        let (new, descend) = self.keep(r);
        if let Some(new) = new {
            *xs = new;
        }
        descend
    }

    /// Applies the `Blocks` function and reports whether to visit the elements.
    fn blocks(&mut self, xs: &mut Vec<Block>) -> bool {
        if self.error.is_some() {
            return false;
        }
        let r = call(self.l, self.filter.get("Blocks"), |l| push_blocks(l, xs), peek_blocks_fuzzy);
        let (new, descend) = self.keep(r);
        if let Some(new) = new {
            *xs = new;
        }
        descend
    }
}

/// Bottom-up traversal applying one kind of function.
struct Typewise<'a> {
    calls: Calls<'a>,
    pass: Pass,
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Inline,
    Inlines,
    Block,
    Blocks,
}

impl Visitor for Typewise<'_> {
    fn inlines(&mut self, xs: &mut Vec<Inline>) {
        if self.pass == Pass::Inline {
            splice(xs, |x| {
                walk::walk_inline(self, x);
                self.calls.inline(x).0
            });
            return;
        }
        xs.iter_mut().for_each(|x| walk::walk_inline(self, x));
        if self.pass == Pass::Inlines {
            self.calls.inlines(xs);
        }
    }

    fn blocks(&mut self, xs: &mut Vec<Block>) {
        if self.pass == Pass::Block {
            splice(xs, |x| {
                walk::walk_block(self, x);
                self.calls.block(x).0
            });
            return;
        }
        xs.iter_mut().for_each(|x| walk::walk_block(self, x));
        if self.pass == Pass::Blocks {
            self.calls.blocks(xs);
        }
    }
}

/// Depth-first traversal from the root, applying all functions in one run.
struct Topdown<'a> {
    calls: Calls<'a>,
}

impl Visitor for Topdown<'_> {
    fn inlines(&mut self, xs: &mut Vec<Inline>) {
        if !self.calls.inlines(xs) {
            return;
        }
        splice(xs, |x| {
            let (mut new, descend) = self.calls.inline(x);
            if descend {
                match &mut new {
                    Some(new) => new.iter_mut().for_each(|x| walk::walk_inline(self, x)),
                    None => walk::walk_inline(self, x),
                }
            }
            new
        });
    }

    fn blocks(&mut self, xs: &mut Vec<Block>) {
        if !self.calls.blocks(xs) {
            return;
        }
        splice(xs, |x| {
            let (mut new, descend) = self.calls.block(x);
            if descend {
                match &mut new {
                    Some(new) => new.iter_mut().for_each(|x| walk::walk_block(self, x)),
                    None => walk::walk_block(self, x),
                }
            }
            new
        });
    }
}

/// Replaces each element for which `f` returns a list by the elements of that list.
fn splice<T>(xs: &mut Vec<T>, mut f: impl FnMut(&mut T) -> Option<Vec<T>>) {
    for i in 0..xs.len() {
        let Some(mut new) = f(&mut xs[i]) else { continue };
        if new.len() == 1 {
            xs[i] = new.remove(0);
            continue;
        }
        // The length changes: move the remaining elements only once.
        let rest = xs.split_off(i + 1);
        xs.pop();
        xs.append(&mut new);
        xs.reserve(rest.len());
        for mut x in rest {
            match f(&mut x) {
                Some(mut new) => xs.append(&mut new),
                None => xs.push(x),
            }
        }
        return;
    }
}

/// Calls a filter function with one argument. The outcome is the first result,
/// unless it is nil, and whether the second result allows visiting children.
fn call<T>(
    l: Lua,
    f: Option<&FilterFunction>,
    push: impl FnOnce(Lua) -> LuaResult<()>,
    peek: fn(Lua, c_int) -> Peek<T>,
) -> LuaResult<(Option<T>, bool)> {
    let Some(f) = f else { return Ok((None, true)) };
    let top = l.top();
    let r = (|| {
        l.need(6)?;
        let nested = in_function(l);
        if nested {
            l.push_c(relay, 0);
        }
        f.push(l);
        push(l)?;
        l.call_trace(if nested { 2 } else { 1 }, 2)?;
        let new = if l.ty(top + 1) == LUA_TNIL { None } else { Some(force(peek(l, top + 1))?) };
        Ok((new, l.ty(top + 2) != LUA_TBOOLEAN || l.to_bool(top + 2)))
    })();
    l.set_top(top);
    r
}

/// Whether Lua is currently running a function, as opposed to the host
/// applying a filter file.
fn in_function(l: Lua) -> bool {
    let mut ar = MaybeUninit::uninit();
    // SAFETY: `ar` is only written, and only if the level exists.
    unsafe { ffi::lua_getstack(l.0, 0, ar.as_mut_ptr()) != 0 }
}

/// Calls its first argument with the others. pandoc's `walk` methods run filter
/// functions from an unnamed C function, which shows up in tracebacks.
unsafe extern "C-unwind" fn relay(l: *mut ffi::lua_State) -> c_int {
    ffi::lua_call(l, ffi::lua_gettop(l) - 1, LUA_MULTRET);
    ffi::lua_gettop(l)
}

#[cfg(test)]
mod tests {
    //! The expected strings are the output of `pandoc lua` for the same scripts.

    use super::*;
    use crate::func::Args;
    use crate::lua::{LuaFn, LUA_TTABLE};
    use crate::peek::peek_text;

    struct State(Lua);

    impl Drop for State {
        fn drop(&mut self) {
            // SAFETY: created by `state`, and nothing refers to it any more.
            unsafe { ffi::lua_close(self.0 .0) }
        }
    }

    /// A Lua state with the element constructors in the global `pandoc`.
    fn state() -> State {
        // SAFETY: plain setup of a new state.
        let l = unsafe {
            let l = ffi::luaL_newstate();
            ffi::luaL_openlibs(l);
            Lua(l)
        };
        l.new_table(0, 0);
        for f in INLINE_CONSTRUCTORS.iter().chain(BLOCK_CONSTRUCTORS) {
            l.push_func(f);
            l.raw_set_field(-2, f.name);
        }
        let others: [(&str, LuaFn); 6] = [
            ("Pandoc", pandoc_constructor),
            ("Citation", citation_constructor),
            ("Cell", cell_constructor),
            ("Row", row_constructor),
            ("Inlines", |l| {
                push_inlines(l, &Args::new(l, "Inlines").req(1, "content", peek_inlines_fuzzy)?).map(|_| 1)
            }),
            ("Blocks", |l| push_blocks(l, &Args::new(l, "Blocks").req(1, "content", peek_blocks_fuzzy)?).map(|_| 1)),
        ];
        for (name, f) in others {
            l.push_fn(f);
            l.raw_set_field(-2, name);
        }
        l.set_global("pandoc");
        State(l)
    }

    const PRELUDE: &str = r#"
local P = pandoc
local log = {}
local function note(name) return function(x) log[#log + 1] = name .. (x.text and '=' .. x.text or '') end end
local function tracer(order, extra)
  local f = {traverse = order, Inlines = note 'Inlines', Blocks = note 'Blocks', Meta = note 'Meta', Pandoc = note 'Pandoc'}
  f.Inline = function(x) note(x.t)(x) end
  f.Block = function(x) note(x.t)(x) end
  for k, v in pairs(extra or {}) do f[k] = v end
  return f
end
local function sample()
  return P.Pandoc({
    P.Para {P.Emph 'a', P.Note {P.Plain 'b'}, P.Cite('c', {P.Citation('i', 'NormalCitation', 'd', 'e')})},
    P.Figure({P.Plain 'f'}, {long = {P.Plain 'g'}, short = P.Inlines 'h'}),
    P.DefinitionList {{'j', {{P.Plain 'k'}}}},
  }, {z = P.Inlines 'l', y = {P.Blocks {P.Plain 'm'}}, x = 'text'})
end
"#;

    /// Runs a script and returns its string result or its error message.
    fn run(script: &str) -> String {
        let state = state();
        let l = state.0;
        let r = l.load(format!("{PRELUDE}{script}").as_bytes(), "=test").and_then(|_| l.call_trace(0, 1));
        match r {
            Ok(()) => force(peek_text(l, -1)).unwrap_or_else(|e| e.into_error(l).to_string()),
            Err(e) => e.into_error(l).to_string(),
        }
    }

    #[test]
    fn typewise_runs_one_pass_per_kind() {
        let got = run(
            r#"
sample():walk(tracer 'typewise')
return table.concat(log, ' ')"#,
        );
        assert_eq!(
            got,
            r#"Str=m Str=l Str=a Emph Str=b Note Str=d Str=e Str=c Cite Str=h Str=g Str=f Str=j Str=k Inlines Inlines Inlines Inlines Inlines Inlines Inlines Inlines Inlines Inlines Inlines Inlines Inlines Plain Plain Para Plain Plain Figure Plain DefinitionList Blocks Blocks Blocks Blocks Blocks Blocks Meta Pandoc"#
        );
    }

    #[test]
    fn topdown_goes_from_the_root_to_the_leaves() {
        let got = run(
            r#"
sample():walk(tracer 'topdown')
return table.concat(log, ' ')"#,
        );
        assert_eq!(
            got,
            r#"Pandoc Meta Blocks Plain Inlines Str=m Inlines Str=l Blocks Para Inlines Emph Inlines Str=a Note Blocks Plain Inlines Str=b Cite Inlines Str=d Inlines Str=e Inlines Str=c Figure Inlines Str=h Blocks Plain Inlines Str=g Blocks Plain Inlines Str=f DefinitionList Inlines Str=j Blocks Plain Inlines Str=k"#
        );
    }

    #[test]
    fn second_result_false_skips_children_in_topdown_only() {
        let got = run(
            r#"
local doc = P.Pandoc({P.Para {P.Emph 'a'}, P.Plain 'b'}, {m = P.Inlines 'c'})
for _, order in ipairs {'topdown', 'typewise'} do
  for _, name in ipairs {'Emph', 'Para', 'Inlines', 'Blocks', 'Meta', 'Pandoc'} do
    doc:walk(tracer(order, {[name] = function(x) note(name)(x) return nil, false end}))
    log[#log + 1] = '\n'
  end
end
return table.concat(log, ' ')"#,
        );
        assert_eq!(
            got,
            r#"Pandoc Meta Inlines Str=c Blocks Para Inlines Emph Plain Inlines Str=b 
 Pandoc Meta Inlines Str=c Blocks Para Plain Inlines Str=b 
 Pandoc Meta Inlines Blocks Para Inlines Plain Inlines 
 Pandoc Meta Inlines Str=c Blocks 
 Pandoc Meta Inlines Str=c Blocks Para Inlines Emph Inlines Str=a Plain Inlines Str=b 
 Pandoc Meta Inlines Str=c Blocks Para Inlines Emph Inlines Str=a Plain Inlines Str=b 
 Str=c Str=a Emph Str=b Inlines Inlines Inlines Inlines Para Plain Blocks Meta Pandoc 
 Str=c Str=a Emph Str=b Inlines Inlines Inlines Inlines Para Plain Blocks Meta Pandoc 
 Str=c Str=a Emph Str=b Inlines Inlines Inlines Inlines Para Plain Blocks Meta Pandoc 
 Str=c Str=a Emph Str=b Inlines Inlines Inlines Inlines Para Plain Blocks Meta Pandoc 
 Str=c Str=a Emph Str=b Inlines Inlines Inlines Inlines Para Plain Blocks Meta Pandoc 
 Str=c Str=a Emph Str=b Inlines Inlines Inlines Inlines Para Plain Blocks Meta Pandoc 
"#
        );
    }

    #[test]
    fn results_are_spliced_and_not_filtered_again() {
        let got = run(
            r#"
local function run(order) return tostring(P.Blocks {
  P.Para {'a', P.Emph {'b'}, 'c', P.Strong {'d'}, 'e'}, P.HorizontalRule(), P.Plain 'f',
}:walk {
  traverse = order,
  Emph = function() return {} end,
  Strong = function(x) return x.content .. {P.Strong {'g'}} end,
  Str = function(x) return x.text .. '!' end,
  HorizontalRule = function() return {'one', P.Plain 'two'} end,
}) end
return run 'typewise' .. '\n' .. run 'topdown'"#,
        );
        assert_eq!(
            got,
            r#"[Para [Str "a!",Str "c!",Str "d!",Strong [Str "g"],Str "e!"],Plain [Str "one"],Plain [Str "two"],Plain [Str "f!"]]
[Para [Str "a!",Str "c!",Str "d",Strong [Str "g!"],Str "e!"],Plain [Str "one!"],Plain [Str "two!"],Plain [Str "f!"]]"#
        );
    }

    #[test]
    fn walk_methods_filter_the_contents_only() {
        let got = run(
            r#"
for _, order in ipairs {'typewise', 'topdown'} do
  local f = {traverse = order, Inline = function() return {} end, Block = function() return {} end,
    Inlines = function(x) return x .. {'i'} end}
  for _, x in ipairs {P.Emph {'a'}, P.Para {'a'}, P.Str 'a', P.Div {P.Para 'a'}} do log[#log + 1] = tostring(x:walk(f)) end
end
return table.concat(log, '\n')"#,
        );
        assert_eq!(
            got,
            r#"Emph [Str "i"]
Para [Str "i"]
Str "a"
Div ("",[],[]) []
Emph []
Para []
Str "a"
Div ("",[],[]) []"#
        );
    }

    #[test]
    fn rows_and_cells() {
        let got = run(
            r#"
local row = P.Row {P.Cell {P.Plain 'a'}, P.Cell {P.Plain 'b'}}
row:walk(tracer 'topdown')
row.cells[1]:walk(tracer 'typewise')
return table.concat(log, ' ')"#,
        );
        assert_eq!(
            got,
            r#"Blocks Plain Inlines Str=a Blocks Plain Inlines Str=b Str=a Inlines Plain Blocks"#
        );
    }

    #[test]
    fn specific_functions_shadow_generic_ones() {
        let got = run(
            r#"
P.Para {P.Emph 'a', P.Code 'b'}:walk {
  Inline = note 'generic', Str = note 'specific', Code = 'not a function', Block = note 'block',
}
return table.concat(log, ' ')"#,
        );
        assert_eq!(
            got,
            r#"specific=a generic generic=b"#
        );
    }

    #[test]
    fn errors_have_a_traceback_and_bad_results_do_not() {
        let message = |walk: &str| run(&format!("return tostring(select(2, pcall(function() {walk} end)))"));
        let raised = message("P.Para 'a':walk {Str = function() error('boom', 0) end}");
        assert!(raised.starts_with("boom\nstack traceback:\n\ttest:"), "{raised}");
        assert!(raised.contains("\n\t[C]: in ?\n\t[C]: in method 'walk'\n"), "{raised}");
        assert_eq!(
            message("P.Para 'a':walk {Str = function() return 5 end}"),
            "Inline, list of Inlines, or string expected, got number"
        );
        assert_eq!(
            message("P.Div {P.Para 'a'}:walk {Para = function() return true end}"),
            "Block, list of Blocks, or compatible element expected, got boolean"
        );
        assert_eq!(
            message("sample():walk {Meta = function() return 'x' end}"),
            "table expected, got string\n\twhile retrieving Map\n\twhile retrieving Meta"
        );
    }

    #[test]
    fn nothing_is_called_after_an_error_and_the_stack_is_restored() {
        let state = state();
        let l = state.0;
        let script = b"calls = 0 return {Str = function() calls = calls + 1 error('boom', 0) end}";
        l.load(script, "=filter").and_then(|_| l.pcall(0, 1)).map_err(|e| e.into_error(l)).unwrap();
        assert_eq!(l.ty(-1), LUA_TTABLE);
        let filter = force(peek_filter(l, -1)).map_err(|e| e.into_error(l)).unwrap();
        let top = l.top();
        let text = |s: &str| Block::Para(vec![Inline::Str(s.into()), Inline::Str(s.into())]);
        let doc = Pandoc::new(Meta::new(), vec![text("a"), text("b")]);
        let e = walk_pandoc(l, &filter, doc).unwrap_err().into_error(l).to_string();
        // The host is not a Lua function, so the traceback ends at the filter.
        assert!(e.contains("boom\nstack traceback:"), "{e}");
        assert!(!e.contains("[C]: in ?"), "{e}");
        assert_eq!(l.top(), top);
        l.global("calls");
        assert_eq!(l.to_integer(-1), Some(1));
    }
}
