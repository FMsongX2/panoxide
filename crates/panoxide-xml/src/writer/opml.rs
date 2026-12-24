//! OPML: an outline of the headings, with the text below them as notes in markdown.

use super::dates::rfc822;
use super::markup::{escape, finish};
use panoxide_core::ast::*;
use panoxide_core::ext::default_extensions;
use panoxide_core::util::stringify_meta;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_html::write_html5;
use panoxide_layout::literal;
use panoxide_markdown_writer::write_markdown;
use panoxide_template::{meta_context, Val};
use panoxide_writer::{make_sections, SectionOptions};

/// Writes `opml`.
pub fn write_opml(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    // Other options have no effect on the notes.
    let markdown = WriterOptions {
        extensions: default_extensions("markdown"),
        wrap: opts.wrap,
        columns: opts.columns,
        ..Default::default()
    };
    let mut out = String::new();
    for block in make_sections(&SectionOptions::default(), doc.blocks.clone()) {
        outline(block, 0, &markdown, env, &mut out)?;
    }
    let cell = std::cell::RefCell::new(&mut *env);
    let mut ctx = meta_context(
        &doc.meta,
        &mut |b| to_markdown(b.to_vec(), &markdown, &mut cell.borrow_mut()).map(|s| literal(&s)),
        &mut |i| to_markdown(vec![Block::Plain(i.to_vec())], &markdown, &mut cell.borrow_mut()).map(|s| literal(&s)),
    )?;
    let date = doc.meta.get("date").and_then(|d| rfc822(&stringify_meta(d)));
    ctx.set("date", date.map_or(Val::Null, Val::from));
    finish(opts, env, literal(&out), ctx)
}

/// Writes a section with its subsections. The blocks in front of the first
/// subsection make up the note; other text outside of sections is left out.
fn outline(b: Block, depth: usize, markdown: &WriterOptions, env: &mut Env, out: &mut String) -> Result<()> {
    if !is_section(&b) {
        return Ok(());
    }
    let Block::Div(_, contents) = b else { return Ok(()) };
    let mut contents = contents.into_iter().peekable();
    let Some(Block::Header(_, _, title)) = contents.next() else { return Ok(()) };
    let note: Vec<Block> = std::iter::from_fn(|| contents.next_if(|b| !is_section(b))).collect();
    let indent = "  ".repeat(depth);
    let title =
        text(write_html5(&Pandoc::new(Meta::default(), vec![Block::Plain(title)]), &WriterOptions::default(), env)?);
    out.push_str(&format!("{indent}<outline text=\"{}\"", attribute(title.trim_end())));
    if !note.is_empty() {
        out.push_str(&format!(" _note=\"{}\"", attribute(&to_markdown(note, markdown, env)?)));
    }
    out.push_str(">\n");
    for section in contents {
        outline(section, depth + 1, markdown, env, out)?;
    }
    out.push_str(&format!("{indent}</outline>\n"));
    Ok(())
}

fn is_section(b: &Block) -> bool {
    matches!(b, Block::Div(Attr(_, classes, _), contents)
        if classes.first().is_some_and(|c| c == "section") && matches!(contents.first(), Some(Block::Header(..))))
}

fn to_markdown(blocks: Vec<Block>, opts: &WriterOptions, env: &mut Env) -> Result<String> {
    let mut markdown = text(write_markdown(&Pandoc::new(Meta::default(), blocks), opts, env)?);
    markdown.truncate(markdown.trim_end().len());
    Ok(markdown)
}

fn text(output: Output) -> String {
    match output {
        Output::Text(t) => t,
        Output::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
    }
}

fn attribute(s: &str) -> String {
    escape(s).replace('\n', "&#10;")
}
