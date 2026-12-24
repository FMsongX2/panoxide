//! Thin wrapper around the Lua C API.
//!
//! Every Rust function callable from Lua has the type [`LuaFn`] and reports
//! errors as [`LuaError`]; the trampolines in this module turn them into Lua
//! errors after all Rust values have been dropped. Calls that may raise go
//! through `lua_pcall`, so a Lua error never unwinds through Rust frames.

use mlua_sys as ffi;
use panoxide_core::Error;
use std::ffi::{c_char, c_int, c_void, CStr, CString};

pub use ffi::{
    lua_CFunction, lua_Integer, lua_State, LUA_MULTRET, LUA_OK, LUA_REGISTRYINDEX, LUA_TBOOLEAN, LUA_TFUNCTION,
    LUA_TLIGHTUSERDATA, LUA_TNIL, LUA_TNONE, LUA_TNUMBER, LUA_TSTRING, LUA_TTABLE, LUA_TUSERDATA,
};

/// A Lua state. Copying it copies the pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Lua(pub *mut lua_State);

pub type LuaResult<T> = Result<T, LuaError>;
/// A function callable from Lua; returns the number of results left on the stack.
pub type LuaFn = fn(Lua) -> LuaResult<c_int>;

/// An error travelling between Rust and Lua.
#[derive(Debug)]
pub enum LuaError {
    /// Raised in Lua as a plain string (failed argument checks).
    Str(String),
    /// Raised in Lua as a `PandocError` object.
    Pandoc(Error),
    /// Any other Lua value.
    Value(Ref),
}

impl LuaError {
    /// The equivalent of hslua's `failLua`.
    pub fn msg(m: impl Into<String>) -> Self {
        LuaError::Pandoc(Error::Lua(m.into()))
    }

    /// Pushes the error value.
    pub fn push(self, l: Lua) {
        match self {
            LuaError::Str(s) => l.push_str(&s),
            LuaError::Pandoc(e) => crate::error::push_pandoc_error(l, e),
            LuaError::Value(r) => r.push(l),
        }
    }

    /// Converts to a panoxide error, using `tostring` for arbitrary values.
    pub fn into_error(self, l: Lua) -> Error {
        match self {
            LuaError::Str(s) => Error::Lua(s),
            LuaError::Pandoc(e) => e,
            LuaError::Value(r) => {
                r.push(l);
                l.pop_error()
            }
        }
    }
}

impl From<Error> for LuaError {
    fn from(e: Error) -> Self {
        LuaError::Pandoc(e)
    }
}

/// A value kept alive in the registry.
#[derive(Debug)]
pub struct Ref {
    main: Lua,
    id: c_int,
}

impl Ref {
    /// Pops the value on top of the stack into the registry.
    pub fn take(l: Lua) -> Ref {
        // SAFETY: the registry always holds the main thread at this index.
        unsafe {
            ffi::lua_rawgeti(l.0, LUA_REGISTRYINDEX, ffi::LUA_RIDX_MAINTHREAD as lua_Integer);
            let main = Lua(ffi::lua_tothread(l.0, -1));
            ffi::lua_pop(l.0, 1);
            Ref { main, id: ffi::luaL_ref(l.0, LUA_REGISTRYINDEX) }
        }
    }
    pub fn push(&self, l: Lua) {
        unsafe {
            ffi::lua_rawgeti(l.0, LUA_REGISTRYINDEX, self.id as lua_Integer);
        }
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        unsafe { ffi::luaL_unref(self.main.0, LUA_REGISTRYINDEX, self.id) }
    }
}

/// Stack index of the `i`-th element from the top, starting at 1.
pub const fn nth(i: c_int) -> c_int {
    -i
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

// SAFETY for the methods below: `self.0` is a live Lua state, and callers keep
// indices valid. Methods documented as raw do not invoke metamethods and can
// only raise on memory exhaustion.
#[allow(clippy::missing_safety_doc)]
impl Lua {
    pub fn top(self) -> c_int {
        unsafe { ffi::lua_gettop(self.0) }
    }
    pub fn set_top(self, i: c_int) {
        unsafe { ffi::lua_settop(self.0, i) }
    }
    pub fn pop(self, n: c_int) {
        unsafe { ffi::lua_pop(self.0, n) }
    }
    pub fn abs(self, i: c_int) -> c_int {
        unsafe { ffi::lua_absindex(self.0, i) }
    }
    pub fn check_stack(self, n: c_int) -> bool {
        unsafe { ffi::lua_checkstack(self.0, n) != 0 }
    }
    /// Makes sure `n` more values fit, or fails with a stack overflow error.
    pub fn need(self, n: c_int) -> LuaResult<()> {
        if self.check_stack(n) {
            Ok(())
        } else {
            Err(LuaError::msg("stack overflow"))
        }
    }
    /// Lua type code of the value at `i`.
    pub fn ty(self, i: c_int) -> c_int {
        unsafe { ffi::lua_type(self.0, i) }
    }
    pub fn type_name(self, t: c_int) -> &'static str {
        unsafe { CStr::from_ptr(ffi::lua_typename(self.0, t)).to_str().unwrap_or("?") }
    }
    pub fn is_none_or_nil(self, i: c_int) -> bool {
        self.ty(i) <= LUA_TNIL
    }
    pub fn is_integer(self, i: c_int) -> bool {
        unsafe { ffi::lua_isinteger(self.0, i) != 0 }
    }
    pub fn to_bool(self, i: c_int) -> bool {
        unsafe { ffi::lua_toboolean(self.0, i) != 0 }
    }
    pub fn to_integer(self, i: c_int) -> Option<i64> {
        let mut ok = 0;
        let n = unsafe { ffi::lua_tointegerx(self.0, i, &mut ok) };
        (ok != 0).then_some(n)
    }
    pub fn to_number(self, i: c_int) -> Option<f64> {
        let mut ok = 0;
        let n = unsafe { ffi::lua_tonumberx(self.0, i, &mut ok) };
        (ok != 0).then_some(n)
    }
    /// Bytes of a string or number (which is converted on a copy).
    pub fn to_bytes(self, i: c_int) -> Option<Vec<u8>> {
        unsafe {
            let copied = self.ty(i) != LUA_TSTRING;
            if copied {
                if !self.check_stack(1) {
                    return None;
                }
                ffi::lua_pushvalue(self.0, i);
            }
            let mut len = 0;
            let p = ffi::lua_tolstring(self.0, if copied { -1 } else { i }, &mut len);
            let r = (!p.is_null()).then(|| std::slice::from_raw_parts(p as *const u8, len).to_vec());
            if copied {
                self.pop(1);
            }
            r
        }
    }
    pub fn to_string_lossy(self, i: c_int) -> Option<String> {
        self.to_bytes(i).map(crate::peek::decode)
    }
    pub fn raw_len(self, i: c_int) -> usize {
        unsafe { ffi::lua_rawlen(self.0, i) }
    }
    pub fn raw_equal(self, a: c_int, b: c_int) -> bool {
        unsafe { ffi::lua_rawequal(self.0, a, b) != 0 }
    }

    pub fn push_nil(self) {
        unsafe { ffi::lua_pushnil(self.0) }
    }
    pub fn push_bool(self, b: bool) {
        unsafe { ffi::lua_pushboolean(self.0, b as c_int) }
    }
    pub fn push_int(self, n: i64) {
        unsafe { ffi::lua_pushinteger(self.0, n) }
    }
    pub fn push_num(self, n: f64) {
        unsafe { ffi::lua_pushnumber(self.0, n) }
    }
    pub fn push_bytes(self, b: &[u8]) {
        unsafe {
            ffi::lua_pushlstring(self.0, b.as_ptr() as *const c_char, b.len());
        }
    }
    pub fn push_str(self, s: &str) {
        self.push_bytes(s.as_bytes())
    }
    pub fn push_value(self, i: c_int) {
        unsafe { ffi::lua_pushvalue(self.0, i) }
    }
    /// The pointer is only stored, never followed, by Lua.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn push_light(self, p: *mut c_void) {
        unsafe { ffi::lua_pushlightuserdata(self.0, p) }
    }
    pub fn push_c(self, f: lua_CFunction, upvalues: c_int) {
        unsafe { ffi::lua_pushcclosure(self.0, f, upvalues) }
    }
    pub fn new_table(self, narr: usize, nrec: usize) {
        let cap = |n: usize| n.min(c_int::MAX as usize) as c_int;
        unsafe { ffi::lua_createtable(self.0, cap(narr), cap(nrec)) }
    }
    pub fn insert(self, i: c_int) {
        unsafe { ffi::lua_insert(self.0, i) }
    }
    pub fn remove(self, i: c_int) {
        unsafe { ffi::lua_remove(self.0, i) }
    }
    pub fn replace(self, i: c_int) {
        unsafe { ffi::lua_replace(self.0, i) }
    }

    /// Raw: replaces the key on top with its value in the table at `i`.
    pub fn raw_get(self, i: c_int) -> c_int {
        unsafe { ffi::lua_rawget(self.0, i) }
    }
    /// Raw: `t[k] = v` with value on top and key below it.
    pub fn raw_set(self, i: c_int) {
        unsafe { ffi::lua_rawset(self.0, i) }
    }
    pub fn raw_geti(self, i: c_int, n: i64) -> c_int {
        unsafe { ffi::lua_rawgeti(self.0, i, n) }
    }
    pub fn raw_seti(self, i: c_int, n: i64) {
        unsafe { ffi::lua_rawseti(self.0, i, n) }
    }
    /// Raw field access with a string key.
    pub fn raw_field(self, i: c_int, k: &str) -> c_int {
        let i = self.abs(i);
        self.push_str(k);
        self.raw_get(i)
    }
    /// Raw: sets a string-keyed field to the value on top and pops it.
    pub fn raw_set_field(self, i: c_int, k: &str) {
        let i = self.abs(i);
        self.push_str(k);
        self.insert(-2);
        self.raw_set(i)
    }
    /// Raw traversal step, see `lua_next`. The key on top must come from this table.
    pub fn next(self, i: c_int) -> bool {
        unsafe { ffi::lua_next(self.0, i) != 0 }
    }
    pub fn get_metatable(self, i: c_int) -> bool {
        unsafe { ffi::lua_getmetatable(self.0, i) != 0 }
    }
    pub fn set_metatable(self, i: c_int) {
        unsafe {
            ffi::lua_setmetatable(self.0, i);
        }
    }
    /// Pushes a field of the metatable and returns its type; pushes nothing for nil.
    pub fn get_metafield(self, i: c_int, name: &CStr) -> c_int {
        unsafe { ffi::luaL_getmetafield(self.0, i, name.as_ptr()) }
    }
    /// Pushes the registered metatable `name`, creating it if needed.
    pub fn new_metatable(self, name: &CStr) -> bool {
        unsafe { ffi::luaL_newmetatable(self.0, name.as_ptr()) != 0 }
    }
    pub fn user_value(self, i: c_int) -> c_int {
        unsafe { ffi::lua_getiuservalue(self.0, i, 1) }
    }

    // ------------------------------------------------------------ protected access

    /// `t[k]` with metamethods; the field replaces nothing and is pushed.
    pub fn get_field(self, i: c_int, k: &str) -> LuaResult<c_int> {
        let i = self.abs(i);
        self.need(4)?;
        unsafe extern "C-unwind" fn get(l: *mut lua_State) -> c_int {
            ffi::lua_gettable(l, 1);
            1
        }
        self.push_c(get, 0);
        self.push_value(i);
        self.push_str(k);
        self.pcall(2, 1)?;
        Ok(self.ty(-1))
    }
    /// `t[k] = v` with metamethods, popping the value on top.
    pub fn set_field(self, i: c_int, k: &str) -> LuaResult<()> {
        let i = self.abs(i);
        self.need(4)?;
        unsafe extern "C-unwind" fn set(l: *mut lua_State) -> c_int {
            ffi::lua_settable(l, 1);
            0
        }
        self.push_c(set, 0);
        self.push_value(i);
        self.push_str(k);
        self.push_value(-4);
        self.pcall(3, 0)?;
        self.pop(1);
        Ok(())
    }
    /// `t[k] = v` with metamethods for the key and value on top, popping both.
    pub fn set_table(self, i: c_int) -> LuaResult<()> {
        let i = self.abs(i);
        self.need(4)?;
        unsafe extern "C-unwind" fn set(l: *mut lua_State) -> c_int {
            ffi::lua_settable(l, 1);
            0
        }
        self.push_c(set, 0);
        self.insert(-3);
        self.push_value(i);
        self.insert(-3);
        self.pcall(3, 0)
    }
    /// Raw access to a global variable.
    pub fn global(self, k: &str) -> c_int {
        unsafe {
            ffi::lua_pushglobaltable(self.0);
        }
        let t = self.raw_field(-1, k);
        self.remove(-2);
        t
    }
    /// Pushes a global variable, respecting a metatable of the global table.
    pub fn get_global(self, k: &str) -> LuaResult<c_int> {
        unsafe {
            ffi::lua_pushglobaltable(self.0);
        }
        self.get_field(-1, k)?;
        self.remove(-2);
        Ok(self.ty(-1))
    }
    /// Sets a global to the value on top and pops it.
    pub fn set_global(self, k: &str) {
        unsafe {
            ffi::lua_pushglobaltable(self.0);
        }
        self.insert(-2);
        self.raw_set_field(-2, k);
        self.pop(1);
    }

    /// Pops the error value on top of the stack and converts it.
    pub fn pop_error(self) -> Error {
        if let Some(e) = crate::error::to_pandoc_error(self, -1) {
            self.pop(1);
            return e;
        }
        let m = self.tostring(-1);
        self.pop(1);
        Error::Lua(m)
    }

    /// `tostring(v)`; does not raise.
    pub fn tostring(self, i: c_int) -> String {
        if self.ty(i) == LUA_TSTRING {
            return self.to_string_lossy(i).unwrap_or_default();
        }
        unsafe extern "C-unwind" fn ts(l: *mut lua_State) -> c_int {
            ffi::luaL_tolstring(l, 1, std::ptr::null_mut());
            1
        }
        let i = self.abs(i);
        if !self.check_stack(3) {
            return String::new();
        }
        self.push_c(ts, 0);
        self.push_value(i);
        let st = unsafe { ffi::lua_pcall(self.0, 1, 1, 0) };
        let s = if st == LUA_OK {
            self.to_string_lossy(-1).unwrap_or_default()
        } else {
            "An error occurred, but the error object could not be retrieved.".into()
        };
        self.pop(1);
        s
    }

    /// Calls the function below its `nargs` arguments.
    pub fn pcall(self, nargs: c_int, nres: c_int) -> LuaResult<()> {
        let st = unsafe { ffi::lua_pcall(self.0, nargs, nres, 0) };
        if st == LUA_OK {
            Ok(())
        } else {
            Err(LuaError::Pandoc(self.pop_error()))
        }
    }

    /// Like [`Lua::pcall`], keeping the raised value as it is.
    pub fn pcall_value(self, nargs: c_int, nres: c_int) -> LuaResult<()> {
        let st = unsafe { ffi::lua_pcall(self.0, nargs, nres, 0) };
        if st == LUA_OK {
            Ok(())
        } else {
            Err(LuaError::Value(Ref::take(self)))
        }
    }

    /// Like [`Lua::pcall`], with a stack traceback appended to the message.
    pub fn call_trace(self, nargs: c_int, nres: c_int) -> LuaResult<()> {
        let base = self.top() - nargs;
        self.need(1)?;
        self.push_c(msg_handler, 0);
        self.insert(base);
        let st = unsafe { ffi::lua_pcall(self.0, nargs, nres, base) };
        self.remove(base);
        if st == LUA_OK {
            Ok(())
        } else {
            Err(LuaError::Pandoc(self.pop_error()))
        }
    }

    /// Compiles a chunk and leaves the function on the stack.
    pub fn load(self, code: &[u8], chunk: &str) -> LuaResult<()> {
        let name = cstring(chunk);
        let st = unsafe {
            ffi::luaL_loadbufferx(
                self.0,
                code.as_ptr() as *const c_char,
                code.len(),
                name.as_ptr(),
                std::ptr::null(),
            )
        };
        if st == LUA_OK {
            Ok(())
        } else {
            Err(LuaError::Pandoc(self.pop_error()))
        }
    }

    /// Compiles a file; `None` reads standard input.
    pub fn load_file(self, path: Option<&str>) -> LuaResult<()> {
        let name = path.map(cstring);
        let p = name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr());
        let st = unsafe { ffi::luaL_loadfilex(self.0, p, std::ptr::null()) };
        if st == LUA_OK {
            Ok(())
        } else {
            Err(LuaError::Pandoc(self.pop_error()))
        }
    }

    /// Pushes a documented function.
    pub fn push_func(self, f: &'static crate::func::Func) {
        self.push_light(f as *const crate::func::Func as *mut c_void);
        self.push_c(call_func, 1);
    }

    /// Pushes a plain Rust function.
    pub fn push_fn(self, f: LuaFn) {
        // A function pointer fits a light userdata on every supported platform.
        self.push_light(f as *const () as *mut c_void);
        self.push_c(call_fn, 1);
    }
}

impl Lua {
    /// Whether the value at `i` is the same function as `f` pushed with [`Lua::push_func`].
    pub fn as_func(self, i: c_int) -> Option<&'static crate::func::Func> {
        // SAFETY: closures of `call_func` have a pointer to a static `Func` as their upvalue.
        unsafe {
            let c = ffi::lua_tocfunction(self.0, i)?;
            if c as usize != call_func as *const () as usize || ffi::lua_getupvalue(self.0, i, 1).is_null() {
                return None;
            }
            let p = ffi::lua_touserdata(self.0, -1) as *const crate::func::Func;
            self.pop(1);
            p.as_ref()
        }
    }
}

/// Ends a trampoline: returns the result count or raises the error.
///
/// # Safety
/// Must be the last call of an `extern` function without live destructors.
pub unsafe fn finish(l: *mut lua_State, r: LuaResult<c_int>) -> c_int {
    match r {
        Ok(n) => n,
        Err(e) => {
            ffi::lua_checkstack(l, 8);
            e.push(Lua(l));
            ffi::lua_error(l)
        }
    }
}

pub(crate) unsafe extern "C-unwind" fn call_func(l: *mut lua_State) -> c_int {
    let f = ffi::lua_touserdata(l, ffi::lua_upvalueindex(1)) as *const crate::func::Func;
    let r = ((*f).call)(Lua(l));
    finish(l, r)
}

unsafe extern "C-unwind" fn call_fn(l: *mut lua_State) -> c_int {
    let p = ffi::lua_touserdata(l, ffi::lua_upvalueindex(1));
    let f = std::mem::transmute::<*mut c_void, LuaFn>(p);
    let r = f(Lua(l));
    finish(l, r)
}

unsafe extern "C-unwind" fn msg_handler(l: *mut lua_State) -> c_int {
    let msg = ffi::luaL_tolstring(l, 1, std::ptr::null_mut());
    ffi::luaL_traceback(l, l, msg, 2);
    1
}
