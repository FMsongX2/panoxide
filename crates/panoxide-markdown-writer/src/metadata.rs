//! Metadata blocks and the table of contents.

use crate::writer::{Variant, Writer};
use panoxide_core::ast::{Attr, Block, Inline, Meta};
use panoxide_core::ext::*;
use panoxide_core::Result;
use panoxide_layout::{blankline, cr, hang, literal, nest, space, vcat, Doc};
use panoxide_template::{Context, Val};
use panoxide_writer::{make_sections, toc_to_list, toc_tree, SectionOptions};

impl Writer<'_> {
    /// Template fields: metadata, title block and table of contents.
    pub fn metadata(&mut self, meta: &Meta, blocks: &[Block]) -> Result<Context> {
        if self.opts.template.is_none() {
            return Ok(Context::new());
        }
        let cell = std::cell::RefCell::new(&mut *self);
        let mut context = panoxide_template::meta_context(
            meta,
            &mut |bs| cell.borrow_mut().blocks(bs),
            &mut |v| cell.borrow_mut().inlines(v),
        )?;
        let title_block = self.title_block(&context);
        if !title_block.is_empty() {
            context.define("titleblock", title_block);
        }
        if self.opts.table_of_contents {
            let toc = self.table_of_contents(blocks)?;
            // Without entries, the template still leaves room for it.
            context.define("table-of-contents", if toc.is_empty() { blankline() } else { toc });
            context.define("toc", true);
        }
        Ok(context)
    }

    fn title_block(&self, context: &Context) -> Doc {
        let fields = Context(context.0.iter().filter(|(k, _)| *k != "meta-json").map(|(k, v)| (k.clone(), v.clone())).collect());
        if self.plain() {
            plain_title_block(&fields)
        } else if self.variant == Variant::Markua {
            Doc::Empty
        } else if self.has(YAML_METADATA_BLOCK) {
            if fields.0.is_empty() {
                return Doc::Empty;
            }
            literal("---") + cr() + yaml_map(&fields) + cr() + literal("---")
        } else if self.has(PANDOC_TITLE_BLOCK) {
            pandoc_title_block(&fields)
        } else if self.has(MMD_TITLE_BLOCK) {
            mmd_title_block(&fields)
        } else {
            Doc::Empty
        }
    }

    fn table_of_contents(&mut self, blocks: &[Block]) -> Result<Doc> {
        let options = SectionOptions { number_sections: self.opts.number_sections, ..Default::default() };
        let entries = toc_tree(&make_sections(&options, blocks.to_vec()));
        let mut list = toc_to_list(&entries, self.opts.toc_depth, self.opts.number_sections);
        if !self.has(LINK_ATTRIBUTES) && !self.has(ATTRIBUTES) {
            remove_link_attributes(&mut list);
        }
        self.block(&list)
    }
}

fn remove_link_attributes(list: &mut Block) {
    let Block::BulletList(items) = list else { return };
    for b in items.iter_mut().flatten() {
        match b {
            Block::Plain(v) => v.iter_mut().for_each(|i| {
                if let Inline::Link(attr, ..) = i {
                    *attr = Attr::empty();
                }
            }),
            b => remove_link_attributes(b),
        }
    }
}

fn is_multiline(d: &Doc) -> bool {
    let text = d.render(None);
    text.contains('\n')
}

/// A value on its own: a mapping, a sequence or a scalar.
fn yaml_value(v: &Val) -> Doc {
    match v {
        Val::Map(c) => yaml_map(c),
        Val::List(l) => vcat(l.iter().map(|v| hang(2, literal("- "), yaml_value(v)))),
        Val::Bool(b) => literal(if *b { "true" } else { "false" }),
        Val::Null => Doc::Empty,
        Val::Simple(d) => {
            if is_multiline(d) {
                return literal("|") + cr() + d.clone().chomp();
            }
            let text = d.render(None);
            if needs_quotes(&text) {
                literal("\"") + map_text(d.clone(), &|s| s.replace('\\', "\\\\").replace('"', "\\\"")) + literal("\"")
            } else {
                d.clone()
            }
        }
    }
}

fn yaml_map(c: &Context) -> Doc {
    vcat(sorted_fields(c).into_iter().filter(|(_, v)| !is_empty(v)).map(|(k, v)| {
        let key = literal(&format!("{k}:"));
        match v {
            Val::Map(m) if m.0.is_empty() => key + literal(" {}"),
            Val::Map(m) => key + cr() + nest(2, yaml_map(m)),
            Val::List(_) => key + cr() + yaml_value(v),
            Val::Simple(d) if is_multiline(d) => key + literal(" ") + hang(2, literal("|") + cr(), d.clone().chomp()),
            _ => hang(2, key + literal(" "), yaml_value(v)),
        }
    }))
}

/// The fields in alphabetical order, ignoring case.
fn sorted_fields(c: &Context) -> Vec<(&str, &Val)> {
    let mut fields: Vec<(&str, &Val)> = c.0.iter().map(|(k, v)| (k.as_ref(), v)).collect();
    fields.sort_by_cached_key(|(k, _)| k.to_lowercase());
    fields
}

fn is_empty(v: &Val) -> bool {
    match v {
        Val::List(l) => l.is_empty(),
        Val::Simple(d) => d.is_empty(),
        Val::Null => true,
        Val::Map(_) | Val::Bool(_) => false,
    }
}

fn map_text(d: Doc, f: &dyn Fn(&str) -> String) -> Doc {
    match d {
        // Lines are filled as if nothing had been escaped.
        Doc::Text(n, s) => Doc::Text(n, f(&s)),
        Doc::Concat(v) => Doc::Concat(v.into_iter().map(|d| map_text(d, f)).collect()),
        d => d,
    }
}

/// Whether a YAML scalar would not be read back as the same string.
fn needs_quotes(s: &str) -> bool {
    const WORDS: &[&str] = &["y", "yes", "n", "no", "true", "false", "on", "off", "null"];
    let lower = s.to_ascii_lowercase();
    s.starts_with(['-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`'])
        || s.contains([':', '#'])
        || s == "~"
        || WORDS.contains(&lower.as_str()) && (s == lower || s == s.to_ascii_uppercase() || s[1..] == lower[1..])
        || is_number_with_leading_zero(s)
        // A trailing zero after the decimal point would be lost.
        || s.split_once('.').is_some_and(|(i, f)| {
            !i.is_empty() && f.ends_with('0') && [i, f].iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn is_number_with_leading_zero(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('0') else { return false };
    let all = |s: &str, f: fn(&char) -> bool| !s.is_empty() && s.chars().all(|c| f(&c));
    for (prefix, digit) in [
        (['x', 'X'], char::is_ascii_hexdigit as fn(&char) -> bool),
        (['o', 'O'], |c| matches!(c, '0'..='7')),
        (['b', 'B'], |c| matches!(c, '0' | '1')),
    ] {
        if let Some(digits) = rest.strip_prefix(prefix) {
            return all(digits, digit);
        }
    }
    let (mantissa, exponent) = rest.split_once(['e', 'E']).map_or((rest, None), |(m, e)| (m, Some(e)));
    let (int, fraction) = mantissa.split_once('.').map_or((mantissa, None), |(i, f)| (i, Some(f)));
    int.chars().all(|c| c.is_ascii_digit())
        && fraction.is_none_or(|f| all(f, char::is_ascii_digit))
        && exponent.is_none_or(|e| all(e.strip_prefix(['+', '-']).unwrap_or(e), char::is_ascii_digit))
}

fn texts(v: Option<&Val>) -> Vec<Doc> {
    match v {
        Some(Val::Simple(d)) => vec![d.clone()],
        Some(Val::List(l)) => l.iter().flat_map(|v| texts(Some(v))).collect(),
        _ => Vec::new(),
    }
}

fn joined(docs: Vec<Doc>, separator: &str) -> Doc {
    let mut out = Doc::Empty;
    for (i, d) in docs.into_iter().enumerate() {
        if i > 0 {
            out += literal(separator);
        }
        out += d;
    }
    out
}

fn plain_title_block(c: &Context) -> Doc {
    if c.0.is_empty() {
        return Doc::Empty;
    }
    let line = |field: &str| joined(texts(c.get(field)), "; ") + cr();
    line("title") + line("author") + line("date")
}

fn pandoc_title_block(c: &Context) -> Doc {
    if c.0.is_empty() {
        return Doc::Empty;
    }
    let line = |d: Doc| literal("% ") + nest(2, d) + cr();
    let title = joined(texts(c.get("title")), "");
    let date = joined(texts(c.get("date")), "");
    line(title) + line(vcat(texts(c.get("author")))) + line(date)
}

/// A blank line would end the title block.
fn without_blank_lines(d: Doc) -> Doc {
    match d {
        Doc::BlankLines(_) => cr() + "." + cr(),
        Doc::Concat(v) => v.into_iter().map(without_blank_lines).sum(),
        Doc::Prefixed(p, d) => Doc::Prefixed(p, Box::new(without_blank_lines(*d))),
        d => d,
    }
}

fn mmd_title_block(c: &Context) -> Doc {
    vcat(sorted_fields(c).into_iter().filter_map(|(k, v)| match v {
        Val::List(l) if l.is_empty() => None,
        Val::List(_) => Some(literal(&format!("{k}:")) + space() + joined(texts(Some(v)), "; ")),
        Val::Simple(d) if d.is_empty() => None,
        Val::Simple(d) => Some(hang(2, literal(&format!("{k}: ")), without_blank_lines(d.clone().chomp()))),
        _ => None,
    }))
}
