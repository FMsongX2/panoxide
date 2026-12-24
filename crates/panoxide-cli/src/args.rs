//! Command-line parsing with the conventions of GNU getopt that pandoc follows.

use crate::defaults::apply_defaults_file;
use crate::info;
use crate::opts::*;
use panoxide_ast::MetaValue;
use panoxide_core::{CiteMethod, Env, Error, HtmlMathMethod, Result, Verbosity};
use serde_json::Value;

/// How an option takes its argument; the label is shown in the usage text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arg {
    None,
    Optional(&'static str),
    Required(&'static str),
}
use Arg::{None as Flag, Optional as Opt, Required as Req};

/// An option: short names, long names, argument.
pub struct Spec {
    pub short: &'static str,
    pub long: &'static [&'static str],
    pub arg: Arg,
}

const fn spec(short: &'static str, long: &'static [&'static str], arg: Arg) -> Spec {
    Spec { short, long, arg }
}

const BOOL: Arg = Opt("true|false");

/// All options in the order of the usage text. The first long name identifies the option.
pub const OPTIONS: &[Spec] = &[
    spec("fr", &["from", "read"], Req("FORMAT")),
    spec("tw", &["to", "write"], Req("FORMAT")),
    spec("o", &["output"], Req("FILE")),
    spec("", &["data-dir"], Req("DIRECTORY")),
    spec("M", &["metadata"], Req("KEY[=VALUE]")),
    spec("", &["metadata-file"], Req("FILE")),
    spec("d", &["defaults"], Req("FILE")),
    spec("", &["file-scope"], BOOL),
    spec("", &["sandbox"], BOOL),
    spec("s", &["standalone"], BOOL),
    spec("", &["template"], Req("FILE")),
    spec("V", &["variable"], Req("KEY[=VALUE]")),
    spec("", &["variable-json"], Req("KEY[:JSON]")),
    spec("", &["wrap"], Req("auto|none|preserve")),
    spec("", &["ascii"], BOOL),
    spec("", &["toc", "table-of-contents"], BOOL),
    spec("", &["toc-depth"], Req("NUMBER")),
    spec("", &["lof", "list-of-figures"], BOOL),
    spec("", &["lot", "list-of-tables"], BOOL),
    spec("N", &["number-sections"], BOOL),
    spec("", &["number-offset"], Req("NUMBERS")),
    spec("", &["top-level-division"], Req("section|chapter|part")),
    spec("", &["extract-media"], Req("PATH")),
    spec("", &["resource-path"], Req("SEARCHPATH")),
    spec("H", &["include-in-header"], Req("FILE")),
    spec("B", &["include-before-body"], Req("FILE")),
    spec("A", &["include-after-body"], Req("FILE")),
    spec("", &["no-highlight"], Flag),
    spec("", &["highlight-style"], Req("STYLE|FILE")),
    spec("", &["syntax-definition"], Req("FILE")),
    spec("", &["syntax-highlighting"], Req("none|default|idiomatic|<stylename>|<themepath>")),
    spec("", &["dpi"], Req("NUMBER")),
    spec("", &["eol"], Req("crlf|lf|native")),
    spec("", &["columns"], Req("NUMBER")),
    spec("p", &["preserve-tabs"], BOOL),
    spec("", &["tab-stop"], Req("NUMBER")),
    spec("", &["pdf-engine"], Req("PROGRAM")),
    spec("", &["pdf-engine-opt"], Req("STRING")),
    spec("", &["reference-doc"], Req("FILE")),
    spec("", &["self-contained"], BOOL),
    spec("", &["embed-resources"], BOOL),
    spec("", &["link-images"], BOOL),
    spec("", &["request-header"], Req("NAME=VALUE")),
    spec("", &["no-check-certificate"], BOOL),
    spec("", &["abbreviations"], Req("FILE")),
    spec("", &["typst-input"], Req("KEY=VALUE")),
    spec("", &["indented-code-classes"], Req("STRING")),
    spec("", &["default-image-extension"], Req("extension")),
    spec("F", &["filter"], Req("PROGRAM")),
    spec("L", &["lua-filter"], Req("SCRIPTPATH")),
    spec("", &["shift-heading-level-by"], Req("NUMBER")),
    spec("", &["base-header-level"], Req("NUMBER")),
    spec("", &["track-changes"], Req("accept|reject|all")),
    spec("", &["strip-comments"], BOOL),
    spec("", &["reference-links"], BOOL),
    spec("", &["reference-location"], Req("block|section|document")),
    spec("", &["figure-caption-position"], Req("above|below")),
    spec("", &["table-caption-position"], Req("above|below")),
    spec("", &["markdown-headings"], Req("setext|atx")),
    spec("", &["list-tables"], BOOL),
    spec("", &["listings"], BOOL),
    spec("i", &["incremental"], BOOL),
    spec("", &["slide-level"], Req("NUMBER")),
    spec("", &["section-divs"], BOOL),
    spec("", &["html-q-tags"], BOOL),
    spec("", &["email-obfuscation"], Req("none|javascript|references")),
    spec("", &["id-prefix"], Req("STRING")),
    spec("T", &["title-prefix"], Req("STRING")),
    spec("c", &["css"], Req("URL")),
    spec("", &["epub-subdirectory"], Req("DIRNAME")),
    spec("", &["epub-cover-image"], Req("FILE")),
    spec("", &["epub-title-page"], BOOL),
    spec("", &["epub-metadata"], Req("FILE")),
    spec("", &["epub-embed-font"], Req("FILE")),
    spec("", &["split-level"], Req("NUMBER")),
    spec("", &["chunk-template"], Req("PATHTEMPLATE")),
    spec("", &["epub-chapter-level"], Req("NUMBER")),
    spec("", &["ipynb-output"], Req("all|none|best")),
    spec("C", &["citeproc"], Flag),
    spec("", &["bibliography"], Req("FILE")),
    spec("", &["csl"], Req("FILE")),
    spec("", &["citation-abbreviations"], Req("FILE")),
    spec("", &["natbib"], Flag),
    spec("", &["biblatex"], Flag),
    spec("", &["math-method"], Req("METHOD")),
    spec("", &["mathml"], Flag),
    spec("", &["webtex"], Opt("URL")),
    spec("", &["mathjax"], Opt("URL")),
    spec("", &["katex"], Opt("URL")),
    spec("", &["gladtex"], Flag),
    spec("", &["trace"], BOOL),
    spec("", &["dump-args"], BOOL),
    spec("", &["ignore-args"], BOOL),
    spec("", &["verbose"], Flag),
    spec("", &["quiet"], Flag),
    spec("", &["fail-if-warnings"], BOOL),
    spec("", &["log"], Req("FILE")),
    spec("", &["completion"], Req("SHELL")),
    spec("", &["bash-completion"], Flag),
    spec("", &["list-input-formats"], Flag),
    spec("", &["list-output-formats"], Flag),
    spec("", &["list-extensions"], Opt("FORMAT")),
    spec("", &["list-highlight-languages"], Flag),
    spec("", &["list-highlight-styles"], Flag),
    spec("D", &["print-default-template"], Req("FORMAT")),
    spec("", &["print-default-data-file"], Req("FILE")),
    spec("", &["print-highlight-style"], Req("STYLE|FILE")),
    spec("v", &["version"], Flag),
    spec("h", &["help"], Flag),
];

impl Spec {
    /// `-M KEY[=VALUE]`
    fn show_short(&self, c: char) -> String {
        match self.arg {
            Flag => format!("-{c}"),
            Opt(l) => format!("-{c}[{l}]"),
            Req(l) => format!("-{c} {l}"),
        }
    }
    /// `--metadata=KEY[=VALUE]`
    fn show_long(&self, n: &str) -> String {
        match self.arg {
            Flag => format!("--{n}"),
            Opt(l) => format!("--{n}[={l}]"),
            Req(l) => format!("--{n}={l}"),
        }
    }
    /// The columns of the usage text.
    fn columns(&self) -> (String, String) {
        let join = |v: Vec<String>| v.join(", ");
        (
            join(self.short.chars().map(|c| self.show_short(c)).collect()),
            join(self.long.iter().map(|n| self.show_long(n)).collect()),
        )
    }
    /// `--standalone/-s`, as named in error messages.
    fn display_name(&self) -> String {
        let long = self.long.iter().map(|n| format!("--{n}"));
        long.chain(self.short.chars().map(|c| format!("-{c}"))).collect::<Vec<_>>().join("/")
    }
}

/// The option list printed by `--help`.
pub fn usage() -> String {
    let rows: Vec<_> = OPTIONS.iter().map(Spec::columns).collect();
    let width = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
    rows.iter().map(|(s, l)| format!("  {s:width$}  {l}\n")).collect()
}

/// Options that no longer exist, with the hint pandoc gives.
const REMOVED: &[(&str, &str)] = &[
    ("smart", "--smart/-S has been removed.  Use +smart or -smart extension instead.\nFor example: pandoc -f markdown+smart -t markdown-smart."),
    ("S", "--smart/-S has been removed.  Use +smart or -smart extension instead.\nFor example: pandoc -f markdown+smart -t markdown-smart."),
    ("normalize", "--normalize has been removed.  Normalization is now automatic."),
    ("old-dashes", "--old-dashes has been removed.  Use +old_dashes extension instead."),
    ("no-wrap", "--no-wrap has been removed.  Use --wrap=none instead."),
    ("latex-engine", "--latex-engine has been removed.  Use --pdf-engine instead."),
    ("latex-engine-opt", "--latex-engine-opt has been removed.  Use --pdf-engine-opt instead."),
    ("chapters", "--chapters has been removed. Use --top-level-division=chapter instead."),
    ("reference-docx", "--reference-docx has been removed. Use --reference-doc instead."),
    ("reference-odt", "--reference-odt has been removed. Use --reference-doc instead."),
    ("parse-raw", "--parse-raw/-R has been removed. Use +raw_html or +raw_tex extension.\n"),
    ("R", "--parse-raw/-R has been removed. Use +raw_html or +raw_tex extension.\n"),
    ("epub-stylesheet", "--epub-stylesheet has been removed. Use --css instead.\n"),
];

/// An option on the command line with its value.
type Given = (&'static Spec, Option<String>);

/// Splits arguments into options with their values and file names.
fn split(argv: &[String]) -> Result<(Vec<Given>, Vec<String>)> {
    let (mut found, mut files, mut errors) = (Vec::new(), Vec::new(), String::new());
    let unknown = |errors: &mut String, dashes: &str, name: &str| {
        match REMOVED.iter().find(|r| r.0 == name && (r.0.len() == 1) == (dashes == "-")) {
            Some(r) => errors.push_str(r.1),
            None => errors.push_str(&format!("Unknown option {dashes}{name}.")),
        }
        errors.push('\n');
    };
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        if arg == "--" {
            files.extend(it.cloned());
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let exact: Vec<_> = OPTIONS.iter().filter(|s| s.long.contains(&name)).collect();
            let candidates = if exact.is_empty() {
                OPTIONS.iter().filter(|s| s.long.iter().any(|l| l.starts_with(name))).collect()
            } else {
                exact
            };
            match candidates.as_slice() {
                [] => unknown(&mut errors, "--", name),
                [s] => match (s.arg, value) {
                    (Flag, Some(_)) => errors.push_str(&format!("option `--{name}' doesn't allow an argument\n")),
                    (Req(label), None) => match it.next() {
                        Some(v) => found.push((*s, Some(v.clone()))),
                        None => errors.push_str(&format!("option `--{name}' requires an argument {label}\n")),
                    },
                    (_, value) => found.push((*s, value)),
                },
                many => {
                    errors.push_str(&format!("option `--{name}' is ambiguous; could be one of:\n"));
                    let rows: Vec<_> = many.iter().map(|s| s.columns()).collect();
                    let (a, b) = rows.iter().fold((0, 0), |w, r| (w.0.max(r.0.len()), w.1.max(r.1.len())));
                    rows.iter().for_each(|(s, l)| errors.push_str(&format!("  {s:a$}  {l:b$}  \n")));
                }
            }
            continue;
        }
        if arg == "-" || !arg.starts_with('-') {
            files.push(arg.clone());
            continue;
        }
        // Short options may be bundled (-sN) or have attached values (-fmarkdown).
        let mut rest = &arg[1..];
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            let by_letter = |c: char| OPTIONS.iter().find(|s| s.short.contains(c));
            let Some(s) = by_letter(c) else {
                unknown(&mut errors, "-", &c.to_string());
                continue;
            };
            match s.arg {
                Flag => found.push((s, None)),
                Req(label) => {
                    let value = if rest.is_empty() { it.next().cloned() } else { Some(rest.to_string()) };
                    match value {
                        Some(v) => found.push((s, Some(v))),
                        None => errors.push_str(&format!("option `-{c}' requires an argument {label}\n")),
                    }
                    break;
                }
                // `-strue` is a value, `-sN` another option.
                Opt(_) if rest.is_empty() => found.push((s, None)),
                Opt(_) if rest != "true" && rest != "false" && rest.starts_with(|c| by_letter(c).is_some()) => {
                    found.push((s, None))
                }
                Opt(_) => {
                    found.push((s, Some(rest.to_string())));
                    break;
                }
            }
        }
    }
    if errors.is_empty() {
        Ok((found, files))
    } else {
        Err(Error::Option(format!("{errors}Try {} --help for more information.", env!("CARGO_BIN_NAME"))))
    }
}

/// Result of parsing: settings for a conversion, or `None` if an
/// informational option such as `--version` has been carried out.
pub fn parse(argv: &[String], env: &mut Env) -> Result<Option<Opts>> {
    parse_onto(Opts::default(), argv, env)
}

pub fn parse_onto(mut o: Opts, argv: &[String], env: &mut Env) -> Result<Option<Opts>> {
    let (found, files) = split(argv)?;
    for (s, value) in found {
        if info::run(s.long[0], value.as_deref(), &o, env)? {
            return Ok(None);
        }
        apply(&mut o, s, value, env)?;
    }
    if !files.is_empty() {
        o.inputs.get_or_insert_with(Vec::new).extend(files);
    }
    Ok(Some(o))
}

/// `KEY=VALUE` or `KEY:VALUE`; a key alone means `true`.
fn key_value(v: &str) -> (String, String) {
    match v.split_once(['=', ':']) {
        Some((k, v)) => (k.to_string(), v.to_string()),
        None => (v.to_string(), "true".to_string()),
    }
}

/// The metadata value given by a string on the command line.
fn metadata_value(s: String) -> MetaValue {
    match s.as_str() {
        "true" | "True" | "TRUE" => MetaValue::MetaBool(true),
        "false" | "False" | "FALSE" => MetaValue::MetaBool(false),
        _ => MetaValue::MetaString(s),
    }
}

/// Template variables hold text, not numbers.
fn numbers_to_text(v: Value) -> Value {
    match v {
        Value::Number(n) => Value::String(match n.as_i64() {
            Some(n) => n.to_string(),
            None => panoxide_lua::number_text(n.as_f64().unwrap_or(0.0)),
        }),
        Value::Array(l) => Value::Array(l.into_iter().map(numbers_to_text).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, numbers_to_text(v))).collect()),
        v => v,
    }
}

fn positive(name: &str, v: &str) -> Result<i64> {
    match integer(v) {
        Some(n) if n > 0 => Ok(n),
        _ => Err(Error::Option(format!("Argument of {name} must be a number greater than 0"))),
    }
}

/// An integer; values beyond the range of 64 bits are clamped.
fn integer(v: &str) -> Option<i64> {
    let v = v.trim();
    let digits = v.strip_prefix('-').unwrap_or(v);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(v.parse().unwrap_or(if v.starts_with('-') { i64::MIN } else { i64::MAX }))
}

fn in_range(what: &str, v: &str, range: std::ops::RangeInclusive<i64>) -> Result<i64> {
    integer(v).filter(|n| range.contains(n)).ok_or_else(|| Error::Option(format!("Argument of {what}")))
}

fn choose<T: Copy>(table: &[(&str, &str, T)], v: &str, message: &str) -> Result<T> {
    table.iter().find(|t| t.0 == v).map(|t| t.2).ok_or_else(|| Error::Option(message.into()))
}

pub const PDF_ENGINES: &[&str] = &[
    "weasyprint",
    "wkhtmltopdf",
    "pagedjs-cli",
    "prince",
    "pdflatex",
    "lualatex",
    "xelatex",
    "latexmk",
    "tectonic",
    "pdflatex-dev",
    "lualatex-dev",
    "groff",
    "pdfroff",
    "typst",
    "context",
];

fn apply(o: &mut Opts, s: &'static Spec, value: Option<String>, env: &mut Env) -> Result<()> {
    let name = s.long[0];
    let flag = || match value.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None | Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => Err(Error::Option(format!("Argument of {} must be either true or false", s.display_name()))),
    };
    let mut deprecated = |new: &str| {
        env.warn(match new {
            "" => format!("Deprecated: --{name}."),
            _ => format!("Deprecated: --{name}. Use {new} instead."),
        })
    };
    let val = || value.clone().unwrap_or_default();
    match name {
        "from" => o.from = Some(val()),
        "to" => o.to = Some(val()),
        "output" => o.output = Some(val()),
        "data-dir" => o.data_dir = Some(val()),
        "metadata" => {
            let (k, v) = key_value(&val());
            add_metadata(&mut o.metadata, k, metadata_value(v));
        }
        "metadata-file" => o.metadata_files.push(val()),
        "defaults" => apply_defaults_file(o, &val(), env)?,
        "file-scope" => o.file_scope = flag()?,
        "sandbox" => o.sandbox = flag()?,
        "standalone" => o.standalone = flag()?,
        "template" => {
            o.template = Some(val());
            o.standalone = true;
        }
        "variable" => {
            let (k, v) = key_value(&val());
            add_variable(&mut o.variables, &k, v);
        }
        "variable-json" => {
            let v = val();
            let (k, v) = v.split_once(['=', ':']).unwrap_or((v.as_str(), "true"));
            let json: Value =
                serde_json::from_str(v).map_err(|e| Error::Option(format!("Could not parse '{v}' as JSON:\n{e}")))?;
            o.variables.insert(k.into(), numbers_to_text(json));
        }
        "wrap" => o.wrap = choose(WRAP, &val(), "--wrap must be auto, none, or preserve")?,
        "ascii" => o.ascii = flag()?,
        "toc" => o.toc = flag()?,
        "toc-depth" => o.toc_depth = in_range("--toc-depth must be a number 1-6", &val(), 1..=6)?,
        "lof" => o.lof = flag()?,
        "lot" => o.lot = flag()?,
        "number-sections" => o.number_sections = flag()?,
        "number-offset" => {
            o.number_offset = val()
                .split(',')
                .map(integer)
                .collect::<Option<_>>()
                .ok_or_else(|| Error::Option("could not parse argument of --number-offset".into()))?;
            o.number_sections = true;
        }
        "top-level-division" => {
            let message = "Argument of --top-level division must be section,  chapter, part, or default";
            o.top_level_division = choose(DIVISIONS, &val(), message)?;
        }
        "extract-media" => o.extract_media = Some(val()),
        "resource-path" => {
            let mut p: Vec<String> = val().split(':').map(String::from).collect();
            p.append(&mut o.resource_path);
            o.resource_path = p;
        }
        "include-in-header" | "include-before-body" | "include-after-body" => {
            o.standalone = true;
            match name {
                "include-in-header" => &mut o.include_in_header,
                "include-before-body" => &mut o.include_before_body,
                _ => &mut o.include_after_body,
            }
            .push(val());
        }
        "no-highlight" => {
            deprecated("--syntax-highlighting=none");
            o.syntax_highlighting = "none".into();
        }
        "highlight-style" => {
            deprecated("--syntax-highlighting");
            o.syntax_highlighting = val();
        }
        "syntax-highlighting" => o.syntax_highlighting = val(),
        "syntax-definition" => o.syntax_definitions.push(val()),
        "dpi" => o.dpi = positive("--dpi", &val())?,
        "eol" => o.eol = choose(EOL, &val().to_lowercase(), "Argument of --eol must be crlf, lf, or native")?,
        "columns" => o.columns = positive("--columns", &val())?,
        "preserve-tabs" => o.preserve_tabs = flag()?,
        "tab-stop" => o.tab_stop = positive("--tab-stop", &val())?,
        "pdf-engine" => {
            let engine = val();
            let program = engine.rsplit(std::path::is_separator).next().unwrap_or(&engine);
            if !PDF_ENGINES.contains(&program) {
                let message = format!("Argument of --pdf-engine must be one of\n\t{}\n", PDF_ENGINES.join("\n\t"));
                return Err(Error::Option(message));
            }
            o.pdf_engine = Some(engine);
        }
        "pdf-engine-opt" => o.pdf_engine_opts.push(val()),
        "reference-doc" => o.reference_doc = Some(val()),
        "self-contained" => {
            deprecated("--embed-resources --standalone");
            let on = flag()?;
            o.self_contained = on;
            if on {
                o.standalone = true;
            }
        }
        "embed-resources" => o.embed_resources = flag()?,
        "link-images" => o.link_images = flag()?,
        "request-header" => o.request_headers.insert(0, key_value(&val())),
        "no-check-certificate" => o.no_check_certificate = flag()?,
        "abbreviations" => o.abbreviations = Some(val()),
        "typst-input" => o.typst_inputs.push(key_value(&val())),
        "indented-code-classes" => {
            o.indented_code_classes = val().split([',', ' ']).filter(|c| !c.is_empty()).map(String::from).collect()
        }
        "default-image-extension" => o.default_image_extension = val(),
        "filter" => o.filters.push(Filter::Json(val())),
        "lua-filter" => o.filters.push(Filter::Lua(val())),
        "citeproc" => o.filters.push(Filter::Citeproc),
        "shift-heading-level-by" => {
            let message = "Argument of --shift-heading-level-by must be an integer";
            o.shift_heading_level_by = integer(&val()).ok_or_else(|| Error::Option(message.into()))?;
        }
        "base-header-level" => {
            deprecated("--shift-heading-level-by");
            o.shift_heading_level_by = match integer(&val()) {
                Some(n) if (1..=5).contains(&n) => n - 1,
                _ => return Err(Error::Option("Argument of --base-header-level must be 1-5".into())),
            }
        }
        "track-changes" => {
            o.track_changes =
                choose(TRACK_CHANGES, &val(), "Argument of --track-changes must be accept, reject, or all")?
        }
        "strip-comments" => o.strip_comments = flag()?,
        "reference-links" => o.reference_links = flag()?,
        "reference-location" => {
            let message = "Argument of --reference-location must be block, section, or document";
            o.reference_location = choose(REFERENCE_LOCATIONS, &val(), message)?;
        }
        "figure-caption-position" | "table-caption-position" => {
            let position = choose(CAPTION_POSITIONS, &val(), &format!("Argument of --{name} must be above or below"))?;
            if name.starts_with('f') {
                o.figure_caption_position = position;
            } else {
                o.table_caption_position = position;
            }
        }
        "markdown-headings" => {
            o.setext_headers = match val().as_str() {
                "setext" => true,
                "atx" => false,
                _ => return Err(Error::Option("Argument of --markdown-headings must be setext or atx".into())),
            }
        }
        "list-tables" => o.list_tables = flag()?,
        "listings" => {
            deprecated("--syntax-highlighting=idiomatic");
            if flag()? {
                o.syntax_highlighting = "idiomatic".into();
            }
        }
        "incremental" => o.incremental = flag()?,
        "slide-level" => {
            o.slide_level = Some(in_range("--slide-level must be a number between 0 and 6", &val(), 0..=6)?)
        }
        "section-divs" => o.section_divs = flag()?,
        "html-q-tags" => o.html_q_tags = flag()?,
        "email-obfuscation" => {
            let message = "Argument of --email-obfuscation must be references, javascript, or none";
            o.email_obfuscation = choose(OBFUSCATION, &val(), message)?;
        }
        "id-prefix" => o.identifier_prefix = val(),
        "title-prefix" => {
            add_variable(&mut o.variables, "title-prefix", val());
            o.standalone = true;
        }
        "css" => o.css.push(val()),
        "epub-subdirectory" => o.epub_subdirectory = val(),
        "epub-cover-image" => o.epub_cover_image = Some(val()),
        "epub-title-page" => o.epub_title_page = flag()?,
        "epub-metadata" => o.epub_metadata = Some(val()),
        "epub-embed-font" => o.epub_fonts.push(val()),
        "split-level" => o.split_level = in_range("--split-level must be a number between 1 and 6", &val(), 1..=6)?,
        "epub-chapter-level" => {
            deprecated("--split-level");
            o.split_level = in_range("--epub-chapter-level must be a number between 1 and 6", &val(), 1..=6)?;
        }
        "chunk-template" => o.chunk_template = Some(val()),
        "ipynb-output" => {
            let v = val();
            if !["all", "none", "best"].contains(&v.as_str()) {
                return Err(Error::Option("Argument of --ipynb-output must be all, none, or best".into()));
            }
            o.ipynb_output = v;
        }
        "bibliography" => o.bibliography.push(val()),
        "csl" => o.csl = Some(val()),
        "citation-abbreviations" => {
            o.metadata.insert("citation-abbreviations".into(), MetaValue::MetaString(val()));
        }
        "natbib" => o.cite_method = CiteMethod::Natbib,
        "biblatex" => o.cite_method = CiteMethod::Biblatex,
        "math-method" => {
            let v = val();
            let (method, url) = match v.split_once(':') {
                Some((m, u)) => (m, Some(u.to_string())),
                None => (v.as_str(), None),
            };
            o.math_method = math_method(method, url).ok_or_else(|| {
                Error::Option(format!(
                    "Unknown math-method '{method}'.  Expected one of: plain, mathml, webtex, mathjax, katex, gladtex."
                ))
            })?;
        }
        "mathml" => {
            deprecated("--math-method=mathml");
            o.math_method = HtmlMathMethod::MathML;
        }
        "gladtex" | "webtex" | "mathjax" | "katex" => {
            deprecated(&format!("--math-method={name}[:URL]"));
            if let Some(m) = math_method(name, value.clone()) {
                o.math_method = m;
            }
        }
        "trace" => o.trace = flag()?,
        "dump-args" => o.dump_args = flag()?,
        "ignore-args" => o.ignore_args = flag()?,
        "verbose" => o.verbosity = Verbosity::Info,
        "quiet" => o.verbosity = Verbosity::Error,
        "fail-if-warnings" => o.fail_if_warnings = flag()?,
        "log" => o.log_file = Some(val()),
        _ => return Err(Error::not_implemented(format!("--{name}"))),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Opts> {
        let argv: Vec<_> = s.split_whitespace().map(String::from).collect();
        parse(&argv, &mut Env::default()).map(Option::unwrap)
    }

    #[test]
    fn parses_bundled_abbreviated_and_attached_options() {
        let a = p("-fmarkdown -sNt html5 --toc -V foo=bar --wrap=none --colu 60 -pfalse in.md").unwrap();
        assert_eq!((a.from.as_deref(), a.to.as_deref()), (Some("markdown"), Some("html5")));
        assert!(a.standalone && a.toc && a.number_sections && !a.preserve_tabs);
        assert_eq!(a.variables["foo"], "bar");
        assert_eq!(a.columns, 60);
        assert_eq!(a.inputs, Some(vec!["in.md".into()]));
    }

    #[test]
    fn reports_errors_like_pandoc() {
        let e = |s: &str| p(s).unwrap_err().to_string();
        assert_eq!(
            e("--foo -Z"),
            "Unknown option --foo.\nUnknown option -Z.\nTry panoxide --help for more information."
        );
        assert_eq!(e("--css"), "option `--css' requires an argument URL\nTry panoxide --help for more information.");
        assert_eq!(e("-s=true"), "Argument of --standalone/-s must be either true or false");
        assert!(e("--ver")
            .starts_with("option `--ver' is ambiguous; could be one of:\n      --verbose  \n  -v  --version  \n"));
    }
}
