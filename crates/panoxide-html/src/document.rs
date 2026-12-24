//! Complete documents: metadata, table of contents and template.

use crate::buf::Buf;
use crate::writer::{escape_attribute, text_of_blocks, Used, Writer};
use crate::Flavor;
use panoxide_ast::{Block, Inline, Meta, MetaValue, Pandoc};
use panoxide_core::lang::Lang;
use panoxide_core::time::normalize_date;
use panoxide_core::translations::{term, Term};
use panoxide_core::util::{stringify, stringify_meta};
use panoxide_core::{CaptionPosition, Env, Highlighting, HtmlMathMethod, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::Doc;
use panoxide_template::{meta_context, Context};
use panoxide_writer::{make_sections, slide_level, toc_to_list, toc_tree, SectionOptions, TocEntry};
use std::borrow::Cow;
use std::cell::RefCell;

/// Writes a document, as a fragment or with the template in `opts`.
pub fn write(doc: &Pandoc, opts: &WriterOptions, flavor: Flavor, env: &mut Env) -> Result<Output> {
    if let Some(lang) = doc.meta.get("lang").map(stringify_meta).filter(|l| !l.is_empty()) {
        Lang::parse_or_warn(&lang, env);
    }
    let slide_level = flavor.is_slides().then(|| opts.slide_level.unwrap_or_else(|| slide_level(&doc.blocks)));
    let mut blocks = doc.blocks.clone();
    if flavor.is_slides() {
        title_before_bibliography(&mut blocks);
    }
    let sections = make_sections(
        &SectionOptions {
            number_sections: opts.number_sections,
            number_offset: opts.number_offset.clone(),
            base_level: None,
            slide_level,
        },
        blocks,
    );
    write_sections(&doc.meta, &sections, None, opts, flavor, slide_level, env)
}

/// Moves the heading of a bibliography at the end of the document out of its
/// `Div`, to be the title of the slide.
fn title_before_bibliography(blocks: &mut Vec<Block>) {
    if let Some(Block::Div(attr, bs)) = blocks.last_mut() {
        if attr.0 == "refs" && matches!(bs.first(), Some(Block::Header(..))) {
            let heading = bs.remove(0);
            blocks.insert(blocks.len() - 1, heading);
        }
    }
}

/// What the pages of chunked HTML have besides their contents.
pub struct Page<'a> {
    pub toc: Option<&'a [TocEntry]>,
    /// Template variables with URL and title of other pages.
    pub links: Vec<(&'static str, (String, Vec<Inline>))>,
}

/// Writes blocks that `make_sections` has already been applied to.
pub fn write_sections(
    meta: &Meta,
    sections: &[Block],
    page: Option<&Page>,
    opts: &WriterOptions,
    flavor: Flavor,
    slide_level: Option<i64>,
    env: &mut Env,
) -> Result<Output> {
    let mut w = Writer::new(opts, flavor, env);
    w.slide_level = slide_level.unwrap_or(0);
    if !opts.standalone() {
        w.body(sections);
        let mut text = match opts.wrap {
            WrapOption::Auto => w.out.render(opts.columns),
            _ => w.out.into_text(),
        };
        if !text.ends_with('\n') {
            text.push('\n');
        }
        return Ok(Output::Text(ascii(opts, text)));
    }
    let shared = RefCell::new(w);
    let mut ctx = meta_context(
        meta,
        &mut |blocks| {
            Ok(shared
                .borrow_mut()
                .capture(|w| {
                    w.blocks(blocks);
                })
                .to_doc())
        },
        &mut |inlines| Ok(shared.borrow_mut().capture(|w| w.inlines(inlines)).to_doc()),
    )?;
    let mut w = shared.into_inner();
    let entries = match page {
        Some(p) => p.toc.map(Cow::Borrowed),
        // S5 has no table of contents.
        None => (opts.table_of_contents && flavor != Flavor::S5).then(|| Cow::Owned(toc_tree(sections))),
    };
    w.in_toc = true;
    let contents = entries.map(|entries| match toc_to_list(&entries, opts.toc_depth, opts.number_sections) {
        Block::BulletList(items) if items.is_empty() && page.is_none() => Doc::Empty,
        list => w
            .capture(|w| {
                w.block(&list);
            })
            .to_doc(),
    });
    w.in_toc = false;
    if let Some(page) = page {
        ctx.define("toc", page.toc.is_some());
        for (name, (url, title)) in &page.links {
            let mut link = Context::new();
            let title = w.capture(|w| w.inlines(title));
            link.set(
                "title",
                if opts.wrap == WrapOption::Auto { title.render(opts.columns) } else { title.into_text() },
            );
            link.set("url", url.as_str());
            ctx.define(name, link);
        }
    }
    w.body(sections);
    let body = std::mem::take(&mut w.out);
    let used = w.used;
    set_fields(&mut ctx, meta, opts, flavor, used, env);
    if let Some(contents) = contents.filter(|c| !c.is_empty()) {
        ctx.define("toc", contents.clone());
        ctx.define("table-of-contents", contents);
    }
    let width = (opts.wrap == WrapOption::Auto).then_some(opts.columns);
    let text = panoxide_template::apply(opts, env, body.to_doc(), ctx)?.render(width);
    Ok(Output::Text(ascii(opts, text)))
}

fn set_fields(ctx: &mut Context, meta: &Meta, opts: &WriterOptions, flavor: Flavor, used: Used, env: &mut Env) {
    let escaped = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let authors = match meta.get("author") {
        Some(MetaValue::MetaList(l)) => l.as_slice(),
        Some(v) => std::slice::from_ref(v),
        None => &[],
    };
    let authors = authors.iter().filter_map(line).map(|a| escaped(&a)).collect::<Vec<_>>();
    ctx.define("author-meta", authors);
    // Whether the template asks for a variable; nobody misses one that is not used.
    let uses = |name: &str| {
        let used = |t: &String| ["$", "(", "{"].iter().any(|open| t.contains(&format!("{open}{name}")));
        opts.template.as_ref().is_some_and(used)
    };
    if uses("lang") && !flavor.is_epub() && !ctx.contains("lang") && !opts.variables.contains_key("lang") {
        env.info(
            "No value for 'lang' was specified in the metadata.\n  \
             It is recommended that lang be specified for this format.",
        );
    }
    if let Some(date) = meta.get("date").and_then(line).and_then(|d| normalize_date(&d)) {
        ctx.define("date-meta", date);
    }
    let description = match meta.get("description") {
        Some(MetaValue::MetaBlocks(b)) => text_of_blocks(b),
        Some(MetaValue::MetaBool(b)) => if *b { "True" } else { "False" }.to_string(),
        v => v.and_then(line).unwrap_or_default(),
    };
    ctx.define("description-meta", escaped(&description));
    let known = |s: Option<String>| s.is_some_and(|s| !s.is_empty());
    if !known(ctx.text("pagetitle")) && !known(opts.variables.get("pagetitle").and_then(|v| v.as_str()).map(Into::into))
    {
        let title = meta.get("title").and_then(line).unwrap_or_default();
        let title = match title.is_empty() {
            true if uses("pagetitle") => default_title(opts, env),
            true => String::new(),
            false => escaped(&title),
        };
        ctx.set("pagetitle", title);
    }
    if flavor.is_epub() {
        ctx.define("abstract-title", "Abstract");
    } else {
        let lang = meta.get("lang").map(stringify_meta);
        ctx.define("abstract-title", term(env, lang.as_deref(), Term::Abstract));
    }
    ctx.define("idprefix", opts.identifier_prefix.as_str());
    ctx.define("html5", flavor.is_html5());
    let own_style = matches!(flavor, Flavor::Html4 | Flavor::Html5);
    ctx.define("document-css", own_style && !opts.variables.contains_key("css") && !ctx.contains("css"));
    ctx.define("quotes", used.quotes);
    ctx.define("table-caption-below", opts.table_caption_position == CaptionPosition::Below);
    if used.citations {
        ctx.define("csl-css", true);
        if let Some(n) = used.entry_spacing {
            ctx.define("csl-entry-spacing", format!("{n}em"));
        }
    }
    if used.highlighting {
        if let Highlighting::Style(name) = &opts.highlighting {
            if let Ok(style) = panoxide_highlight::style(name) {
                ctx.define("highlighting-css", panoxide_highlight::style_to_css(&style));
            }
        }
    }
    let method = &opts.html_math_method;
    ctx.define("mathjax", matches!(method, HtmlMathMethod::MathJax(_)));
    if let HtmlMathMethod::MathJax(url) = method {
        ctx.define("mathjaxurl", url.split('?').next().unwrap_or(url));
    }
    if used.math {
        ctx.define("math", math_header(method, flavor).to_doc());
    }
    if matches!(method, HtmlMathMethod::Plain | HtmlMathMethod::WebTeX(_)) {
        ctx.define("displaymath-css", true);
    }
    for (key, url) in [
        ("s5-url", "s5/default"),
        ("slidy-url", "https://www.w3.org/Talks/Tools/Slidy2"),
        ("slideous-url", "slideous"),
        ("revealjs-url", "https://unpkg.com/reveal.js@^6"),
    ] {
        ctx.define(key, url);
    }
    match flavor {
        Flavor::RevealJs => {
            if opts.highlighting == Highlighting::Idiomatic {
                ctx.define("highlight-js", true);
                ctx.define("highlightjs-theme", "monokai");
            }
            // The progress bar is automatic unless switched on or off with a boolean.
            let switched = match opts.variables.get("scrollProgress") {
                Some(v) => v.is_boolean(),
                None => matches!(meta.get("scrollProgress"), Some(MetaValue::MetaBool(_))),
            };
            if !switched {
                ctx.define("scrollProgressAuto", true);
            }
            for (key, value) in REVEALJS_DEFAULTS {
                match *value {
                    "true" => ctx.define(key, true),
                    "false" => ctx.define(key, false),
                    value => ctx.define(key, value),
                }
            }
        }
        Flavor::DzSlides => {
            let core = match env.data_file("dzslides/template.html") {
                Some(b) => dzslides_core(&String::from_utf8_lossy(&b)),
                None => DZSLIDES_CORE.to_string(),
            };
            ctx.define("dzslides-core", core);
        }
        _ => {}
    }
}

/// The part of a dzslides page that makes the slides work.
pub const DZSLIDES_CORE: &str = include_str!("../data/dzslides-core.html");

/// The plain text of a metadata value that is a single line of text.
fn line(v: &MetaValue) -> Option<String> {
    match v {
        MetaValue::MetaInlines(v) => Some(stringify(v)),
        MetaValue::MetaString(s) => Some(s.clone()),
        MetaValue::MetaBlocks(b) => match b.as_slice() {
            [Block::Plain(v) | Block::Para(v)] => Some(stringify(v)),
            _ => None,
        },
        _ => None,
    }
}

/// The style sheet and script of DZSlides: the end of its template.
fn dzslides_core(template: &str) -> String {
    const START: &str = "\n<!-- {{{{ dzslides core";
    template.find(START).map_or(String::new(), |i| template[i + 1..].to_string())
}

const REVEALJS_DEFAULTS: &[(&str, &str)] = &[
    ("controls", "true"),
    ("controlsTutorial", "true"),
    ("controlsLayout", "bottom-right"),
    ("controlsBackArrows", "faded"),
    ("progress", "true"),
    ("slideNumber", "false"),
    ("showSlideNumber", "all"),
    ("hash", "true"),
    ("hashOneBasedIndex", "false"),
    ("respondToHashChanges", "true"),
    ("history", "false"),
    ("keyboard", "true"),
    ("overview", "true"),
    ("disableLayout", "false"),
    ("center", "true"),
    ("touch", "true"),
    ("loop", "false"),
    ("rtl", "false"),
    ("navigationMode", "default"),
    ("shuffle", "false"),
    ("fragments", "true"),
    ("fragmentInURL", "true"),
    ("embedded", "false"),
    ("help", "true"),
    ("pause", "true"),
    ("showNotes", "false"),
    ("autoPlayMedia", "null"),
    ("preloadIframes", "null"),
    ("autoSlide", "0"),
    ("autoSlideStoppable", "true"),
    ("autoSlideMethod", "null"),
    ("defaultTiming", "null"),
    ("mouseWheel", "false"),
    ("display", "block"),
    ("hideInactiveCursor", "true"),
    ("hideCursorTime", "5000"),
    ("previewLinks", "false"),
    ("transition", "slide"),
    ("transitionSpeed", "default"),
    ("backgroundTransition", "fade"),
    ("viewDistance", "3"),
    ("mobileViewDistance", "2"),
    ("scrollActivationWidth", "0"),
    ("scrollLayout", "full"),
    ("scrollSnap", "mandatory"),
];

/// The title of a document without one: the name of its input file.
fn default_title(opts: &WriterOptions, env: &mut Env) -> String {
    let source = opts
        .variables
        .get("sourcefile")
        .and_then(|v| v.get(0).unwrap_or(v).as_str())
        .map_or_else(|| "Untitled".to_string(), str::to_string);
    let file = source.rsplit('/').next().unwrap_or(&source);
    let base = match file.rfind('.') {
        Some(i) if i > 0 => &file[..i],
        _ => file,
    };
    env.info(format!(
        "This document format requires a nonempty <title> element.\n  \
         Defaulting to '{base}' as the title.\n  \
         To specify a title, use --variable pagetitle=\"...\"."
    ));
    base.to_string()
}

/// Scripts and style sheets of a math renderer.
fn math_header(method: &HtmlMathMethod, flavor: Flavor) -> Buf {
    let mut out = Buf::default();
    let attr = |out: &mut Buf, name: &str, value: &str| {
        out.brk();
        out.push(name);
        out.push("=\"");
        escape_attribute(value, out);
        out.push("\"");
    };
    match method {
        // reveal.js loads MathJax by itself.
        HtmlMathMethod::MathJax(_) if flavor == Flavor::RevealJs => {}
        HtmlMathMethod::MathJax(url) => {
            out.push("<script");
            attr(&mut out, "defer", "");
            attr(&mut out, "src", url);
            attr(&mut out, "type", "text/javascript");
            out.push(">");
            if flavor == Flavor::Slideous {
                out.begin_flush();
                out.push("MathJax.Hub.Queue([\"Typeset\",MathJax.Hub]);");
                out.end_flush();
            }
            out.push("</script>");
        }
        HtmlMathMethod::KaTeX(url) => {
            out.push("<script");
            attr(&mut out, "defer", "");
            attr(&mut out, "src", &format!("{url}katex.min.js"));
            out.push("></script>\n<script>");
            out.begin_flush();
            out.push(KATEX_SCRIPT);
            out.end_flush();
            out.push("</script>\n<link");
            attr(&mut out, "rel", "stylesheet");
            attr(&mut out, "href", &format!("{url}katex.min.css"));
            out.push(" />");
        }
        _ => {}
    }
    out
}

const KATEX_SCRIPT: &str = r#"document.addEventListener("DOMContentLoaded", function () {
 var mathElements = document.getElementsByClassName("math");
 var macros = [];
 for (var i = 0; i < mathElements.length; i++) {
  var texText = mathElements[i].firstChild;
  if (mathElements[i].tagName == "SPAN") {
   katex.render(texText.data, mathElements[i], {
    displayMode: mathElements[i].classList.contains('display'),
    throwOnError: false,
    macros: macros,
    fleqn: false
   });
}}});
"#;

/// With `--ascii`, non-ASCII characters are written as references.
fn ascii(opts: &WriterOptions, s: String) -> String {
    if !opts.ascii || s.is_ascii() {
        return s;
    }
    let mut out = String::with_capacity(s.len() + s.len() / 4);
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            out.push_str(&format!("&#x{:X};", c as u32));
        }
    }
    out
}
