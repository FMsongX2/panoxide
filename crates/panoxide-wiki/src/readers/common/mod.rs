//! Helpers used by several readers.

pub mod builder;
pub mod chars;
pub mod headings;
pub mod html;
pub mod notes;
pub mod numbers;
pub mod parser;
pub mod smart;

use panoxide_core::{Error, Input, ReaderOptions, Result};

/// The input text with tabs expanded, carriage returns removed and a final
/// newline.
pub fn source(input: &Input, opts: &ReaderOptions) -> String {
    normalize(&input.text(), opts)
}

/// Normalizes text like [`source`].
pub fn normalize(text: &str, opts: &ReaderOptions) -> String {
    let mut out = expand_tabs(text, if opts.preserve_tabs { 0 } else { opts.tab_stop });
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn expand_tabs(text: &str, tab_stop: usize) -> String {
    if tab_stop == 0 || !text.contains('\t') {
        return text.replace('\r', "");
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = tab_stop - col % tab_stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\r' => {}
            '\n' => {
                out.push(c);
                col = 0;
            }
            _ => {
                out.push(c);
                col += 1;
            }
        }
    }
    out
}

/// Runs a recursive parser on a stack that is large enough for deeply nested
/// input.
pub fn with_deep_stack<T: Send>(f: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    const STACK: usize = 1 << 30;
    std::thread::scope(|s| match std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, f) {
        Ok(h) => h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)),
        Err(e) => Err(e.into()),
    })
}

/// Adds the name of the input file to a parse error.
pub fn in_file<T>(result: Result<T>, env: &panoxide_core::Env) -> Result<T> {
    result.map_err(|e| {
        let Error::Parse(message) = e else { return e };
        let Some(rest) = message.strip_prefix("Error at (line ") else { return Error::Parse(message) };
        let Some((line, rest)) = rest.split_once(',') else { return Error::Parse(message) };
        let mut line: usize = line.parse().unwrap_or(1);
        let files = &env.input_files;
        for (i, name) in files.iter().enumerate().filter(|(_, f)| *f != "-") {
            if i + 1 < files.len() {
                // The text of all files is read as one.
                let lines = env.read_file(name).map_or(0, |b| b.iter().filter(|c| **c == b'\n').count() + 1);
                if line > lines {
                    line -= lines;
                    continue;
                }
            }
            return Error::Parse(format!("Error at \"{name}\" (line {line},{rest}"));
        }
        Error::Parse(message)
    })
}

/// A parse error at byte offset `at`, in the wording of pandoc's parsers.
pub fn parse_error(text: &str, at: usize, unexpected: &str) -> Error {
    if at == text.len() && text.ends_with('\n') {
        // Another line break has been added to the text.
        let line = text.matches('\n').count() + 2;
        return Error::Parse(format!("Error at (line {line}, column 1):\nunexpected {unexpected}\n\n^"));
    }
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = text[..start].matches('\n').count() + 1;
    let column = text[start..at].chars().count() + 1;
    let source = text[start..].lines().next().unwrap_or_default();
    let pad = " ".repeat(column - 1);
    Error::Parse(format!("Error at (line {line}, column {column}):\nunexpected {unexpected}\n{source}\n{pad}^"))
}
