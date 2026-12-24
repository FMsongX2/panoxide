//! Heading identifiers, ported from commonmark-extensions 0.2.7.3,
//! `Commonmark.Extensions.AutoIdentifiers`, with the plain text conversion of
//! commonmark-pandoc 0.3.0.2, `Commonmark.Pandoc`. Copyright John MacFarlane
//! (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::char_data::ASCII;
use panoxide_core::ast::{Inline, QuoteType};
use panoxide_core::chars::{is_connector, is_identifier_char, is_space, push_lowercase};
use panoxide_core::emoji::replace_with_aliases;

pub fn identifier(heading: &[Inline], ascii: bool) -> String {
    let mut text = String::new();
    plain_text(heading, &mut text);
    let mut out = String::with_capacity(text.len());
    let mut lower = String::new();
    replace_with_aliases(&text).chars().for_each(|c| push_lowercase(c, &mut lower));
    for c in lower.chars() {
        if is_space(c) {
            out.push('-');
        } else if c == '-' || is_identifier_char(c) || is_connector(c) {
            if c.is_ascii() || !ascii {
                out.push(c);
            } else if let Ok(i) = ASCII.binary_search_by_key(&c, |e| e.0) {
                out.push(ASCII[i].1);
            }
        }
    }
    out
}

fn plain_text(inlines: &[Inline], out: &mut String) {
    for i in inlines {
        match i {
            Inline::Str(s) | Inline::Code(_, s) | Inline::Math(_, s) => out.push_str(s),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
            Inline::RawInline(format, s) => {
                if format == "html" && s.starts_with("<br") {
                    out.push(' ');
                }
            }
            Inline::Quoted(quote, x) => {
                let (open, close) = match quote {
                    QuoteType::SingleQuote => ('‘', '’'),
                    QuoteType::DoubleQuote => ('“', '”'),
                };
                out.push(open);
                plain_text(x, out);
                out.push(close);
            }
            Inline::Span(attr, x) => match (attr.1.as_slice(), attr.2.as_slice()) {
                ([class], [(key, alias)]) if attr.0.is_empty() && class == "emoji" && key == "data-emoji" => {
                    out.push(':');
                    out.push_str(alias);
                    out.push(':');
                }
                _ => plain_text(x, out),
            },
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Cite(_, x)
            | Inline::Link(_, x, _)
            | Inline::Image(_, x, _) => plain_text(x, out),
            Inline::Note(_) => {}
        }
    }
}
