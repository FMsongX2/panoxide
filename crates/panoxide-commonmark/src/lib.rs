//! Readers for `commonmark`, `commonmark_x` and `gfm`.
//!
//! The parser is a port of the Haskell packages commonmark 0.3.1,
//! commonmark-extensions 0.2.7.3 and commonmark-pandoc 0.3.0.2 (Copyright John
//! MacFarlane (c) 2018, BSD-3-Clause, see `licenses/commonmark-hs.txt`), which
//! the reference pandoc uses. `Commonmark` parses blocks into a tree of nodes
//! (`blocks`, `starts`), and `render` turns the tree into pandoc's AST, parsing
//! inline content on the way (`inlines`, `brackets`, `emphasis`).

mod attributes;
mod autolink;
mod blocks;
mod brackets;
mod char_data;
mod chars;
mod chunk;
mod cursor;
mod emphasis;
mod entity;
mod ident;
mod inlines;
mod link;
mod list;
mod list_marker;
mod metadata;
mod node;
mod rebase;
mod render;
mod starts;
mod syntax;
mod table;
mod tag;
mod tokens;

use blocks::Blocks;
use panoxide_core::ast::{Attr, Block, Caption, Inline, MathType, Meta, Pandoc};
use panoxide_core::walk::Visitor;
use panoxide_core::{ext, Env, Input, ReaderOptions, Result};
use std::borrow::Cow;
use syntax::Syntax;
use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};

/// Reads `commonmark`.
pub fn read_commonmark(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(input, opts, env)
}

/// Reads `commonmark_x`.
pub fn read_commonmark_x(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(input, opts, env)
}

/// Reads `gfm`.
pub fn read_gfm(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read(input, opts, env)
}

/// Reads CommonMark with the extensions enabled in `opts`.
fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let syn = Syntax::new(opts.extensions);
    let mut parts = sources(&text, env);
    for (_, text) in &mut parts {
        *text = prepare(std::mem::take(text), opts);
    }
    let mut meta = Meta::new();
    let mut skipped = 0;
    let mut first_line = 1;
    if opts.has(ext::YAML_METADATA_BLOCK) {
        // Values are documents of their own, without source positions.
        let syn = Syntax { sourcepos: false, ..syn };
        let mut parse = |s: &str| parse_blocks(syn, &[String::new()], &[(0, 1, s)]);
        let (name, text) = &parts[0];
        if let Some((m, rest, lines)) = metadata::split_metadata(text, name, env, &mut parse)? {
            meta = m;
            skipped = text.len() - rest.len();
            first_line += lines;
        }
    }
    let mut names: Vec<String> = parts.iter().map(|p| p.0.clone()).collect();
    names.sort_unstable();
    names.dedup();
    let texts: Vec<(u32, u32, &str)> = parts
        .iter()
        .enumerate()
        .map(|(i, (name, text))| {
            let src = names.binary_search(name).unwrap_or(0) as u32;
            if i == 0 {
                (src, first_line, &text[skipped..])
            } else {
                (src, 1, &text[..])
            }
        })
        .collect();
    let blocks = parse_blocks(syn, &names, &texts)?;
    let mut doc = Pandoc::new(meta, blocks);
    let mut finish = Finish {
        figures: opts.has(ext::IMPLICIT_FIGURES),
        gfm_math: opts.has(ext::TEX_MATH_GFM),
        strip_comments: opts.strip_comments,
    };
    if finish.figures || finish.gfm_math || finish.strip_comments {
        finish.blocks(&mut doc.blocks);
    }
    Ok(doc)
}

/// Splits the input into its source files. Like pandoc, makes every source end
/// with a line ending followed by a blank line.
fn sources<'a>(text: &'a str, env: &Env) -> Vec<(String, Cow<'a, str>)> {
    if env.sources.len() > 1 {
        // The files were joined this way by the caller.
        let ends = env.sources.iter().skip(1).map(|s| s.1).chain([text.len()]);
        return env.sources.iter().zip(ends).map(|((name, from), to)| (name.clone(), text[*from..to].into())).collect();
    }
    let name = env.sources.first().map_or(String::new(), |s| s.0.clone());
    let end = if text.is_empty() || text.ends_with('\n') { "\n" } else { "\n\n" };
    vec![(name, format!("{text}{end}").into())]
}

/// Expands tabs and normalizes to NFC.
fn prepare<'a>(text: Cow<'a, str>, opts: &ReaderOptions) -> Cow<'a, str> {
    let text = if opts.preserve_tabs || !text.contains('\t') {
        text
    } else {
        Cow::Owned(expand_tabs(&text, opts.tab_stop))
    };
    if text.is_ascii() || is_nfc_quick(text.chars()) == IsNormalized::Yes {
        text
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// Replaces tabs by spaces up to the next tab stop.
fn expand_tabs(src: &str, tab_stop: usize) -> String {
    let mut out = String::with_capacity(src.len() + src.len() / 8);
    let mut col = 0;
    for ch in src.chars() {
        match ch {
            '\t' if tab_stop > 0 => {
                let n = tab_stop - col % tab_stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(ch);
                col = 0;
            }
            _ => {
                out.push(ch);
                col += 1;
            }
        }
    }
    out
}

/// Parses texts given with the index of their source name and their first line.
fn parse_blocks(syn: Syntax, names: &[String], texts: &[(u32, u32, &str)]) -> Result<Vec<Block>> {
    let mut toks = Vec::with_capacity(texts.iter().map(|t| t.2.len() / 3).sum());
    for (src, line, text) in texts {
        tokens::tokenize(*src, *line, text, &mut toks);
    }
    let mut state = Blocks::new(syn, names, &toks);
    let root = state.run()?;
    render::render_document(state, root)
}

/// Changes that pandoc makes to the parsed document.
struct Finish {
    figures: bool,
    gfm_math: bool,
    strip_comments: bool,
}

impl Visitor for Finish {
    fn inline(&mut self, i: &mut Inline) {
        match i {
            Inline::Math(MathType::InlineMath, s) if self.gfm_math => {
                if let Some(inner) = strip_backticks(s) {
                    *s = inner.to_string();
                }
                // GitHub needs two backslashes before a literal brace.
                if s.contains(r"\\") {
                    *s = s.replace(r"\\{", r"\{").replace(r"\\}", r"\}");
                }
            }
            Inline::RawInline(format, s) if self.strip_comments => strip_comments(format, s),
            _ => {}
        }
    }

    fn block(&mut self, b: &mut Block) {
        match b {
            Block::CodeBlock(attr, code)
                if self.gfm_math && attr.0.is_empty() && attr.1 == ["math"] && attr.2.is_empty() =>
            {
                *b = Block::Para(vec![Inline::Math(MathType::DisplayMath, std::mem::take(code))]);
            }
            Block::RawBlock(format, s) if self.strip_comments => strip_comments(format, s),
            Block::Para(inlines) if self.figures => {
                let [Inline::Image(attr, alt, _)] = inlines.as_mut_slice() else { return };
                if alt.is_empty() {
                    return;
                }
                let caption = Caption(None, vec![Block::Plain(alt.clone())]);
                let attr = Attr(std::mem::take(&mut attr.0), Vec::new(), Vec::new());
                *b = Block::Figure(attr, caption, vec![Block::Plain(std::mem::take(inlines))]);
            }
            _ => {}
        }
    }
}

/// Removes the comments in raw HTML.
fn strip_comments(format: &str, s: &mut String) {
    if format != "html" {
        return;
    }
    let mut from = 0;
    while let Some(start) = s[from..].find("<!--").map(|i| from + i) {
        let Some(len) = s[start + 4..].find("-->") else { return };
        s.replace_range(start..start + len + 7, "");
        from = start;
    }
}

/// Content of GitHub's "$`...`$" math, which has the same number of backticks on both sides.
fn strip_backticks(s: &str) -> Option<&str> {
    let start = s.len() - s.trim_start_matches('`').len();
    let end = s.len() - s.trim_end_matches('`').len();
    (start == end && start > 0 && start + end < s.len()).then(|| &s[start..s.len() - end])
}

#[cfg(test)]
mod tests;
