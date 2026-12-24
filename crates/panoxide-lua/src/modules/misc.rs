//! `pandoc.cli`, `pandoc.image`, `pandoc.json` and `pandoc.log`

use super::push_functions;
use crate::ctx::{env, host};
use crate::func::{Args, Func};
use crate::json::{encode, peek_json_value, push_json_value, Json};
use crate::lua::*;
use crate::options::peek_writer_options;
use crate::peek::*;
use crate::push::*;
use crate::types::*;
use crate::userdata::*;
use mlua_sys as ffi;
use panoxide_core::ast::*;
use panoxide_core::image::{image_size, image_type, ImageType};

// ---------------------------------------------------------------- pandoc.cli

static CLI: &[Func] =
    &[
        Func::new("parse_options", |l| {
            let args = Args::new(l, "parse_options").req(1, "args", |l, i| peek_list(l, i, peek_text))?;
            let v = (host()?.parse_options)(&args)?;
            // Unlike the defaults, these contain proper lists.
            push_decoded(l, &v.into()).map(|_| 1)
        }),
        Func::new("repl", |l| {
            let env = Args::new(l, "repl").opt(1, "env", |l, i| {
                if l.ty(i) == LUA_TTABLE {
                    Ok(i)
                } else {
                    mismatch(l, "table", i)
                }
            })?;
            crate::engine::repl(l, env)
        }),
    ];

pub fn push_cli(l: Lua) -> LuaResult<()> {
    push_functions(l, CLI);
    push_json_value(l, &(host()?.default_options)().into())?;
    l.raw_set_field(-2, "default_options");
    Ok(())
}

// ---------------------------------------------------------------- pandoc.image

static IMAGE: &[Func] = &[
    Func::new("format", |l| {
        let b = Args::new(l, "format").req(1, "image", peek_bytes)?;
        match image_type(&b) {
            Some(t) => l.push_str(match t {
                ImageType::Png => "png",
                ImageType::Gif => "gif",
                ImageType::Tiff => "tiff",
                ImageType::Jpeg => "jpeg",
                ImageType::Pdf => "pdf",
                ImageType::Svg => "svg",
                ImageType::Eps => "eps",
                ImageType::Emf => "emf",
                ImageType::Webp => "webp",
            }),
            None => l.push_nil(),
        }
        Ok(1)
    }),
    Func::new("size", |l| {
        let a = Args::new(l, "size");
        let b = a.req(1, "image", peek_bytes)?;
        let opts = a.opt(2, "opts", peek_writer_options)?;
        let dpi = opts.map_or(96, |o| i64::from(o.opts.dpi));
        let s = image_size(&b, dpi).map_err(LuaError::msg)?;
        l.new_table(0, 4);
        for (k, v) in [("width", s.width), ("height", s.height), ("dpi_horz", s.dpi_x), ("dpi_vert", s.dpi_y)] {
            l.push_int(v);
            l.raw_set_field(-2, k);
        }
        Ok(1)
    }),
];

pub fn push_image(l: Lua) -> LuaResult<()> {
    push_functions(l, IMAGE);
    Ok(())
}

// ---------------------------------------------------------------- pandoc.json

static JSON: &[Func] = &[
    Func::new("decode", |l| {
        let a = Args::new(l, "decode");
        let s = a.req(1, "str", peek_bytes)?;
        let types = a.opt(2, "pandoc_types", peek_bool)?.unwrap_or(true);
        let text = decode(s);
        if types {
            if let Ok(x) = serde_json::from_str::<Inline>(&text) {
                return push_ud(l, x).map(|_| 1);
            }
            if let Ok(x) = serde_json::from_str::<Block>(&text) {
                return push_ud(l, x).map(|_| 1);
            }
            if let Ok(x) = Pandoc::from_json(&text) {
                return push_ud(l, Pandoc::new(x.meta, x.blocks)).map(|_| 1);
            }
            if let Ok(x) = serde_json::from_str::<Vec<Inline>>(&text) {
                return push_inlines(l, &x).map(|_| 1);
            }
            if let Ok(x) = serde_json::from_str::<Vec<Block>>(&text) {
                return push_blocks(l, &x).map(|_| 1);
            }
        }
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => push_decoded(l, &v.into())?,
            Err(_) => l.push_nil(),
        }
        Ok(1)
    }),
    Func::new("encode", |l| {
        let v = Args::new(l, "encode").req(1, "object", peek_json_value)?;
        let mut s = String::new();
        encode(&v, &mut s);
        l.push_str(&s);
        Ok(1)
    }),
];

/// Like [`push_json_value`], with arrays as `List`s.
fn push_decoded(l: Lua, v: &Json) -> LuaResult<()> {
    match v {
        Json::Array(a) => push_list(l, a, push_decoded),
        Json::Object(o) => push_map(l, o, push_decoded),
        v => push_json_value(l, v),
    }
}

pub fn push_json(l: Lua) -> LuaResult<()> {
    push_functions(l, JSON);
    l.push_light(std::ptr::null_mut());
    l.raw_set_field(-2, "null");
    Ok(())
}

// ---------------------------------------------------------------- pandoc.log

/// A recorded message.
#[derive(Clone, PartialEq)]
pub struct LogMessage {
    text: String,
    is_warning: bool,
}

/// Warnings and informational messages in the order they were reported.
pub fn messages(warnings: &[String], infos: &[(usize, String)]) -> Vec<LogMessage> {
    let info = |i: &(usize, String)| LogMessage { text: i.1.clone(), is_warning: false };
    let mut out = Vec::with_capacity(warnings.len() + infos.len());
    let mut infos = infos.iter().peekable();
    for (n, w) in warnings.iter().enumerate() {
        while let Some(i) = infos.next_if(|i| i.0 <= n) {
            out.push(info(i));
        }
        out.push(LogMessage { text: w.clone(), is_warning: true });
    }
    out.extend(infos.map(info));
    out
}

impl UserData for LogMessage {
    fn ty() -> &'static UdType<LogMessage> {
        static T: std::sync::LazyLock<UdType<LogMessage>> = std::sync::LazyLock::new(|| {
            UdType::<LogMessage>::new(c"LogMessage").op("__eq", |l| eq_op(l, peek_ud::<LogMessage>)).op(
                "__tojson",
                |l| {
                    let m = Args::new(l, "").req(1, "msg", peek_ud::<LogMessage>)?;
                    l.push_str(&(host()?.message_json)(&m.text, m.is_warning));
                    Ok(1)
                },
            )
        });
        &T
    }
}

/// `script.lua line 3 column 1` for the Lua code calling the current function.
fn position(l: Lua) -> String {
    // SAFETY: `ar` is initialized by `lua_getstack` before it is read.
    unsafe {
        let mut ar: ffi::lua_Debug = std::mem::zeroed();
        if ffi::lua_getstack(l.0, 1, &mut ar) == 0 || ffi::lua_getinfo(l.0, c"Sl".as_ptr(), &mut ar) == 0 {
            return String::new();
        }
        let src = std::ffi::CStr::from_ptr(ar.short_src.as_ptr()).to_string_lossy().into_owned();
        format!(" at {src} line {} column 1", ar.currentline)
    }
}

static LOG: &[Func] = &[
    Func::new("info", |l| {
        let m = Args::new(l, "info").req(1, "message", peek_text)?;
        let m = format!("Scripting info{}: {m}", position(l));
        env(l).info(m);
        Ok(0)
    }),
    Func::new("silence", |l| {
        Args::new(l, "silence").req(1, "fn", |l, i| {
            if l.ty(i) == LUA_TFUNCTION {
                Ok(())
            } else {
                mismatch(l, "function", i)
            }
        })?;
        let saved = {
            let mut e = env(l);
            (std::mem::take(&mut e.warnings), std::mem::take(&mut e.infos))
        };
        let nargs = l.top() - 1;
        let r = l.pcall_value(nargs, LUA_MULTRET);
        let (warnings, infos) = {
            let mut e = env(l);
            (std::mem::replace(&mut e.warnings, saved.0), std::mem::replace(&mut e.infos, saved.1))
        };
        r?;
        push_list(l, &messages(&warnings, &infos), |l, m| push_ud(l, m.clone()))?;
        l.insert(1);
        Ok(l.top())
    }),
    Func::new("warn", |l| {
        let m = Args::new(l, "warn").req(1, "message", peek_text)?;
        let m = format!("Scripting warning{}: {m}", position(l));
        env(l).warn(m);
        Ok(0)
    }),
];

pub fn push_log(l: Lua) -> LuaResult<()> {
    push_functions(l, LOG);
    Ok(())
}
