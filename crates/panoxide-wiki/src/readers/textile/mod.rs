//! Reads Textile markup.

mod attributes;
mod block;
mod inline;

use super::common::{in_file, notes, source, with_deep_stack};
use block::{first_line, Reader};
use panoxide_core::ast::*;
use panoxide_core::walk::map_inlines;
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::{HashMap, HashSet};

/// Reads `textile`.
pub fn read_textile(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let definitions = Definitions::take(&text);
    let result = with_deep_stack(|| {
        let markers: Vec<(String, &str)> =
            definitions.notes.iter().map(|(name, text)| (format!("[{name}]"), *text)).collect();
        let known: HashSet<&str> = markers.iter().map(|m| m.0.as_str()).collect();
        let mut r = Reader::new(opts, &known);
        let mut blocks = r.blocks(&definitions.text)?;
        if definitions.starts_with_link {
            // The line break after the first definition is kept.
            if let Some(Block::Para(ils)) = blocks.first_mut() {
                ils.insert(0, Inline::LineBreak);
            }
        }
        let mut doc = Pandoc::new(Meta::new(), blocks);
        let mut notes = HashMap::new();
        for (marker, text) in &markers {
            if !notes.contains_key(marker.as_str()) {
                notes.insert(marker.as_str(), r.blocks(text)?);
            }
        }
        notes::resolve(&mut doc, &notes);
        if !definitions.links.is_empty() {
            map_inlines(&mut doc, |i| {
                if let Inline::Link(_, _, target) = i {
                    if let Some(url) = definitions.links.get(target.0.as_str()) {
                        target.0 = url.to_string();
                    }
                }
            });
        }
        Ok(doc)
    });
    in_file(result, env)
}

/// Notes and named link targets, which can be anywhere between other blocks.
struct Definitions<'a> {
    /// The document without them.
    text: String,
    notes: Vec<(&'a str, &'a str)>,
    links: HashMap<&'a str, &'a str>,
    starts_with_link: bool,
}

impl<'a> Definitions<'a> {
    fn take(text: &'a str) -> Self {
        let mut out = Definitions {
            text: String::with_capacity(text.len()),
            notes: Vec::new(),
            links: HashMap::new(),
            starts_with_link: false,
        };
        let mut pos = 0;
        let mut at_start = true;
        while pos < text.len() {
            let rest = &text[pos..];
            let line = first_line(rest);
            let next = (pos + line.len() + 1).min(text.len());
            if line.trim().is_empty() {
                at_start = true;
            } else if at_start {
                if let Some((name, start)) = note_start(line) {
                    let mut end = next;
                    while end < text.len() {
                        let l = first_line(&text[end..]);
                        if l.trim().is_empty() || note_start(l).is_some() {
                            break;
                        }
                        end = (end + l.len() + 1).min(text.len());
                    }
                    out.notes.push((name, &text[pos + start..end]));
                    pos = end;
                    continue;
                }
                if let Some((name, url)) = link_definition(line) {
                    out.links.insert(name, url);
                    out.starts_with_link = pos == 0 && !first_line(&text[next..]).trim().is_empty();
                    pos = next;
                    continue;
                }
                at_start = false;
            }
            out.text.push_str(&text[pos..next]);
            pos = next;
        }
        out
    }
}

/// The name of a note and where its text starts, for `fn1. text`.
fn note_start(line: &str) -> Option<(&str, usize)> {
    let r = line.strip_prefix("fn")?;
    let n = r.bytes().take_while(u8::is_ascii_digit).count();
    let after = r[n..].strip_prefix('^').unwrap_or(&r[n..]).strip_prefix(". ")?;
    (n > 0).then_some((&r[..n], line.len() - after.len()))
}

/// `[name]url`
fn link_definition(line: &str) -> Option<(&str, &str)> {
    let (name, url) = line.strip_prefix('[')?.split_once(']')?;
    (!name.is_empty() && !name.contains(' ') && !url.is_empty()).then_some((name, url))
}
