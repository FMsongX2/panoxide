//! ConTeXt writer.

mod block;
mod escape;
mod inline;
mod table;

use panoxide_core::ast::*;
use panoxide_core::lang::{document_lang, Lang};
use panoxide_core::{ext, Env, Error, Highlighting, Output, Result, WriterOptions};
use panoxide_template::{finish, meta_context, Context, Val};
use panoxide_writer::{make_sections, SectionOptions};
use std::borrow::Cow;
use std::cell::RefCell;

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    /// Write the quotation marks and dashes of TeX.
    smart: bool,
    /// Mark up paragraphs and emphasis for tagged PDF.
    tagging: bool,
    state: State,
}

/// What has been written so far. pandoc forgets what happens in an ordered
/// list: the features used there are not reported to the template, and numbers
/// of URLs are used again after it.
#[derive(Clone, Default)]
struct State {
    /// Number of ordered lists around the current text.
    list_level: usize,
    /// Number of URLs defined with `\useURL`.
    urls: usize,
    highlighting: bool,
    /// Whether there is a bibliography, and whether it has hanging indents.
    csl_refs: Option<bool>,
    /// Emphasis commands in use, for tagged output.
    emphasis: Vec<(&'static str, &'static str)>,
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let lang = document_lang(opts, &doc.meta).and_then(|l| Lang::parse_or_warn(&l, env));
    let mut w = Writer {
        opts,
        env,
        smart: opts.has(ext::SMART),
        tagging: opts.has(ext::TAGGING),
        state: State::default(),
    };
    let mut ctx = {
        let cell = RefCell::new(&mut w);
        meta_context(
            &doc.meta,
            &mut |b| Ok(cell.borrow_mut().blocks(b)),
            &mut |i| Ok(cell.borrow_mut().inlines(i).chomp()),
        )?
    };
    let sections = make_sections(&SectionOptions::default(), doc.blocks.clone());
    let body = w.blocks(&sections);
    if opts.template.is_some() {
        define_variables(&w, doc, lang.as_ref(), &mut ctx)?;
    }
    let mut opts = Cow::Borrowed(opts);
    normalize_paper_size(&mut opts, &mut ctx);
    finish(&opts, env, body, ctx)
}

/// Writes the names of paper sizes such as A4 in upper case, in the metadata and
/// in variables.
fn normalize_paper_size(opts: &mut Cow<WriterOptions>, ctx: &mut Context) {
    let is_a_series = |s: &str| {
        s.strip_prefix(['a', 'A']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if let Some(size) = ctx.text("papersize").filter(|s| is_a_series(s)) {
        ctx.set("papersize", size.to_uppercase());
    }
    if let Some(size) = opts.variables.get("papersize").and_then(|v| v.as_str()).filter(|s| is_a_series(s)) {
        let size = size.to_uppercase();
        opts.to_mut().variables.insert("papersize".into(), size.into());
    }
}

fn define_variables(w: &Writer, doc: &Pandoc, lang: Option<&Lang>, ctx: &mut Context) -> Result<()> {
    let opts = w.opts;
    for (name, value) in [
        ("toc", opts.table_of_contents),
        ("lof", opts.list_of_figures),
        ("lot", opts.list_of_tables),
        ("number-sections", opts.number_sections),
        ("tagging", w.tagging),
    ] {
        if value {
            ctx.define(name, true);
        }
    }
    let margins: Vec<String> = [
        ("leftmargin", "margin-left"),
        ("rightmargin", "margin-right"),
        ("top", "margin-top"),
        ("bottom", "margin-bottom"),
    ]
    .iter()
    .filter_map(|(option, name)| {
        let value = match opts.variables.get(*name) {
            Some(v) => v.as_str()?.to_string(),
            None => ctx.text(name)?,
        };
        Some(format!("{option}={value}"))
    })
    .collect();
    if !margins.is_empty() {
        ctx.define("layout", margins.join(","));
    }
    if let Some(l) = lang {
        ctx.define("context-lang", language(l));
    }
    let dir = match opts.variables.get("dir") {
        Some(v) => v.as_str().map(str::to_string),
        None => ctx.text("dir"),
    };
    match dir.as_deref() {
        Some("rtl") => ctx.define("context-dir", "r2l"),
        Some("ltr") => ctx.define("context-dir", "l2r"),
        _ => {}
    }
    match doc.meta.get("pdfa") {
        Some(MetaValue::MetaBool(true)) => ctx.set("pdfa", "1b:2005"),
        Some(MetaValue::MetaBool(false)) => {
            ctx.0.shift_remove("pdfa");
        }
        _ => {}
    }
    if let Some(hanging) = w.state.csl_refs {
        ctx.define("csl-refs", true);
        if hanging {
            ctx.define("csl-hanging-indent", true);
        }
    }
    if !w.state.emphasis.is_empty() {
        let mut commands = w.state.emphasis.clone();
        commands.sort_unstable();
        let commands: Vec<String> =
            commands.iter().map(|(name, style)| format!("\\definehighlight [{name}][style={{{style}}}]")).collect();
        ctx.define("emphasis-commands", Val::from(commands.concat()));
    }
    if let (true, Highlighting::Style(name)) = (w.state.highlighting, &opts.highlighting) {
        let style = panoxide_highlight::style(name).map_err(Error::Option)?;
        ctx.define("highlighting-commands", panoxide_highlight::style_to_context(&style));
    }
    Ok(())
}

/// Language tag used by ConTeXt.
fn language(l: &Lang) -> String {
    let region = l.region.as_deref().unwrap_or("");
    match (l.language.as_str(), region) {
        ("ar", "DZ" | "IQ" | "JO" | "LB" | "MA" | "SY") | ("en", "GB" | "US") => {
            format!("{}-{}", l.language, region.to_lowercase())
        }
        ("de", _) if l.variants.iter().any(|v| v == "1901") => "deo".into(),
        ("de", "AT" | "CH" | "DE") => format!("de-{}", region.to_lowercase()),
        ("el", _) => "gr".into(),
        ("eu", _) => "ba".into(),
        ("grc", _) => "agr".into(),
        ("he", _) => "il".into(),
        ("uk", _) => "ua".into(),
        ("vi", _) => "vn".into(),
        ("zh", _) => "cn".into(),
        (other, _) => other.into(),
    }
}
