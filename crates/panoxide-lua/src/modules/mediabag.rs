//! `pandoc.mediabag`

use crate::ctx::{env, host, with_env};
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::types::peek_pandoc;
use crate::userdata::{push_iterator, push_ud};
use panoxide_core::media::mime_type_for;
use panoxide_core::Error;
use std::ffi::c_int;

pub static FUNCTIONS: &[Func] = &[
    Func::new("delete", |l| {
        let p = Args::new(l, "delete").req(1, "filepath", peek_text)?;
        env(l).media.remove(&p);
        Ok(0)
    }),
    Func::new("empty", |l| {
        env(l).media.clear();
        Ok(0)
    }),
    Func::new("fetch", |l| {
        let src = Args::new(l, "fetch").req(1, "source", peek_text)?;
        let fetch = host()?.fetch;
        let (contents, mime) = with_env(l, |e| fetch(&src, e))?;
        l.push_str(&mime.unwrap_or_default());
        l.push_bytes(&contents);
        Ok(2)
    }),
    Func::new("fill", |l| {
        let doc = Args::new(l, "fill").req(1, "doc", peek_pandoc)?;
        let fill = host()?.fill_media;
        push_ud(l, with_env(l, |e| fill(doc, e))?).map(|_| 1)
    }),
    Func::new("insert", |l| {
        let a = Args::new(l, "insert");
        let path = a.req(1, "filepath", peek_text)?;
        let mime = a.opt(2, "mimetype", peek_text)?;
        let contents = a.req(3, "contents", peek_bytes)?;
        let mime = mime.unwrap_or_else(|| mime_type_for(&path).unwrap_or("application/octet-stream").to_string());
        env(l).media.insert(path, mime, contents);
        Ok(0)
    }),
    Func::new("items", |l| {
        let paths: Vec<String> = env(l).media.iter().map(|(k, _)| k.clone()).collect();
        push_iterator(l, paths, |l, key| {
            let e = env(l);
            let Some(item) = e.media.get(&key) else { return Ok(0) };
            l.push_str(&e.media.output_path(&key).unwrap_or_default());
            l.push_str(&item.mime_type);
            l.push_bytes(&item.contents);
            Ok(3)
        })
    }),
    Func::new("list", |l| {
        let items: Vec<(String, String, usize)> = {
            let e = env(l);
            let path = |k: &str| e.media.output_path(k).unwrap_or_default();
            e.media.iter().map(|(k, m)| (path(k), m.mime_type.clone(), m.contents.len())).collect()
        };
        crate::push::push_list(l, &items, |l, (path, mime, len)| {
            l.new_table(0, 3);
            l.push_str(path);
            l.raw_set_field(-2, "path");
            l.push_str(mime);
            l.raw_set_field(-2, "type");
            l.push_int(*len as i64);
            l.raw_set_field(-2, "length");
            Ok(())
        })
        .map(|_| 1)
    }),
    Func::new("lookup", |l| {
        let p = Args::new(l, "lookup").req(1, "filepath", peek_text)?;
        let e = env(l);
        match e.media.get(&p) {
            Some(item) => {
                l.push_str(&item.mime_type);
                l.push_bytes(&item.contents);
                Ok(2)
            }
            None => {
                l.push_nil();
                l.push_nil();
                Ok(2)
            }
        }
    }),
    Func::new("make_data_uri", |l| {
        let a = Args::new(l, "make_data_uri");
        let mime = a.req(1, "mime_type", peek_text)?;
        l.push_str(&make_data_uri(&mime, &a.req(2, "raw_data", peek_bytes)?));
        Ok(1)
    }),
    Func::new("write", write),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}

fn write(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "write");
    let dir = a.req(1, "dir", peek_text)?;
    let only = a.opt(2, "fp", peek_text)?;
    let mut e = env(l);
    let keys: Vec<String> = match only {
        Some(p) if e.media.get(&p).is_none() => {
            return Err(LuaError::msg(format!("Resource not in mediabag: {p}")));
        }
        Some(p) => vec![p],
        None => e.media.iter().map(|(k, _)| k.clone()).collect(),
    };
    for k in keys {
        let path = crate::filepath::combine(&dir, &e.media.output_path(&k).unwrap_or_default());
        let contents = e.media.get(&k).map(|m| m.contents.clone()).unwrap_or_default();
        let r = std::path::Path::new(&path)
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, contents));
        r.map_err(|err| LuaError::Pandoc(Error::Io(format!("{path}: {}", super::pandoc::describe_io(&err)))))?;
        e.info(format!("Extracting {path}..."));
    }
    Ok(0)
}

/// Text is percent-encoded, everything else base64-encoded.
fn make_data_uri(mime: &str, data: &[u8]) -> String {
    if mime.starts_with("text/") {
        let mime = if mime.contains(';') { mime.to_string() } else { format!("{mime};charset=utf-8") };
        let mut out = format!("data:{mime},");
        for &b in data {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        return out;
    }
    format!("data:{mime};base64,{}", panoxide_core::resource::base64_encode(data))
}
