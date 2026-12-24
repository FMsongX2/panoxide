//! HTML reader.

mod attrs;
mod entities;
mod names;
mod parser;
mod table;
pub mod tags;
mod text;
pub mod uri;

pub use attrs::HTML_ATTRIBUTES;

use panoxide_core::ast::{Attr, Block, Pandoc};
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use std::borrow::Cow;

/// Reads `html`.
pub fn read_html(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let mut src = expand_tabs(&text, if opts.preserve_tabs { 0 } else { opts.tab_stop }).into_owned();
    // Pandoc ends every input file with a newline and separates files by another.
    if env.sources.len() < 2 {
        if !src.ends_with('\n') {
            src.push('\n');
        }
        src.push('\n');
    }
    let out = parse(&src, opts)?;
    for w in out.warnings {
        env.warn(w);
    }
    Ok(Pandoc::new(out.meta, select_main(out.blocks)))
}

/// Parses an HTML snippet embedded in another format, such as raw HTML in
/// Markdown. Metadata and duplicate-identifier warnings are discarded.
/// Inline-only snippets yield one `Plain`.
pub fn parse_html_fragment(html: &str, opts: &ReaderOptions) -> Result<Vec<Block>> {
    Ok(parse(html, opts)?.blocks)
}

/// Stack for deeply nested documents; pages are only committed when used.
const DEEP_STACK: usize = 1 << 30;

fn parse(src: &str, opts: &ReaderOptions) -> Result<parser::Outcome> {
    let toks = tags::parse(src);
    let run = || parser::Parser::new(&toks, src, opts).document();
    if toks.iter().filter(|t| matches!(t.tag, tags::Tag::Open(..))).count() < 200 {
        run()
    } else {
        std::thread::scope(|s| {
            let t = std::thread::Builder::new().stack_size(DEEP_STACK).spawn_scoped(s, run)?;
            t.join().unwrap_or_else(|_| Err(Error::Other(1, "internal error in the HTML reader".into())))
        })
    }
}

/// Replaces tabs by spaces up to the next multiple of `stop` columns (0 keeps them).
fn expand_tabs(s: &str, stop: usize) -> Cow<'_, str> {
    if stop == 0 || !s.contains('\t') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    let mut col = 0;
    for c in s.chars() {
        match c {
            '\t' => {
                let n = stop - col % stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    Cow::Owned(out)
}

/// If parts of the document are marked as the main content, only they count.
fn select_main(mut blocks: Vec<Block>) -> Vec<Block> {
    fn is_main(b: &Block) -> bool {
        matches!(b, Block::Div(a, _) if a.2.iter().any(|(k, v)| k == "role" && v == "main"))
    }
    struct Find(Vec<Block>);
    impl panoxide_core::walk::Visitor for Find {
        fn blocks(&mut self, v: &mut Vec<Block>) {
            for b in v {
                if is_main(b) {
                    self.0.push(b.clone());
                }
                panoxide_core::walk::walk_block(self, b);
            }
        }
    }
    let mut find = Find(Vec::new());
    panoxide_core::walk::Visitor::blocks(&mut find, &mut blocks);
    let mut found = find.0;
    match found.as_mut_slice() {
        [] => blocks,
        [Block::Div(Attr(id, classes, _), content)] if id.is_empty() && classes.is_empty() => {
            std::mem::take(content)
        }
        _ => found,
    }
}

fn base64(data: &[u8]) -> String {
    const CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() { CHARS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoxide_core::ast::Inline;
    use panoxide_core::ext::{self, Extension};

    fn read(html: &str, exts: &[Extension]) -> Result<(Pandoc, Vec<String>)> {
        let mut extensions = ext::default_extensions("html");
        exts.iter().for_each(|e| extensions.enable(*e));
        let opts = ReaderOptions { extensions, ..Default::default() };
        let mut env = Env::default();
        read_html(&Input::Text(html.into()), &opts, &mut env).map(|d| (d, env.warnings))
    }

    /// The JSON encoding of the blocks, with empty attributes shortened to `@`.
    fn blocks(html: &str, exts: &[Extension]) -> String {
        let json = read(html, exts).unwrap().0.to_json();
        let (_, blocks) = json.split_once("\"blocks\":").unwrap();
        blocks.trim_end_matches('}').replace(r#"["",[],[]]"#, "@").replace('"', "'")
    }

    #[test]
    fn unclosed_and_misnested_elements() {
        assert_eq!(
            blocks("<p>a<p>b<div>c</p>d</div>", &[]),
            "[{'t':'Para','c':[{'t':'Str','c':'a'}]},{'t':'Para','c':[{'t':'Str','c':'b'}]},\
             {'t':'Div','c':[@,[{'t':'Plain','c':[{'t':'Str','c':'c'}]},{'t':'Plain','c':[{'t':'Str','c':'d'}]}]]}]"
        );
        assert_eq!(
            blocks("<b>a<i>b</b>c</i>d", &[]),
            "[{'t':'Plain','c':[{'t':'Strong','c':[{'t':'Str','c':'a'},{'t':'Emph','c':[{'t':'Str','c':'bc'}]},\
             {'t':'Str','c':'d'}]}]}]"
        );
        // An element that does not fit is skipped and its content kept.
        assert_eq!(blocks("<ul><li>x", &[]), "[{'t':'Plain','c':[{'t':'Str','c':'x'}]}]");
        assert_eq!(
            blocks("<ul><li>x", &[ext::RAW_HTML]),
            "[{'t':'RawBlock','c':['html','<ul>']},{'t':'RawBlock','c':['html','<li>']},\
             {'t':'Plain','c':[{'t':'Str','c':'x'}]}]"
        );
        assert_eq!(read("<div><q>x</div>", &[]).unwrap_err(), Error::Parse("TagClose \"div\"".into()));
    }

    #[test]
    fn endnotes_become_notes() {
        let html = "<p>a<a role=doc-noteref href='#n'>1</a><a role=doc-noteref href='#m'>2</a></p>\
                    <section role=doc-endnotes><hr><ol><li id=n>x<a role=doc-backlink href='#r'>^</a></ol></section>";
        let (doc, warnings) = read(html, &[]).unwrap();
        let note = Inline::Note(vec![Block::Plain(vec![Inline::Str("x".into())])]);
        assert_eq!(doc.blocks, [Block::Para(vec![Inline::Str("a".into()), note, Inline::Note(vec![])])]);
        assert_eq!(warnings, ["Reference not found for 'm' at input line 1 column 40"]);
    }

    #[test]
    fn failed_attempts_leave_no_trace() {
        // The headings are parsed several times before the lists are given up.
        let (doc, warnings) = read("<ul><li><h1 id=a>x</h1><h2>y</h2><ul><li><h2>y</h2>", &[]).unwrap();
        let ids: Vec<&str> = doc
            .blocks
            .iter()
            .filter_map(|b| if let Block::Header(_, a, _) = b { Some(a.0.as_str()) } else { None })
            .collect();
        assert_eq!(ids, ["a", "y", "y-1"]);
        assert!(warnings.is_empty());
    }

    #[test]
    fn base_url_applies_to_later_links() {
        let html = "<head><base href='http://h/a/b?q'></head><a href='../c#d'>x</a><a href='c d'>y</a>";
        let json = blocks(html, &[]);
        assert!(json.contains("'http://h/c#d'"), "{json}");
        assert!(json.contains("'c%20d'"), "{json}");
    }

    #[test]
    fn deep_nesting_is_refused() {
        for tag in ["<div>", "<i>", "<ul><li>", "<table><tr><td>"] {
            let r = read(&tag.repeat(50_000), &[]);
            assert!(matches!(r, Err(Error::NotImplemented(_))), "{tag}");
        }
    }

    #[test]
    fn base64_pads() {
        assert_eq!([base64(b""), base64(b"a"), base64(b"ab"), base64(b"abc")], ["", "YQ==", "YWI=", "YWJj"]);
    }
}
