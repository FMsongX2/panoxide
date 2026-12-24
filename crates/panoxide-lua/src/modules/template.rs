//! `pandoc.template`

use crate::ctx::{ctx, env};
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::template::*;
use crate::types::*;
use panoxide_core::Error;
use panoxide_layout::Doc;
use std::ffi::c_int;

pub static FUNCTIONS: &[Func] = &[
    Func::new("apply", |l| {
        let a = Args::new(l, "apply");
        let t = a.req(1, "template", peek_template)?;
        let c = a.req(2, "context", peek_context)?;
        push_doc(l, t.compiled.render(&c)).map(|_| 1)
    }),
    Func::new("compile", |l| {
        let a = Args::new(l, "compile");
        let text = a.req(1, "template", peek_text)?;
        let path = a.opt(2, "templates_path", peek_text)?;
        let data_dir = env(l).data_dir.clone();
        push_template(
            l,
            &TemplateObj::compile(path.as_deref().unwrap_or("templates/default"), &text, data_dir.as_deref())?,
        )
        .map(|_| 1)
    }),
    Func::new("default", |l| {
        let f = match Args::new(l, "default").opt(1, "writer", peek_text)? {
            Some(f) => f,
            None => ctx(l).format.clone().unwrap_or_default(),
        };
        l.push_str(&default_template(l, &f)?);
        Ok(1)
    }),
    Func::new("get", |l| {
        let f = Args::new(l, "get").req(1, "filename", peek_text)?;
        l.push_str(&get_template(l, &f)?);
        Ok(1)
    }),
    Func::new("meta_to_context", meta_to_context),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}

fn default_template(l: Lua, format: &str) -> LuaResult<String> {
    let name = format!("default.{format}");
    if let Some(d) = &env(l).data_dir {
        if let Ok(s) = std::fs::read_to_string(d.join("templates").join(&name)) {
            return Ok(s);
        }
    }
    match panoxide_template::default_template(format) {
        Some(t) => Ok(t.to_string()),
        // Formats that do without a template have an empty one.
        None if format != "pdf" && panoxide_core::ext::format_info(format).is_some_and(|f| f.writable) => {
            Ok(String::new())
        }
        None => Err(Error::Other(97, format!("Could not find data file 'templates/{name}'")).into()),
    }
}

fn get_template(l: Lua, name: &str) -> LuaResult<String> {
    let e = env(l);
    let base = crate::filepath::filename(name);
    let found = e
        .resource_path
        .iter()
        .map(|d| d.join(name))
        .chain(e.data_dir.iter().map(|d| d.join("templates").join(name)))
        .find_map(|p| std::fs::read_to_string(p).ok())
        .or_else(|| panoxide_template::template_file(base).map(str::to_string));
    found.ok_or_else(|| Error::Other(97, format!("Could not find data file 'templates/{name}'")).into())
}

/// Calls the renderer at stack index `f` with the value pushed by `push`.
fn render_with(l: Lua, f: c_int, push: impl FnOnce() -> LuaResult<()>) -> LuaResult<Doc> {
    l.need(4)?;
    l.push_value(f);
    push()?;
    l.call_trace(1, 1)?;
    let d = force(peek_doc(l, l.top()));
    l.pop(1);
    d
}

fn meta_to_context(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "meta_to_context");
    let meta = a.req(1, "meta", peek_meta)?;
    let c = panoxide_template::meta_context(
        &meta,
        &mut |b| render_with(l, 2, || push_blocks(l, b)).map_err(|e| e.into_error(l)),
        &mut |i| render_with(l, 3, || push_inlines(l, i)).map_err(|e| e.into_error(l)),
    )?;
    let mut c = c;
    c.0.shift_remove("meta-json");
    push_context(l, &c).map(|_| 1)
}
