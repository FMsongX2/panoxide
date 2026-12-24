//! LaTeX in fields.

use super::tables::Strings;
use crate::inlines::Inlines;
use panoxide_core::ast::{Block, Inline};
use panoxide_core::ext::{self, default_extensions};
use panoxide_core::walk::{walk_inline, Visitor};
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};

pub struct Latex<'a> {
    env: &'a mut Env,
    pub strings: Strings,
    opts: ReaderOptions,
}

impl<'a> Latex<'a> {
    pub fn new(strings: Strings, env: &'a mut Env) -> Self {
        let extensions = default_extensions("latex").with(ext::RAW_TEX);
        Latex { env, strings, opts: ReaderOptions { format: "latex".into(), extensions, ..ReaderOptions::default() } }
    }

    /// Contents of a field, or `None` if they are not correct LaTeX.
    pub fn field(&mut self, s: &str) -> Result<Option<Inlines>> {
        match self.inlines(s) {
            Err(Error::Parse(_)) => Ok(None),
            x => x.map(Some),
        }
    }

    pub fn inlines(&mut self, s: &str) -> Result<Inlines> {
        if is_plain(s) {
            let words = s.split_ascii_whitespace().map(|w| Inline::Str(w.to_string()));
            let mut x = Inlines::new();
            for w in words {
                if !x.is_empty() {
                    x.push(Inline::Space);
                }
                x.push(w);
            }
            return Ok(x);
        }
        let doc = panoxide_latex_reader::read_latex(&Input::Text(s.to_string()), &self.opts, self.env)?;
        let mut x = match <[Block; 1]>::try_from(doc.blocks) {
            Ok([Block::Para(x) | Block::Plain(x)]) => x,
            Ok([Block::RawBlock(format, tex)]) => vec![Inline::RawInline(format, tex)],
            Ok([b]) => all_inlines(vec![b]),
            // Commands alone, each a block of its own.
            Err(blocks) if blocks.iter().all(|b| matches!(b, Block::RawBlock(..))) => blocks
                .into_iter()
                .filter_map(|b| match b {
                    Block::RawBlock(format, tex) => Some(Inline::RawInline(format, tex)),
                    _ => None,
                })
                .collect(),
            Err(blocks) => all_inlines(blocks),
        };
        Clean(&self.strings).inlines(&mut x);
        Ok(x)
    }
}

/// Text in which nothing has a meaning in LaTeX, so that it does not have to be parsed.
fn is_plain(s: &str) -> bool {
    let plain =
        |c: char| c.is_alphanumeric() || matches!(c, ' ' | '\n' | '.' | ',' | ';' | ':' | '(' | ')' | '/' | '-');
    s.chars().all(plain) && !s.contains("--") && s.trim().lines().all(|l| !l.trim().is_empty())
}

/// What pandoc gets from fields of more than a paragraph: every element, and again those inside of it.
fn all_inlines(mut blocks: Vec<Block>) -> Inlines {
    struct All(Inlines);
    impl Visitor for All {
        fn inlines(&mut self, v: &mut Inlines) {
            for i in v {
                self.0.push(i.clone());
                walk_inline(self, i);
            }
        }
    }
    let mut all = All(Inlines::new());
    all.blocks(&mut blocks);
    all.0
}

/// Makes line ends spaces and looks up localization strings.
struct Clean<'a>(&'a Strings);

impl Visitor for Clean<'_> {
    fn inline(&mut self, i: &mut Inline) {
        match i {
            Inline::SoftBreak => *i = Inline::Space,
            Inline::Span(a, _) => {
                let key = a.2.iter().find(|(k, _)| k == "bibstring");
                if let Some((_, key)) = key {
                    *i = Inline::Str(self.0.resolve(key).to_string());
                }
            }
            _ => {}
        }
    }
}

/// Removes comments, up to the end of the line.
pub fn without_comments(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('%') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut escaped = false;
    let mut in_comment = false;
    for c in s.chars() {
        in_comment = (in_comment || (c == '%' && !escaped)) && c != '\n';
        escaped = c == '\\' && !escaped;
        if !in_comment {
            out.push(c);
        }
    }
    out.into()
}
