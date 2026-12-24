//! `pandoc.zip`
//!
//! Ported from hslua-module-zip 1.2.1 (HsLua.Module.Zip).
//! Copyright © 2022-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use super::pandoc::describe_io;
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::push::*;
use crate::userdata::*;
use crate::ziparchive::{self, Entry};
use panoxide_core::Error;
use std::ffi::c_int;
use std::path::Path;
use std::sync::LazyLock;

#[derive(Clone)]
pub struct Archive(Vec<Entry>);

#[derive(Default)]
struct Options {
    recursive: bool,
    verbose: bool,
    destination: Option<String>,
    location: Option<String>,
    preserve_symlinks: bool,
}

fn peek_options(l: Lua, i: c_int) -> Peek<Options> {
    let read = || {
        if l.ty(i) != LUA_TTABLE {
            return raise_mismatch(l, "table", i);
        }
        Ok(Options {
            recursive: peek_field(l, i, "recursive", peek_bool)?,
            verbose: peek_field(l, i, "verbose", peek_bool)?,
            destination: optional(peek_field(l, i, "destination", peek_text))?,
            location: optional(peek_field(l, i, "location", peek_text))?,
            preserve_symlinks: peek_field(l, i, "preserve_symlinks", peek_bool)?,
        })
    };
    retrieving("Zip options", read())
}

fn peek_entry(l: Lua, i: c_int) -> Peek<Entry> {
    retrieving(
        "ZipEntry",
        match l.ty(i) {
            LUA_TUSERDATA => peek_ud(l, i),
            LUA_TTABLE => {
                let path = peek_field(l, i, "path", peek_text)?;
                let modtime = peek_field(l, i, "modtime", |l, i| optional(peek_int(l, i)))?.unwrap_or(0);
                Ok(Entry::new(&path, modtime, peek_field(l, i, "contents", peek_bytes)?))
            }
            _ => mismatch(l, "ZipEntry userdata or table", i),
        },
    )
}

impl UserData for Entry {
    fn ty() -> &'static UdType<Entry> {
        static T: LazyLock<UdType<Entry>> = LazyLock::new(|| {
            UdType::<Entry>::new(c"zip.Entry")
                .prop(
                    "path",
                    |l, e| push_text(l, &e.path).map(|_| 1),
                    |l, i, mut e| {
                        e.path = force(peek_text(l, i))?;
                        Ok(e)
                    },
                )
                .prop(
                    "modtime",
                    |l, e| {
                        l.push_int(e.modtime);
                        Ok(1)
                    },
                    |l, i, mut e| {
                        e.modtime = force(peek_int(l, i))?;
                        Ok(e)
                    },
                )
                .method("contents", |l| {
                    let a = Args::new(l, "contents");
                    let e = a.req(1, "self", peek_ud::<Entry>)?;
                    a.opt(2, "password", peek_text)?;
                    if e.encrypted {
                        return Err(Error::not_implemented("encrypted zip entries").into());
                    }
                    l.push_bytes(&e.contents);
                    Ok(1)
                })
                .method("symlink", |l| {
                    match Args::new(l, "symlink").req(1, "self", peek_ud::<Entry>)?.symlink() {
                        Some(t) => l.push_str(&t),
                        None => l.push_nil(),
                    }
                    Ok(1)
                })
        });
        &T
    }
}

impl UserData for Archive {
    fn ty() -> &'static UdType<Archive> {
        static T: LazyLock<UdType<Archive>> = LazyLock::new(|| {
            UdType::<Archive>::new(c"zip.Archive")
                .prop(
                    "entries",
                    |l, a| {
                        push_seq(l, &a.0, |l, e| push_ud(l, e.clone()))?;
                        new_list_metatable(l, c"ZipEntry list", |_| {});
                        l.set_metatable(-2);
                        Ok(1)
                    },
                    |l, i, mut a| {
                        a.0 = force(peek_list(l, i, peek_entry))?;
                        Ok(a)
                    },
                )
                .method("bytestring", |l| {
                    l.push_bytes(&ziparchive::write(&Args::new(l, "bytestring").req(1, "self", peek_ud::<Archive>)?.0));
                    Ok(1)
                })
                .method("extract", extract)
        });
        &T
    }
}

fn io<T>(path: &Path, r: std::io::Result<T>) -> LuaResult<T> {
    r.map_err(|e| {
        LuaError::Pandoc(Error::Io(format!("{}: getSymbolicLinkStatus: {}", path.display(), describe_io(&e))))
    })
}

fn extract(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "extract");
    let archive = a.req(1, "self", peek_ud::<Archive>)?;
    let opts = a.opt(2, "opts", peek_options)?.unwrap_or_default();
    for e in &archive.0 {
        use std::path::Component;
        let unsafe_path =
            Path::new(&e.path).components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
        if unsafe_path || e.encrypted {
            return Err(LuaError::msg(format!("Unsafe or unreadable path in archive: {}", e.path)));
        }
        let path = Path::new(opts.destination.as_deref().unwrap_or("")).join(&e.path);
        if e.path.ends_with('/') {
            io(&path, std::fs::create_dir_all(&path))?;
            continue;
        }
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            io(d, std::fs::create_dir_all(d))?;
        }
        #[cfg(unix)]
        if let (true, Some(target)) = (opts.preserve_symlinks, e.symlink()) {
            io(&path, std::os::unix::fs::symlink(target, &path))?;
            continue;
        }
        if opts.verbose {
            println!("  inflating: {}", e.path);
        }
        io(&path, std::fs::write(&path, &e.contents))?;
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(e.modtime.max(0) as u64);
        io(&path, std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(time)))?;
    }
    Ok(0)
}

fn read_entry(path: &str, opts: &Options) -> LuaResult<Entry> {
    let p = Path::new(path);
    let meta = io(p, std::fs::symlink_metadata(p))?;
    let link = opts.preserve_symlinks && meta.is_symlink();
    let meta = if link { meta } else { io(p, std::fs::metadata(p))? };
    let contents = if link {
        io(p, std::fs::read_link(p))?.to_string_lossy().into_owned().into_bytes()
    } else if meta.is_dir() {
        Vec::new()
    } else {
        io(p, std::fs::read(p))?
    };
    let modtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let mut name = match &opts.location {
        Some(loc) => crate::filepath::combine(loc, path),
        None => path.to_string(),
    };
    if meta.is_dir() && !name.ends_with('/') {
        name.push('/');
    }
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut e = Entry::new(&name, modtime.map_or(0, |d| d.as_secs() as i64), contents);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        e.external_attributes = meta.mode() << 16;
    }
    if opts.verbose {
        println!("  adding: {}", e.path);
    }
    Ok(e)
}

fn add_files(paths: &[String], opts: &Options, out: &mut Vec<Entry>) -> LuaResult<()> {
    for p in paths {
        out.push(read_entry(p, opts)?);
        if opts.recursive && Path::new(p).is_dir() {
            let dir = io(Path::new(p), std::fs::read_dir(p))?;
            let mut children: Vec<String> =
                dir.filter_map(|e| e.ok()).map(|e| e.path().to_string_lossy().into_owned()).collect();
            children.sort();
            add_files(&children, opts, out)?;
        }
    }
    Ok(())
}

pub static FUNCTIONS: &[Func] = &[
    Func::new("Archive", |l| {
        let entries = Args::new(l, "Archive").opt(1, "bytestring_or_entries", |l, i| {
            if matches!(l.ty(i), LUA_TSTRING | LUA_TNUMBER) {
                return ziparchive::read(&peek_bytes(l, i)?).map_err(|e| PeekError::Raise(LuaError::msg(e)));
            }
            or_else(peek_list(l, i, peek_entry), || fail("all choices failed"))
        })?;
        push_ud(l, Archive(entries.unwrap_or_default())).map(|_| 1)
    }),
    Func::new("Entry", |l| {
        let a = Args::new(l, "Entry");
        let path = a.req(1, "path", peek_text)?;
        let contents = a.req(2, "contents", peek_bytes)?;
        let now =
            || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let modtime = a.opt(3, "modtime", peek_int)?.unwrap_or_else(now);
        push_ud(l, Entry::new(&path, modtime, contents)).map(|_| 1)
    }),
    Func::new("read_entry", |l| {
        let a = Args::new(l, "read_entry");
        let path = a.req(1, "filepath", peek_text)?;
        let opts = a.opt(2, "opts", peek_options)?.unwrap_or_default();
        push_ud(l, read_entry(&path, &opts)?).map(|_| 1)
    }),
    Func::new("zip", zip),
];

fn zip(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "zip");
    let paths = a.req(1, "filepaths", |l, i| peek_list(l, i, peek_text))?;
    let opts = a.opt(2, "opts", peek_options)?.unwrap_or_default();
    let mut out = Vec::new();
    add_files(&paths, &opts, &mut out)?;
    push_ud(l, Archive(out)).map(|_| 1)
}

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    l.new_table(0, 1);
    l.push_fn(|l| {
        l.remove(1);
        zip(l)
    });
    l.raw_set_field(-2, "__call");
    l.set_metatable(-2);
    Ok(())
}
