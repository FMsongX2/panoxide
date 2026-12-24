//! `Template` and `Doc` objects and template contexts.

use crate::func::Args;
use crate::lua::*;
use crate::peek::*;
use crate::push::push_seq;
use crate::userdata::*;
use panoxide_layout as layout;
use panoxide_layout::Doc;
use panoxide_template::{Context, Template, Val};
use std::ffi::c_int;
use std::path::Path;
use std::sync::LazyLock;

/// A compiled template with its source.
#[derive(Clone)]
pub struct TemplateObj {
    pub path: String,
    pub text: String,
    pub compiled: Template,
}

impl TemplateObj {
    pub fn compile(path: &str, text: &str, data_dir: Option<&Path>) -> LuaResult<TemplateObj> {
        let compiled = panoxide_template::compile(path, text, data_dir)?;
        Ok(TemplateObj { path: path.into(), text: text.into(), compiled })
    }
}

impl UserData for TemplateObj {
    fn ty() -> &'static UdType<TemplateObj> {
        static T: LazyLock<UdType<TemplateObj>> = LazyLock::new(|| UdType::<TemplateObj>::new(c"Template"));
        &T
    }
}

pub fn push_template(l: Lua, t: &TemplateObj) -> LuaResult<()> {
    push_ud(l, t.clone())
}

/// A template object, or template source text.
pub fn peek_template(l: Lua, i: c_int) -> Peek<TemplateObj> {
    if l.ty(i) == LUA_TSTRING {
        let text = peek_text(l, i)?;
        return Ok(TemplateObj::compile("", &text, crate::ctx::env(l).data_dir.as_deref())?);
    }
    peek_ud(l, i)
}

// ---------------------------------------------------------------- layout documents

fn binary(l: Lua, f: fn(Doc, Doc) -> Doc) -> LuaResult<c_int> {
    let a = Args::new(l, "");
    let x = a.req(1, "a", peek_doc)?;
    let y = a.req(2, "b", peek_doc)?;
    push_doc(l, f(x, y)).map(|_| 1)
}

impl UserData for Doc {
    fn ty() -> &'static UdType<Doc> {
        static T: LazyLock<UdType<Doc>> = LazyLock::new(|| {
            let mut t = UdType::<Doc>::new(c"Doc")
                .op("__add", |l| binary(l, |a, b| layout::hsep([a, b])))
                .op("__concat", |l| binary(l, |a, b| a + b))
                .op("__div", |l| binary(l, Doc::above))
                .op("__idiv", |l| binary(l, Doc::above_blank))
                .op("__eq", |l| {
                    let a = Args::new(l, "");
                    let r = a.req(1, "a", peek_doc)? == a.req(2, "b", peek_doc)?;
                    l.push_bool(r);
                    Ok(1)
                })
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "doc", peek_doc)?.render(None));
                    Ok(1)
                });
            for f in crate::modules::layout::FUNCTIONS {
                let function_only = matches!(
                    f.name,
                    "after_break"
                        | "blanklines"
                        | "concat"
                        | "literal"
                        | "real_length"
                        | "bold"
                        | "italic"
                        | "underlined"
                        | "strikeout"
                        | "fg"
                        | "bg"
                );
                if !function_only {
                    t = t.method(f.name, f.call);
                }
            }
            t
        });
        &T
    }
}

pub fn push_doc(l: Lua, d: Doc) -> LuaResult<()> {
    push_ud(l, d)
}

/// A `Doc`, or text treated as literal.
pub fn peek_doc(l: Lua, i: c_int) -> Peek<Doc> {
    match l.ty(i) {
        LUA_TSTRING | LUA_TNUMBER => peek_text(l, i).map(|s| layout::literal(&s)),
        _ => peek_ud(l, i),
    }
}

// ---------------------------------------------------------------- contexts

fn push_val(l: Lua, v: &Val) -> LuaResult<()> {
    match v {
        Val::Simple(d) => push_doc(l, d.clone())?,
        Val::List(v) => push_seq(l, v, push_val)?,
        Val::Map(c) => push_context(l, c)?,
        Val::Bool(b) => l.push_bool(*b),
        Val::Null => l.push_nil(),
    }
    Ok(())
}

pub fn push_context(l: Lua, c: &Context) -> LuaResult<()> {
    l.need(6)?;
    l.new_table(0, c.0.len());
    for (k, v) in &c.0 {
        l.push_str(k);
        push_val(l, v)?;
        l.raw_set(-3);
    }
    if l.new_metatable(c"pandoc Context") {
        l.push_fn(|l| {
            let a = Args::new(l, "");
            let x = a.req(1, "a", peek_context)?;
            let mut y = a.req(2, "b", peek_context)?;
            // Fields of the first context take precedence.
            for (k, v) in x.0 {
                y.0.insert(k, v);
            }
            push_context(l, &y).map(|_| 1)
        });
        l.raw_set_field(-2, "__concat");
    }
    l.set_metatable(-2);
    Ok(())
}

fn peek_val(l: Lua, i: c_int) -> Peek<Val> {
    match l.ty(i) {
        LUA_TBOOLEAN => Ok(Val::Bool(l.to_bool(i))),
        LUA_TNIL => Ok(Val::Null),
        LUA_TTABLE if l.raw_len(i) > 0 => peek_list(l, i, peek_val).map(Val::List),
        LUA_TTABLE => peek_context(l, i).map(Val::Map),
        _ => peek_doc(l, i).map(Val::Simple),
    }
}

pub fn peek_context(l: Lua, i: c_int) -> Peek<Context> {
    let mut kv = peek_pairs(l, i, peek_text, peek_val)?;
    kv.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(kv.into_iter().collect())
}
