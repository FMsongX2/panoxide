//! Whole documents: template variables and options.

use super::escape::{Context as Esc, Escaper};
use super::query::{any_block, Node};
use super::*;
use panoxide_core::ast::*;
use panoxide_core::ext;
use panoxide_core::util::stringify;
use panoxide_core::{CiteMethod, Error, Highlighting, Output, Result, TopLevelDivision};
use panoxide_highlight as highlight;
use panoxide_template::{finish, meta_context, Context, Val};
use panoxide_writer::{make_sections, SectionOptions};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;

/// Document classes that have chapters.
const CHAPTER_CLASSES: &[&str] = &[
    "memoir",
    "book",
    "report",
    "scrreprt",
    "scrreport",
    "scrbook",
    "extreport",
    "extbook",
    "tufte-book",
    "ctexrep",
    "ctexbook",
    "elegantbook",
];
/// Document classes with `\frontmatter`.
const FRONTMATTER_CLASSES: &[&str] = &["memoir", "book", "scrbook", "extbook", "tufte-book", "ctexbook", "elegantbook"];

/// Text of a variable, or else of a metadata field that is a string or a single word.
fn setting(opts: &WriterOptions, meta: &Meta, key: &str) -> Option<String> {
    if let Some(v) = opts.variables.get(key) {
        return v.as_str().map(str::to_string);
    }
    match meta.get(key)? {
        MetaValue::MetaInlines(v) => match v.as_slice() {
            [Inline::Str(s)] => Some(s.clone()),
            _ => None,
        },
        MetaValue::MetaString(s) => Some(s.clone()),
        _ => None,
    }
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, beamer: bool) -> Result<Output> {
    let meta = &doc.meta;
    let class = setting(opts, meta, "documentclass");
    let class = class.as_deref().unwrap_or(match opts.top_level_division {
        _ if beamer => "beamer",
        TopLevelDivision::Chapter | TopLevelDivision::Part => "book",
        _ => "article",
    });
    let has_chapters = CHAPTER_CLASSES.contains(&class);
    let lang = setting(opts, meta, "lang").filter(|l| !l.is_empty());
    let lang = lang.and_then(|l| Lang::parse_or_warn(&l, env));
    let mut w = Writer {
        opts,
        env,
        beamer,
        escaper: Escaper { smart: opts.has(ext::SMART), ascii: opts.ascii, ..Escaper::default() },
        csquotes: match opts.variables.get("csquotes") {
            Some(v) => !matches!(v.as_str(), Some("" | "false")) && *v != serde_json::Value::Bool(false),
            None => meta.contains_key("csquotes"),
        },
        chapters: opts.top_level_division == TopLevelDivision::Default && has_chapters && !beamer,
        lang,
        features: Features::default(),
        notes: Vec::new(),
        in_note: false,
        external_notes: false,
        skip_notes: false,
        in_heading: false,
        in_figure: false,
        in_caption: false,
        in_term: false,
        in_soul: false,
        in_quote: false,
        in_cite: false,
        cell: CellMode::None,
        incremental: opts.incremental,
        slide_level: 0,
        enumerate_level: 0,
        starts_definition: false,
        empty_line: true,
    };

    let mut ctx = {
        let cell = RefCell::new(&mut w);
        meta_context(meta, &mut |b| Ok(cell.borrow_mut().blocks(b)), &mut |i| Ok(cell.borrow_mut().inlines(i).chomp()))?
    };
    let title: Vec<Inline> = meta_inlines(meta.get("title"));
    let subtitle: Vec<Inline> = meta_inlines(meta.get("subtitle"));
    let authors: Vec<Vec<Inline>> = match meta.get("author") {
        Some(MetaValue::MetaList(l)) => l
            .iter()
            .filter(|a| matches!(a, MetaValue::MetaInlines(_) | MetaValue::MetaString(_)))
            .map(|a| meta_inlines(Some(a)))
            .collect(),
        Some(a) => vec![meta_inlines(Some(a))],
        None => Vec::new(),
    };
    let (blocks, bibliography_title) = without_bibliography(opts, &doc.blocks);
    let title_doc = bibliography_title.map(|t| w.inlines(t));
    let body = if beamer {
        w.slides(blocks.into_owned())
    } else {
        let sections = make_sections(&SectionOptions::default(), blocks.into_owned());
        w.blocks(&sections)
    };

    if opts.template.is_some() {
        let plain = |v: &[Inline]| w.escaper.escape(Esc::Text, &stringify(v));
        // File names have no escaped underscores.
        let file_name = |v: &Val| match v {
            Val::Simple(d) => Val::from(d.render(None).replace("\\_", "_")),
            other => other.clone(),
        };
        let files = match ctx.get("bibliography") {
            Some(Val::List(l)) => Some(Val::List(l.iter().map(file_name).collect())),
            other => other.map(file_name),
        };
        if let Some(files) = files {
            ctx.set("bibliography", files);
        }
        // A comma would end the value for hyperref.
        ctx.set("title-meta", plain(&title).replace(',', "{,}"));
        ctx.set("subtitle-meta", plain(&subtitle));
        ctx.set("author-meta", authors.iter().map(|a| plain(a)).collect::<Vec<_>>().join("; "));
        ctx.define("documentclass", class);
        ctx.define("toc", opts.table_of_contents);
        ctx.define("toc-depth", (opts.toc_depth - i64::from(has_chapters)).to_string());
        ctx.define("lof", opts.list_of_figures);
        ctx.define("lot", opts.list_of_tables);
        ctx.define("numbersections", opts.number_sections);
        ctx.define("has-chapters", has_chapters);
        ctx.define("has-frontmatter", FRONTMATTER_CLASSES.contains(&class));
        ctx.define("section-titles", true);
        ctx.define("beamer", beamer);
        define_features(&w, &mut ctx);
        define_highlighting(&w, &mut ctx)?;
        define_languages(&w, doc, &mut ctx);
        define_colors_and_margins(opts, &mut ctx);
        define_citations(opts, meta, &mut ctx);
        if let Some(t) = title_doc {
            ctx.define("biblio-title", t);
        }
        define_pdf_options(opts, meta, &body, &mut ctx);
    }
    let mut opts = Cow::Borrowed(opts);
    normalize_paper_size(&mut opts, &mut ctx);
    finish(&opts, env, body, ctx)
}

/// Writes the names of paper sizes such as A4 in lower case, in the metadata and
/// in variables.
fn normalize_paper_size(opts: &mut Cow<WriterOptions>, ctx: &mut Context) {
    let is_a_series =
        |s: &str| s.strip_prefix(['a', 'A']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if let Some(size) = ctx.text("papersize").filter(|s| is_a_series(s)) {
        ctx.set("papersize", size.to_lowercase());
    }
    if let Some(size) = opts.variables.get("papersize").and_then(|v| v.as_str()).filter(|s| is_a_series(s)) {
        let size = size.to_lowercase();
        opts.to_mut().variables.insert("papersize".into(), size.into());
    }
}

/// With natbib or biblatex, the bibliography is printed by the template: leaves
/// out the one made by citeproc and a heading at the end, which is its title.
fn without_bibliography<'a>(opts: &WriterOptions, blocks: &'a [Block]) -> (Cow<'a, [Block]>, Option<&'a [Inline]>) {
    if opts.cite_method == CiteMethod::Citeproc {
        return (blocks.into(), None);
    }
    let is_bibliography = |b: &&Block| matches!(b, Block::Div(Attr(id, ..), _) if id == "refs");
    let end = blocks.iter().rev().take_while(is_bibliography).count();
    let title = match blocks[..blocks.len() - end].last() {
        Some(Block::Header(1, _, v)) => Some(v.as_slice()),
        _ => None,
    };
    let blocks = &blocks[..blocks.len() - end - usize::from(title.is_some())];
    if blocks.iter().any(|b| is_bibliography(&b)) {
        (blocks.iter().filter(|b| !is_bibliography(b)).cloned().collect(), title)
    } else {
        (blocks.into(), title)
    }
}

fn meta_inlines(v: Option<&MetaValue>) -> Vec<Inline> {
    match v {
        Some(MetaValue::MetaString(s)) => vec![Inline::Str(s.clone())],
        Some(MetaValue::MetaInlines(v)) => v.clone(),
        Some(MetaValue::MetaBlocks(b)) => match b.as_slice() {
            [Block::Plain(v)] | [Block::Para(v)] => v.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn define_features(w: &Writer, ctx: &mut Context) {
    let f = &w.features;
    for (name, used) in [
        ("verbatim-in-note", f.code_in_note),
        ("listings", w.opts.highlighting == Highlighting::Idiomatic || f.listings),
        ("tables", f.table),
        ("multirow", f.multirow),
        ("strikeout", f.strikeout),
        ("graphics", f.graphics),
        ("svg", f.svg),
        ("subfigure", f.subfigure),
        ("csl-refs", f.csl_refs),
        ("cancel", f.cancel),
        ("zero-width-non-joiner", w.escaper.joiner.get()),
        ("lhs", w.opts.has(ext::LITERATE_HASKELL)),
    ] {
        if used {
            ctx.define(name, true);
        }
    }
}

fn define_highlighting(w: &Writer, ctx: &mut Context) -> Result<()> {
    if let (true, Highlighting::Style(name)) = (w.features.highlighting, &w.opts.highlighting) {
        let style = highlight::style(name).map_err(Error::Option)?;
        ctx.define("highlighting-macros", highlight::style_to_latex(&style));
    }
    Ok(())
}

fn define_colors_and_margins(opts: &WriterOptions, ctx: &mut Context) {
    let has_color = ["linkcolor", "filecolor", "citecolor", "urlcolor", "toccolor"]
        .iter()
        .any(|name| opts.variables.contains_key(*name) || !matches!(ctx.get(name), None | Some(Val::Bool(false))));
    if has_color {
        ctx.define("colorlinks", true);
    }
    let margins: Vec<String> = [
        ("lmargin", "margin-left"),
        ("rmargin", "margin-right"),
        ("tmargin", "margin-top"),
        ("bmargin", "margin-bottom"),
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
        ctx.define("geometry", margins.join(","));
    }
}

fn define_citations(opts: &WriterOptions, meta: &Meta, ctx: &mut Context) {
    let name = match opts.cite_method {
        CiteMethod::Citeproc => return,
        CiteMethod::Natbib => "natbib",
        CiteMethod::Biblatex => "biblatex",
    };
    ctx.define(name, true);
    let mut ids: Vec<String> = Vec::new();
    let mut collect = |n: Node| {
        if let Node::Inline(Inline::Cite(cs, _)) = n {
            ids.extend(cs.iter().map(|c| c.id.clone()));
        }
        false
    };
    match meta.get("nocite") {
        Some(MetaValue::MetaInlines(v)) => {
            query::any_inline(v, &mut collect);
        }
        Some(MetaValue::MetaBlocks(v)) => {
            any_block(v, &mut collect);
        }
        _ => {}
    }
    if !ids.is_empty() {
        ctx.define("nocite-ids", ids);
    }
}

fn define_languages(w: &Writer, doc: &Pandoc, ctx: &mut Context) {
    let mut langs: Vec<String> = Vec::new();
    let mut has_dir = false;
    // pandoc does not look into terms, line blocks and short captions.
    let mut ignored: HashSet<*const Inline> = HashSet::new();
    let mut ignored_divs: HashSet<*const Block> = HashSet::new();
    any_block(&doc.blocks, &mut |n| {
        let mut ignore = |v| {
            query::any_inline(v, &mut |n| {
                match n {
                    Node::Inline(i) => ignored.insert(i),
                    Node::Block(b) => ignored_divs.insert(b),
                };
                false
            });
        };
        let attr = match n {
            Node::Block(Block::DefinitionList(items)) => {
                items.iter().for_each(|(term, _)| ignore(term));
                return false;
            }
            Node::Block(Block::LineBlock(lines)) => {
                lines.iter().for_each(|l| ignore(l));
                return false;
            }
            Node::Block(
                Block::Figure(_, Caption(Some(short), _), _) | Block::Table(_, Caption(Some(short), _), ..),
            ) => {
                ignore(short);
                return false;
            }
            Node::Block(b @ Block::Div(a, _)) if !ignored_divs.contains(&std::ptr::from_ref(b)) => a,
            Node::Inline(i @ Inline::Span(a, _)) if !ignored.contains(&std::ptr::from_ref(i)) => a,
            _ => return false,
        };
        for (k, v) in &attr.2 {
            match k.as_str() {
                "lang" if !v.is_empty() => langs.push(v.clone()),
                "dir" => has_dir |= !v.is_empty(),
                _ => {}
            }
        }
        false
    });
    let mut main = setting(w.opts, &doc.meta, "lang");
    if ctx.contains("dir") || w.opts.variables.contains_key("dir") {
        has_dir = true;
    }
    if has_dir {
        ctx.define("dir", "ltr");
    }
    if !langs.is_empty() {
        ctx.define("lang", "en");
        main = main.or(Some("en".into()));
    }
    let main = main.as_deref().and_then(Lang::parse);
    let main = main.as_ref().and_then(lang::babel);
    let mut others: Vec<&str> = Vec::new();
    for (name, ini) in langs.iter().filter_map(|l| lang::babel(&Lang::parse(l)?)) {
        if !ini && !others.contains(&name) && main.is_none_or(|m| m.0 != name) {
            others.push(name);
        }
    }
    if let Some((name, ini)) = main {
        ctx.define("babel-lang", name);
        if ini {
            ctx.define("babeloptions", "provide=*");
        }
    }
    if !others.is_empty() {
        ctx.define("babel-otherlangs", others);
    }
}

fn define_pdf_options(opts: &WriterOptions, meta: &Meta, body: &Doc, ctx: &mut Context) {
    if std::env::var_os("SOURCE_DATE_EPOCH").is_some() {
        let hash = md5::hex(format!("{}s{}", panoxide_core::time::timestamp(), body.render(None)).as_bytes());
        ctx.define("pdf-trailer-id", format!("<{hash}> <{hash}>"));
    }
    let standards: Vec<String> = match (opts.variables.get("pdfstandard"), meta.get("pdfstandard")) {
        (Some(serde_json::Value::Array(l)), _) => l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        (Some(v), _) => v.as_str().map(str::to_string).into_iter().collect(),
        (None, Some(MetaValue::MetaList(l))) => l.iter().map(panoxide_core::util::stringify_meta).collect(),
        (None, Some(v)) => vec![panoxide_core::util::stringify_meta(v)],
        (None, None) => return,
    };
    if standards.is_empty() {
        return;
    }
    ctx.set("pdfstandard", pdf_standard(&standards));
}

fn pdf_standard(standards: &[String]) -> Val {
    let (versions, names): (Vec<&str>, Vec<&str>) =
        standards.iter().map(String::as_str).partition(|s| s.starts_with(|c: char| c.is_ascii_digit()));
    let version =
        versions.first().map(|v| if v.contains('.') { v.to_string() } else { format!("{v}.0") }).or_else(|| {
            names.iter().find_map(|n| {
                Some(match n.to_ascii_lowercase().as_str() {
                    n if n.starts_with("a-1") => "1.4".to_string(),
                    n if n.starts_with("a-2") || n.starts_with("a-3") => "1.7".to_string(),
                    _ => return None,
                })
            })
        });
    let mut map = Context::new();
    if let Some(v) = version {
        map.set("version", v);
    }
    if names.iter().any(|n| n.to_ascii_lowercase().starts_with("ua-")) {
        map.set("tagging", true);
    }
    if !names.is_empty() {
        map.set("standards", names);
    }
    Val::Map(map)
}
