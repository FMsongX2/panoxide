//! Attribute syntax `{#id .class key=value}`, ported from
//! commonmark-extensions 0.2.7.3, `Commonmark.Extensions.Attributes`, and the
//! attribute handling of commonmark-pandoc 0.3.0.2, `Commonmark.Pandoc`.
//! Copyright John MacFarlane (c) 2018. BSD-3-Clause, see
//! `licenses/commonmark-hs.txt`.

use crate::cursor::Cur;
use crate::entity::un_entity;
use crate::tag::{attribute_name, quoted_value};
use crate::tokens::{untokenize, Ty};
use panoxide_core::ast::{Attr, Block, Inline};

/// Key-value pairs; identifiers and classes use the keys `id` and `class`.
pub type Attributes = Vec<(String, String)>;

/// One or more adjacent `{...}` groups.
pub fn attributes(c: &mut Cur) -> Option<Attributes> {
    let mut out = Vec::new();
    while c.attempt(|c| group(c, &mut out)).is_some() {}
    (!out.is_empty()).then_some(out)
}

fn group(c: &mut Cur, out: &mut Attributes) -> Option<()> {
    let len = out.len();
    let r = group_items(c, out);
    if r.is_none() {
        out.truncate(len);
    }
    r
}

fn group_items(c: &mut Cur, out: &mut Attributes) -> Option<()> {
    c.sym('{')?;
    c.skip_white();
    out.push(attribute(c)?);
    while let Some(a) = c.attempt(|c| {
        c.white()?;
        attribute(c)
    }) {
        out.push(a);
    }
    c.skip_white();
    c.sym('}')
}

fn attribute(c: &mut Cur) -> Option<(String, String)> {
    let key = match c.peek_ty()? {
        Ty::Sym('#') => "id",
        Ty::Sym('.') => "class",
        _ => return key_value(c),
    };
    c.advance();
    let start = c.i;
    c.skip_while(|t| match t.ty {
        Ty::Word | Ty::Sym('-' | '_') => true,
        Ty::Sym(':' | '.') => key == "id",
        _ => false,
    });
    (c.i > start).then(|| (key.into(), un_entity(&c.toks[start..c.i])))
}

fn key_value(c: &mut Cur) -> Option<(String, String)> {
    let start = c.i;
    attribute_name(c)?;
    let name = untokenize(&c.toks[start..c.i]);
    c.sym('=')?;
    let start = c.i;
    if c.attempt(|c| quoted_value(c, '"')).is_some() {
        return Some((name, un_entity(&c.toks[start + 1..c.i - 1])));
    }
    c.skip_while(|t| {
        !matches!(t.ty, Ty::Spaces | Ty::LineEnd | Ty::Sym('<' | '>' | '=' | '`' | '\'' | '"' | '}'))
    });
    (c.i > start).then(|| (name, un_entity(&c.toks[start..c.i])))
}

/// `{=format}`.
pub fn raw_attribute(c: &mut Cur) -> Option<String> {
    c.sym('{')?;
    c.skip_white();
    c.sym('=')?;
    let format = c.word(|_| true)?.to_string();
    c.skip_white();
    c.sym('}')?;
    Some(format)
}

/// Adds `new` to `attr`: a new identifier wins, existing classes and keys are kept.
pub fn add_to_attr(new: &[(String, String)], attr: &mut Attr) {
    let Attr(id, classes, kvs) = attr;
    if let [(key, _)] = new {
        // The wrapper already has the position of its only child.
        if key == "data-pos" && kvs.iter().any(|(k, v)| k == "wrapper" && v == "1") {
            return;
        }
    }
    for (k, v) in new.iter().rev() {
        match k.as_str() {
            "id" => *id = v.clone(),
            "class" => {
                if !classes.contains(v) {
                    let words = v.split(panoxide_core::chars::is_space).filter(|w| !w.is_empty());
                    classes.splice(0..0, words.map(String::from));
                }
            }
            _ => {
                if !kvs.iter().any(|(k2, _)| k2 == k) {
                    kvs.insert(0, (k.clone(), v.clone()));
                }
            }
        }
    }
}

/// Attributes for a `Div` or `Span` that exists only to carry them.
fn wrapper_attr(new: &[(String, String)]) -> Attr {
    let mut attr = Attr::empty();
    add_to_attr(new, &mut attr);
    if !attr.2.iter().any(|(k, _)| k == "wrapper") {
        attr.2.insert(0, ("wrapper".into(), "1".into()));
    }
    attr
}

pub fn add_to_inlines(new: &[(String, String)], inlines: &mut [Inline]) {
    for i in inlines {
        match i {
            Inline::Link(a, ..) | Inline::Image(a, ..) | Inline::Span(a, _) | Inline::Code(a, _) => {
                add_to_attr(new, a)
            }
            _ => {
                let inner = std::mem::replace(i, Inline::Space);
                *i = Inline::Span(wrapper_attr(new), vec![inner]);
            }
        }
    }
}

pub fn add_to_blocks(new: &[(String, String)], blocks: &mut [Block]) {
    for b in blocks {
        match b {
            Block::Header(_, a, _) | Block::CodeBlock(a, _) | Block::Table(a, ..) | Block::Div(a, _) => {
                add_to_attr(new, a)
            }
            _ => {
                let inner = std::mem::replace(b, Block::HorizontalRule);
                *b = Block::Div(wrapper_attr(new), vec![inner]);
            }
        }
    }
}
