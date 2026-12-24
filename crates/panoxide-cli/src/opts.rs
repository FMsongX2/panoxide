//! All settings of a conversion, collected from defaults files and the command line.

use panoxide_ast::{Meta, MetaValue};
use panoxide_core::*;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const MATHJAX_URL: &str = "https://cdn.jsdelivr.net/npm/mathjax@4/tex-chtml.js";
pub const KATEX_URL: &str = "https://cdn.jsdelivr.net/npm/katex@latest/dist/";
pub const WEBTEX_URL: &str = "https://latex.codecogs.com/png.latex?";

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    Json(String),
    Lua(String),
    Citeproc,
}

impl Filter {
    /// `.lua` files are Lua filters, everything else is a JSON filter.
    pub fn from_path(p: &str) -> Filter {
        match p {
            "citeproc" => Filter::Citeproc,
            p if p.ends_with(".lua") => Filter::Lua(p.into()),
            p => Filter::Json(p.into()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Opts {
    pub from: Option<String>,
    pub to: Option<String>,
    pub output: Option<String>,
    /// `None` reads standard input, an empty list means no input at all.
    pub inputs: Option<Vec<String>>,
    pub data_dir: Option<String>,
    pub metadata: Meta,
    pub metadata_files: Vec<String>,
    pub file_scope: bool,
    pub sandbox: bool,
    pub standalone: bool,
    pub template: Option<String>,
    pub variables: BTreeMap<String, Value>,
    pub wrap: WrapOption,
    pub ascii: bool,
    pub toc: bool,
    pub toc_depth: i64,
    pub lof: bool,
    pub lot: bool,
    pub number_sections: bool,
    pub number_offset: Vec<i64>,
    pub top_level_division: TopLevelDivision,
    pub extract_media: Option<String>,
    pub resource_path: Vec<String>,
    pub include_in_header: Vec<String>,
    pub include_before_body: Vec<String>,
    pub include_after_body: Vec<String>,
    pub syntax_highlighting: String,
    pub syntax_definitions: Vec<String>,
    pub dpi: i64,
    pub eol: Eol,
    pub columns: i64,
    pub preserve_tabs: bool,
    pub tab_stop: i64,
    pub pdf_engine: Option<String>,
    pub pdf_engine_opts: Vec<String>,
    pub reference_doc: Option<String>,
    pub self_contained: bool,
    pub embed_resources: bool,
    pub link_images: bool,
    pub request_headers: Vec<(String, String)>,
    pub no_check_certificate: bool,
    pub abbreviations: Option<String>,
    pub typst_inputs: Vec<(String, String)>,
    pub indented_code_classes: Vec<String>,
    pub default_image_extension: String,
    pub filters: Vec<Filter>,
    pub shift_heading_level_by: i64,
    pub track_changes: TrackChanges,
    pub strip_comments: bool,
    pub reference_links: bool,
    pub reference_location: ReferenceLocation,
    pub figure_caption_position: CaptionPosition,
    pub table_caption_position: CaptionPosition,
    pub setext_headers: bool,
    pub list_tables: bool,
    pub incremental: bool,
    pub slide_level: Option<i64>,
    pub section_divs: bool,
    pub html_q_tags: bool,
    pub email_obfuscation: ObfuscationMethod,
    pub identifier_prefix: String,
    pub title_prefix: Option<String>,
    pub css: Vec<String>,
    pub epub_subdirectory: String,
    pub epub_cover_image: Option<String>,
    pub epub_title_page: bool,
    pub epub_metadata: Option<String>,
    pub epub_fonts: Vec<String>,
    pub split_level: i64,
    pub chunk_template: Option<String>,
    pub ipynb_output: String,
    pub bibliography: Vec<String>,
    pub csl: Option<String>,
    pub citation_abbreviations: Option<String>,
    pub cite_method: CiteMethod,
    pub math_method: HtmlMathMethod,
    pub trace: bool,
    pub dump_args: bool,
    pub ignore_args: bool,
    pub verbosity: Verbosity,
    pub fail_if_warnings: bool,
    pub log_file: Option<String>,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            from: None,
            to: None,
            output: None,
            inputs: None,
            data_dir: None,
            metadata: Meta::default(),
            metadata_files: vec![],
            file_scope: false,
            sandbox: false,
            standalone: false,
            template: None,
            variables: BTreeMap::new(),
            wrap: WrapOption::Auto,
            ascii: false,
            toc: false,
            toc_depth: 3,
            lof: false,
            lot: false,
            number_sections: false,
            number_offset: vec![],
            top_level_division: TopLevelDivision::Default,
            extract_media: None,
            resource_path: vec![".".into()],
            include_in_header: vec![],
            include_before_body: vec![],
            include_after_body: vec![],
            syntax_highlighting: "default".into(),
            syntax_definitions: vec![],
            dpi: 96,
            eol: Eol::Native,
            columns: 72,
            preserve_tabs: false,
            tab_stop: 4,
            pdf_engine: None,
            pdf_engine_opts: vec![],
            reference_doc: None,
            self_contained: false,
            embed_resources: false,
            link_images: false,
            request_headers: vec![],
            no_check_certificate: false,
            abbreviations: None,
            typst_inputs: vec![],
            indented_code_classes: vec![],
            default_image_extension: String::new(),
            filters: vec![],
            shift_heading_level_by: 0,
            track_changes: TrackChanges::Accept,
            strip_comments: false,
            reference_links: false,
            reference_location: ReferenceLocation::EndOfDocument,
            figure_caption_position: CaptionPosition::Below,
            table_caption_position: CaptionPosition::Above,
            setext_headers: false,
            list_tables: false,
            incremental: false,
            slide_level: None,
            section_divs: false,
            html_q_tags: false,
            email_obfuscation: ObfuscationMethod::None,
            identifier_prefix: String::new(),
            title_prefix: None,
            css: vec![],
            epub_subdirectory: "EPUB".into(),
            epub_cover_image: None,
            epub_title_page: true,
            epub_metadata: None,
            epub_fonts: vec![],
            split_level: 1,
            chunk_template: None,
            ipynb_output: "best".into(),
            bibliography: vec![],
            csl: None,
            citation_abbreviations: None,
            cite_method: CiteMethod::Citeproc,
            math_method: HtmlMathMethod::MathML,
            trace: false,
            dump_args: false,
            ignore_args: false,
            verbosity: Verbosity::Warning,
            fail_if_warnings: false,
            log_file: None,
        }
    }
}

/// Names of option values in defaults files and on the command line, and in the JSON form.
pub const TRACK_CHANGES: &[(&str, &str, TrackChanges)] = &[
    ("accept", "accept-changes", TrackChanges::Accept),
    ("reject", "reject-changes", TrackChanges::Reject),
    ("all", "all-changes", TrackChanges::All),
];
pub const WRAP: &[(&str, &str, WrapOption)] = &[
    ("auto", "wrap-auto", WrapOption::Auto),
    ("none", "wrap-none", WrapOption::None),
    ("preserve", "wrap-preserve", WrapOption::Preserve),
];
pub const DIVISIONS: &[(&str, &str, TopLevelDivision)] = &[
    ("section", "top-level-section", TopLevelDivision::Section),
    ("chapter", "top-level-chapter", TopLevelDivision::Chapter),
    ("part", "top-level-part", TopLevelDivision::Part),
    ("default", "top-level-default", TopLevelDivision::Default),
];
pub const REFERENCE_LOCATIONS: &[(&str, &str, ReferenceLocation)] = &[
    ("block", "end-of-block", ReferenceLocation::EndOfBlock),
    ("section", "end-of-section", ReferenceLocation::EndOfSection),
    ("document", "end-of-document", ReferenceLocation::EndOfDocument),
];
pub const CAPTION_POSITIONS: &[(&str, &str, CaptionPosition)] =
    &[("above", "above", CaptionPosition::Above), ("below", "below", CaptionPosition::Below)];
pub const OBFUSCATION: &[(&str, &str, ObfuscationMethod)] = &[
    ("references", "references", ObfuscationMethod::References),
    ("javascript", "javascript", ObfuscationMethod::JavaScript),
    ("none", "none", ObfuscationMethod::None),
];
pub const EOL: &[(&str, &str, Eol)] =
    &[("crlf", "crlf", Eol::Crlf), ("lf", "lf", Eol::Lf), ("native", "native", Eol::Native)];
pub const CITE_METHODS: &[(&str, &str, CiteMethod)] = &[
    ("citeproc", "citeproc", CiteMethod::Citeproc),
    ("natbib", "natbib", CiteMethod::Natbib),
    ("biblatex", "biblatex", CiteMethod::Biblatex),
];
pub const VERBOSITY: &[(&str, &str, Verbosity)] = &[
    ("ERROR", "ERROR", Verbosity::Error),
    ("WARNING", "WARNING", Verbosity::Warning),
    ("INFO", "INFO", Verbosity::Info),
];

fn name_of<T: PartialEq>(table: &[(&str, &'static str, T)], v: &T) -> &'static str {
    table.iter().find(|t| t.2 == *v).map_or("", |t| t.1)
}

/// The math method called `name`, with `url` or its default URL.
pub fn math_method(name: &str, url: Option<String>) -> Option<HtmlMathMethod> {
    let url = |default: &str| url.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| default.to_string());
    Some(match name {
        "plain" => HtmlMathMethod::Plain,
        "mathml" => HtmlMathMethod::MathML,
        "gladtex" => HtmlMathMethod::GladTeX,
        "webtex" => HtmlMathMethod::WebTeX(url(WEBTEX_URL)),
        "mathjax" => HtmlMathMethod::MathJax(url(MATHJAX_URL)),
        "katex" => HtmlMathMethod::KaTeX(url(KATEX_URL)),
        _ => return None,
    })
}

/// Adds a value to a metadata field, turning repeated fields into lists.
pub fn add_metadata(meta: &mut Meta, key: String, value: MetaValue) {
    match meta.get_mut(&key) {
        Some(MetaValue::MetaList(l)) => l.push(value),
        Some(old) => {
            let first = std::mem::replace(old, MetaValue::MetaBool(false));
            *old = MetaValue::MetaList(vec![first, value]);
        }
        None => {
            meta.insert(key, value);
        }
    }
}

/// Adds a string to a template variable, turning repeated variables into lists.
pub fn add_variable(vars: &mut BTreeMap<String, Value>, key: &str, value: String) {
    let value = Value::String(value);
    match vars.get_mut(key) {
        Some(Value::Array(l)) => l.push(value),
        Some(old) => *old = Value::Array(vec![old.take(), value]),
        None => {
            vars.insert(key.to_string(), value);
        }
    }
}

impl Opts {
    /// The JSON form shown by `pandoc.cli.parse_options` in Lua.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        let mut set = |k: &str, v: Value| {
            m.insert(k.to_string(), v);
        };
        let optional = [
            ("from", &self.from),
            ("to", &self.to),
            ("output-file", &self.output),
            ("data-dir", &self.data_dir),
            ("template", &self.template),
            ("extract-media", &self.extract_media),
            ("pdf-engine", &self.pdf_engine),
            ("reference-doc", &self.reference_doc),
            ("abbreviations", &self.abbreviations),
            ("title-prefix", &self.title_prefix),
            ("epub-cover-image", &self.epub_cover_image),
            ("epub-metadata", &self.epub_metadata),
            ("chunk-template", &self.chunk_template),
            ("csl", &self.csl),
            ("citation-abbreviations", &self.citation_abbreviations),
            ("log-file", &self.log_file),
        ];
        for (k, v) in optional {
            if let Some(v) = v {
                set(k, json!(v));
            }
        }
        if let Some(i) = &self.inputs {
            set("input-files", json!(i));
        }
        if let Some(n) = self.slide_level {
            set("slide-level", json!(n));
        }
        let meta: Map<String, Value> =
            self.metadata.iter().map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap_or_default())).collect();
        set("metadata", Value::Object(meta));
        set("metadata-files", json!(self.metadata_files));
        set("file-scope", json!(self.file_scope));
        set("sandbox", json!(self.sandbox));
        set("standalone", json!(self.standalone));
        set("variables", json!(self.variables));
        set("wrap", json!(name_of(WRAP, &self.wrap)));
        set("ascii", json!(self.ascii));
        set("table-of-contents", json!(self.toc));
        set("toc-depth", json!(self.toc_depth));
        set("list-of-figures", json!(self.lof));
        set("list-of-tables", json!(self.lot));
        set("number-sections", json!(self.number_sections));
        set("number-offset", json!(self.number_offset));
        set("top-level-division", json!(name_of(DIVISIONS, &self.top_level_division)));
        set("resource-path", json!(self.resource_path));
        set("include-in-header", json!(self.include_in_header));
        set("include-before-body", json!(self.include_before_body));
        set("include-after-body", json!(self.include_after_body));
        set("syntax-highlighting", json!(self.syntax_highlighting));
        set("syntax-definitions", json!(self.syntax_definitions));
        set("dpi", json!(self.dpi));
        set("eol", json!(name_of(EOL, &self.eol)));
        set("columns", json!(self.columns));
        set("preserve-tabs", json!(self.preserve_tabs));
        set("tab-stop", json!(self.tab_stop));
        set("pdf-engine-opts", json!(self.pdf_engine_opts));
        set("self-contained", json!(self.self_contained));
        set("embed-resources", json!(self.embed_resources));
        set("link-images", json!(self.link_images));
        set("request-headers", json!(self.request_headers));
        set("no-check-certificate", json!(self.no_check_certificate));
        set("typst-inputs", json!(self.typst_inputs));
        set("indented-code-classes", json!(self.indented_code_classes));
        set("default-image-extension", json!(self.default_image_extension));
        let filters = self.filters.iter().map(|f| match f {
            Filter::Json(p) => json!({"type": "json", "path": p}),
            Filter::Lua(p) => json!({"type": "lua", "path": p}),
            Filter::Citeproc => json!({"type": "citeproc"}),
        });
        set("filters", Value::Array(filters.collect()));
        set("shift-heading-level-by", json!(self.shift_heading_level_by));
        set("track-changes", json!(name_of(TRACK_CHANGES, &self.track_changes)));
        set("strip-comments", json!(self.strip_comments));
        set("reference-links", json!(self.reference_links));
        set("reference-location", json!(name_of(REFERENCE_LOCATIONS, &self.reference_location)));
        set("figure-caption-position", json!(name_of(CAPTION_POSITIONS, &self.figure_caption_position)));
        set("table-caption-position", json!(name_of(CAPTION_POSITIONS, &self.table_caption_position)));
        set("setext-headers", json!(self.setext_headers));
        set("list-tables", json!(self.list_tables));
        set("incremental", json!(self.incremental));
        set("section-divs", json!(self.section_divs));
        set("html-q-tags", json!(self.html_q_tags));
        set("email-obfuscation", json!(name_of(OBFUSCATION, &self.email_obfuscation)));
        set("identifier-prefix", json!(self.identifier_prefix));
        set("css", json!(self.css));
        set("epub-subdirectory", json!(self.epub_subdirectory));
        set("epub-title-page", json!(self.epub_title_page));
        set("epub-fonts", json!(self.epub_fonts));
        set("split-level", json!(self.split_level));
        set(
            "ipynb-output",
            json!(match self.ipynb_output.as_str() {
                "all" => "IpynbOutputAll",
                "none" => "IpynbOutputNone",
                _ => "IpynbOutputBest",
            }),
        );
        set("bibliography", json!(self.bibliography));
        set("cite-method", json!(name_of(CITE_METHODS, &self.cite_method)));
        set(
            "math-method",
            match &self.math_method {
                HtmlMathMethod::Plain => json!("plain"),
                HtmlMathMethod::MathML => json!("mathml"),
                HtmlMathMethod::GladTeX => json!("gladtex"),
                HtmlMathMethod::WebTeX(u) => json!({"method": "webtex", "url": u}),
                HtmlMathMethod::MathJax(u) => json!({"method": "mathjax", "url": u}),
                HtmlMathMethod::KaTeX(u) => json!({"method": "katex", "url": u}),
            },
        );
        set("trace", json!(self.trace));
        set("dump-args", json!(self.dump_args));
        set("ignore-args", json!(self.ignore_args));
        set("verbosity", json!(name_of(VERBOSITY, &self.verbosity)));
        set("fail-if-warnings", json!(self.fail_if_warnings));
        Value::Object(m)
    }
}
