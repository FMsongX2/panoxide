//! Readers for pandoc's Markdown and its variants: markdown, markdown_strict,
//! markdown_phpextra, markdown_mmd and markdown_github.
//!
//! The document is parsed twice. The first pass collects definitions that may
//! be used before they appear (links, footnotes, headings, example numbers);
//! the second one resolves them.

mod abbrev;
mod attr;
mod block;
mod finish;
mod html;
mod inline;
mod latex;
mod link;
mod list;
mod meta;
mod parser;
mod state;
mod table;

use panoxide_core::ast::{Meta, Pandoc};
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use parser::{Context, Parser};
use state::{Defs, State};
use std::borrow::Cow;
use std::rc::Rc;

/// Reads `markdown`.
pub fn read_markdown(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(&input.text(), opts, env)
}

/// Reads `markdown_strict`.
pub fn read_markdown_strict(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(&input.text(), opts, env)
}

/// Reads `markdown_phpextra`.
pub fn read_markdown_phpextra(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(&input.text(), opts, env)
}

/// Reads `markdown_mmd`.
pub fn read_markdown_mmd(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(&input.text(), opts, env)
}

/// Reads `markdown_github`.
pub fn read_markdown_github(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(&input.text(), opts, env)
}

/// Stack size of the parsing thread; nesting is bounded by [`state::MAX_DEPTH`].
const STACK: usize = 256 << 20;

fn on_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> Result<T> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(s, f)
            .map_err(|e| Error::Io(e.to_string()))?
            .join()
            .map_err(|_| Error::Parse("internal error in the markdown reader".into()))
    })
}

/// Replaces tabs by spaces up to the next tab stop.
fn expand_tabs<'a>(text: &'a str, opts: &ReaderOptions) -> Cow<'a, str> {
    if opts.preserve_tabs || opts.tab_stop == 0 || !text.contains('\t') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = opts.tab_stop - col % opts.tab_stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            _ => {
                out.push(c);
                col = if c == '\n' { 0 } else { col + 1 };
            }
        }
    }
    Cow::Owned(out)
}

fn read(text: &str, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let original = text;
    let text = expand_tabs(original, opts);
    let mut newlines = 0;
    let mut from = 0;
    let mut sources = Vec::new();
    for (name, offset) in &env.sources {
        newlines += original[from..*offset].matches('\n').count();
        from = *offset;
        sources.push((name.clone(), newlines + 1));
    }
    let sources = &sources;
    let (doc, warnings) = on_big_stack(|| {
        let end = if text.ends_with("\n\n") {
            "\n"
        } else if text.ends_with('\n') {
            "\n\n"
        } else {
            "\n\n\n"
        };
        let source = format!("{text}{end}");
        let known = Rc::new(pass(&source, opts, Rc::default(), false, sources).found);
        let mut st = pass(&source, opts, known, true, sources);
        if let Some(e) = st.error.take() {
            return Err(e);
        }
        Ok((finish::document(&mut st), finish::warnings(st)))
    })??;
    env.warnings.extend(warnings);
    Ok(doc)
}

/// Parses the whole document once; the blocks are left in the state.
fn pass<'o>(
    source: &str,
    opts: &'o ReaderOptions,
    known: Rc<Defs>,
    last: bool,
    sources: &'o [(String, usize)],
) -> State<'o> {
    let mut st = State::new(opts, known, last);
    st.sources = sources;
    let mut p = Parser::new(source, &mut st, Context::default());
    meta::title_block(&mut p);
    let mut blocks = Vec::new();
    loop {
        blocks.extend(p.blocks());
        if p.at_end() {
            break;
        }
        p.next_line();
    }
    st.blocks = blocks;
    st
}

/// Parses YAML metadata text, as in `--metadata-file` and YAML bibliographies.
/// Strings are read with the Markdown format of `opts`. The first name in
/// `env.sources` is used in messages.
pub fn parse_yaml_metadata(text: &str, opts: &ReaderOptions, env: &mut Env) -> Result<Meta> {
    let name = env.sources.first().map(|s| s.0.clone()).unwrap_or_default();
    let at = meta::yaml_position(Some(&name), 1, 1);
    // A final `---` ends the document rather than starting another one.
    let body = text.trim_end();
    let closed = body.strip_suffix("\n---").map(|b| format!("{b}\n...\n"));
    let text = closed.as_deref().unwrap_or(text);
    let (meta, warnings) = on_big_stack(|| {
        let parsed = panoxide_core::yaml::parse(text).map_err(|e| meta::yaml_error(&at, &e))?;
        let entries = match parsed.value {
            panoxide_core::yaml::Yaml::Map(m) => m,
            panoxide_core::yaml::Yaml::Null => Vec::new(),
            _ => return Err(Error::Parse(format!("Error at {at}:\nexpected YAML object"))),
        };
        let chunk = Some(format!("{name}_chunk"));
        let mut st = State::new(opts, Rc::default(), false);
        st.chunk = chunk.clone();
        meta::yaml_map(&mut st, entries.clone());
        let known = Rc::new(std::mem::take(&mut st.found));
        let mut st = State::new(opts, known, true);
        st.chunk = chunk;
        for k in parsed.duplicate_keys {
            let space = if name.is_empty() { "" } else { " " };
            st.warn(format!("YAML warning ({name}{space}line 1 column 1): Duplicate key: {k}"));
        }
        let meta = meta::yaml_map(&mut st, entries);
        st.meta = meta;
        let doc = finish::document(&mut st);
        Ok((doc.meta, st.warnings))
    })??;
    env.warnings.extend(warnings);
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoxide_core::ast::{Block, Inline, MetaValue};

    fn options(format: &str) -> ReaderOptions {
        ReaderOptions {
            extensions: panoxide_core::ext::default_extensions(format),
            ..ReaderOptions::default()
        }
    }

    fn blocks(text: &str) -> Vec<Block> {
        let input = Input::Text(text.into());
        read_markdown(&input, &options("markdown"), &mut Env::default()).unwrap().blocks
    }

    /// Unbalanced delimiters are plain text, and looking for their partners
    /// must neither take quadratic time nor exhaust the stack.
    #[test]
    fn unbalanced_delimiters() {
        for s in ["[", "![", "^[", "*a **b ", "'a ", "~~a ", "`", "\\foo{", "\\begin{a}", "<div>", "> ", "- ", "[a]("] {
            let text = s.repeat(3000);
            assert!(!blocks(&text).is_empty(), "{s}");
        }
    }

    #[test]
    fn nested_lines_do_not_split_characters() {
        for s in ["\u{e9}", "\u{1f600}", "\u{a0}", "\u{2028}"] {
            for t in ["- ", "> ", "[", "@", "\\", "`", "$", "| ", "# ", "[^1]: ", "a\n: ", "<", "&", "^", "--- ---\n"] {
                blocks(&format!("{t}{s}{t}{s}\n{s}{t}"));
            }
        }
    }

    #[test]
    fn warnings_name_the_file_and_its_line() {
        let mut env = Env { sources: vec![("a.md".into(), 0), ("b.md".into(), 3)], ..Env::default() };
        let input = Input::Text("x\n\n[a]: b\n[a]: c\n\n[^n]: d\n".into());
        read_markdown(&input, &options("markdown"), &mut env).unwrap();
        assert_eq!(
            env.warnings,
            [
                "Note with key 'n' defined at b.md line 4 column 1 but not used.",
                "Duplicate link reference '[a]' at b.md line 2 column 1",
            ]
        );
    }

    #[test]
    fn metadata_file() {
        let mut env = Env { sources: vec![("m.yaml".into(), 0)], ..Env::default() };
        let opts = options("markdown");
        let meta = parse_yaml_metadata("---\na: '*b*'\n---\n", &opts, &mut env).unwrap();
        let MetaValue::MetaInlines(a) = &meta["a"] else { panic!("{meta:?}") };
        assert!(matches!(a.as_slice(), [Inline::Emph(_)]));
        let error = parse_yaml_metadata("a: 'b", &opts, &mut env).unwrap_err();
        assert!(error.to_string().starts_with("Error parsing YAML metadata at \"m.yaml\" (line 1, column 1):\n"));
        assert_eq!(error.exit_code(), 64);
    }
}
