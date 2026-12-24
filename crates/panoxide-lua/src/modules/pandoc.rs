//! Top-level functions of the `pandoc` module.

use super::push_functions;
use crate::ctx::*;
use crate::func::{Args, Func};
use crate::lua::*;
use crate::options::*;
use crate::peek::*;
use crate::types::*;
use crate::userdata::*;
use panoxide_core::ast::{Block, Inline, Pandoc};
use panoxide_core::ext::{format_info, Extension, FormatSpec};
use panoxide_core::format_data::FORMATS;
use panoxide_core::{normal_path, Error, Highlighting, Input, Output, WriterOptions};
use std::ffi::c_int;
use std::path::PathBuf;

/// Readers that take binary input.
pub const BINARY_READERS: &[&str] = &["docx", "epub", "odt", "pptx", "xlsx"];
/// Writers that produce binary output.
pub const BINARY_WRITERS: &[&str] = &["chunkedhtml", "docx", "epub", "epub2", "epub3", "odt", "pptx"];

pub static FUNCTIONS: &[Func] = &[
    Func::new("Pandoc", pandoc_constructor),
    Func::new("Meta", |l| push_meta(l, &Args::new(l, "Meta").req(1, "meta", peek_meta)?).map(|_| 1)),
    Func::new("Blocks", |l| {
        push_blocks(l, &Args::new(l, "Blocks").req(1, "block_like_elements", peek_blocks_fuzzy)?).map(|_| 1)
    }),
    Func::new("Inlines", |l| {
        push_inlines(l, &Args::new(l, "Inlines").req(1, "inline_like_elements", peek_inlines_fuzzy)?).map(|_| 1)
    }),
    Func::new("Attr", attr_constructor),
    Func::new("AttributeList", attribute_list_constructor),
    Func::new("Caption", caption_constructor),
    Func::new("Cell", cell_constructor),
    Func::new("Citation", citation_constructor),
    Func::new("ListAttributes", list_attributes_constructor),
    Func::new("Row", row_constructor),
    Func::new("SimpleTable", simple_table_constructor),
    Func::new("TableBody", table_body_constructor),
    Func::new("TableFoot", table_foot_constructor),
    Func::new("TableHead", table_head_constructor),
    Func::new("ReaderOptions", reader_options_constructor),
    Func::new("WriterOptions", writer_options_constructor),
    Func::new("pipe", pipe),
    Func::new("read", read),
    Func::new("write", write),
    Func::new("write_classic", crate::classic::write_classic),
    Func::new("walk_block", |l| {
        let a = Args::new(l, "walk_block");
        let b = a.req(1, "block", peek_block_fuzzy)?;
        let f = Filter { order: WalkingOrder::Typewise, ..a.req(2, "lua_filter", peek_filter)? };
        push_ud(l, crate::walk::walk_block(l, &f, b)?).map(|_| 1)
    }),
    Func::new("walk_inline", |l| {
        let a = Args::new(l, "walk_inline");
        let x = a.req(1, "inline", peek_inline_fuzzy)?;
        let f = Filter { order: WalkingOrder::Typewise, ..a.req(2, "lua_filter", peek_filter)? };
        push_ud(l, crate::walk::walk_inline(l, &f, x)?).map(|_| 1)
    }),
    Func::new("with_state", with_state),
    Func::new("sha1", super::utils::sha1),
];

pub fn push(l: Lua) -> LuaResult<()> {
    push_functions(l, FUNCTIONS);
    for fs in [INLINE_CONSTRUCTORS, BLOCK_CONSTRUCTORS, META_CONSTRUCTORS] {
        for f in fs {
            l.push_func(f);
            l.raw_set_field(-2, f.name);
        }
    }
    for (name, fs) in [("Inline", INLINE_CONSTRUCTORS), ("Block", BLOCK_CONSTRUCTORS)] {
        l.new_table(0, 1);
        push_functions(l, fs);
        l.raw_set_field(-2, "constructor");
        l.raw_set_field(-2, name);
    }
    let constants = ALIGNMENTS
        .iter()
        .map(|x| x.0)
        .chain(MATH_TYPES.iter().map(|x| x.0))
        .chain(QUOTE_TYPES.iter().map(|x| x.0))
        .chain(CITATION_MODES.iter().map(|x| x.0))
        .chain(LIST_STYLES.iter().map(|x| x.0))
        .chain(LIST_DELIMS.iter().map(|x| x.0));
    for c in constants {
        l.push_str(c);
        l.raw_set_field(-2, c);
    }
    for (name, reading, binary) in [("readers", true, BINARY_READERS), ("writers", false, BINARY_WRITERS)] {
        l.new_table(0, FORMATS.len());
        for f in FORMATS.iter().filter(|f| if reading { f.1 } else { f.2 } && f.0 != "pdf") {
            l.push_str(if binary.contains(&f.0) { "bytestring" } else { "text" });
            l.raw_set_field(-2, f.0);
        }
        l.raw_set_field(-2, name);
    }
    Ok(())
}

// ---------------------------------------------------------------- formats

fn unsupported_extension(ext: &str, format: &str) -> Error {
    Error::UnsupportedExtension(ext.into(), format.into())
}

/// A format given as `name+ext-ext` or as a table with `format` and `extensions`.
fn peek_format(l: Lua, i: c_int, reading: bool) -> Peek<FormatSpec> {
    let unknown = |name: &str| -> PeekError {
        let e = if reading { Error::UnknownReader(name.into()) } else { Error::UnknownWriter(name.into()) };
        PeekError::Raise(LuaError::Pandoc(e))
    };
    let known =
        |name: &str| format_info(name).filter(|f| if reading { f.readable } else { f.writable && name != "pdf" });
    let r = match l.ty(i) {
        LUA_TSTRING => {
            let spec = peek_text(l, i)?;
            let name = spec.split(['+', '-']).next().unwrap_or("");
            if known(name).is_none() {
                return Err(unknown(name));
            }
            panoxide_core::ext::parse_format_spec(&spec, reading).map_err(|e| PeekError::Raise(LuaError::Pandoc(e)))
        }
        LUA_TTABLE => (|| {
            let name = peek_field(l, i, "format", peek_text)?;
            let info = known(&name).ok_or_else(|| unknown(&name))?;
            let changes = peek_field(l, i, "extensions", |l, i| {
                if l.is_none_or_nil(i) {
                    Ok(None)
                } else {
                    peek_extension_changes(l, i).map(Some)
                }
            })?;
            let mut extensions = info.default_extensions;
            if let Some((exclusive, changes)) = changes {
                if exclusive {
                    extensions = Default::default();
                }
                for (ext, on) in changes {
                    let e = Extension::from_name(&ext)
                        .filter(|e| info.supported_extensions.has(*e))
                        .ok_or_else(|| PeekError::Raise(LuaError::Pandoc(unsupported_extension(&ext, &name))))?;
                    if on {
                        extensions.enable(e)
                    } else {
                        extensions.disable(e)
                    }
                }
            }
            Ok(FormatSpec { name, extensions })
        })(),
        _ => peek_text(l, i).and_then(|n| Err(unknown(&n))),
    };
    retrieving("flavored format", r)
}

/// Extension settings: a list of all enabled extensions (`true`), or changes to the defaults.
type ExtensionChanges = (bool, Vec<(String, bool)>);

fn peek_extension_changes(l: Lua, i: c_int) -> Peek<ExtensionChanges> {
    if l.ty(i) == LUA_TTABLE && l.raw_len(i) > 0 {
        return Ok((true, peek_list(l, i, peek_text)?.into_iter().map(|e| (e, true)).collect()));
    }
    let status = |l: Lua, i: c_int| match l.ty(i) {
        LUA_TSTRING => match peek_text(l, i)?.as_str() {
            "enable" => Ok(true),
            "disable" => Ok(false),
            _ => fail("extension status must be 'enable' or 'disable'"),
        },
        _ => peek_bool(l, i),
    };
    // The names can also be listed under `enable` and `disable`.
    let mut changes = Vec::new();
    for (key, on) in [("enable", true), ("disable", false)] {
        let names =
            peek_field(l, i, key, |l, i| if l.ty(i) == LUA_TTABLE { peek_list(l, i, peek_text) } else { Ok(vec![]) })?;
        changes.extend(names.into_iter().map(|n| (n, on)));
    }
    let single = |l: Lua, i: c_int| if l.ty(i) == LUA_TTABLE { Ok(None) } else { status(l, i).map(Some) };
    changes.extend(peek_pairs(l, i, peek_text, single)?.into_iter().filter_map(|(n, on)| Some((n, on?))));
    Ok((false, changes))
}

/// Formats that end every ordinary block with a line ending.
fn is_line_format(format: &str) -> bool {
    const FORMATS: &[&str] = &[
        "asciidoc",
        "asciidoc_legacy",
        "asciidoctor",
        "context",
        "csljson",
        "djot",
        "fb2",
        "gfm",
        "haddock",
        "ipynb",
        "markua",
        "mediawiki",
        "muse",
        "org",
        "plain",
        "rst",
        "typst",
        "vimdoc",
    ];
    FORMATS.contains(&format) || format.starts_with("markdown") || format.starts_with("commonmark")
}

/// Whether a writer ends its output with a line ending when `last` is the last block.
fn ends_with_newline(w: &WriterOptions, last: &Block) -> bool {
    use Block::*;
    let ends_in_note = |v: &[Inline]| matches!(v.last(), Some(Inline::Note(_)));
    let format = w.format.as_str();
    match (format, last) {
        ("latex" | "ms", Div(_, inner)) => inner.last().is_some_and(|b| ends_with_newline(w, b)),
        ("latex", b) => matches!(b, CodeBlock(..)),
        ("ms", b) => matches!(b, Para(v) if ends_in_note(v)),
        ("dzslides" | "revealjs" | "s5" | "slideous" | "slidy", b) => matches!(b, Header(..)),
        ("mediawiki", Para(v)) => !ends_in_note(v),
        ("mediawiki", b) => !matches!(b, Plain(_) | BlockQuote(_) | CodeBlock(..) | RawBlock(..)),
        ("textile", b) => !matches!(b, Plain(_) | RawBlock(..)),
        ("org" | "texinfo", RawBlock(f, _)) if f == "latex" || f == "tex" => false,
        ("context" | "dokuwiki" | "org" | "rst" | "t2t", b) => !matches!(b, Plain(_)),
        ("typst", b) => !matches!(b, Plain(_) | Div(..)),
        ("xwiki", b) => !matches!(b, Plain(_) | BlockQuote(_) | Figure(..)),
        ("zimwiki", b) => !matches!(b, Plain(_) | DefinitionList(_)),
        ("jira", b) => !matches!(b, BlockQuote(_) | CodeBlock(..) | Header(..) | HorizontalRule),
        ("texinfo", b) => {
            !matches!(b, Plain(_) | Para(_) | BlockQuote(_) | Div(..) | Figure(..) | Header(..) | LineBlock(_))
        }
        ("rtf", _) => true,
        _ => is_line_format(format),
    }
}

/// The output of a writer without the line ending that the command line adds
/// to every output: only some formats end in one by themselves.
pub fn writer_text(mut text: String, doc: &Pandoc, w: &WriterOptions) -> String {
    let format = w.format.as_str();
    let keep = match (&w.template, doc.blocks.last()) {
        (Some(t), _) => t.ends_with('\n') || matches!(format, "native" | "xml") || is_line_format(format),
        _ if w.standalone_requested && matches!(format, "native" | "xml") => true,
        (None, None) => matches!(format, "csljson" | "fb2" | "ipynb" | "rtf" | "texinfo"),
        (None, Some(_)) if text == "\n" => format == "rtf",
        // Code that is highlighted here is a function call.
        (None, Some(Block::CodeBlock(..))) if format == "typst" => text.ends_with("```\n"),
        (None, Some(b)) => ends_with_newline(w, b),
    };
    if !keep && text.ends_with('\n') {
        text.pop();
    }
    text
}

// ---------------------------------------------------------------- reading and writing

fn read(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "read");
    let sources = a.req(1, "content", super::types::peek_sources)?;
    let spec = match a.opt(2, "formatspec", |l, i| peek_format(l, i, true))? {
        Some(s) => s,
        None => panoxide_core::ext::parse_format_spec("markdown", true)?,
    };
    let opts = a.opt(3, "reader_options", peek_reader_options)?.unwrap_or_else(default_reader_options);
    let files = a.opt(4, "read_env", peek_read_env)?;
    let mut ropts = opts.opts;
    ropts.format = spec.name.clone();
    ropts.extensions = spec.extensions;
    let binary = BINARY_READERS.contains(&spec.name.as_str());
    let host = host()?;
    let doc = with_env(l, |env| {
        let old_sources = std::mem::take(&mut env.sources);
        let input = if binary {
            Input::Bytes(sources.iter().flat_map(|s| s.text.iter().copied()).collect())
        } else {
            let mut text = String::new();
            for s in &sources {
                env.sources.push((s.name.clone(), text.len()));
                text.push_str(&String::from_utf8_lossy(&s.text).replace('\r', ""));
            }
            Input::Text(text)
        };
        let old_sandbox = files.map(|f| env.sandbox.replace(f));
        let r = (host.read)(&input, &ropts, env);
        if let Some(old) = old_sandbox {
            env.sandbox = old;
        }
        env.sources = old_sources;
        r
    })?;
    push_ud(l, doc).map(|_| 1)
}

type Files = std::collections::BTreeMap<String, Vec<u8>>;

/// Names of files to provide, or names mapped to contents.
fn peek_read_env(l: Lua, i: c_int) -> Peek<Files> {
    if l.ty(i) != LUA_TTABLE {
        return mismatch(l, "table", i);
    }
    let i = l.abs(i);
    let mut files = Files::new();
    l.need(4)?;
    let top = l.top();
    l.push_nil();
    while l.next(i) {
        if l.ty(-2) == LUA_TNUMBER {
            let name = peek_text(l, l.top())?;
            let bytes = std::fs::read(&name).map_err(|e| PeekError::Raise(LuaError::Pandoc(io_error(&name, &e))))?;
            files.insert(normal_path(&name), bytes);
        } else {
            files.insert(normal_path(&peek_text(l, l.top() - 1)?), peek_bytes(l, l.top())?);
        }
        l.pop(1);
    }
    l.set_top(top);
    Ok(files)
}

/// An I/O error in the wording of pandoc's runtime.
pub fn io_error(path: &str, e: &std::io::Error) -> Error {
    Error::Io(format!("{path}: withBinaryFile: {}", describe_io(e)))
}

pub fn describe_io(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    let text = e.to_string();
    let detail = text.split(" (os error").next().unwrap_or("").to_string();
    let kind = match e.kind() {
        NotFound => "does not exist",
        PermissionDenied => "permission denied",
        AlreadyExists => "already exists",
        IsADirectory | NotADirectory => "inappropriate type",
        DirectoryNotEmpty => "unsatisfied constraints",
        _ => "failed",
    };
    format!("{kind} ({detail})")
}

/// Pushes a document as text or bytes of a format.
pub fn push_written(l: Lua, doc: &Pandoc, wopts: &WriterOptions) -> LuaResult<()> {
    let host = host()?;
    match with_env(l, |env| (host.write)(doc, wopts, env))? {
        Output::Text(s) => l.push_str(&writer_text(s, doc, wopts)),
        Output::Bytes(b) => l.push_bytes(&b),
    }
    Ok(())
}

/// An output format given as optional argument `i`.
pub fn format_argument(l: Lua, i: c_int) -> LuaResult<Option<FormatSpec>> {
    Args::new(l, "documentation").opt(i, "format", |l, i| peek_format(l, i, false))
}

fn write(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "write");
    let doc = a.req(1, "doc", peek_pandoc)?;
    let spec = match a.opt(2, "formatspec", |l, i| peek_format(l, i, false))? {
        Some(s) => s,
        None => panoxide_core::ext::parse_format_spec("html", false)?,
    };
    let opts = a.opt(3, "writer_options", peek_writer_options)?.unwrap_or_else(default_writer_options);
    let mut wopts = opts.into_options();
    wopts.format = spec.name;
    wopts.extensions = spec.extensions;
    // By default, Typst highlights code itself.
    if wopts.format == "typst" && matches!(&wopts.highlighting, Highlighting::Style(s) if s == "pygments") {
        wopts.highlighting = Highlighting::Idiomatic;
    }
    push_written(l, &doc, &wopts)?;
    Ok(1)
}

fn pipe(l: Lua) -> LuaResult<c_int> {
    use std::io::Write;
    let a = Args::new(l, "pipe");
    let command = a.req(1, "command", peek_text)?;
    let args = a.req(2, "args", |l, i| peek_list(l, i, peek_text))?;
    let input = a.req(3, "input", peek_bytes)?;
    let mut child = std::process::Command::new(&command)
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            LuaError::Pandoc(Error::Io(format!("{command}: createProcess: posix_spawnp: {}", describe_io(&e))))
        })?;
    let mut stdin = child.stdin.take();
    let writer = std::thread::spawn(move || {
        if let Some(s) = &mut stdin {
            let _ = s.write_all(&input);
        }
    });
    let out = child.wait_with_output().map_err(|e| LuaError::Pandoc(e.into()))?;
    let _ = writer.join();
    if out.status.success() {
        l.push_bytes(&out.stdout);
        return Ok(1);
    }
    l.new_table(0, 3);
    l.push_str(&command);
    l.raw_set_field(-2, "command");
    l.push_int(exit_code(&out.status));
    l.raw_set_field(-2, "error_code");
    l.push_bytes(&out.stdout);
    l.raw_set_field(-2, "output");
    if l.new_metatable(c"pandoc pipe error") {
        l.push_fn(|l| {
            let get = |k: &str| {
                l.raw_field(1, k);
                let s = l.to_string_lossy(-1).unwrap_or_default();
                l.pop(1);
                s
            };
            let output = get("output");
            let output = if output.is_empty() { "<no output>".to_string() } else { output };
            l.push_str(&format!("Error running {} (error code {}): {output}", get("command"), get("error_code")));
            Ok(1)
        });
        l.raw_set_field(-2, "__tostring");
    }
    l.set_metatable(-2);
    Err(LuaError::Value(Ref::take(l)))
}

/// Exit code; a process killed by signal `n` counts as `-n`.
pub fn exit_code(s: &std::process::ExitStatus) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(n) = s.signal() {
            return -n as i64;
        }
    }
    s.code().unwrap_or(1) as i64
}

enum StateChange {
    Headers(Vec<(String, String)>),
    Resources(Vec<PathBuf>),
    DataDir(PathBuf),
}

fn with_state(l: Lua) -> LuaResult<c_int> {
    let a = Args::new(l, "with_state");
    let changes = a.req(1, "options", |l, i| {
        let i = l.abs(i);
        let mut out = Vec::new();
        for key in peek_pairs(l, i, peek_text, |_, _| Ok(()))?.into_iter().map(|kv| kv.0) {
            out.push(match key.as_str() {
                "request_headers" => StateChange::Headers(peek_field(l, i, &key, |l, i| {
                    peek_list(l, i, |l, i| peek_pair(l, i, peek_text, peek_text))
                })?),
                "resource_path" => StateChange::Resources(
                    peek_field(l, i, &key, |l, i| peek_list(l, i, peek_text))?.into_iter().map(PathBuf::from).collect(),
                ),
                "user_data_dir" => StateChange::DataDir(peek_field(l, i, &key, peek_text)?.into()),
                _ => return fail(format!("Unknown or unsupported state option: {key}")),
            });
        }
        Ok(out)
    })?;
    a.req(2, "callback", |l, i| if l.ty(i) == LUA_TFUNCTION { Ok(()) } else { mismatch(l, "function", i) })?;
    let saved = {
        let mut e = env(l);
        let saved = (e.request_headers.clone(), e.resource_path.clone(), e.data_dir.clone());
        for c in changes {
            match c {
                StateChange::Headers(h) => e.request_headers = h,
                StateChange::Resources(r) => e.resource_path = r,
                StateChange::DataDir(d) => e.data_dir = Some(d),
            }
        }
        saved
    };
    l.set_top(2);
    let r = l.pcall_value(0, LUA_MULTRET);
    let mut e = env(l);
    (e.request_headers, e.resource_path, e.data_dir) = saved;
    drop(e);
    r?;
    Ok(l.top() - 1)
}
