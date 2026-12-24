//! `Inline` elements and `Inlines` lists.

use super::content::*;
use super::*;
use crate::func::{Args, Func};
use crate::push::*;
use crate::show::Show;
use crate::userdata::*;
use std::sync::LazyLock;

pub fn push_inline(l: Lua, x: &Inline) -> LuaResult<()> {
    push_ud(l, x.clone())
}

pub fn peek_inline(l: Lua, i: c_int) -> Peek<Inline> {
    peek_ud(l, i)
}

pub fn push_inlines(l: Lua, xs: &[Inline]) -> LuaResult<()> {
    push_seq(l, xs, push_inline)?;
    new_list_metatable(l, c"Inlines", |l| {
        l.push_fn(|l| {
            let a = Args::new(l, "");
            let x = a.req(1, "self", peek_inlines_fuzzy)?;
            let f = a.req(2, "lua_filter", peek_filter)?;
            push_inlines(l, &crate::walk::walk_inlines(l, &f, x)?).map(|_| 1)
        });
        l.raw_set_field(-2, "walk");
        l.push_fn(|l| push_inlines(l, &Args::new(l, "").req(1, "self", peek_inlines_fuzzy)?).map(|_| 1));
        l.raw_set_field(-2, "clone");
        l.push_fn(|l| {
            l.push_str(&Args::new(l, "").req(1, "self", peek_inlines_fuzzy)?.show_string());
            Ok(1)
        });
        l.raw_set_field(-2, "__tostring");
        l.push_fn(|l| push_json(l, &Args::new(l, "").req(1, "self", peek_inlines_fuzzy)?));
        l.raw_set_field(-2, "__tojson");
    });
    l.set_metatable(-2);
    Ok(())
}

/// Converts through a metamethod such as `__toinline`.
pub(super) fn peek_metamethod<T>(l: Lua, i: c_int, name: &'static std::ffi::CStr, f: Peeker<T>) -> Peek<T> {
    let i = l.abs(i);
    l.need(4)?;
    let shown = name.to_string_lossy();
    match l.get_metafield(i, name) {
        LUA_TNIL => fail(format!("object has no {shown} metamethod")),
        LUA_TFUNCTION => {
            l.push_value(i);
            match l.pcall(1, 1) {
                Ok(()) => {
                    let r = f(l, l.top());
                    l.pop(1);
                    r
                }
                Err(e) => fail(format!("failure in {shown}: {}", e.into_error(l))),
            }
        }
        _ => {
            l.pop(1);
            fail(format!("{shown} metafield does not contain a function"))
        }
    }
}

fn peek_inline_metamethod(l: Lua, i: c_int) -> Peek<Inline> {
    peek_metamethod(l, i, c"__toinline", peek_inline)
}

pub fn peek_inline_fuzzy(l: Lua, i: c_int) -> Peek<Inline> {
    retrieving(
        "Inline",
        match l.ty(i) {
            LUA_TSTRING => peek_text(l, i).map(Inline::Str),
            LUA_TTABLE => or_else(peek_inline_metamethod(l, i), || peek_inline(l, i)),
            LUA_TUSERDATA => or_else(peek_inline(l, i), || peek_inline_metamethod(l, i)),
            _ => mismatch(l, "Inline-ish", i),
        },
    )
}

pub fn peek_inlines_fuzzy(l: Lua, i: c_int) -> Peek<Vec<Inline>> {
    match l.ty(i) {
        LUA_TSTRING => peek_text(l, i).map(|s| panoxide_core::builder::text(&s)),
        LUA_TTABLE => or_else(peek_inline_metamethod(l, i).map(|x| vec![x]), || peek_list(l, i, peek_inline_fuzzy)),
        LUA_TUSERDATA => peek_inline_fuzzy(l, i).map(|x| vec![x]),
        _ => mismatch(l, "Inline, list of Inlines, or string", i),
    }
}

/// Constructor name of an inline.
pub fn inline_tag(x: &Inline) -> &'static str {
    use Inline::*;
    match x {
        Str(_) => "Str",
        Emph(_) => "Emph",
        Underline(_) => "Underline",
        Strong(_) => "Strong",
        Strikeout(_) => "Strikeout",
        Superscript(_) => "Superscript",
        Subscript(_) => "Subscript",
        SmallCaps(_) => "SmallCaps",
        Quoted(..) => "Quoted",
        Cite(..) => "Cite",
        Code(..) => "Code",
        Space => "Space",
        SoftBreak => "SoftBreak",
        LineBreak => "LineBreak",
        Math(..) => "Math",
        RawInline(..) => "RawInline",
        Link(..) => "Link",
        Image(..) => "Image",
        Note(_) => "Note",
        Span(..) => "Span",
    }
}

fn attr_ref(x: &mut Inline) -> Option<&mut Attr> {
    match x {
        Inline::Code(a, _) | Inline::Image(a, ..) | Inline::Link(a, ..) | Inline::Span(a, _) => Some(a),
        _ => None,
    }
}

fn text_ref(x: &mut Inline) -> Option<&mut String> {
    match x {
        Inline::Code(_, t) | Inline::Math(_, t) | Inline::RawInline(_, t) | Inline::Str(t) => Some(t),
        _ => None,
    }
}

fn get_content(l: Lua, x: &Inline) -> LuaResult<c_int> {
    use Inline::*;
    match x {
        Cite(_, i)
        | Emph(i)
        | Link(_, i, _)
        | Quoted(_, i)
        | SmallCaps(i)
        | Span(_, i)
        | Strikeout(i)
        | Strong(i)
        | Subscript(i)
        | Superscript(i)
        | Underline(i) => one(l, i, |l, i| push_inlines(l, i)),
        Note(b) => one(l, b, |l, b| push_blocks(l, b)),
        _ => Ok(0),
    }
}

fn set_content(l: Lua, at: c_int, mut x: Inline) -> LuaResult<Inline> {
    use Inline::*;
    let c = force(peek_content(l, at))?;
    match &mut x {
        Cite(_, i)
        | Emph(i)
        | Link(_, i, _)
        | Quoted(_, i)
        | SmallCaps(i)
        | Span(_, i)
        | Strikeout(i)
        | Strong(i)
        | Subscript(i)
        | Superscript(i)
        | Underline(i) => *i = c.inlines()?,
        Note(b) => {
            *b = match c {
                Content::Blocks(b) => b,
                Content::Inlines(i) if i.is_empty() => vec![],
                c => return c.unexpected("Blocks"),
            }
        }
        _ => return unavailable("content"),
    }
    Ok(x)
}

/// Defines a property that only some constructors have: a pattern binding the field, its pusher and its peeker.
macro_rules! field_prop {
    ($t:expr, $name:literal, $pat:pat => $field:ident, $push:expr, $peek:expr) => {
        $t.prop(
            $name,
            |l, x| match x {
                $pat => one(l, $field, $push),
                _ => Ok(0),
            },
            |l, i, mut x| {
                let v = force($peek(l, i))?;
                match &mut x {
                    $pat => *$field = v,
                    _ => return unavailable($name),
                }
                Ok(x)
            },
        )
    };
}
pub(super) use field_prop;

impl UserData for Inline {
    fn ty() -> &'static UdType<Inline> {
        static T: LazyLock<UdType<Inline>> = LazyLock::new(|| {
            let t = UdType::<Inline>::new(c"Inline")
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "Inline", peek_inline)?.show_string());
                    Ok(1)
                })
                .op("__eq", |l| eq_op(l, peek_inline))
                .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_inline)?))
                .prop(
                    "attr",
                    |l, x| match x {
                        Inline::Code(a, _) | Inline::Image(a, ..) | Inline::Link(a, ..) | Inline::Span(a, _) => {
                            one(l, a, push_attr)
                        }
                        _ => Ok(0),
                    },
                    |l, i, mut x| {
                        let a = force(peek_attr(l, i))?;
                        match attr_ref(&mut x) {
                            Some(r) => *r = a,
                            None => return unavailable("attr"),
                        }
                        Ok(x)
                    },
                )
                .prop("content", get_content, set_content)
                .prop(
                    "text",
                    |l, x| match x {
                        Inline::Code(_, t) | Inline::Math(_, t) | Inline::RawInline(_, t) | Inline::Str(t) => {
                            one(l, t, push_text)
                        }
                        _ => Ok(0),
                    },
                    |l, i, mut x| {
                        let s = force(peek_text(l, i))?;
                        match text_ref(&mut x) {
                            Some(r) => *r = s,
                            None => return unavailable("text"),
                        }
                        Ok(x)
                    },
                );
            let t =
                field_prop!(t, "caption", Inline::Image(_, c, _) => c, |l, c| push_inlines(l, c), peek_inlines_fuzzy);
            let t = field_prop!(t, "citations", Inline::Cite(c, _) => c,
                |l, c| push_list(l, c, push_citation), |l, i| peek_list(l, i, peek_citation));
            let t = field_prop!(t, "format", Inline::RawInline(f, _) => f, push_text, peek_text);
            let t = field_prop!(t, "mathtype", Inline::Math(m, _) => m,
                |l, m| push_enum(l, m).map(|_| ()), |l, i| peek_enum(l, i, MATH_TYPES));
            let t = field_prop!(t, "quotetype", Inline::Quoted(q, _) => q,
                |l, q| push_enum(l, q).map(|_| ()), |l, i| peek_enum(l, i, QUOTE_TYPES));
            let t = field_prop!(t, "src", Inline::Image(_, _, Target(s, _)) => s, push_text, peek_text);
            let t = field_prop!(t, "target", Inline::Link(_, _, Target(s, _)) => s, push_text, peek_text);
            let t = field_prop!(t, "title",
                Inline::Image(_, _, Target(_, s)) | Inline::Link(_, _, Target(_, s)) => s, push_text, peek_text);
            t.readonly("tag", |l, x| {
                l.push_str(inline_tag(x));
                Ok(1)
            })
            .alias("t", &["tag"])
            .alias("c", &["content"])
            .attr_aliases()
            .method("clone", |l| push_ud(l, Args::new(l, "clone").req(1, "Inline", peek_inline)?).map(|_| 1))
            .method("walk", |l| {
                let a = Args::new(l, "walk");
                let x = a.req(1, "self", peek_inline)?;
                let f = a.req(2, "lua_filter", peek_filter)?;
                push_ud(l, crate::walk::walk_inline(l, &f, x)?).map(|_| 1)
            })
        });
        &T
    }
}

type Wrapper = fn(Vec<Inline>) -> Inline;

/// A constructor whose only argument is a list of inlines.
fn wrap(l: Lua, name: &'static str, f: Wrapper) -> LuaResult<c_int> {
    let x = Args::new(l, name).req(1, "content", peek_inlines_fuzzy)?;
    push_ud(l, f(x)).map(|_| 1)
}

pub static INLINE_CONSTRUCTORS: &[Func] = &[
    Func::new("Cite", |l| {
        let a = Args::new(l, "Cite");
        let content = a.req(1, "content", peek_inlines_fuzzy)?;
        let cs = a.req(2, "citations", |l, i| peek_list(l, i, peek_citation))?;
        push_ud(l, Inline::Cite(cs, content)).map(|_| 1)
    }),
    Func::new("Code", |l| {
        let a = Args::new(l, "Code");
        let s = a.req(1, "code", peek_text)?;
        let attr = a.opt(2, "attr", peek_attr)?;
        push_ud(l, Inline::Code(attr.unwrap_or_default(), s)).map(|_| 1)
    }),
    Func::new("Emph", |l| wrap(l, "Emph", Inline::Emph)),
    Func::new("Image", |l| {
        let a = Args::new(l, "Image");
        let c = a.req(1, "caption", peek_inlines_fuzzy)?;
        let src = a.req(2, "src", peek_text)?;
        let title = a.opt(3, "title", peek_text)?.unwrap_or_default();
        let attr = a.opt(4, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Inline::Image(attr, c, Target(src, title))).map(|_| 1)
    }),
    Func::new("LineBreak", |l| push_ud(l, Inline::LineBreak).map(|_| 1)),
    Func::new("Link", |l| {
        let a = Args::new(l, "Link");
        let c = a.req(1, "content", peek_inlines_fuzzy)?;
        let url = a.req(2, "target", peek_text)?;
        let title = a.opt(3, "title", peek_text)?.unwrap_or_default();
        let attr = a.opt(4, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Inline::Link(attr, c, Target(url, title))).map(|_| 1)
    }),
    Func::new("Math", |l| {
        let a = Args::new(l, "Math");
        let t = a.req(1, "mathtype", |l, i| peek_enum(l, i, MATH_TYPES))?;
        let s = a.req(2, "text", peek_text)?;
        push_ud(l, Inline::Math(t, s)).map(|_| 1)
    }),
    Func::new("Note", |l| {
        let b = Args::new(l, "Note").req(1, "content", peek_blocks_fuzzy)?;
        push_ud(l, Inline::Note(b)).map(|_| 1)
    }),
    Func::new("Quoted", |l| {
        let a = Args::new(l, "Quoted");
        let q = a.req(1, "quotetype", |l, i| peek_enum(l, i, QUOTE_TYPES))?;
        let c = a.req(2, "content", peek_inlines_fuzzy)?;
        push_ud(l, Inline::Quoted(q, c)).map(|_| 1)
    }),
    Func::new("RawInline", |l| {
        let a = Args::new(l, "RawInline");
        let f = a.req(1, "format", peek_text)?;
        let s = a.req(2, "text", peek_text)?;
        push_ud(l, Inline::RawInline(f, s)).map(|_| 1)
    }),
    Func::new("SmallCaps", |l| wrap(l, "SmallCaps", Inline::SmallCaps)),
    Func::new("SoftBreak", |l| push_ud(l, Inline::SoftBreak).map(|_| 1)),
    Func::new("Space", |l| push_ud(l, Inline::Space).map(|_| 1)),
    Func::new("Span", |l| {
        let a = Args::new(l, "Span");
        let c = a.req(1, "content", peek_inlines_fuzzy)?;
        let attr = a.opt(2, "attr", peek_attr)?.unwrap_or_default();
        push_ud(l, Inline::Span(attr, c)).map(|_| 1)
    }),
    Func::new("Str", |l| {
        let s = Args::new(l, "Str").req(1, "text", peek_text)?;
        push_ud(l, Inline::Str(s)).map(|_| 1)
    }),
    Func::new("Strikeout", |l| wrap(l, "Strikeout", Inline::Strikeout)),
    Func::new("Strong", |l| wrap(l, "Strong", Inline::Strong)),
    Func::new("Subscript", |l| wrap(l, "Subscript", Inline::Subscript)),
    Func::new("Superscript", |l| wrap(l, "Superscript", Inline::Superscript)),
    Func::new("Underline", |l| wrap(l, "Underline", Inline::Underline)),
];
