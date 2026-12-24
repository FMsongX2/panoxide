//! Filters: external programs that exchange JSON, Lua scripts, citeproc.

use crate::input::io_error;
use crate::opts::Filter;
use panoxide_ast::Pandoc;
use panoxide_core::*;
use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Runs all filters in order. `format` is the output format without extensions.
pub fn run(
    filters: &[Filter],
    format: &str,
    ropts: &ReaderOptions,
    wopts: &WriterOptions,
    mut doc: Pandoc,
    env: &mut Env,
    printer: &mut crate::log::Printer,
) -> Result<Pandoc> {
    for f in filters {
        let name = match f {
            Filter::Citeproc => "citeproc".to_string(),
            Filter::Json(p) | Filter::Lua(p) => locate(p, env),
        };
        env.info(format!("Running filter {name}"));
        printer.flush(env);
        let start = std::time::Instant::now();
        doc = match f {
            Filter::Citeproc => {
                panoxide_citeproc::process_citations(&mut doc, env)?;
                doc
            }
            Filter::Json(_) => json_filter(&name, &[format.to_string()], &doc, ropts, env)?,
            Filter::Lua(_) => {
                let globals = panoxide_lua::Globals {
                    format: Some(format),
                    reader_options: Some(ropts),
                    writer_options: Some(wopts),
                };
                panoxide_lua::run_filter(&name, &globals, doc, env).map_err(|e| failure(&name, e))?
            }
        };
        printer.flush(env);
        env.info(format!("Completed filter {name} in {} ms", start.elapsed().as_millis()));
        printer.flush(env);
    }
    Ok(doc)
}

fn failure(name: &str, e: impl std::fmt::Display) -> Error {
    Error::Filter(format!("Error running filter '{name}':\n{e}"))
}

/// The path of a filter: as given, or in the `filters` directory of the user data directory.
fn locate(name: &str, env: &Env) -> String {
    if !Path::new(name).exists() {
        if let Some(p) = crate::defaults::in_data_dir(env.data_dir.as_deref(), "filters", name) {
            return p.to_string_lossy().into_owned();
        }
    }
    name.to_string()
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    p.is_file()
}

/// Finds a program in `PATH`.
pub fn find_program(name: &str) -> Option<std::path::PathBuf> {
    if name.contains('/') {
        return Some(name.into()).filter(|p: &std::path::PathBuf| is_executable(p));
    }
    let path = std::env::var_os("PATH")?;
    let suffix = std::env::consts::EXE_SUFFIX;
    std::env::split_paths(&path)
        .flat_map(|d| [d.join(name), d.join(format!("{name}{suffix}"))])
        .find(|p| is_executable(p))
}

/// The program and first argument that run a filter. Scripts that are not
/// executable are run by the interpreter for their extension.
fn command(name: &str) -> std::result::Result<Command, String> {
    let path = Path::new(name);
    if path.is_file() {
        if is_executable(path) {
            return Ok(Command::new(panoxide_core::paths::canonical(path)));
        }
        let interpreter = match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
            "py" => "python",
            "hs" => "runhaskell",
            "pl" => "perl",
            "rb" => "ruby",
            "php" => "php",
            "js" => "node",
            "r" => "Rscript",
            _ => return Err(name.into()),
        };
        let mut c = Command::new(find_program(interpreter).ok_or(interpreter)?);
        c.arg(name);
        return Ok(c);
    }
    find_program(name).map(Command::new).ok_or_else(|| name.to_string())
}

/// Runs a JSON filter with the given arguments.
pub fn json_filter(name: &str, args: &[String], doc: &Pandoc, ropts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let mut child = command(name)
        .map_err(|e| failure(name, format!("Could not find executable {e}")))?
        .args(args)
        .env("PANDOC_VERSION", format_data::REFERENCE_PANDOC_VERSION)
        .env("PANDOC_READER_OPTIONS", reader_options_json(ropts))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| failure(name, io_error(name, &e)))?;
    let mut stdin = child.stdin.take();
    let input = doc.to_json();
    let out = std::thread::scope(|s| {
        // A filter may write before it has read everything, or not read at all.
        s.spawn(move || stdin.take().map(|mut i| i.write_all(input.as_bytes())));
        child.wait_with_output()
    })?;
    if !out.status.success() {
        let code = out.status.code().unwrap_or(1);
        return Err(failure(name, format!("Filter returned error status {code}")));
    }
    Pandoc::from_json(&String::from_utf8_lossy(&out.stdout)).map_err(|e| failure(name, e))
}

/// The value of `PANDOC_READER_OPTIONS`.
fn reader_options_json(o: &ReaderOptions) -> String {
    let mut extensions: Vec<&str> = o.extensions.iter().map(|e| e.name()).collect();
    // pandoc's own order is alphabetical except for two extensions.
    extensions.sort_by_key(|e| match *e {
        "table_attributes" => "header_attributez",
        "table_captions" => "task_listz",
        e => e,
    });
    // Written by hand to keep the order of fields.
    let fields = [
        ("extensions", json!(extensions)),
        ("standalone", json!(o.standalone)),
        ("columns", json!(o.columns)),
        ("tab-stop", json!(o.tab_stop)),
        ("indented-code-classes", json!(o.indented_code_classes)),
        ("abbreviations", json!(o.abbreviations)),
        ("default-image-extension", json!(o.default_image_extension)),
        (
            "track-changes",
            json!(match o.track_changes {
                TrackChanges::Accept => "accept-changes",
                TrackChanges::Reject => "reject-changes",
                TrackChanges::All => "all-changes",
            }),
        ),
        ("strip-comments", json!(o.strip_comments)),
        ("typst-inputs", json!(o.typst_inputs)),
    ];
    let fields: Vec<String> = fields.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    format!("{{{}}}", fields.join(","))
}
