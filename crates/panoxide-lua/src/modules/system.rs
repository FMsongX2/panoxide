//! `pandoc.system`
//!
//! Ported from hslua-module-system 1.3.0 (HsLua.Module.System, HsLua.Module.SystemUtils).
//! Copyright © 2019-2026 Albert Krewinkel. License: MIT, see licenses/hslua.txt.

use super::pandoc::{describe_io, exit_code};
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::push::*;
use panoxide_core::Error;
use std::ffi::c_int;
use std::path::{Path, PathBuf};

/// Converts an I/O failure of `operation` on `path` to pandoc's wording.
fn io<T>(path: &str, operation: &str, r: std::io::Result<T>) -> LuaResult<T> {
    r.map_err(|e| LuaError::msg(format!("{path}: {operation}: {}", describe_io(&e))))
}

fn path_arg(l: Lua, name: &'static str, param: &str) -> LuaResult<String> {
    Args::new(l, name).req(1, param, peek_text)
}

pub static FUNCTIONS: &[Func] = &[
    Func::new("command", command),
    Func::new("copy", |l| {
        let a = Args::new(l, "copy");
        let from = a.req(1, "source", peek_text)?;
        let to = a.req(2, "target", peek_text)?;
        let op = "copyFile:atomicCopyFileContents:withReplacementFile:copyFileToHandle:openFileWithCloseOnExec";
        io(&from, op, std::fs::copy(&from, to)).map(|_| 0)
    }),
    Func::new("cputime", |l| {
        l.push_int(cpu_time_ps());
        Ok(1)
    }),
    Func::new("environment", |l| {
        l.new_table(0, 32);
        for (k, v) in std::env::vars_os() {
            l.push_str(&v.to_string_lossy());
            l.raw_set_field(-2, &k.to_string_lossy());
        }
        Ok(1)
    }),
    Func::new("get_working_directory", |l| {
        let d = io("", "getCurrentDirectory", std::env::current_dir())?;
        l.push_str(&d.to_string_lossy());
        Ok(1)
    }),
    Func::new("list_directory", |l| {
        let d = Args::new(l, "list_directory").opt(1, "directory", peek_text)?.unwrap_or_else(|| ".".into());
        let mut names = Vec::new();
        for e in io(&d, "getDirectoryContents:openDirStream", std::fs::read_dir(&d))? {
            names.push(io(&d, "getDirectoryContents:readDirStream", e)?.file_name().to_string_lossy().into_owned());
        }
        push_path_list(l, &names)
    }),
    Func::new("make_directory", |l| {
        let a = Args::new(l, "make_directory");
        let d = a.req(1, "dirname", peek_text)?;
        let parents = a.opt(2, "create_parent", peek_bool)?.unwrap_or(false);
        let r = if parents { std::fs::create_dir_all(&d) } else { std::fs::create_dir(&d) };
        io(&d, "createDirectory", r).map(|_| 0)
    }),
    Func::new("read_file", |l| {
        let p = path_arg(l, "read_file", "filepath")?;
        l.push_bytes(&io(&p, "withBinaryFile", std::fs::read(&p))?);
        Ok(1)
    }),
    Func::new("remove", |l| {
        let p = path_arg(l, "remove", "filename")?;
        io(&p, "removeLink", std::fs::remove_file(&p)).map(|_| 0)
    }),
    Func::new("remove_directory", |l| {
        let a = Args::new(l, "remove_directory");
        let d = a.req(1, "dirname", peek_text)?;
        if a.opt(2, "recursive", peek_bool)?.unwrap_or(false) {
            io(&d, "removeDirectoryRecursive:getSymbolicLinkStatus", std::fs::remove_dir_all(&d))?;
        } else {
            io(&d, "removeDirectory", std::fs::remove_dir(&d))?;
        }
        Ok(0)
    }),
    Func::new("rename", |l| {
        let a = Args::new(l, "rename");
        let old = a.req(1, "old", peek_text)?;
        let new = a.req(2, "new", peek_text)?;
        let what = if Path::new(&old).is_dir() { "renameDirectory" } else { "renameFile" };
        std::fs::rename(&old, &new)
            .map(|_| 0)
            .map_err(|e| LuaError::msg(format!("{what}:renamePath:rename '{old}' to '{new}': {}", describe_io(&e))))
    }),
    Func::new("times", |l| {
        let p = path_arg(l, "times", "filepath")?;
        let m = io(&p, "getModificationTime:getFileStatus", std::fs::metadata(&p))?;
        for t in [m.modified(), m.accessed()] {
            let t = io(&p, "getFileStatus", t)?;
            let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let mut s = panoxide_core::time::iso8601(d.as_secs() as i64);
            if d.subsec_nanos() > 0 {
                let frac = format!("{:09}", d.subsec_nanos());
                s = format!("{}.{}Z", s.trim_end_matches('Z'), frac.trim_end_matches('0'));
            }
            l.push_str(&s);
        }
        Ok(2)
    }),
    Func::new("with_environment", |l| {
        let a = Args::new(l, "with_environment");
        let new = a.req(1, "environment", |l, i| peek_pairs(l, i, peek_text, peek_text))?;
        a.req(2, "callback", peek_callback)?;
        let old: Vec<_> = std::env::vars_os().collect();
        let clear = || std::env::vars_os().for_each(|(k, _)| std::env::remove_var(k));
        clear();
        new.iter().for_each(|(k, v)| std::env::set_var(k, v));
        let r = invoke(l, 2, None);
        clear();
        old.iter().for_each(|(k, v)| std::env::set_var(k, v));
        r
    }),
    Func::new("with_temporary_directory", |l| {
        // The first argument may be omitted.
        if l.top() < 3 {
            l.push_nil();
            l.insert(1);
        }
        let a = Args::new(l, "with_temporary_directory");
        let parent = a.opt(1, "parent_dir", peek_text)?;
        let template = a.req(2, "templ", peek_text)?;
        a.req(3, "callback", peek_callback)?;
        let parent = parent.map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = temp_dir_in(&parent, &template)?;
        let r = invoke(l, 3, Some(&dir.to_string_lossy()));
        let _ = std::fs::remove_dir_all(&dir);
        r
    }),
    Func::new("with_working_directory", |l| {
        let a = Args::new(l, "with_working_directory");
        let d = a.req(1, "directory", peek_text)?;
        a.req(2, "callback", peek_callback)?;
        let old = io("", "getCurrentDirectory", std::env::current_dir())?;
        io(&d, "changeWorkingDirectory", std::env::set_current_dir(&d))?;
        let r = invoke(l, 2, Some(&d));
        io(&old.to_string_lossy(), "changeWorkingDirectory", std::env::set_current_dir(&old))?;
        r
    }),
    Func::new("write_file", |l| {
        let a = Args::new(l, "write_file");
        let p = a.req(1, "filepath", peek_text)?;
        let b = a.req(2, "contents", peek_bytes)?;
        io(&p, "withBinaryFile", std::fs::write(&p, b)).map(|_| 0)
    }),
    Func::new("xdg", xdg),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    l.push_str(std::env::consts::ARCH);
    l.raw_set_field(-2, "arch");
    l.push_str(match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "mingw32",
        os => os,
    });
    l.raw_set_field(-2, "os");
    Ok(())
}

fn push_path_list(l: Lua, names: &[String]) -> LuaResult<c_int> {
    push_seq(l, names, push_text)?;
    new_list_metatable(l, c"FilePath list", |_| {});
    l.set_metatable(-2);
    Ok(1)
}

fn peek_callback(l: Lua, i: c_int) -> Peek<()> {
    if l.ty(i) == LUA_TFUNCTION {
        Ok(())
    } else {
        mismatch(l, "function", i)
    }
}

/// Calls the function at `f`, optionally with one argument, and returns all its results.
fn invoke(l: Lua, f: c_int, arg: Option<&str>) -> LuaResult<c_int> {
    let top = l.top();
    l.push_value(f);
    if let Some(a) = arg {
        l.push_str(a);
    }
    l.pcall_value(arg.is_some() as c_int, LUA_MULTRET)?;
    Ok(l.top() - top)
}

fn temp_dir_in(parent: &Path, template: &str) -> LuaResult<PathBuf> {
    let mut n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
        as u64
        ^ (u64::from(std::process::id()) << 32);
    loop {
        let d = parent.join(format!("{template}-{n:016x}"));
        match std::fs::create_dir(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n = n.wrapping_add(1),
            Err(e) => return io(&d.to_string_lossy(), "createDirectory", Err(e)),
        }
    }
}

#[cfg(unix)]
fn cpu_time_ps() -> i64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: std::ffi::c_long,
    }
    extern "C" {
        fn clock_gettime(clock: c_int, t: *mut Timespec) -> c_int;
    }
    // CLOCK_PROCESS_CPUTIME_ID
    let clock = if cfg!(target_vendor = "apple") { 12 } else { 2 };
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: `t` matches struct timespec on 64-bit Unix systems.
    unsafe { clock_gettime(clock, &mut t) };
    t.sec * 1_000_000_000_000 + t.nsec * 1000
}

#[cfg(not(unix))]
fn cpu_time_ps() -> i64 {
    0
}

fn command(l: Lua) -> LuaResult<c_int> {
    use std::io::Write;
    let a = Args::new(l, "command");
    let program = a.req(1, "command", peek_text)?;
    let args = a.req(2, "args", |l, i| peek_list(l, i, peek_text))?;
    let input = a.opt(3, "input", peek_text)?.unwrap_or_default();
    let opts = a.opt(4, "opts", |l, i| {
        if l.ty(i) != LUA_TTABLE {
            return mismatch(l, "table", i);
        }
        let env = peek_field(l, i, "env", |l, i| peek_nil_or(l, i, |l, i| peek_pairs(l, i, peek_text, peek_text)))?;
        Ok((env, peek_field(l, i, "cwd", |l, i| peek_nil_or(l, i, peek_text))?))
    })?;
    let mut c = std::process::Command::new(&program);
    c.args(&args);
    if let Some((env, cwd)) = opts {
        if let Some(env) = env {
            c.env_clear().envs(env);
        }
        if let Some(d) = cwd {
            c.current_dir(d);
        }
    }
    let pipe = std::process::Stdio::piped;
    let spawned = c.stdin(pipe()).stdout(pipe()).stderr(pipe()).spawn();
    let mut child = io(&program, "readCreateProcessWithExitCode: posix_spawnp", spawned)?;
    let mut stdin = child.stdin.take();
    let writer = std::thread::spawn(move || {
        if let Some(s) = &mut stdin {
            let _ = s.write_all(input.as_bytes());
        }
    });
    let out = child.wait_with_output().map_err(|e| LuaError::Pandoc(Error::from(e)))?;
    let _ = writer.join();
    if out.status.success() {
        l.push_bool(false);
    } else {
        l.push_int(exit_code(&out.status));
    }
    l.push_str(&decode(out.stdout));
    l.push_str(&decode(out.stderr));
    Ok(3)
}

fn xdg(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "xdg");
    let kind = a.req(1, "xdg_directory_type", |l, i| {
        let s = peek_text(l, i)?.to_lowercase().replace('_', "");
        let s = s.strip_prefix("xdg").unwrap_or(&s).to_string();
        match s.as_str() {
            "cache" | "config" | "data" | "state" | "datadirs" | "configdirs" => Ok(s),
            _ => fail(format!("Expected 'cache', 'config', 'data', or 'state', got: {s}")),
        }
    })?;
    let file = a.opt(2, "filepath", peek_text)?.unwrap_or_default();
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let list = |name: &str, default: &[&str]| -> Vec<String> {
        match var(name) {
            Some(v) => crate::filepath::split_search_path(&v),
            None => default.iter().map(|s| s.to_string()).collect(),
        }
    };
    let home = |name: &str, default: &str| -> String {
        let base = var(name)
            .filter(|v| v.starts_with('/'))
            .unwrap_or_else(|| crate::filepath::combine(&std::env::var("HOME").unwrap_or_default(), default));
        if file.is_empty() {
            base
        } else {
            crate::filepath::combine(&base, &file)
        }
    };
    let dir = match kind.as_str() {
        "datadirs" => return push_path_list(l, &list("XDG_DATA_DIRS", &["/usr/local/share/", "/usr/share/"])),
        "configdirs" => return push_path_list(l, &list("XDG_CONFIG_DIRS", &["/etc/xdg"])),
        "cache" => home("XDG_CACHE_HOME", ".cache"),
        "config" => home("XDG_CONFIG_HOME", ".config"),
        "data" => home("XDG_DATA_HOME", ".local/share"),
        _ => home("XDG_STATE_HOME", ".local/state"),
    };
    l.push_str(&dir);
    Ok(1)
}
