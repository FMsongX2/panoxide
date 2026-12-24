//! State shared by all functions of one Lua interpreter, and the converter
//! functions supplied by the program that embeds it.

use crate::lua::*;
use mlua_sys as ffi;
use panoxide_core::ast::{Inline, Pandoc};
use panoxide_core::{Env, Input, Output, ReaderOptions, Result, WriterOptions};
use std::cell::{RefCell, RefMut};
use std::sync::OnceLock;

/// Structured data that is shown to Lua as plain tables.
#[derive(Debug, Clone)]
pub enum Data {
    Text(String),
    Int(i64),
    Bool(bool),
    Inlines(Vec<Inline>),
    List(Vec<Data>),
    Table(Vec<(String, Data)>),
}

/// Retrieves a resource: contents and MIME type.
pub type Fetch = fn(&str, &mut Env) -> Result<(Vec<u8>, Option<String>)>;

/// Converter functions that live outside this crate.
pub struct Host {
    /// Parses input with the reader named by `ReaderOptions::format`.
    pub read: fn(&Input, &ReaderOptions, &mut Env) -> Result<Pandoc>,
    /// Renders with the writer named by `WriterOptions::format`.
    pub write: fn(&Pandoc, &WriterOptions, &mut Env) -> Result<Output>,
    pub citeproc: fn(&mut Pandoc, &mut Env) -> Result<()>,
    /// References cited in a document.
    pub references: fn(&Pandoc, &mut Env) -> Result<Vec<Data>>,
    /// Runs a JSON filter: path, arguments, document.
    pub json_filter: fn(&str, &[String], &Pandoc, &ReaderOptions, &mut Env) -> Result<Pandoc>,
    /// Retrieves a resource: contents and MIME type.
    pub fetch: Fetch,
    /// Loads all images of a document into the media bag.
    pub fill_media: fn(Pandoc, &mut Env) -> Result<Pandoc>,
    pub format_from_paths: fn(&[String]) -> Option<String>,
    /// Parses command-line arguments to the JSON form of the options.
    pub parse_options: fn(&[String]) -> Result<serde_json::Value>,
    /// The JSON form of a log message; the flag tells warnings from information.
    pub message_json: fn(&str, bool) -> String,
    pub default_options: fn() -> serde_json::Value,
}

static HOST: OnceLock<Host> = OnceLock::new();

/// Registers the converter functions; must be called once before using Lua.
pub fn set_host(h: Host) {
    let _ = HOST.set(h);
}

pub fn host() -> LuaResult<&'static Host> {
    HOST.get().ok_or_else(|| LuaError::msg("panoxide-lua: no host registered"))
}

/// Per-interpreter state.
pub struct Ctx {
    env: RefCell<Env>,
    pub reader_options: ReaderOptions,
    /// Output format name, the global `FORMAT`.
    pub format: Option<String>,
}

impl Ctx {
    pub fn new(env: Env, reader_options: ReaderOptions, format: Option<String>) -> Ctx {
        Ctx { env: RefCell::new(env), reader_options, format }
    }
    /// Exchanges the environment with `env`.
    pub fn swap_env(&self, env: &mut Env) {
        std::mem::swap(&mut *self.env.borrow_mut(), env);
    }
}

/// Stores the context pointer in the state's extra space, from where new
/// coroutines inherit it.
pub fn attach(l: Lua, c: &Ctx) {
    // SAFETY: the extra space is one pointer wide (LUA_EXTRASPACE).
    unsafe { *(ffi::lua_getextraspace(l.0) as *mut *const Ctx) = c }
}

/// The context of the running interpreter.
pub fn ctx<'a>(l: Lua) -> &'a Ctx {
    // SAFETY: `attach` runs before any Lua code and the context outlives the state.
    unsafe { &**(ffi::lua_getextraspace(l.0) as *mut *const Ctx) }
}

/// The conversion environment. Must not be held while calling into Lua.
pub fn env<'a>(l: Lua) -> RefMut<'a, Env> {
    ctx(l).env.borrow_mut()
}

/// Runs a host function with the environment moved out, so that nested Lua
/// interpreters and callbacks may borrow it again.
pub fn with_env<T>(l: Lua, f: impl FnOnce(&mut Env) -> Result<T>) -> LuaResult<T> {
    let mut e = std::mem::take(&mut *env(l));
    let r = f(&mut e);
    *env(l) = e;
    r.map_err(LuaError::Pandoc)
}
