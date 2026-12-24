//! Default templates (BSD-3-Clause, from pandoc 3.12.1) and the template engine.

mod engine;
mod parser;

pub use engine::{Align, Context, Pipe, Template, Val, Variable};

use panoxide_core::ast::{Block, Inline, Meta, MetaValue};
use panoxide_core::{Env, Error, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::Doc;
use std::cell::RefCell;
use std::path::Path;

/// Template files shipped with pandoc, by file name.
pub const TEMPLATE_FILES: &[(&str, &str)] = &[
    ("affiliations.jats", include_str!("../templates/affiliations.jats")),
    ("after-header-includes.latex", include_str!("../templates/after-header-includes.latex")),
    ("article.jats_publishing", include_str!("../templates/article.jats_publishing")),
    ("common.latex", include_str!("../templates/common.latex")),
    ("default.ansi", include_str!("../templates/default.ansi")),
    ("default.asciidoc", include_str!("../templates/default.asciidoc")),
    ("default.bbcode", include_str!("../templates/default.bbcode")),
    ("default.beamer", include_str!("../templates/default.beamer")),
    ("default.biblatex", include_str!("../templates/default.biblatex")),
    ("default.bibtex", include_str!("../templates/default.bibtex")),
    ("default.chunkedhtml", include_str!("../templates/default.chunkedhtml")),
    ("default.commonmark", include_str!("../templates/default.commonmark")),
    ("default.context", include_str!("../templates/default.context")),
    ("default.djot", include_str!("../templates/default.djot")),
    ("default.docbook4", include_str!("../templates/default.docbook4")),
    ("default.docbook5", include_str!("../templates/default.docbook5")),
    ("default.dokuwiki", include_str!("../templates/default.dokuwiki")),
    ("default.dzslides", include_str!("../templates/default.dzslides")),
    ("default.epub2", include_str!("../templates/default.epub2")),
    ("default.epub3", include_str!("../templates/default.epub3")),
    ("default.haddock", include_str!("../templates/default.haddock")),
    ("default.html4", include_str!("../templates/default.html4")),
    ("default.html5", include_str!("../templates/default.html5")),
    ("default.icml", include_str!("../templates/default.icml")),
    ("default.jats_archiving", include_str!("../templates/default.jats_archiving")),
    ("default.jats_articleauthoring", include_str!("../templates/default.jats_articleauthoring")),
    ("default.jats_publishing", include_str!("../templates/default.jats_publishing")),
    ("default.jira", include_str!("../templates/default.jira")),
    ("default.latex", include_str!("../templates/default.latex")),
    ("default.man", include_str!("../templates/default.man")),
    ("default.markdown", include_str!("../templates/default.markdown")),
    ("default.markua", include_str!("../templates/default.markua")),
    ("default.mediawiki", include_str!("../templates/default.mediawiki")),
    ("default.ms", include_str!("../templates/default.ms")),
    ("default.muse", include_str!("../templates/default.muse")),
    ("default.opendocument", include_str!("../templates/default.opendocument")),
    ("default.openxml", include_str!("../templates/default.openxml")),
    ("default.opml", include_str!("../templates/default.opml")),
    ("default.org", include_str!("../templates/default.org")),
    ("default.plain", include_str!("../templates/default.plain")),
    ("default.revealjs", include_str!("../templates/default.revealjs")),
    ("default.rst", include_str!("../templates/default.rst")),
    ("default.rtf", include_str!("../templates/default.rtf")),
    ("default.s5", include_str!("../templates/default.s5")),
    ("default.slideous", include_str!("../templates/default.slideous")),
    ("default.slidy", include_str!("../templates/default.slidy")),
    ("default.t2t", include_str!("../templates/default.t2t")),
    ("default.tei", include_str!("../templates/default.tei")),
    ("default.texinfo", include_str!("../templates/default.texinfo")),
    ("default.textile", include_str!("../templates/default.textile")),
    ("default.typst", include_str!("../templates/default.typst")),
    ("default.vimdoc", include_str!("../templates/default.vimdoc")),
    ("default.xwiki", include_str!("../templates/default.xwiki")),
    ("default.zimwiki", include_str!("../templates/default.zimwiki")),
    ("document-metadata.latex", include_str!("../templates/document-metadata.latex")),
    ("font-settings.latex", include_str!("../templates/font-settings.latex")),
    ("fonts.latex", include_str!("../templates/fonts.latex")),
    ("hypersetup.latex", include_str!("../templates/hypersetup.latex")),
    ("passoptions.latex", include_str!("../templates/passoptions.latex")),
    ("styles.citations.html", include_str!("../templates/styles.citations.html")),
    ("styles.html", include_str!("../templates/styles.html")),
    ("template.typst", include_str!("../templates/template.typst")),
];

/// Text of a bundled template file (e.g. `default.html5`, `common.latex`).
pub fn template_file(name: &str) -> Option<&'static str> {
    TEMPLATE_FILES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

/// The default template for an output format, as `pandoc -D FORMAT` prints it.
pub fn default_template(format: &str) -> Option<&'static str> {
    let name = match format {
        "html" => "html5",
        "docbook" => "docbook5",
        "jats" => "jats_archiving",
        "epub" => "epub3",
        "markdown_strict" | "markdown_phpextra" | "markdown_mmd" | "markdown_github" | "gfm" | "commonmark_x" => {
            if format == "commonmark_x" || format == "gfm" {
                "commonmark"
            } else {
                "markdown"
            }
        }
        "asciidoctor" | "asciidoc_legacy" => "asciidoc",
        "fodt" | "odt" => "opendocument",
        "docx" => "openxml",
        "bbcode_fluxbb" | "bbcode_hubzilla" | "bbcode_phpbb" | "bbcode_steam" | "bbcode_xenforo" => "bbcode",
        other => other,
    };
    template_file(&format!("default.{name}"))
}

/// The default template for `format`, from the user data directory or the
/// bundled one. For writers that need a template even without `--standalone`.
pub fn load_default_template(format: &str, env: &panoxide_core::Env) -> Option<String> {
    let user = env.data_file(&format!("templates/default.{format}"));
    user.map(|t| String::from_utf8_lossy(&t).into_owned()).or_else(|| default_template(format).map(str::to_string))
}

/// Compiles a template. `path` locates it for error messages and partials;
/// partials are searched next to the template, then in the user data
/// directory, then among the bundled templates.
pub fn compile(path: &str, text: &str, data_dir: Option<&Path>) -> Result<Template> {
    compile_with(path, text, data_dir, &|name| std::fs::read_to_string(name).ok())
}

/// The partials that a template takes from `read`, by name.
pub fn partials(
    path: &str,
    text: &str,
    data_dir: Option<&Path>,
    read: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<(String, String)>> {
    let used = RefCell::new(Vec::new());
    compile_with(path, text, data_dir, &|name| {
        let text = read(name)?;
        used.borrow_mut().push((name.to_string(), text.clone()));
        Some(text)
    })
    .map_err(compile_error)?;
    Ok(used.into_inner())
}

fn compile_with(
    path: &str,
    text: &str,
    data_dir: Option<&Path>,
    read: &dyn Fn(&str) -> Option<String>,
) -> Result<Template> {
    parser::parse(path, text, &|name: &str| {
        let base = name.rsplit(std::path::is_separator).next().unwrap_or(name);
        read(name)
            .or_else(|| std::fs::read_to_string(data_dir?.join("templates").join(base)).ok())
            .or_else(|| template_file(base).map(str::to_string))
            .ok_or_else(|| Error::Other(97, format!("Could not find data file 'templates/{base}'")))
    })
}

/// The error of a template that is used, not just compiled.
fn compile_error(e: Error) -> Error {
    match e {
        Error::Template(m) => Error::Template(format!("Error compiling template '{m}'")),
        e => e,
    }
}

/// Turns document metadata into template values, using the writer's own
/// rendering of blocks and inlines, and adds the `meta-json` field.
pub fn meta_context(
    meta: &Meta,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
) -> Result<Context> {
    let mut ctx = meta_map(meta, blocks, inlines)?;
    let json = Val::Map(ctx.clone()).to_json().to_string();
    ctx.set("meta-json", json);
    Ok(ctx)
}

fn meta_map(
    meta: &Meta,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
) -> Result<Context> {
    meta.iter().map(|(k, v)| Ok((k.clone(), meta_value(v, blocks, inlines)?))).collect::<Result<_>>().map(Context)
}

fn meta_value(
    v: &MetaValue,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
) -> Result<Val> {
    Ok(match v {
        MetaValue::MetaMap(m) => Val::Map(meta_map(m, blocks, inlines)?),
        MetaValue::MetaList(l) => Val::List(l.iter().map(|x| meta_value(x, blocks, inlines)).collect::<Result<_>>()?),
        MetaValue::MetaBool(b) => Val::Bool(*b),
        MetaValue::MetaString(s) => inlines(&panoxide_core::builder::text(s))?.into(),
        MetaValue::MetaInlines(i) => inlines(i)?.into(),
        MetaValue::MetaBlocks(b) => blocks(b)?.into(),
    })
}

/// Finishes a text writer: returns `body` itself for a fragment, or the
/// template applied to `body` and `context` for standalone output.
///
/// Variables given with `-V` take precedence over fields of `context`
/// (metadata and writer defaults). Text is reflowed only with `--wrap=auto`,
/// and a fragment always ends with a newline.
pub fn finish(opts: &WriterOptions, env: &Env, body: Doc, context: Context) -> Result<Output> {
    let width = (opts.wrap == WrapOption::Auto).then_some(opts.columns);
    let mut text = apply(opts, env, body, context)?.render(width);
    if opts.template.is_none() && !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(Output::Text(text))
}

/// The document [`finish`] renders, for writers with their own rendering.
pub fn apply(opts: &WriterOptions, env: &Env, body: Doc, context: Context) -> Result<Doc> {
    let Some(template) = &opts.template else { return Ok(body) };
    let mut ctx = context;
    ctx.define("body", body);
    for (k, v) in &opts.variables {
        ctx.set(k, Val::from(v));
    }
    let path = opts.template_path.clone().unwrap_or_else(|| format!("templates/default.{}", opts.format));
    // Partials beside the template are files like any other.
    let read = |name: &str| String::from_utf8(env.read_file(name).ok()?).ok();
    Ok(compile_with(&path, template, env.data_dir.as_deref(), &read).map_err(compile_error)?.render(&ctx))
}
