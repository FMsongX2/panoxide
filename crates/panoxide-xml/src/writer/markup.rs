//! XML elements as layout documents, and conversions shared by the XML writers.

use panoxide_core::ast::*;
use panoxide_core::util::{escape_xml, is_alpha};
use panoxide_core::{Env, HtmlMathMethod, Output, Result, WriterOptions};
use panoxide_layout::{cr, literal, nest, Doc};
use panoxide_template::Context;
use std::borrow::Cow;
use std::fmt::Write;

pub type Attrs<'a> = Vec<(&'a str, Cow<'a, str>)>;

/// Like [`panoxide_template::finish`], with character references for other
/// than ASCII characters if `--ascii` is given.
pub fn finish(opts: &WriterOptions, env: &Env, body: Doc, context: Context) -> Result<Output> {
    let out = panoxide_template::finish(opts, env, body, context)?;
    Ok(match out {
        Output::Text(t) if opts.ascii && !t.is_ascii() => {
            let mut s = String::with_capacity(t.len() * 2);
            for c in t.chars() {
                if c.is_ascii() {
                    s.push(c);
                } else {
                    let _ = write!(s, "&#x{:X};", c as u32);
                }
            }
            Output::Text(s)
        }
        out => out,
    })
}

/// Text with `&`, `<`, `>` and `"` escaped, without characters that XML does not allow.
pub fn escape(s: &str) -> String {
    let allowed = |c: char| c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}') || matches!(c, '\t' | '\n' | '\r');
    if s.chars().all(allowed) {
        escape_xml(s, true)
    } else {
        escape_xml(&s.chars().filter(|&c| allowed(c)).collect::<String>(), true)
    }
}

pub fn text(s: &str) -> Doc {
    literal(&escape(s))
}

fn open_tag(tag: &str, attrs: &[(&str, Cow<str>)], end: &str) -> Doc {
    let mut s = format!("<{tag}");
    for (k, v) in attrs {
        s.push(' ');
        s.push_str(k);
        s.push_str("=\"");
        s.push_str(&escape(v).replace('\n', "&#10;"));
        s.push('"');
    }
    s.push_str(end);
    literal(&s)
}

/// `<tag attrs>contents</tag>`
pub fn inline_tag(tag: &str, attrs: &[(&str, Cow<str>)], contents: Doc) -> Doc {
    open_tag(tag, attrs, ">") + contents + literal(&format!("</{tag}>"))
}

/// The start tag, indented contents and the end tag on lines of their own.
pub fn block_tag(tag: &str, attrs: &[(&str, Cow<str>)], contents: Doc) -> Doc {
    open_tag(tag, attrs, ">") + cr() + nest(2, contents) + cr() + literal(&format!("</{tag}>"))
}

/// `<tag attrs />`
pub fn empty_tag(tag: &str, attrs: &[(&str, Cow<str>)]) -> Doc {
    open_tag(tag, attrs, " />")
}

/// A start tag alone.
pub fn start_tag(tag: &str, attrs: &[(&str, Cow<str>)]) -> Doc {
    open_tag(tag, attrs, ">")
}

/// An identifier made valid by a prefix if it does not start with a letter.
pub fn xml_id(id: &str) -> Cow<'_, str> {
    if id.chars().next().is_none_or(is_alpha) {
        id.into()
    } else {
        format!("id_{id}").into()
    }
}

/// Value of an attribute.
pub fn key<'a>(attr: &'a Attr, name: &str) -> Option<&'a str> {
    attr.2.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

pub fn has_class(attr: &Attr, name: &str) -> bool {
    attr.1.iter().any(|c| c == name)
}

/// The `language` attribute for code with these classes: the first class that
/// names a syntax, or the syntax it is a file extension of.
pub fn code_language(attr: &Attr) -> Option<String> {
    attr.1.iter().find_map(|c| {
        let name = panoxide_highlight::syntax_for(c)?.to_lowercase();
        Some(if c.to_lowercase() == name { c.clone() } else { name })
    })
}

/// Whether formulas are written as MathML rather than as formatted text.
pub fn uses_mathml(opts: &WriterOptions) -> bool {
    opts.html_math_method == HtmlMathMethod::MathML
}

/// Reports a formula that has to be shown as TeX.
pub fn warn_math(env: &mut Env, tex: &str, error: &str) {
    if error.is_empty() {
        env.warn(format!("Could not convert TeX math {tex}, rendering as TeX"));
    } else {
        env.warn(format!("Could not convert TeX math {tex}, rendering as TeX:\n{error}"));
    }
}

/// A formula as formatted text, or as TeX between dollar signs.
pub fn math_inlines(env: &mut Env, kind: MathType, tex: &str) -> Vec<Inline> {
    match panoxide_math::tex_to_inlines(kind, tex) {
        Ok(v) => v,
        Err(e) => {
            warn_math(env, tex, &e);
            let d = if kind == MathType::DisplayMath { "$$" } else { "$" };
            vec![Inline::Str(format!("{d}{tex}{d}"))]
        }
    }
}

/// Puts all elements of a MathML formula into the `mml` namespace and replaces
/// the attributes of `math` by `math_attrs`. With `attributes`, attributes
/// get the prefix too.
pub fn prefix_mathml(xml: &str, math_attrs: &str, attributes: bool) -> String {
    let mut out = String::with_capacity(xml.len() * 3 / 2);
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let end = tag_end(&rest[i..]) + i;
        let tag = &rest[i + 1..end];
        rest = &rest[end..];
        if let Some(name) = tag.strip_prefix('/') {
            out.push_str("</mml:");
            out.push_str(name);
            continue;
        }
        let name_len = tag.find([' ', '/', '>']).unwrap_or(tag.len());
        let (name, attrs) = tag.split_at(name_len);
        out.push_str("<mml:");
        out.push_str(name);
        if name == "math" {
            out.push_str(math_attrs);
            out.push('>');
        } else if attributes {
            let mut quoted = false;
            for c in attrs.chars() {
                out.push(c);
                quoted ^= c == '"';
                if c == ' ' && !quoted {
                    out.push_str("mml:");
                }
            }
        } else {
            out.push_str(attrs);
        }
    }
    out.push_str(rest);
    out
}

/// Length of the tag at the start of `s`, quoted `>` included.
fn tag_end(s: &str) -> usize {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '>' if !quoted => return i + 1,
            _ => {}
        }
    }
    s.len()
}

/// Whether a line break occurs outside of notes.
pub fn has_line_break(inl: &[Inline]) -> bool {
    inl.iter().any(|i| match i {
        Inline::LineBreak => true,
        Inline::Emph(v)
        | Inline::Underline(v)
        | Inline::Strong(v)
        | Inline::Strikeout(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::SmallCaps(v)
        | Inline::Quoted(_, v)
        | Inline::Cite(_, v)
        | Inline::Link(_, v, _)
        | Inline::Image(_, v, _)
        | Inline::Span(_, v) => has_line_break(v),
        _ => false,
    })
}

/// Whether `pred` holds for one of the blocks or a block in them; notes are not searched.
pub fn any_block(blocks: &[Block], pred: &dyn Fn(&Block) -> bool) -> bool {
    let any = |bs: &[Block]| any_block(bs, pred);
    let any_row = |r: &Row| r.1.iter().any(|c| any(&c.4));
    blocks.iter().any(|b| {
        pred(b)
            || match b {
                Block::BlockQuote(bs) | Block::Div(_, bs) => any(bs),
                Block::Figure(_, caption, bs) => any(&caption.1) || any(bs),
                Block::OrderedList(_, items) | Block::BulletList(items) => items.iter().any(|i| any(i)),
                Block::DefinitionList(items) => items.iter().any(|(_, defs)| defs.iter().any(|d| any(d))),
                Block::Table(_, caption, _, head, bodies, foot) => {
                    any(&caption.1)
                        || head.1.iter().any(any_row)
                        || bodies.iter().any(|b| b.2.iter().chain(&b.3).any(any_row))
                        || foot.1.iter().any(any_row)
                }
                _ => false,
            }
    })
}

/// Whether every list item is empty or starts with text that is not a paragraph.
pub fn is_tight<'a>(mut items: impl Iterator<Item = &'a Vec<Block>>) -> bool {
    items.all(|it| match it.first() {
        None | Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items) | Block::OrderedList(_, items)) => is_tight(items.iter()),
        _ => false,
    })
}

/// The title, unless it consists of several blocks.
pub fn doc_title(meta: &Meta) -> Vec<Inline> {
    meta.get("title").map(meta_inlines).unwrap_or_default()
}

/// The text of a metadata value; empty for lists, maps and several blocks.
pub fn meta_inlines(m: &MetaValue) -> Vec<Inline> {
    match m {
        MetaValue::MetaInlines(i) => i.clone(),
        MetaValue::MetaString(s) => vec![Inline::Str(s.clone())],
        MetaValue::MetaBlocks(b) => match b.as_slice() {
            [Block::Plain(i) | Block::Para(i)] => i.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Authors given as text; authors with structured fields are left out.
/// Inlines come first, then paragraphs, then plain strings.
pub fn doc_authors(meta: &Meta) -> Vec<Vec<Inline>> {
    match meta.get("author") {
        Some(MetaValue::MetaString(s)) => vec![vec![Inline::Str(s.clone())]],
        Some(MetaValue::MetaInlines(i)) => vec![i.clone()],
        Some(MetaValue::MetaList(l)) => {
            let inlines = l.iter().filter_map(|v| match v {
                MetaValue::MetaInlines(i) => Some(i.clone()),
                _ => None,
            });
            let blocks = l.iter().filter_map(|v| match v {
                MetaValue::MetaBlocks(b) => match b.as_slice() {
                    [Block::Plain(i) | Block::Para(i)] => Some(i.clone()),
                    _ => None,
                },
                _ => None,
            });
            let strings = l.iter().filter_map(|v| match v {
                MetaValue::MetaString(s) => Some(vec![Inline::Str(s.clone())]),
                _ => None,
            });
            inlines.chain(blocks).chain(strings).collect()
        }
        _ => Vec::new(),
    }
}

/// A length as attribute value, e.g. `50.0%` or `3cm`.
pub fn dimension(attr: &Attr, name: &str) -> Option<String> {
    use panoxide_core::image::Dimension::*;
    let (n, unit) = match panoxide_core::image::Dimension::from_attr(attr, name)? {
        Pixel(n) => return Some(format!("{n}px")),
        Percent(p) => return Some(show_double(p) + "%"),
        Inch(n) => (n, "in"),
        Centimeter(n) => (n, "cm"),
        Millimeter(n) => (n, "mm"),
        Point(n) => (n, "pt"),
        Pica(n) => (n, "pc"),
        Em(n) => (n, "em"),
    };
    let s = format!("{n:.5}");
    Some(format!("{}{unit}", s.trim_end_matches('0').trim_end_matches('.')))
}
