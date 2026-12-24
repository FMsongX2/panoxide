//! Rust values as Lua userdata with properties, methods and aliases.
//!
//! Ported from hslua-objectorientation 2.5.0 (HsLua.ObjectOrientation.Generic,
//! HsLua.ObjectOrientation.ListType) and hslua-marshalling 2.3.2
//! (HsLua.Marshalling.Userdata). Copyright © 2021-2026 Albert Krewinkel;
//! © 2007–2012 Gracjan Polak; © 2012–2016 Ömer Sinan Ağacan.
//! License: MIT, see licenses/hslua.txt.
//!
//! Property values are computed once and cached in the userdata's user value;
//! mutations go to the cache and are merged when the object is read back.

use crate::func::Func;
use crate::lua::*;
use crate::peek::*;
use mlua_sys as ffi;
use std::ffi::{c_int, c_void, CStr};

extern "C-unwind" {
    fn hslua_udindex(l: *mut lua_State) -> c_int;
    fn hslua_udnewindex(l: *mut lua_State) -> c_int;
    fn hslua_udsetter(l: *mut lua_State) -> c_int;
    fn hslua_udreadonly(l: *mut lua_State) -> c_int;
}

// ---------------------------------------------------------------- boxed values

/// Pushes a full userdata owning `x`; the caller sets a metatable with [`set_gc`].
pub fn push_boxed<T: 'static>(l: Lua, x: T, uservalues: c_int) {
    let b = Box::into_raw(Box::new(x));
    // SAFETY: the block holds exactly one pointer, freed by `gc::<T>`.
    unsafe {
        let p = ffi::lua_newuserdatauv(l.0, std::mem::size_of::<*mut T>(), uservalues) as *mut *mut T;
        *p = b;
    }
}

unsafe extern "C-unwind" fn gc<T: 'static>(l: *mut lua_State) -> c_int {
    let p = ffi::lua_touserdata(l, 1) as *mut *mut T;
    if !p.is_null() && !(*p).is_null() {
        drop(Box::from_raw(*p));
        *p = std::ptr::null_mut();
    }
    0
}

/// Sets `__gc` in the metatable on top of the stack.
pub fn set_gc<T: 'static>(l: Lua) {
    l.push_c(gc::<T>, 0);
    l.raw_set_field(-2, "__gc");
}

/// The boxed value at `i` if its metatable is the one registered as `name`.
pub fn to_boxed<'a, T: 'static>(l: Lua, i: c_int, name: &CStr) -> Option<&'a mut T> {
    // SAFETY: metatable names are unique per type, so the block holds a `*mut T`.
    // The reference stays valid while the userdata is reachable from the stack.
    unsafe {
        if !l.check_stack(4) || l.ty(i) != LUA_TUSERDATA {
            return None;
        }
        let p = ffi::luaL_testudata(l.0, i, name.as_ptr()) as *mut *mut T;
        if p.is_null() {
            None
        } else {
            (*p).as_mut()
        }
    }
}

// ---------------------------------------------------------------- typed objects

/// How to read and write one property.
pub struct Prop<T> {
    pub name: &'static str,
    /// Pushes the value and returns 1, or returns 0 if this object lacks the property.
    pub get: fn(Lua, &T) -> LuaResult<c_int>,
    /// Reads the new value at the index and returns the updated object.
    pub set: Option<Setter<T>>,
}

/// Returns a changed copy of an object with the value at a stack index assigned to a property.
pub type Setter<T> = fn(Lua, c_int, T) -> LuaResult<T>;

/// Description of a userdata type.
pub struct UdType<T: 'static> {
    pub name: &'static CStr,
    pub operations: Vec<Func>,
    /// Sorted by name.
    pub properties: Vec<Prop<T>>,
    /// Sorted by name.
    pub methods: Vec<Func>,
    pub aliases: Vec<(&'static str, &'static [&'static str])>,
}

impl<T: 'static> UdType<T> {
    pub fn new(name: &'static CStr) -> Self {
        UdType { name, operations: vec![], properties: vec![], methods: vec![], aliases: vec![] }
    }
    pub fn op(mut self, name: &'static str, f: LuaFn) -> Self {
        self.operations.push(Func::new(name, f));
        self
    }
    pub fn method(mut self, name: &'static str, f: LuaFn) -> Self {
        self.methods.push(Func::new(name, f));
        self.methods.sort_by_key(|m| m.name);
        self
    }
    pub fn prop(
        mut self,
        name: &'static str,
        get: fn(Lua, &T) -> LuaResult<c_int>,
        set: fn(Lua, c_int, T) -> LuaResult<T>,
    ) -> Self {
        self.properties.push(Prop { name, get, set: Some(set) });
        self.properties.sort_by_key(|p| p.name);
        self
    }
    pub fn readonly(mut self, name: &'static str, get: fn(Lua, &T) -> LuaResult<c_int>) -> Self {
        self.properties.push(Prop { name, get, set: None });
        self.properties.sort_by_key(|p| p.name);
        self
    }
    pub fn alias(mut self, name: &'static str, path: &'static [&'static str]) -> Self {
        self.aliases.push((name, path));
        self
    }
    /// The `identifier`, `classes` and `attributes` aliases of types with an `attr`.
    pub fn attr_aliases(self) -> Self {
        self.alias("identifier", &["attr", "identifier"])
            .alias("classes", &["attr", "classes"])
            .alias("attributes", &["attr", "attributes"])
    }
}

/// A Rust type that can live in a userdata.
pub trait UserData: Clone + 'static {
    fn ty() -> &'static UdType<Self>;
}

/// The error for setting a property the object does not have.
pub fn unavailable<T>(name: &str) -> LuaResult<T> {
    Err(LuaError::msg(format!("Trying to set unavailable property {name}.")))
}

unsafe extern "C-unwind" fn getter<T: UserData>(l: *mut lua_State) -> c_int {
    let p = ffi::lua_touserdata(l, ffi::lua_upvalueindex(1)) as *const Prop<T>;
    let l_ = Lua(l);
    let r = with_ud::<T, _>(l_, 1, |x| ((*p).get)(l_, x));
    finish(l, r)
}

unsafe extern "C-unwind" fn pairs<T: UserData>(l: *mut lua_State) -> c_int {
    let r = (|| {
        let l = Lua(l);
        let x = force(peek_ud::<T>(l, 1))?;
        l.push_c(pairs_next::<T>, 0);
        push_boxed(l, (x, 0usize), 0);
        l.new_table(0, 1);
        set_gc::<(T, usize)>(l);
        l.set_metatable(-2);
        l.push_nil();
        Ok(3)
    })();
    finish(l, r)
}

unsafe extern "C-unwind" fn pairs_next<T: UserData>(l: *mut lua_State) -> c_int {
    let r = (|| {
        let p = ffi::lua_touserdata(l, 1) as *mut *mut (T, usize);
        let l = Lua(l);
        if p.is_null() || (*p).is_null() {
            return Err(LuaError::msg("Error in iterator: could not retrieve iterator state."));
        }
        let (x, n) = &mut **p;
        let ty = T::ty();
        while *n < ty.properties.len() {
            let prop = &ty.properties[*n];
            *n += 1;
            l.push_str(prop.name);
            if (prop.get)(l, x)? > 0 {
                return Ok(2);
            }
            l.pop(1);
        }
        if let Some(m) = ty.methods.get(*n - ty.properties.len()) {
            *n += 1;
            l.push_str(m.name);
            l.push_func(m);
            return Ok(2);
        }
        l.push_nil();
        Ok(1)
    })();
    finish(l, r)
}

/// Pushes the metatable of `T`.
pub fn push_metatable<T: UserData>(l: Lua) {
    let ty = T::ty();
    if !l.new_metatable(ty.name) {
        return;
    }
    set_gc::<T>(l);
    l.push_c(hslua_udindex, 0);
    l.raw_set_field(-2, "__index");
    l.push_c(hslua_udnewindex, 0);
    l.raw_set_field(-2, "__newindex");
    l.push_c(pairs::<T>, 0);
    l.raw_set_field(-2, "__pairs");
    l.push_bool(true);
    l.raw_set_field(-2, "__metatable");
    for op in &ty.operations {
        l.push_func(op);
        l.raw_set_field(-2, op.name);
    }
    l.new_table(0, ty.properties.len());
    for p in &ty.properties {
        l.push_light(p as *const Prop<T> as *mut c_void);
        l.push_c(getter::<T>, 1);
        l.raw_set_field(-2, p.name);
    }
    l.raw_set_field(-2, "getters");
    l.new_table(0, ty.properties.len());
    for p in &ty.properties {
        l.push_c(if p.set.is_some() { hslua_udsetter } else { hslua_udreadonly }, 0);
        l.raw_set_field(-2, p.name);
    }
    l.raw_set_field(-2, "setters");
    l.new_table(0, ty.methods.len());
    for m in &ty.methods {
        l.push_func(m);
        l.raw_set_field(-2, m.name);
    }
    l.raw_set_field(-2, "methods");
    l.new_table(0, ty.aliases.len());
    for (name, path) in &ty.aliases {
        l.new_table(path.len(), 0);
        for (n, part) in path.iter().enumerate() {
            l.push_str(part);
            l.raw_seti(-2, n as i64 + 1);
        }
        l.raw_set_field(-2, name);
    }
    l.raw_set_field(-2, "aliases");
}

pub fn push_ud<T: UserData>(l: Lua, x: T) -> LuaResult<()> {
    l.need(8)?;
    push_boxed(l, x, 1);
    push_metatable::<T>(l);
    l.set_metatable(-2);
    Ok(())
}

/// Applies the cached property values at the top of the stack to `x`.
fn apply_cache<T: UserData>(l: Lua, mut x: T) -> Peek<T> {
    let ty = T::ty();
    let cache = l.top();
    l.push_nil();
    while l.next(cache) {
        if l.ty(-2) == LUA_TSTRING {
            let key = l.to_string_lossy(-2).unwrap_or_default();
            if let Ok(n) = ty.properties.binary_search_by_key(&key.as_str(), |p| p.name) {
                if let Some(set) = ty.properties[n].set {
                    match set(l, l.top(), x) {
                        Ok(y) => x = y,
                        Err(e) => {
                            l.set_top(cache);
                            return Err(PeekError::Raise(e));
                        }
                    }
                }
            }
        }
        l.pop(1);
    }
    Ok(x)
}

/// Reads the object at `i`, including modifications made in Lua.
pub fn peek_ud<T: UserData>(l: Lua, i: c_int) -> Peek<T> {
    let Some(x) = to_boxed::<T>(l, i, T::ty().name) else {
        return mismatch(l, &T::ty().name.to_string_lossy(), i);
    };
    l.need(8)?;
    let has_cache = l.user_value(i) == LUA_TTABLE;
    let r = if has_cache { apply_cache(l, x.clone()) } else { Ok(x.clone()) };
    l.pop(1);
    r
}

/// Calls `f` with the object at `i`, copying it only if it was modified or cached.
pub fn with_ud<T: UserData, R>(l: Lua, i: c_int, f: impl FnOnce(&T) -> LuaResult<R>) -> LuaResult<R> {
    let i = l.abs(i);
    let Some(x) = to_boxed::<T>(l, i, T::ty().name) else {
        return Err(force(mismatch::<()>(l, &T::ty().name.to_string_lossy(), i)).unwrap_err());
    };
    l.need(8)?;
    let cached = l.user_value(i) == LUA_TTABLE;
    let y = if cached { Some(force(apply_cache(l, x.clone()))?) } else { None };
    l.pop(1);
    f(y.as_ref().unwrap_or(x))
}

/// `__eq`: both operands must be readable as `T` and equal.
pub fn eq_op<T: PartialEq>(l: Lua, peek: impl Fn(Lua, c_int) -> Peek<T>) -> LuaResult<c_int> {
    let a = force(optional(peek(l, 1)))?;
    let b = force(optional(peek(l, 2)))?;
    l.push_bool(a.is_some() && a == b);
    Ok(1)
}

type IterState<T> = (std::vec::IntoIter<T>, fn(Lua, T) -> LuaResult<c_int>);

unsafe extern "C-unwind" fn iterator_next<T: 'static>(l: *mut lua_State) -> c_int {
    let r = (|| {
        // SAFETY: the upvalue is the state pushed by `push_iterator` for the same `T`.
        let p = ffi::lua_touserdata(l, ffi::lua_upvalueindex(1)) as *mut *mut IterState<T>;
        if p.is_null() || (*p).is_null() {
            return Err(LuaError::msg("Error in iterator: could not retrieve iterator state."));
        }
        let (items, f) = &mut **p;
        match items.next() {
            Some(x) => f(Lua(l), x),
            None => {
                ffi::lua_pushnil(l);
                Ok(1)
            }
        }
    })();
    finish(l, r)
}

/// Pushes an iterator triple for a generic `for`; `f` pushes the values of one step.
pub fn push_iterator<T: 'static>(l: Lua, items: Vec<T>, f: fn(Lua, T) -> LuaResult<c_int>) -> LuaResult<c_int> {
    push_boxed::<IterState<T>>(l, (items.into_iter(), f), 0);
    l.new_table(0, 1);
    set_gc::<IterState<T>>(l);
    l.set_metatable(-2);
    l.push_c(iterator_next::<T>, 1);
    l.push_nil();
    l.push_nil();
    Ok(3)
}
