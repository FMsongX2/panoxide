//! `Attr` and `AttributeList`.

use super::*;
use crate::func::Args;
use crate::push::*;
use crate::show::Show;
use crate::userdata::*;
use std::sync::LazyLock;

/// Key-value pairs; a type of its own because Lua modifies it in place.
#[derive(Clone, PartialEq, Debug)]
pub struct AttrList(pub Vec<(String, String)>);

impl UserData for Attr {
    fn ty() -> &'static UdType<Attr> {
        static T: LazyLock<UdType<Attr>> = LazyLock::new(|| {
            UdType::<Attr>::new(c"Attr")
                .op("__eq", |l| eq_op(l, peek_attr))
                .op("__tostring", |l| {
                    let a = Args::new(l, "").req(1, "Attr", peek_attr)?;
                    l.push_str(&a.show_string());
                    Ok(1)
                })
                .op("__tojson", |l| push_json(l, &Args::new(l, "").req(1, "self", peek_ud::<Attr>)?))
                .prop(
                    "identifier",
                    |l, a| one(l, &a.0, push_text),
                    |l, i, mut a| {
                        a.0 = force(peek_text(l, i))?;
                        Ok(a)
                    },
                )
                .prop(
                    "classes",
                    |l, a| push_list(l, &a.1, push_text).map(|_| 1),
                    |l, i, mut a| {
                        a.1 = force(peek_list(l, i, peek_text))?;
                        Ok(a)
                    },
                )
                .prop(
                    "attributes",
                    |l, a| push_ud(l, AttrList(a.2.clone())).map(|_| 1),
                    |l, i, mut a| {
                        a.2 = force(peek_attribute_list(l, i))?;
                        Ok(a)
                    },
                )
                .readonly("tag", |l, _| {
                    l.push_str("Attr");
                    Ok(1)
                })
                .alias("t", &["tag"])
                .method("clone", |l| {
                    let a = Args::new(l, "clone").req(1, "Attr", peek_attr)?;
                    push_ud(l, a).map(|_| 1)
                })
        });
        &T
    }
}

pub fn push_attr(l: Lua, a: &Attr) -> LuaResult<()> {
    push_ud(l, a.clone())
}

pub fn peek_attr(l: Lua, i: c_int) -> Peek<Attr> {
    retrieving(
        "Attr",
        match l.ty(i) {
            LUA_TSTRING => peek_text(l, i).map(|id| Attr(id, vec![], vec![])),
            LUA_TUSERDATA => peek_ud::<Attr>(l, i),
            LUA_TTABLE => peek_attr_table(l, i),
            t => fail(format!("Cannot get Attr from {}", type_constructor(t))),
        },
    )
}

/// The name hslua gives to a Lua type code.
fn type_constructor(t: c_int) -> &'static str {
    match t {
        LUA_TNONE => "TypeNone",
        LUA_TNIL => "TypeNil",
        LUA_TBOOLEAN => "TypeBoolean",
        LUA_TLIGHTUSERDATA => "TypeLightUserdata",
        LUA_TNUMBER => "TypeNumber",
        LUA_TSTRING => "TypeString",
        LUA_TTABLE => "TypeTable",
        LUA_TFUNCTION => "TypeFunction",
        LUA_TUSERDATA => "TypeUserdata",
        _ => "TypeThread",
    }
}

fn peek_attr_table(l: Lua, i: c_int) -> Peek<Attr> {
    if l.raw_len(i) > 0 {
        let id = peek_index(l, i, 1, peek_text)?;
        let classes = optional(peek_index(l, i, 2, |l, i| peek_list(l, i, peek_text)))?;
        let attribs = optional(peek_index(l, i, 3, peek_attribute_list))?;
        return Ok(Attr(id, classes.unwrap_or_default(), attribs.unwrap_or_default()));
    }
    let kvs = retrieving("HTML-like attributes", peek_pairs(l, i, peek_text, peek_text))?;
    let mut a = Attr::empty();
    for (k, v) in kvs {
        match k.as_str() {
            "id" => a.0 = v,
            "class" => a.1 = v.split_whitespace().map(String::from).collect(),
            _ => a.2.push((k, v)),
        }
    }
    Ok(a)
}

pub fn peek_attribute_list(l: Lua, i: c_int) -> Peek<Vec<(String, String)>> {
    match l.ty(i) {
        LUA_TUSERDATA => match to_boxed::<AttrList>(l, i, AttrList::ty().name) {
            Some(a) => Ok(a.0.clone()),
            None => mismatch(l, "AttributeList", i),
        },
        LUA_TTABLE if l.raw_len(i) == 0 => peek_pairs(l, i, peek_text, peek_text),
        LUA_TTABLE => peek_list(l, i, |l, i| peek_pair(l, i, peek_text, peek_text)),
        _ => fail("unsupported type"),
    }
}

enum Key {
    Str(String),
    Int(i64),
    Other,
}

fn peek_key(l: Lua, i: c_int) -> Peek<Key> {
    match l.ty(i) {
        LUA_TNUMBER => peek_int(l, i).map(Key::Int),
        LUA_TSTRING => peek_text(l, i).map(Key::Str),
        _ => Ok(Key::Other),
    }
}

enum Attribute {
    Value(String),
    Pair((String, String)),
}

fn peek_attribute(l: Lua, i: c_int) -> Peek<Attribute> {
    or_else(peek_text(l, i).map(Attribute::Value), || peek_pair(l, i, peek_text, peek_text).map(Attribute::Pair))
}

/// The list itself, for in-place changes.
fn list_mut<'a>(l: Lua) -> LuaResult<&'a mut AttrList> {
    match to_boxed::<AttrList>(l, 1, AttrList::ty().name) {
        Some(x) => Ok(x),
        None => Args::new(l, "").req(1, "t", |l, i| mismatch(l, "AttributeList", i)),
    }
}

fn set_key(list: &mut Vec<(String, String)>, key: Key, value: Option<Attribute>) -> LuaResult<()> {
    let invalid = || Err(LuaError::msg("invalid attribute value"));
    match key {
        Key::Str(k) => {
            let pos = list.iter().position(|(x, _)| *x == k);
            match (pos, value) {
                (Some(n), None) => drop(list.remove(n)),
                (Some(n), Some(Attribute::Value(v))) => list[n].1 = v,
                (None, None) => {}
                (None, Some(Attribute::Value(v))) => list.push((k, v)),
                (_, Some(Attribute::Pair(_))) => return invalid(),
            }
        }
        Key::Int(n) => {
            let n = usize::try_from(n - 1).unwrap_or(0);
            match (n < list.len(), value) {
                (true, None) => drop(list.remove(n)),
                (true, Some(Attribute::Pair(kv))) => list[n] = kv,
                (true, Some(Attribute::Value(v))) => list[n].1 = v,
                (false, None) => {}
                (false, Some(Attribute::Pair(kv))) => list.push(kv),
                (false, Some(Attribute::Value(_))) => {
                    return Err(LuaError::msg(
                        "trying to set an attribute key-value pair, but got a single string instead.",
                    ))
                }
            }
        }
        Key::Other => return Err(LuaError::msg("invalid attribute key")),
    }
    Ok(())
}

impl UserData for AttrList {
    fn ty() -> &'static UdType<AttrList> {
        static T: LazyLock<UdType<AttrList>> = LazyLock::new(|| {
            UdType::<AttrList>::new(c"AttributeList")
                .op("__eq", |l| eq_op(l, peek_attribute_list))
                .op("__index", |l| {
                    let list = list_mut(l)?;
                    match Args::new(l, "").req(2, "key", peek_key)? {
                        Key::Str(k) => match list.0.iter().find(|(x, _)| *x == k) {
                            Some((_, v)) => l.push_str(v),
                            None => l.push_nil(),
                        },
                        Key::Int(n) => match usize::try_from(n - 1).ok().and_then(|n| list.0.get(n)) {
                            Some((k, v)) => push_pair(l, (k, v), push_text, push_text)?,
                            None => l.push_nil(),
                        },
                        Key::Other => l.push_nil(),
                    }
                    Ok(1)
                })
                .op("__newindex", |l| {
                    let a = Args::new(l, "");
                    let list = list_mut(l)?;
                    let key = a.req(2, "key", peek_key)?;
                    let value = a.opt(3, "value", peek_attribute)?;
                    set_key(&mut list.0, key, value).map(|_| 0)
                })
                .op("__len", |l| {
                    l.push_int(list_mut(l)?.0.len() as i64);
                    Ok(1)
                })
                .op("__pairs", |l| {
                    let list = list_mut(l)?.0.clone();
                    push_iterator(l, list, |l, (k, v)| {
                        l.push_str(&k);
                        l.push_str(&v);
                        Ok(2)
                    })
                })
                .op("__tostring", |l| {
                    l.push_str(&list_mut(l)?.0.show_string());
                    Ok(1)
                })
        });
        &T
    }
}

pub fn attr_constructor(l: Lua) -> LuaResult<c_int> {
    let a = match l.ty(1) {
        LUA_TSTRING => {
            let id = force(peek_text(l, 1))?;
            let classes = force(optional(peek_list(l, 2, peek_text)))?;
            let attribs = force(optional(peek_attribute_list(l, 3)))?;
            Attr(id, classes.unwrap_or_default(), attribs.unwrap_or_default())
        }
        LUA_TTABLE => force(peek_attr_table(l, 1))?,
        LUA_TUSERDATA => {
            let p = or_else(peek_ud::<Attr>(l, 1), || {
                peek_attribute_list(l, 1).map(|kvs| Attr(String::new(), vec![], kvs))
            });
            force(p)?
        }
        LUA_TNIL | LUA_TNONE => Attr::empty(),
        t => return Err(LuaError::msg(format!("Cannot create Attr from {}", type_constructor(t)))),
    };
    push_ud(l, a).map(|_| 1)
}

pub fn attribute_list_constructor(l: Lua) -> LuaResult<c_int> {
    let kvs = Args::new(l, "AttributeList").req(1, "attribs", peek_attribute_list)?;
    push_ud(l, AttrList(kvs)).map(|_| 1)
}
