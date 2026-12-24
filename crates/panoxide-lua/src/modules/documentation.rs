//! `pandoc.utils.documentation`: descriptions of modules and functions.
//!
//! `documentation.txt` has one entry per line that starts with a dot, followed
//! by its text in Markdown. The texts about functions that come from
//! hslua-module-doclayout, -path, -system, -text, -version, -zip and
//! pandoc-lua-marshal are those of these packages (copyright Albert Krewinkel
//! and contributors, MIT license, see `licenses/hslua.txt` and
//! `licenses/pandoc-lua-marshal.txt`); the others were written for panoxide.

use crate::ctx::{host, with_env};
use crate::func::Args;
use crate::lua::*;
use crate::peek::peek_text;
use crate::types::push_blocks;
use panoxide_core::ast::*;
use panoxide_core::ext::{default_extensions, parse_format_spec};
use panoxide_core::{Error, Input, ReaderOptions, WriterOptions};
use std::ffi::c_int;

static ENTRIES: &str = include_str!("documentation.txt");

/// Types of Lua itself, which are not explained.
const BUILTIN: &[&str] = &["boolean", "function", "integer", "nil", "number", "string", "table"];
/// Words in place of a type that name no documented one.
const UNKNOWN: &[&str] = &["any"];

struct Entry {
    /// `module`, `field`, `function`, `param`, `result`, `returns`, `since`, `type` or `method`.
    kind: &'static str,
    /// What follows the kind on the line.
    head: &'static str,
    text: &'static str,
}

fn entries() -> impl Iterator<Item = Entry> {
    let mut rest = ENTRIES;
    std::iter::from_fn(move || {
        let (line, tail) = rest.strip_prefix('.')?.split_once('\n')?;
        let end = if tail.starts_with('.') { 0 } else { tail.find("\n.").map_or(tail.len(), |i| i + 1) };
        let (kind, head) = line.split_once(' ').unwrap_or((line, ""));
        rest = &tail[end..];
        Some(Entry { kind, head, text: tail[..end].trim_end() })
    })
}

/// Text after the last dot.
fn short(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn text(s: &str) -> Inline {
    Inline::Str(s.into())
}

fn words(s: &str) -> Vec<Inline> {
    panoxide_core::builder::text(s)
}

fn header(level: i64, id: String, title: &str) -> Block {
    Block::Header(level, Attr(id, vec![], vec![]), vec![text(title)])
}

fn parse(l: Lua, markdown: &str) -> LuaResult<Vec<Block>> {
    if markdown.is_empty() {
        return Ok(vec![]);
    }
    let opts = ReaderOptions {
        format: "markdown".into(),
        extensions: default_extensions("markdown"),
        // An empty list would stand for the default ones.
        abbreviations: vec![String::new()],
        ..Default::default()
    };
    let read = host()?.read;
    let input = Input::Text(format!("{markdown}\n\n"));
    Ok(with_env(l, |env| {
        let sources = std::mem::take(&mut env.sources);
        let doc = read(&input, &opts, env);
        env.sources = sources;
        doc
    })?
    .blocks)
}

/// A description followed by its type in parentheses.
fn typed(l: Lua, markdown: &str, ty: &str) -> LuaResult<Vec<Block>> {
    let mut blocks = parse(l, markdown)?;
    if !matches!(blocks.last(), Some(Block::Para(_))) {
        blocks.push(Block::Para(vec![]));
    }
    if let Some(Block::Para(v)) = blocks.last_mut() {
        if !v.is_empty() {
            v.push(Inline::Space);
        }
        v.extend(type_inlines(ty));
    }
    Ok(blocks)
}

fn type_inlines(ty: &str) -> Vec<Inline> {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut plain = String::from("(");
    let mut rest = ty;
    while let Some(start) = rest.find(is_name) {
        plain.push_str(&rest[..start]);
        rest = &rest[start..];
        // Dots belong to names such as `zip.Entry`, but not to an ellipsis.
        let end = rest.char_indices().find(|&(i, c)| !is_name(c) && !(c == '.' && rest[i + 1..].starts_with(is_name)));
        let (name, tail) = rest.split_at(end.map_or(rest.len(), |e| e.0));
        rest = tail;
        if UNKNOWN.contains(&name) {
            plain.push_str(name);
            continue;
        }
        out.push(text(&std::mem::take(&mut plain)));
        let class = |c: &str| Attr(String::new(), vec![c.into()], vec![]);
        out.push(if BUILTIN.contains(&name) {
            Inline::Span(class("builtin-lua-type"), vec![text(name)])
        } else {
            Inline::Link(class("documented-type"), vec![text(name)], Target(format!("#{name}"), String::new()))
        });
    }
    plain.push_str(rest);
    plain.push(')');
    out.push(text(&plain));
    out.retain(|i| *i != text(""));
    out
}

/// The part of a description that functions have in common: signature,
/// description, parameters and results. `items` start with the function.
fn function(l: Lua, signature: String, items: &[Entry]) -> LuaResult<Vec<Block>> {
    let mut out = vec![Block::Plain(vec![Inline::Code(Attr::default(), signature)])];
    out.extend(parse(l, items[0].text)?);
    let title = |s: &str| Block::Para(vec![text(s)]);
    let mut params = Vec::new();
    let mut results = Vec::new();
    let mut returns = Vec::new();
    let mut since = None;
    for e in &items[1..] {
        let (name, ty) = e.head.split_once(' ').unwrap_or((e.head, ""));
        match e.kind {
            "param" => {
                let mut blocks = typed(l, e.text, ty)?;
                if let [Block::Para(v)] = blocks.as_mut_slice() {
                    blocks = vec![Block::Plain(std::mem::take(v))];
                }
                params.push((vec![Inline::Code(Attr::default(), name.into())], vec![blocks]));
            }
            "result" => results.push(typed(l, e.text, e.head)?),
            "returns" => returns = parse(l, e.text)?,
            "since" => since = Some(e.head),
            _ => {}
        }
    }
    if !params.is_empty() {
        out.extend([title("Parameters:"), Block::DefinitionList(params)]);
    }
    if !results.is_empty() || !returns.is_empty() {
        out.push(title("Returns:"));
        out.extend(Some(results).filter(|r| !r.is_empty()).map(Block::BulletList));
        out.extend(returns);
    }
    out.extend(since.map(|v| Block::Para(vec![Inline::Emph(words(&format!("Since: {v}")))])));
    Ok(out)
}

/// Describes everything in a module; `items` start with the module.
fn module(l: Lua, items: &[Entry]) -> LuaResult<Vec<Block>> {
    let name = items[0].head;
    let mut out = vec![header(1, format!("module-{name}"), &format!("Module {name}"))];
    out.extend(parse(l, items[0].text)?);
    let mut section = "";
    let mut has_methods = false;
    for (i, e) in items.iter().enumerate() {
        let title = match e.kind {
            "field" => "fields",
            "function" => "functions",
            "type" => "types",
            _ => section,
        };
        if title != section {
            section = title;
            let heading = format!("{}{}", title[..1].to_uppercase(), &title[1..]);
            out.push(header(2, format!("{name}-{title}"), &heading));
        }
        let (id, rest) = e.head.split_once(' ').unwrap_or((e.head, ""));
        match e.kind {
            "field" => {
                out.push(header(3, id.into(), short(id)));
                out.extend(typed(l, e.text, rest)?);
            }
            "type" => {
                out.push(header(3, format!("type-{name}.{id}"), id));
                has_methods = false;
            }
            "function" | "method" => {
                let is_method = e.kind == "method";
                if is_method && !has_methods {
                    out.push(header(4, String::new(), "Methods"));
                    has_methods = true;
                }
                let title = if is_method { id } else { short(id) };
                out.push(header(if is_method { 5 } else { 3 }, id.into(), title));
                out.extend(function(l, format!("{title} {rest}"), own_items(&items[i..]))?);
            }
            _ => {}
        }
    }
    Ok(out)
}

/// An entry and the ones about its parameters and results.
fn own_items(items: &[Entry]) -> &[Entry] {
    let is_part = |e: &Entry| matches!(e.kind, "param" | "result" | "returns" | "since");
    let n = items[1..].iter().take_while(|e| is_part(e)).count();
    &items[..=n]
}

/// Whether the value at `i` is what the library has under a name.
fn is_at(l: Lua, i: c_int, module: &str, name: Option<&str>) -> bool {
    let top = l.top();
    l.raw_field(LUA_REGISTRYINDEX, "_LOADED");
    l.raw_field(-1, module);
    let found = name.into_iter().all(|n| {
        l.ty(-1) == LUA_TTABLE && {
            l.raw_field(-1, n);
            true
        }
    });
    let same = found && l.raw_equal(-1, i);
    l.set_top(top);
    same
}

/// Whether the value at `i` is `pandoc.KIND.constructor.NAME`.
fn is_constructor(l: Lua, i: c_int, kind: &str, name: &str) -> bool {
    let top = l.top();
    l.raw_field(LUA_REGISTRYINDEX, "_LOADED");
    let found = ["pandoc", kind, "constructor", name].iter().all(|k| {
        l.ty(-1) == LUA_TTABLE && {
            l.raw_field(-1, k);
            true
        }
    });
    let same = found && l.raw_equal(-1, i);
    l.set_top(top);
    same
}

fn describe(l: Lua, i: c_int) -> LuaResult<Vec<Block>> {
    let undocumented = || LuaError::Pandoc(Error::Lua("Undocumented object".into()));
    if !matches!(l.ty(i), LUA_TFUNCTION | LUA_TTABLE) {
        return Err(undocumented());
    }
    let all: Vec<Entry> = entries().collect();
    let mut name = "";
    for (n, e) in all.iter().enumerate() {
        match e.kind {
            "module" => {
                name = e.head;
                if is_at(l, i, name, None) {
                    let len = all[n + 1..].iter().take_while(|e| e.kind != "module").count();
                    return module(l, &all[n..=n + len]);
                }
            }
            "function" => {
                let (id, args) = e.head.split_once(' ').unwrap_or((e.head, ""));
                let constructor = |kind| name == "pandoc" && is_constructor(l, i, kind, short(id));
                let by_name = is_at(l, i, name, Some(short(id)));
                if by_name || constructor("Block") || constructor("Inline") {
                    let id = if by_name { id } else { short(id) };
                    let mut out = vec![header(1, id.into(), id)];
                    out.extend(function(l, format!("{id} {args}"), own_items(&all[n..]))?);
                    return Ok(out);
                }
            }
            _ => {}
        }
    }
    Err(undocumented())
}

pub fn documentation(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "documentation");
    let format = if l.ty(2) == LUA_TSTRING { a.opt(2, "format", peek_text)? } else { None };
    if format.as_deref() == Some("blocks") {
        push_blocks(l, &describe(l, 1)?)?;
        return Ok(1);
    }
    let blocks = describe(l, 1)?;
    let spec = match super::pandoc::format_argument(l, 2)? {
        Some(s) => s,
        None => parse_format_spec("ansi", false)?,
    };
    let opts = WriterOptions {
        format: spec.name,
        extensions: spec.extensions,
        ..crate::options::default_writer_options().opts
    };
    super::pandoc::push_written(l, &Pandoc::new(Meta::new(), blocks), &opts)?;
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_complete() {
        let kinds = ["module", "field", "function", "param", "result", "returns", "since", "type", "method"];
        let all: Vec<Entry> = entries().collect();
        assert!(all.iter().all(|e| kinds.contains(&e.kind) && !e.head.is_empty() | (e.kind == "returns")));
        assert_eq!(all.len(), ENTRIES.lines().filter(|l| l.starts_with('.')).count());
    }

    #[test]
    fn types_are_marked() {
        let v = type_inlines("string|{zip.Entry,...}");
        assert_eq!(v.len(), 5);
        assert!(matches!(&v[3], Inline::Link(_, _, t) if t.0 == "#zip.Entry"));
        assert_eq!(v[4], text(",...})"));
        assert_eq!(type_inlines("any"), [text("(any)")]);
    }
}
