//! Writers: markdown, markdown_strict, markdown_phpextra, markdown_mmd, markdown_github, commonmark, commonmark_x, gfm, markua, plain.

mod attributes;
mod blocks;
mod escape;
mod figures;
mod inlines;
mod metadata;
mod references;
mod tables;
mod writer;

use panoxide_core::{ast::Pandoc, Env, Output, Result, WriterOptions};
use writer::{write, Variant};

/// Writes `markdown`.
pub fn write_markdown(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Markdown)
}

/// Writes `markdown_strict`.
pub fn write_markdown_strict(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Markdown)
}

/// Writes `markdown_phpextra`.
pub fn write_markdown_phpextra(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Markdown)
}

/// Writes `markdown_mmd`.
pub fn write_markdown_mmd(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Markdown)
}

/// Writes `markdown_github`.
pub fn write_markdown_github(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Markdown)
}

/// Writes `commonmark`.
pub fn write_commonmark(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Commonmark)
}

/// Writes `commonmark_x`.
pub fn write_commonmark_x(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Commonmark)
}

/// Writes `gfm`.
pub fn write_gfm(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Commonmark)
}

/// Writes `markua`.
pub fn write_markua(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Markua)
}

/// Writes `plain`.
pub fn write_plain(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Variant::Plain)
}
