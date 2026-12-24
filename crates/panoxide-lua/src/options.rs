//! `ReaderOptions` and `WriterOptions` objects.

use crate::func::Args;
use crate::json::{peek_json_value, Json};
use crate::lua::*;
use crate::peek::*;
use crate::push::*;
use crate::show::Show;
use crate::template::{peek_context, peek_template, push_context, push_template, TemplateObj};
use crate::userdata::*;
use panoxide_core::ext::{Extension, Extensions};
use panoxide_core::*;
use std::ffi::c_int;
use std::sync::LazyLock;

/// Abbreviations known to pandoc's `smart` readers by default.
pub const DEFAULT_ABBREVIATIONS: &[&str] = &[
    "Capt.", "Dr.", "Gen.", "Gov.", "Hon.", "M.A.", "M.D.", "Mr.", "Mrs.", "Ms.", "Ph.D.", "Pres.", "Prof.", "Rep.",
    "Rev.", "Sen.", "Sgt.", "St.", "cf.", "ch.", "cp.", "e.g.", "i.e.", "p.", "pp.", "sec.", "vol.", "vs.",
];

/// Names of enabled extensions.
pub fn extension_names(e: Extensions) -> Vec<String> {
    e.iter().map(|x| x.name().to_string()).collect()
}

/// The known extensions among `names`.
pub fn extensions_from_names(names: &[String]) -> Extensions {
    let mut e = Extensions::empty();
    names.iter().filter_map(|n| Extension::from_name(n)).for_each(|x| e.enable(x));
    e
}

/// Reader options with extension names, which may be specific to a custom reader.
#[derive(Clone)]
pub struct ReaderOpts {
    pub opts: ReaderOptions,
    pub extensions: Vec<String>,
}

impl ReaderOpts {
    pub fn new(opts: ReaderOptions) -> ReaderOpts {
        ReaderOpts { extensions: extension_names(opts.extensions), opts }
    }
    fn abbreviations(&self) -> Vec<&str> {
        if self.opts.abbreviations.is_empty() {
            DEFAULT_ABBREVIATIONS.to_vec()
        } else {
            let mut v: Vec<&str> = self.opts.abbreviations.iter().map(String::as_str).collect();
            v.sort_unstable();
            v.dedup();
            v
        }
    }
    /// The options with recognized extension names applied.
    pub fn into_options(mut self) -> ReaderOptions {
        self.opts.extensions = extensions_from_names(&self.extensions);
        self.opts
    }
}

/// The options of the main reader, which Lua code cannot change.
#[derive(Clone)]
pub struct FixedReaderOpts(pub ReaderOpts);

fn push_strings(l: Lua, v: &[String]) -> LuaResult<c_int> {
    push_list(l, v, push_text).map(|_| 1)
}

fn peek_strings(l: Lua, i: c_int) -> LuaResult<Vec<String>> {
    force(peek_list(l, i, peek_text))
}

fn track_changes_name(t: TrackChanges) -> &'static str {
    match t {
        TrackChanges::Accept => "accept-changes",
        TrackChanges::Reject => "reject-changes",
        TrackChanges::All => "all-changes",
    }
}

fn push_s(l: Lua, s: &str) -> LuaResult<c_int> {
    l.push_str(s);
    Ok(1)
}
fn push_i(l: Lua, n: i64) -> LuaResult<c_int> {
    l.push_int(n);
    Ok(1)
}
fn push_b(l: Lua, b: bool) -> LuaResult<c_int> {
    l.push_bool(b);
    Ok(1)
}

type Getter = fn(Lua, &ReaderOpts) -> LuaResult<c_int>;

const READER_GETTERS: &[(&str, Getter)] = &[
    ("abbreviations", |l, o| {
        l.new_table(0, 32);
        for a in o.abbreviations() {
            l.push_bool(true);
            l.raw_set_field(-2, a);
        }
        Ok(1)
    }),
    ("columns", |l, o| push_i(l, o.opts.columns as i64)),
    ("default_image_extension", |l, o| push_s(l, &o.opts.default_image_extension)),
    ("extensions", |l, o| push_strings(l, &o.extensions)),
    ("indented_code_classes", |l, o| push_strings(l, &o.opts.indented_code_classes)),
    ("standalone", |l, o| push_b(l, o.opts.standalone)),
    ("strip_comments", |l, o| push_b(l, o.opts.strip_comments)),
    ("tab_stop", |l, o| push_i(l, o.opts.tab_stop as i64)),
    ("track_changes", |l, o| push_s(l, track_changes_name(o.opts.track_changes))),
];

fn reader_getter(name: &str) -> Getter {
    READER_GETTERS.iter().find(|g| g.0 == name).expect("known option").1
}

fn peek_natural(l: Lua, i: c_int) -> LuaResult<usize> {
    force(peek_int(l, i)).map(|n| usize::try_from(n).unwrap_or(0))
}

macro_rules! setter {
    ($l:ident, $i:ident, $o:ident => $e:expr) => {
        |$l, $i, mut $o| {
            $e;
            Ok($o)
        }
    };
}

impl UserData for ReaderOpts {
    fn ty() -> &'static UdType<ReaderOpts> {
        static T: LazyLock<UdType<ReaderOpts>> = LazyLock::new(|| {
            let g = reader_getter;
            UdType::<ReaderOpts>::new(c"ReaderOptions")
                .op("__tostring", |l| {
                    let o = Args::new(l, "").req(1, "opts", peek_ud::<ReaderOpts>)?;
                    l.push_str(&show_reader_options(&o));
                    Ok(1)
                })
                .prop(
                    "abbreviations",
                    g("abbreviations"),
                    setter!(l, i, o => {
                        let kv = force(retrieving("Set", peek_pairs(l, i, peek_text, peek_bool)))?;
                        o.opts.abbreviations = kv.into_iter().filter(|x| x.1).map(|x| x.0).collect();
                    }),
                )
                .prop("columns", g("columns"), setter!(l, i, o => o.opts.columns = peek_natural(l, i)?))
                .prop(
                    "default_image_extension",
                    g("default_image_extension"),
                    setter!(l, i, o => o.opts.default_image_extension = force(peek_text(l, i))?),
                )
                .prop("extensions", g("extensions"), setter!(l, i, o => o.extensions = peek_extension_names(l, i)?))
                .prop(
                    "indented_code_classes",
                    g("indented_code_classes"),
                    setter!(l, i, o => o.opts.indented_code_classes = peek_strings(l, i)?),
                )
                .prop("standalone", g("standalone"), setter!(l, i, o => o.opts.standalone = l.to_bool(i)))
                .prop("strip_comments", g("strip_comments"), setter!(l, i, o => o.opts.strip_comments = l.to_bool(i)))
                .prop("tab_stop", g("tab_stop"), setter!(l, i, o => o.opts.tab_stop = peek_natural(l, i)?))
                .prop(
                    "track_changes",
                    g("track_changes"),
                    setter!(l, i, o => {
                        o.opts.track_changes = match force(peek_text(l, i))?.as_str() {
                            "accept" | "accept-changes" | "AcceptChanges" => TrackChanges::Accept,
                            "reject" | "reject-changes" | "RejectChanges" => TrackChanges::Reject,
                            "all" | "all-changes" | "AllChanges" => TrackChanges::All,
                            _ => return Err(LuaError::msg("all choices failed")),
                        }
                    }),
                )
        });
        &T
    }
}

impl UserData for FixedReaderOpts {
    fn ty() -> &'static UdType<FixedReaderOpts> {
        static T: LazyLock<UdType<FixedReaderOpts>> = LazyLock::new(|| {
            macro_rules! ro {
                ($t:expr, $($n:literal),*) => {{
                    let t = $t;
                    $(let t = t.readonly($n, |l, o| reader_getter($n)(l, &o.0));)*
                    t
                }};
            }
            ro!(
                UdType::<FixedReaderOpts>::new(c"ReaderOptions (read-only)").op("__tostring", |l| {
                    // pandoc's metamethod only accepts the modifiable type.
                    Args::new(l, "").req(1, "opts", peek_ud::<ReaderOpts>).map(|_| 0)
                }),
                "abbreviations",
                "columns",
                "default_image_extension",
                "extensions",
                "indented_code_classes",
                "standalone",
                "strip_comments",
                "tab_stop",
                "track_changes"
            )
        });
        &T
    }
}

fn show_reader_options(o: &ReaderOpts) -> String {
    let exts: Vec<String> = o.extensions.iter().map(|e| format!("Ext_{e}")).collect();
    let strings = |v: &[&str]| v.iter().map(|s| s.show_string()).collect::<Vec<_>>().join(",");
    let classes: Vec<&str> = o.opts.indented_code_classes.iter().map(String::as_str).collect();
    format!(
        "ReaderOptions {{readerExtensions = Extensions (fromList [{}]), readerStandalone = {}, readerColumns = {}, \
         readerTabStop = {}, readerIndentedCodeClasses = [{}], readerAbbreviations = fromList [{}], \
         readerDefaultImageExtension = {}, readerTrackChanges = {}, readerStripComments = {}, readerTypstInputs = []}}",
        exts.join(","),
        o.opts.standalone.show_string(),
        o.opts.columns,
        o.opts.tab_stop,
        strings(&classes),
        strings(&o.abbreviations()),
        o.opts.default_image_extension.show_string(),
        match o.opts.track_changes {
            TrackChanges::Accept => "AcceptChanges",
            TrackChanges::Reject => "RejectChanges",
            TrackChanges::All => "AllChanges",
        },
        o.opts.strip_comments.show_string(),
    )
}

/// A list of names; a table with names as keys has no list part and yields nothing.
fn peek_extension_names(l: Lua, i: c_int) -> LuaResult<Vec<String>> {
    peek_strings(l, i)
}

/// Builds an options object from a table by assigning every field to a default object.
fn from_table<T: UserData>(l: Lua, i: c_int, default: T) -> Peek<T> {
    let i = l.abs(i);
    l.need(8)?;
    let top = l.top();
    push_ud(l, default)?;
    l.push_nil();
    while l.next(i) {
        l.push_value(-2);
        l.insert(-2);
        if let Err(e) = l.set_table(top + 1) {
            l.set_top(top);
            return Err(e.into());
        }
    }
    let r = peek_ud::<T>(l, top + 1);
    l.set_top(top);
    r
}

pub fn default_reader_options() -> ReaderOpts {
    ReaderOpts::new(ReaderOptions::default())
}

pub fn peek_reader_options(l: Lua, i: c_int) -> Peek<ReaderOpts> {
    retrieving(
        "ReaderOptions",
        match l.ty(i) {
            LUA_TUSERDATA => or_else(peek_ud::<ReaderOpts>(l, i), || peek_ud::<FixedReaderOpts>(l, i).map(|o| o.0)),
            LUA_TTABLE => from_table(l, i, default_reader_options()),
            _ => mismatch(l, "ReaderOptions userdata or table", i),
        },
    )
}

/// Writer options with extension names and a compiled template.
#[derive(Clone)]
pub struct WriterOpts {
    pub opts: WriterOptions,
    pub extensions: Vec<String>,
    pub template: Option<TemplateObj>,
}

impl WriterOpts {
    pub fn new(opts: WriterOptions, data_dir: Option<&std::path::Path>) -> LuaResult<WriterOpts> {
        let template = match &opts.template {
            Some(t) => {
                let path = opts.template_path.clone().unwrap_or_else(|| format!("templates/default.{}", opts.format));
                Some(TemplateObj::compile(&path, t, data_dir)?)
            }
            None => None,
        };
        Ok(WriterOpts { extensions: extension_names(opts.extensions), template, opts })
    }
    /// The options for calling a writer.
    pub fn into_options(mut self) -> WriterOptions {
        self.opts.extensions = extensions_from_names(&self.extensions);
        self.opts.standalone_requested = self.template.is_some();
        (self.opts.template, self.opts.template_path) = match self.template {
            Some(t) => (Some(t.text), Some(t.path)),
            None => (None, None),
        };
        self.opts
    }
}

pub fn default_writer_options() -> WriterOpts {
    let opts = WriterOptions { html_math_method: HtmlMathMethod::MathML, ..Default::default() };
    WriterOpts { opts, extensions: vec![], template: None }
}

pub fn peek_writer_options(l: Lua, i: c_int) -> Peek<WriterOpts> {
    retrieving(
        "WriterOptions",
        match l.ty(i) {
            LUA_TUSERDATA => peek_ud::<WriterOpts>(l, i),
            LUA_TTABLE => from_table(l, i, default_writer_options()),
            _ => mismatch(l, "WriterOptions userdata or table", i),
        },
    )
}

fn undecodable<T>(what: &str, got: &str) -> LuaResult<T> {
    Err(LuaError::msg(format!("failed to decode: Unknown {what} {got:?}")))
}

/// Reads an option given by one of several names.
fn peek_choice<T: Copy>(l: Lua, i: c_int, what: &str, names: &[(&str, T)]) -> LuaResult<T> {
    let s = force(peek_text(l, i))?;
    match names.iter().find(|n| n.0 == s) {
        Some(n) => Ok(n.1),
        None => undecodable(what, &s),
    }
}

fn math_table(l: Lua, method: &str, url: &str) -> LuaResult<c_int> {
    l.new_table(0, 2);
    l.push_str(method);
    l.raw_set_field(-2, "method");
    l.push_str(url);
    l.raw_set_field(-2, "url");
    Ok(1)
}

pub const MATHJAX_URL: &str = "https://cdn.jsdelivr.net/npm/mathjax@4/tex-chtml.js";
pub const KATEX_URL: &str = "https://cdn.jsdelivr.net/npm/katex@latest/dist/";
pub const WEBTEX_URL: &str = "https://latex.codecogs.com/png.latex?";

fn math_method(method: &str, url: Option<String>) -> Option<HtmlMathMethod> {
    let url = |default: &str| url.clone().unwrap_or_else(|| default.to_string());
    Some(match method {
        "plain" => HtmlMathMethod::Plain,
        "mathml" => HtmlMathMethod::MathML,
        "gladtex" => HtmlMathMethod::GladTeX,
        "webtex" => HtmlMathMethod::WebTeX(url(WEBTEX_URL)),
        "mathjax" => HtmlMathMethod::MathJax(url(MATHJAX_URL)),
        "katex" => HtmlMathMethod::KaTeX(url(KATEX_URL)),
        _ => return None,
    })
}

fn peek_math_method(l: Lua, i: c_int) -> LuaResult<HtmlMathMethod> {
    let (method, url) = match force(peek_json_value(l, i))? {
        Json::Str(s) => (s, None),
        Json::Object(o) => match (o.get("method"), o.get("url")) {
            (Some(Json::Str(m)), Some(Json::Str(u))) => (m.clone(), Some(u.clone())),
            (Some(Json::Str(m)), _) => (m.clone(), None),
            _ => return Err(LuaError::msg("failed to decode: Unknown HTML math method")),
        },
        _ => return Err(LuaError::msg("failed to decode: Unknown HTML math method")),
    };
    match math_method(&method, url) {
        Some(m) => Ok(m),
        None => undecodable("HTML math method", &method),
    }
}

fn caption_name(p: CaptionPosition) -> &'static str {
    match p {
        CaptionPosition::Above => "above",
        CaptionPosition::Below => "below",
    }
}

const CAPTION_POSITIONS: &[(&str, CaptionPosition)] =
    &[("above", CaptionPosition::Above), ("below", CaptionPosition::Below)];

fn push_opt_str(l: Lua, s: &Option<String>) -> LuaResult<c_int> {
    match s {
        Some(s) => l.push_str(s),
        None => l.push_nil(),
    }
    Ok(1)
}

fn peek_opt_text(l: Lua, i: c_int) -> LuaResult<Option<String>> {
    force(optional(peek_text(l, i)))
}

macro_rules! flag {
    ($t:expr, $($name:literal => $f:ident),* $(,)?) => {{
        let t = $t;
        $(let t = t.prop($name, |l, o| push_b(l, o.opts.$f), setter!(l, i, o => o.opts.$f = l.to_bool(i)));)*
        t
    }};
}

macro_rules! number {
    ($t:expr, $($name:literal => $f:ident),* $(,)?) => {{
        let t = $t;
        $(let t = t.prop(
            $name,
            |l, o| push_i(l, o.opts.$f as i64),
            setter!(l, i, o => o.opts.$f = force(peek_int(l, i))?.try_into().unwrap_or_default()),
        );)*
        t
    }};
}

impl UserData for WriterOpts {
    fn ty() -> &'static UdType<WriterOpts> {
        static T: LazyLock<UdType<WriterOpts>> = LazyLock::new(|| {
            let t = UdType::<WriterOpts>::new(c"WriterOptions")
                .op("__tostring", |_| Err(LuaError::Pandoc(Error::not_implemented("printing WriterOptions"))));
            let t = flag!(t,
                "epub_title_page" => epub_title_page,
                "html_q_tags" => html_q_tags,
                "incremental" => incremental,
                "link_images" => link_images,
                "list_of_figures" => list_of_figures,
                "list_of_tables" => list_of_tables,
                "list_tables" => list_tables,
                "number_sections" => number_sections,
                "prefer_ascii" => ascii,
                "reference_links" => reference_links,
                "section_divs" => section_divs,
                "setext_headers" => setext_headers,
                "table_of_contents" => table_of_contents,
            );
            let t = number!(t,
                "columns" => columns,
                "dpi" => dpi,
                "epub_chapter_level" => epub_chapter_level,
                "split_level" => split_level,
                "tab_stop" => tab_stop,
                "toc_depth" => toc_depth,
            );
            t.prop(
                "chunk_template",
                |l, o| push_s(l, &o.opts.chunk_template),
                setter!(l, i, o => o.opts.chunk_template = force(peek_text(l, i))?),
            )
            .prop(
                "cite_method",
                |l, o| {
                    push_s(
                        l,
                        match o.opts.cite_method {
                            CiteMethod::Citeproc => "citeproc",
                            CiteMethod::Natbib => "natbib",
                            CiteMethod::Biblatex => "biblatex",
                        },
                    )
                },
                setter!(l, i, o => {
                    let s = force(peek_text(l, i))?;
                    o.opts.cite_method = match s.as_str() {
                        "citeproc" => CiteMethod::Citeproc,
                        "natbib" => CiteMethod::Natbib,
                        "biblatex" => CiteMethod::Biblatex,
                        _ => return undecodable("citation method:", &s),
                    }
                }),
            )
            .prop(
                "email_obfuscation",
                |l, o| {
                    push_s(
                        l,
                        match o.opts.email_obfuscation {
                            ObfuscationMethod::None => "none",
                            ObfuscationMethod::References => "references",
                            ObfuscationMethod::JavaScript => "javascript",
                        },
                    )
                },
                setter!(l, i, o => o.opts.email_obfuscation = peek_choice(l, i, "obfuscation method", &[
                    ("none", ObfuscationMethod::None),
                    ("references", ObfuscationMethod::References),
                    ("javascript", ObfuscationMethod::JavaScript),
                ])?),
            )
            .prop(
                "epub_fonts",
                |l, o| push_strings(l, &o.opts.epub_fonts),
                setter!(l, i, o => o.opts.epub_fonts = peek_strings(l, i)?),
            )
            .prop(
                "epub_metadata",
                |l, o| push_opt_str(l, &o.opts.epub_metadata),
                setter!(l, i, o => o.opts.epub_metadata = peek_opt_text(l, i)?),
            )
            .prop(
                "epub_subdirectory",
                |l, o| push_s(l, &o.opts.epub_subdirectory),
                setter!(l, i, o => o.opts.epub_subdirectory = force(peek_text(l, i))?),
            )
            .prop(
                "extensions",
                |l, o| push_strings(l, &o.extensions),
                setter!(l, i, o => o.extensions = peek_extension_names(l, i)?),
            )
            .prop(
                "figure_caption_position",
                |l, o| push_s(l, caption_name(o.opts.figure_caption_position)),
                setter!(l, i, o => o.opts.figure_caption_position =
                        peek_choice(l, i, "caption position", CAPTION_POSITIONS)?),
            )
            .prop(
                "table_caption_position",
                |l, o| push_s(l, caption_name(o.opts.table_caption_position)),
                setter!(l, i, o => o.opts.table_caption_position =
                        peek_choice(l, i, "caption position", CAPTION_POSITIONS)?),
            )
            .prop(
                "highlight_method",
                |l, o| match &o.opts.highlighting {
                    Highlighting::None => push_s(l, "none"),
                    Highlighting::Idiomatic => push_s(l, "idiomatic"),
                    Highlighting::Style(s) if s == "pygments" => push_s(l, "default"),
                    Highlighting::Style(_) => {
                        Err(LuaError::Pandoc(Error::not_implemented("highlighting styles as Lua tables")))
                    }
                },
                setter!(l, i, o => {
                    let s = force(peek_text(l, i))?;
                    o.opts.highlighting = match s.as_str() {
                        "none" => Highlighting::None,
                        "idiomatic" => Highlighting::Idiomatic,
                        "default" => Highlighting::Style("pygments".into()),
                        _ => return Err(LuaError::msg(format!("failed to decode: Unknown highlighting method {s}"))),
                    }
                }),
            )
            .prop(
                "html_math_method",
                |l, o| match &o.opts.html_math_method {
                    HtmlMathMethod::Plain => push_s(l, "plain"),
                    HtmlMathMethod::MathML => push_s(l, "mathml"),
                    HtmlMathMethod::GladTeX => push_s(l, "gladtex"),
                    HtmlMathMethod::WebTeX(u) => math_table(l, "webtex", u),
                    HtmlMathMethod::MathJax(u) => math_table(l, "mathjax", u),
                    HtmlMathMethod::KaTeX(u) => math_table(l, "katex", u),
                },
                setter!(l, i, o => o.opts.html_math_method = peek_math_method(l, i)?),
            )
            .prop(
                "identifier_prefix",
                |l, o| push_s(l, &o.opts.identifier_prefix),
                setter!(l, i, o => o.opts.identifier_prefix = force(peek_text(l, i))?),
            )
            .prop(
                "number_offset",
                |l, o| push_list(l, &o.opts.number_offset, |l, n| push_i(l, *n).map(|_| ())).map(|_| 1),
                setter!(l, i, o => o.opts.number_offset = force(peek_list(l, i, peek_int))?),
            )
            .prop(
                "reference_doc",
                |l, o| push_opt_str(l, &o.opts.reference_doc),
                setter!(l, i, o => o.opts.reference_doc = peek_opt_text(l, i)?),
            )
            .prop(
                "reference_location",
                |l, o| {
                    push_s(
                        l,
                        match o.opts.reference_location {
                            ReferenceLocation::EndOfBlock => "end-of-block",
                            ReferenceLocation::EndOfSection => "end-of-section",
                            ReferenceLocation::EndOfDocument => "end-of-document",
                        },
                    )
                },
                setter!(l, i, o => o.opts.reference_location = peek_choice(l, i, "reference location", &[
                    ("block", ReferenceLocation::EndOfBlock),
                    ("end-of-block", ReferenceLocation::EndOfBlock),
                    ("section", ReferenceLocation::EndOfSection),
                    ("end-of-section", ReferenceLocation::EndOfSection),
                    ("document", ReferenceLocation::EndOfDocument),
                    ("end-of-document", ReferenceLocation::EndOfDocument),
                ])?),
            )
            .prop(
                "slide_level",
                |l, o| match o.opts.slide_level {
                    Some(n) => push_i(l, n),
                    None => {
                        l.push_nil();
                        Ok(1)
                    }
                },
                setter!(l, i, o => o.opts.slide_level = force(optional(peek_int(l, i)))?),
            )
            .prop(
                "template",
                |l, o| match &o.template {
                    Some(t) => push_template(l, t).map(|_| 1),
                    None => {
                        l.push_nil();
                        Ok(1)
                    }
                },
                setter!(l, i, o => o.template = force(optional(peek_template(l, i)))?),
            )
            .prop(
                "top_level_division",
                |l, o| {
                    push_s(
                        l,
                        match o.opts.top_level_division {
                            TopLevelDivision::Default => "top-level-default",
                            TopLevelDivision::Part => "top-level-part",
                            TopLevelDivision::Chapter => "top-level-chapter",
                            TopLevelDivision::Section => "top-level-section",
                        },
                    )
                },
                setter!(l, i, o => o.opts.top_level_division = peek_choice(l, i, "top level division", &[
                    ("default", TopLevelDivision::Default),
                    ("top-level-default", TopLevelDivision::Default),
                    ("part", TopLevelDivision::Part),
                    ("top-level-part", TopLevelDivision::Part),
                    ("chapter", TopLevelDivision::Chapter),
                    ("top-level-chapter", TopLevelDivision::Chapter),
                    ("section", TopLevelDivision::Section),
                    ("top-level-section", TopLevelDivision::Section),
                ])?),
            )
            .prop(
                "variables",
                |l, o| {
                    let c =
                        o.opts.variables.iter().map(|(k, v)| (k.as_str(), panoxide_template::Val::from(v))).collect();
                    push_context(l, &c).map(|_| 1)
                },
                setter!(l, i, o => {
                    let c = force(peek_context(l, i))?;
                    o.opts.variables = c.0.iter().map(|(k, v)| (k.clone(), v.to_json())).collect();
                }),
            )
            .prop(
                "wrap_text",
                |l, o| {
                    push_s(
                        l,
                        match o.opts.wrap {
                            WrapOption::Auto => "wrap-auto",
                            WrapOption::None => "wrap-none",
                            WrapOption::Preserve => "wrap-preserve",
                        },
                    )
                },
                setter!(l, i, o => o.opts.wrap = peek_choice(l, i, "wrap method", &[
                    ("auto", WrapOption::Auto),
                    ("wrap-auto", WrapOption::Auto),
                    ("none", WrapOption::None),
                    ("wrap-none", WrapOption::None),
                    ("preserve", WrapOption::Preserve),
                    ("wrap-preserve", WrapOption::Preserve),
                ])?),
            )
        });
        &T
    }
}

pub fn reader_options_constructor(l: Lua) -> LuaResult<c_int> {
    push_ud(l, Args::new(l, "ReaderOptions").req(1, "opts", peek_reader_options)?).map(|_| 1)
}

pub fn writer_options_constructor(l: Lua) -> LuaResult<c_int> {
    push_ud(l, Args::new(l, "WriterOptions").req(1, "opts", peek_writer_options)?).map(|_| 1)
}
