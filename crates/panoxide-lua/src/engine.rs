//! Creating interpreters and running filters, custom formats and scripts.

use crate::ctx::*;
use crate::lua::*;
use crate::modules::misc::messages;
use crate::modules::types::{push_sources, Source, Version};
use crate::options::*;
use crate::peek::*;
use crate::push::push_list;
use crate::types::*;
use crate::userdata::*;
use mlua_sys as ffi;
use panoxide_core::ast::{Pandoc, API_VERSION};
use panoxide_core::format_data::REFERENCE_PANDOC_VERSION;
use panoxide_core::{Env, Error, Output, ReaderOptions, Result, Verbosity, WriterOptions};
use std::ffi::c_int;

/// What a script can see of the conversion it is part of.
#[derive(Default)]
pub struct Globals<'a> {
    /// `FORMAT`
    pub format: Option<&'a str>,
    /// `PANDOC_READER_OPTIONS`
    pub reader_options: Option<&'a ReaderOptions>,
    /// `PANDOC_WRITER_OPTIONS`
    pub writer_options: Option<&'a WriterOptions>,
}

/// An interpreter with pandoc's modules loaded.
pub struct Interpreter {
    l: Lua,
    ctx: Box<Ctx>,
}

impl Drop for Interpreter {
    fn drop(&mut self) {
        // SAFETY: the state is owned by this value and closed only here.
        unsafe { ffi::lua_close(self.l.0) }
    }
}

impl Interpreter {
    /// Creates an interpreter that uses `env` while [`Interpreter::with`] runs.
    pub fn new(globals: &Globals, env: &mut Env) -> Result<Interpreter> {
        // SAFETY: a fresh state; opening the standard libraries does not raise.
        let l = unsafe {
            let l = ffi::luaL_newstate();
            if l.is_null() {
                return Err(Error::Lua("not enough memory".into()));
            }
            Lua(l)
        };
        let ropts = globals.reader_options.cloned().unwrap_or_default();
        let ctx = Box::new(Ctx::new(Env::default(), ropts, globals.format.map(String::from)));
        attach(l, &ctx);
        unsafe { ffi::luaL_openlibs(l.0) };
        let i = Interpreter { l, ctx };
        i.with(env, |l| init(l, globals))?;
        Ok(i)
    }

    /// Runs `f` with the conversion environment attached.
    pub fn with<T>(&self, env: &mut Env, f: impl FnOnce(Lua) -> LuaResult<T>) -> Result<T> {
        self.ctx.swap_env(env);
        let r = f(self.l).map_err(|e| e.into_error(self.l));
        self.l.set_top(0);
        self.ctx.swap_env(env);
        r
    }
}

fn init(l: Lua, g: &Globals) -> LuaResult<()> {
    // Functions of older Lua versions that the reference build leaves out.
    l.global("math");
    for name in ["cosh", "sinh", "tanh", "pow", "frexp", "ldexp", "log10"] {
        l.push_nil();
        l.raw_set_field(-2, name);
    }
    l.pop(1);
    crate::modules::open_all(l)?;
    push_ud(l, Version(REFERENCE_PANDOC_VERSION.split('.').filter_map(|p| p.parse().ok()).collect()))?;
    l.set_global("PANDOC_VERSION");
    push_ud(l, Version(API_VERSION.iter().map(|n| i64::from(*n)).collect()))?;
    l.set_global("PANDOC_API_VERSION");
    push_state(l)?;
    l.set_global("PANDOC_STATE");
    let data_dir = env(l).data_dir.clone();
    if let Some(f) = data_dir.map(|d| d.join("init.lua")).filter(|f| f.is_file()) {
        let f = f.to_string_lossy().into_owned();
        l.load_file(Some(&f))?;
        l.call_trace(0, 0)?;
    }
    if let Some(f) = g.format {
        l.push_str(f);
        l.set_global("FORMAT");
    }
    if let Some(o) = g.reader_options {
        push_ud(l, FixedReaderOpts(ReaderOpts::new(o.clone())))?;
        l.set_global("PANDOC_READER_OPTIONS");
    }
    if let Some(o) = g.writer_options {
        let dir = env(l).data_dir.clone();
        push_ud(l, WriterOpts::new(o.clone(), dir.as_deref())?)?;
        l.set_global("PANDOC_WRITER_OPTIONS");
    }
    Ok(())
}

/// `PANDOC_STATE`: a table whose fields reflect the current environment.
fn push_state(l: Lua) -> LuaResult<()> {
    l.new_table(0, 0);
    if l.new_metatable(c"CommonStateInterface") {
        l.push_fn(state_field);
        l.raw_set_field(-2, "__index");
    }
    l.set_metatable(-2);
    Ok(())
}

fn state_field(l: Lua) -> LuaResult<c_int> {
    let key = force(peek_text(l, 2))?;
    let text = |l: Lua, s: &String| {
        l.push_str(s);
        Ok(())
    };
    let opt = |s: Option<String>| {
        match s {
            Some(s) => l.push_str(&s),
            None => l.push_nil(),
        }
        Ok(1)
    };
    match key.as_str() {
        "input_files" => {
            let files = env(l).input_files.clone();
            push_list(l, &files, text)?;
        }
        "output_file" => return opt(env(l).output_file.clone()),
        "log" => {
            let log = {
                let e = env(l);
                messages(&e.warnings, &e.infos)
            };
            push_list(l, &log, |l, m| push_ud(l, m.clone()))?;
        }
        "request_headers" => {
            let h = env(l).request_headers.clone();
            push_list(l, &h, |l, (k, v)| crate::push::push_pair(l, (k, v), text, text))?;
        }
        "resource_path" => {
            let p: Vec<String> = env(l).resource_path.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            push_list(l, &p, text)?;
        }
        "source_url" => l.push_nil(),
        "user_data_dir" => return opt(env(l).data_dir.as_ref().map(|d| d.to_string_lossy().into_owned())),
        "trace" => l.push_bool(env(l).trace),
        "verbosity" => l.push_str(match env(l).verbosity {
            Verbosity::Error => "ERROR",
            Verbosity::Warning => "WARNING",
            Verbosity::Info => "INFO",
        }),
        _ => return Err(LuaError::msg("Unknown key")),
    }
    Ok(1)
}

// ---------------------------------------------------------------- filters

/// Runs the Lua filter at `path` on `doc` in a new interpreter.
pub fn run_filter(path: &str, globals: &Globals, doc: Pandoc, env: &mut Env) -> Result<Pandoc> {
    let i = Interpreter::new(globals, env)?;
    i.with(env, |l| apply_filter_file(l, path, None, doc))
}

fn push_globals(l: Lua) {
    // SAFETY: the registry always holds the table of globals at this index.
    unsafe {
        ffi::lua_rawgeti(l.0, LUA_REGISTRYINDEX, ffi::LUA_RIDX_GLOBALS);
    }
}

/// Pushes a shallow copy of the global table.
pub fn push_globals_copy(l: Lua) -> LuaResult<()> {
    l.need(6)?;
    push_globals(l);
    let globals = l.top();
    l.new_table(0, 64);
    l.push_nil();
    while l.next(globals) {
        l.push_value(-2);
        l.insert(-2);
        l.raw_set(globals + 1);
    }
    l.remove(globals);
    Ok(())
}

/// Loads a filter script and applies the filters it defines. `table` is the
/// stack index of the environment to run it in, by default the global one.
pub fn apply_filter_file(l: Lua, path: &str, table: Option<c_int>, mut doc: Pandoc) -> LuaResult<Pandoc> {
    l.need(8)?;
    let base = l.top();
    match table {
        Some(t) => l.push_value(t),
        None => push_globals(l),
    }
    let globals = base + 1;
    l.push_str(path);
    if table.is_none() {
        l.set_field(globals, "PANDOC_SCRIPT_FILE")?;
    } else {
        l.pop(1);
    }
    l.load_file(Some(path))?;
    l.push_value(globals);
    // The first upvalue of a chunk is its environment.
    unsafe {
        if ffi::lua_setupvalue(l.0, -2, 1).is_null() {
            l.pop(1);
        }
    }
    l.call_trace(0, LUA_MULTRET)?;
    // Without a return value, the functions defined by the script are the filter.
    let at = l.top();
    let length = |i: c_int| if matches!(l.ty(i), LUA_TTABLE | LUA_TSTRING) { l.raw_len(i) } else { 0 };
    let filters = if at != globals && length(at) > 0 {
        force(peek_list(l, at, peek_filter))?
    } else {
        vec![force(peek_filter(l, at))?]
    };
    l.set_top(base);
    for f in &filters {
        doc = crate::walk::walk_pandoc(l, f, doc)?;
    }
    Ok(doc)
}

// ---------------------------------------------------------------- custom readers and writers

/// A loaded script that defines a reader, a writer or both.
pub struct CustomFormat {
    path: String,
    interpreter: Interpreter,
    /// Supported extensions and whether they are on.
    extensions: Vec<(String, bool)>,
}

impl CustomFormat {
    /// Loads a script. `spec` is its path followed by extension changes, e.g. `x.lua+smart`;
    /// `resolve` maps the path to an existing file.
    pub fn load(spec: &str, resolve: impl Fn(&str) -> String, env: &mut Env) -> Result<CustomFormat> {
        let end = spec.rfind(".lua").map_or(spec.len(), |i| i + 4);
        let (path, changes) = spec.split_at(end);
        let interpreter = Interpreter::new(&Globals::default(), env)?;
        let file = resolve(path);
        let extensions = interpreter.with(env, |l| {
            l.push_str(&file);
            l.set_global("PANDOC_SCRIPT_FILE");
            l.load_file(Some(&file))?;
            l.call_trace(0, 0)?;
            l.global("Extensions");
            if l.is_none_or_nil(-1) {
                return Ok(vec![]);
            }
            force(peek_pairs(l, l.top(), peek_text, |l, i| {
                if l.ty(i) == LUA_TBOOLEAN {
                    return Ok(l.to_bool(i));
                }
                match peek_text(l, i)?.as_str() {
                    "enable" => Ok(true),
                    "disable" => Ok(false),
                    _ => fail("expected 'disable' or 'enable'"),
                }
            }))
        })?;
        let mut c = CustomFormat { path: path.to_string(), interpreter, extensions };
        c.extensions.sort();
        let mut rest = changes;
        while !rest.is_empty() {
            let on = rest.starts_with('+');
            rest = &rest[1..];
            let end = rest.find(['+', '-']).unwrap_or(rest.len());
            let name = &rest[..end];
            match c.extensions.iter_mut().find(|e| e.0 == name) {
                Some(e) => e.1 = on,
                None => return Err(Error::UnsupportedExtension(name.into(), c.path)),
            }
            rest = &rest[end..];
        }
        Ok(c)
    }

    fn enabled(&self) -> Vec<String> {
        self.extensions.iter().filter(|e| e.1).map(|e| e.0.clone()).collect()
    }

    /// Name of the first of the global functions that the script defines.
    fn function(&self, names: [&'static str; 2], what: &str) -> Result<&'static str> {
        let l = self.interpreter.l;
        for n in names {
            let found = l.global(n) != LUA_TNIL;
            l.pop(1);
            if found {
                return Ok(n);
            }
        }
        // Classic writers define at least `Doc`.
        let classic = what == "writer" && l.global("Doc") != LUA_TNIL;
        l.set_top(0);
        if classic {
            return Ok("Doc");
        }
        Err(Error::Other(4, format!("{} does not contain a custom {what}", self.path)))
    }

    /// Whether the reader wants bytes; fails if the script defines no reader.
    pub fn is_binary_reader(&self) -> Result<bool> {
        self.function(["Reader", "ByteStringReader"], "reader").map(|f| f == "ByteStringReader")
    }

    /// Whether the writer returns bytes; fails if the script defines no writer.
    pub fn is_binary_writer(&self) -> Result<bool> {
        self.function(["Writer", "ByteStringWriter"], "writer").map(|f| f == "ByteStringWriter")
    }

    /// Parses named inputs.
    pub fn read(&self, inputs: Vec<(String, Vec<u8>)>, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
        let binary = self.is_binary_reader()?;
        let mut o = ReaderOpts::new(opts.clone());
        o.extensions = self.enabled();
        self.interpreter.with(env, |l| {
            l.global(if binary { "ByteStringReader" } else { "Reader" });
            if binary {
                l.push_bytes(&inputs.into_iter().flat_map(|i| i.1).collect::<Vec<u8>>());
            } else {
                let sources: Vec<Source> = inputs.into_iter().map(|(name, text)| Source { name, text }).collect();
                push_sources(l, &sources)?;
            }
            push_ud(l, o)?;
            l.call_trace(2, 1)?;
            force(peek_pandoc(l, l.top()))
        })
    }

    /// The template returned by the script's `Template` global.
    pub fn default_template(&self, env: &mut Env) -> Result<String> {
        self.interpreter.with(env, |l| {
            match l.global("Template") {
                LUA_TNIL => {
                    return Err(Error::Other(87, format!("No template defined in '{}'", self.path)).into());
                }
                LUA_TFUNCTION => l.call_trace(0, 1)?,
                _ => {}
            }
            force(peek_text(l, l.top()))
        })
    }

    /// Renders a document. Fragments end with a newline; standalone output is left as it is.
    pub fn write(&self, doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
        let function = self.function(["Writer", "ByteStringWriter"], "writer")?;
        let mut o =
            WriterOpts::new(opts.clone(), env.data_dir.as_deref()).map_err(|e| e.into_error(self.interpreter.l))?;
        o.extensions = self.enabled();
        let standalone = o.template.is_some();
        self.interpreter.with(env, |l| {
            let bytes = if function == "Doc" {
                crate::classic::render(l, doc, &o)?.into_bytes()
            } else {
                l.global(function);
                push_ud(l, doc.clone())?;
                push_ud(l, o)?;
                l.call_trace(2, 1)?;
                force(peek_bytes(l, l.top()))?
            };
            if function == "ByteStringWriter" {
                return Ok(Output::Bytes(bytes));
            }
            let mut s = decode(bytes);
            if !standalone && !s.ends_with('\n') {
                s.push('\n');
            }
            Ok(Output::Text(s))
        })
    }
}

// ---------------------------------------------------------------- stand-alone interpreter

const USAGE: &str = "Usage: panoxide lua [options] [script [args]]
  -e stat    execute string 'stat'
  -i         interactive mode
  -l mod     require library 'mod' into global 'mod';
             if 'mod' has the pattern 'g=module', then
             require library 'module' into global 'g'
  -v         show version information
  -E         ignore environment variables -- partially supported
  -W         turn warnings on -- currently not supported
";

const LUA_COPYRIGHT: &str = "Lua 5.4.9  Copyright (C) 1994-2026 Lua.org, PUC-Rio";

/// `panoxide lua`: behaves like the standard `lua` program.
///
/// Ported from hslua-cli 1.4.4 (HsLua.CLI). Copyright © 2017-2026 Albert
/// Krewinkel. License: MIT, see licenses/hslua.txt.
pub fn run_interpreter(args: &[String], env: &mut Env) -> Result<()> {
    enum Code {
        Execute(String),
        Require(String, String),
    }
    let (mut code, mut interactive, mut version, mut warnings, mut no_env) = (Vec::new(), false, false, false, false);
    let usage = |m: String| Err(Error::Io(format!("user error ({m}\n{USAGE})")));
    let mut n = 0;
    while let Some(a) = args.get(n) {
        if a == "--" {
            n += 1;
            break;
        }
        if a == "-" || !a.starts_with('-') {
            break;
        }
        n += 1;
        for (i, f) in a[1..].char_indices() {
            match f {
                'e' | 'l' => {
                    let mut value = a[1 + i + 1..].to_string();
                    if value.is_empty() {
                        match args.get(n) {
                            Some(v) => value.clone_from(v),
                            None => {
                                let kind = if f == 'e' { "stat" } else { "mod" };
                                return usage(format!("option `-{f}' requires an argument {kind}"));
                            }
                        }
                        n += 1;
                    }
                    code.push(if f == 'e' {
                        Code::Execute(value)
                    } else {
                        match value.split_once('=') {
                            Some((g, m)) => Code::Require(g.into(), m.into()),
                            None => Code::Require(value.clone(), value),
                        }
                    });
                    break;
                }
                'i' => interactive = true,
                'v' => version = true,
                'W' => warnings = true,
                'E' => no_env = true,
                _ if a.starts_with("--") => return usage(format!("unrecognized option `{a}'")),
                _ => return usage(format!("unrecognized option `-{f}'")),
            }
        }
    }
    let script = args.get(n);
    let script_args = args.get(n + 1..).unwrap_or_default();
    let info = || {
        println!("{LUA_COPYRIGHT}");
        println!(
            "Embedded in panoxide {}, compatible with pandoc {REFERENCE_PANDOC_VERSION}",
            env!("CARGO_PKG_VERSION")
        );
    };
    let interpreter = Interpreter::new(&Globals::default(), env)?;
    interpreter.with(env, |l| {
        if version {
            info();
        }
        // Index 0 is the script, or the program when there is none.
        l.new_table(args.len(), 1);
        let first = if script.is_some() { -(n as i64) - 1 } else { 0 };
        for (i, a) in std::iter::once("pandoc lua").chain(args.iter().map(String::as_str)).enumerate() {
            l.push_str(a);
            l.raw_seti(-2, first + i as i64);
        }
        l.set_global("arg");
        if warnings {
            unsafe { ffi::lua_warning(l.0, c"@on".as_ptr(), 0) };
        }
        if !no_env {
            if let Ok(init) = std::env::var("LUA_INIT") {
                match init.strip_prefix('@') {
                    Some(f) => l.load_file(Some(f))?,
                    None => l.load(init.as_bytes(), &init)?,
                }
                l.call_trace(0, 0)?;
            }
        }
        for c in &code {
            match c {
                Code::Execute(s) => {
                    l.load(s.as_bytes(), s)?;
                    l.call_trace(0, 0)?;
                }
                Code::Require(global, module) => {
                    l.global("require");
                    l.push_str(module);
                    l.call_trace(1, 1)?;
                    l.set_global(global);
                }
            }
        }
        let run = |file: Option<&str>| {
            l.load_file(file)?;
            for a in script_args {
                l.push_str(a);
            }
            l.call_trace(script_args.len() as c_int, 0)
        };
        use std::io::IsTerminal;
        match script.map(String::as_str) {
            Some("-") => run(None)?,
            Some(s) => run(Some(s))?,
            None if interactive => {}
            None if version || !code.is_empty() => return Ok(()),
            None if std::io::stdout().is_terminal() && std::io::stdin().is_terminal() => {}
            None => return run(None),
        }
        if interactive || script.is_none() {
            info();
            repl(l, None)?;
        }
        Ok(())
    })
}

/// A read-eval-print loop on standard input. `table` is the stack index of a
/// table that is merged with the globals and used as environment.
///
/// Ported from hslua-repl 0.1.2 (HsLua.REPL). Copyright © 2017-2024 Albert
/// Krewinkel. License: MIT, see licenses/hslua.txt.
pub fn repl(l: Lua, table: Option<c_int>) -> LuaResult<c_int> {
    let environment = match table {
        Some(t) => {
            push_globals(l);
            let g = l.top();
            l.push_nil();
            while l.next(g) {
                l.push_value(-2);
                if l.raw_get(t) == LUA_TNIL {
                    l.pop(1);
                    l.push_value(-2);
                    l.insert(-2);
                    l.raw_set(t);
                } else {
                    l.pop(2);
                }
            }
            l.push_value(t);
            Some(Ref::take(l))
        }
        None => None,
    };
    let stdin = std::io::stdin();
    let read_line = |prompt: &str| -> Option<String> {
        use std::io::{IsTerminal, Write};
        if stdin.is_terminal() {
            print!("{prompt}");
            let _ = std::io::stdout().flush();
        }
        let mut s = String::new();
        (stdin.read_line(&mut s).ok()? > 0).then_some(s)
    };
    let base = l.top();
    while let Some(mut input) = read_line("> ") {
        l.set_top(base);
        let mut loaded = l.load(format!("return {input}").as_bytes(), "=stdin");
        while loaded.is_err() {
            match l.load(input.as_bytes(), "=stdin") {
                Err(LuaError::Pandoc(e)) if e.to_string().ends_with("<eof>") => match read_line(">> ") {
                    Some(more) => input.push_str(&more),
                    None => break,
                },
                r => {
                    loaded = r;
                    break;
                }
            }
        }
        let r = loaded.and_then(|_| {
            if let Some(e) = &environment {
                e.push(l);
                unsafe {
                    if ffi::lua_setupvalue(l.0, -2, 1).is_null() {
                        l.pop(1);
                    }
                }
            }
            l.call_trace(0, LUA_MULTRET)?;
            let n = l.top() - base;
            if n > 0 {
                l.need(n + 1)?;
                l.global("print");
                for i in 1..=n {
                    l.push_value(base + i);
                }
                l.pcall(n, 0)?;
            }
            Ok(())
        });
        if let Err(e) = r {
            println!("{}", e.into_error(l));
            l.set_top(base);
        }
    }
    Ok(l.top() - base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoxide_core::ast::{Block, Inline, Meta, MetaValue};

    fn filter(name: &str, code: &str) -> Result<Pandoc> {
        set_host(Host {
            read: |_, _, _| unreachable!(),
            write: |_, _, _| unreachable!(),
            citeproc: |_, _| unreachable!(),
            references: |_, _| unreachable!(),
            json_filter: |_, _, _, _, _| unreachable!(),
            fetch: |_, _| unreachable!(),
            fill_media: |_, _| unreachable!(),
            format_from_paths: |_| None,
            parse_options: |_| unreachable!(),
            message_json: |_, _| unreachable!(),
            default_options: || serde_json::Value::Null,
        });
        let path = std::env::temp_dir().join(format!("panoxide-{}-{name}.lua", std::process::id()));
        std::fs::write(&path, code).unwrap();
        let doc = Pandoc::new(Meta::new(), vec![Block::Para(vec![Inline::Str("a".into())])]);
        let globals = Globals { format: Some("html"), ..Default::default() };
        let r = run_filter(&path.to_string_lossy(), &globals, doc, &mut Env::default());
        std::fs::remove_file(path).unwrap();
        r
    }

    #[test]
    fn filters_come_from_globals_or_a_returned_list() {
        let doc = filter("global", "function Str(s) return s.text .. FORMAT end").unwrap();
        assert_eq!(doc.blocks, [Block::Para(vec![Inline::Str("ahtml".into())])]);
        let list = "return {{Str = function() return {} end}, {Meta = function(m) m.x = 'y' return m end}}";
        let doc = filter("list", list).unwrap();
        assert_eq!(doc.blocks, [Block::Para(vec![])]);
        assert_eq!(doc.meta.get("x"), Some(&MetaValue::MetaString("y".into())));
    }

    #[test]
    fn errors_have_a_traceback() {
        let e = filter("error", "function Str(s) error 'no' end").unwrap_err().to_string();
        assert!(e.contains("error.lua:1: no\nstack traceback:\n"), "{e}");
    }
}
