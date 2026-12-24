//! Reads MediaWiki markup.

mod block;
mod inline;
mod table;

use super::common::builder::Inlines;
use super::common::{in_file, source, with_deep_stack};
use block::Reader;
use panoxide_core::ast::*;
use panoxide_core::{Env, Input, ReaderOptions, Result};

/// Reads `mediawiki`.
pub fn read_mediawiki(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let result = with_deep_stack(|| {
        let mut r = Reader::new(opts, &text);
        let mut blocks = r.document(&text)?;
        let categories = std::mem::take(&mut *r.categories.borrow_mut());
        if !categories.is_empty() {
            let mut ils = Inlines::new();
            for c in categories {
                if !ils.is_empty() {
                    ils.push(Inline::Space);
                }
                ils.push(c);
            }
            blocks.push(Block::Para(ils.0));
        }
        let mut meta = Meta::new();
        for name in r.switches.borrow().iter() {
            meta.insert(name.to_ascii_lowercase(), MetaValue::MetaBool(true));
        }
        Ok(Pandoc::new(meta, blocks))
    });
    in_file(result, env)
}

/// Length of the template or variable at the start of `s`.
fn template(s: &str) -> Option<usize> {
    if s.starts_with("{{{") {
        return s.find("}}}").map(|n| n + 3).or_else(|| template_call(s));
    }
    template_call(s)
}

fn template_call(s: &str) -> Option<usize> {
    let starts = |s: &str| {
        s.strip_prefix("{{").is_some_and(|r| r.starts_with(|c: char| super::common::chars::is_alnum(c) || c == ':'))
    };
    if !starts(s) {
        return None;
    }
    // Counts the templates inside, so that long input is read only once.
    let mut open = 1;
    let mut pos = 2;
    while pos < s.len() {
        let rest = &s[pos..];
        if rest.starts_with("}}") {
            open -= 1;
            pos += 2;
            if open == 0 {
                return Some(pos);
            }
        } else if let Some(n) = Some(rest).filter(|r| r.starts_with("{{{")).and_then(|r| r.find("}}}")) {
            pos += n + 3;
        } else if starts(rest) {
            open += 1;
            pos += 2;
        } else {
            let n = rest.chars().next().map_or(1, char::len_utf8);
            pos += n + rest[n..].find(['{', '}']).unwrap_or(rest.len() - n);
        }
    }
    None
}

fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

fn is_blank(s: &str) -> bool {
    first_line(s).trim().is_empty()
}

/// The end of the line at `pos`, including its line break.
fn next_line(s: &str, pos: usize) -> usize {
    s[pos..].find('\n').map_or(s.len(), |n| pos + n + 1)
}
