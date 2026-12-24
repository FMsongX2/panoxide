//! Reader for `docx` (WordprocessingML).
//!
//! [`parse`] turns the XML into an intermediate [`model`], resolving styles,
//! numbering, relationships and fields; [`convert`] turns that into the AST.

mod citations;
mod convert;
mod dom;
mod fields;
mod fonts;
mod inlines;
mod lists;
mod model;
mod numbering;
mod package;
mod parse;
mod styles;
mod table;

use dom::{Elem, Ns};
use package::{parse_error, Package};
use panoxide_core::ast::{MetaValue, Pandoc};
use panoxide_core::{Env, Input, ReaderOptions, Result};

/// Reads `docx`.
pub fn read_docx(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let package = Package::open(input.bytes())?;
    let path = package.document_path().ok_or_else(parse_error)?;
    let part = |name: &str| package.text(name);
    let source = part(&path).ok_or_else(parse_error)?;
    let document = dom::parse(&source).ok_or_else(parse_error)?;
    let body = document.child(Ns::W, "body").ok_or_else(parse_error)?;
    let [footnotes, endnotes, comments] =
        ["word/footnotes.xml", "word/endnotes.xml", "word/comments.xml"].map(part);
    let [footnotes, endnotes, comments] =
        [&footnotes, &endnotes, &comments].map(|s| s.as_deref().and_then(dom::parse));
    let file = path.rsplit('/').next().unwrap_or(&path);

    let mut parser = parse::Parser {
        package: &package,
        opts,
        env,
        styles: styles::Styles::parse(part("word/styles.xml").as_deref()),
        numbering: numbering::Numbering::parse(part("word/numbering.xml").as_deref()),
        footnotes: parse::notes(footnotes.as_ref(), "footnote"),
        endnotes: parse::notes(endnotes.as_ref(), "endnote"),
        comments: parse::notes(comments.as_ref(), "comment"),
        relationships: [file, "footnotes.xml", "endnotes.xml", "comments.xml"].map(|f| package.relationships(f)),
        location: parse::Location::Document,
        fields: Default::default(),
        note_depth: 0,
    };
    let parsed = parser.document(body)?;
    let warnings = parser.fields.warnings;
    env.warnings.extend(warnings);

    let mut converter = convert::Converter::new(opts, env, text_width(body));
    let (mut meta, rest) = converter.metadata(parsed)?;
    let mut blocks = converter.blocks(rest)?;
    convert::resolve_anchors(&mut blocks, &converter.anchors);
    let references = converter.references;
    if !references.is_empty() {
        meta.insert("references".into(), MetaValue::MetaList(references.into_values().collect()));
    }
    Ok(Pandoc::new(meta, blocks))
}

/// Width of the text area given by the last section, in twips.
fn text_width(body: &Elem) -> i64 {
    const DEFAULT: i64 = 9360;
    let width = || {
        let section = body.child(Ns::W, "sectPr")?;
        let size = section.children().rfind(|e| e.is(Ns::W, "pgSz"))?;
        let margins = section.child(Ns::W, "pgMar")?;
        let get = |e: &Elem, n| e.attr(Ns::W, n)?.parse::<i64>().ok();
        let rest = get(margins, "left")?.checked_add(get(margins, "right")?)?.checked_add(get(margins, "gutter")?)?;
        get(size, "w")?.checked_sub(rest)
    };
    width().unwrap_or(DEFAULT)
}
