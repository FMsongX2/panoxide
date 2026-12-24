//! The JSON object that describes a conversion.

use crate::opts::*;
use panoxide_ast::MetaValue;
use panoxide_core::normal_path;
use panoxide_data::json::{field, optional, Decoded, Failure, Json, Object};
use std::collections::BTreeMap;

pub struct Params {
    pub text: String,
    pub opts: Opts,
    pub citeproc: bool,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn bool_of(v: &Json) -> Decoded<bool> {
    match v {
        Json::Bool(b) => Ok(*b),
        v => Failure::mismatch("", "Bool", v),
    }
}

fn path(v: &Json) -> Decoded<String> {
    v.to_tag().map(str::to_string)
}

fn paths(v: &Json) -> Decoded<Vec<String>> {
    v.to_list(path)
}

fn texts(v: &Json) -> Decoded<Vec<String>> {
    v.to_list(Json::to_text)
}

/// A value named as on the command line or as in the JSON form of options.
fn choice<T: Copy>(table: &[(&str, &str, T)], what: &str, v: &Json) -> Decoded<T> {
    let known = v.to_tag().ok().and_then(|s| table.iter().find(|t| t.0 == s || t.1 == s));
    known.map_or_else(|| Failure::new(format!("{what} {}", v.encode())), |t| Ok(t.2))
}

/// A value of an enumeration without friendlier names.
fn tagged<'a>(names: &[&str], kind: &str, v: &'a Json) -> Decoded<&'a str> {
    let expected = |m: String| Failure::new(format!("When parsing Text.Pandoc.App.Opt.{kind} expected {m}."));
    match v {
        Json::String(s) if names.contains(&s.as_str()) => Ok(s),
        Json::String(s) => expected(format!("a String with the tag of a constructor but got {s}")),
        v => expected(format!("String but got {}", v.kind())),
    }
}

fn pair(v: &Json) -> Decoded<(String, String)> {
    match v {
        Json::Array(a) if a.len() == 2 => {
            let mut parts = v.to_list(Json::to_text)?.into_iter();
            Ok((parts.next().unwrap_or_default(), parts.next().unwrap_or_default()))
        }
        Json::Array(a) => Failure::new(format!("cannot unpack array of length {} into a tuple of length 2", a.len())),
        v => Failure::mismatch("parsing (a, b) failed, ", "Array", v),
    }
}

/// Filters are accepted but never run.
fn filter(v: &Json) -> Decoded<()> {
    match v {
        Json::String(_) => Ok(()),
        Json::Object(o) => {
            let has = |key: &str, values: &[&str]| matches!(o.get(key), Some(Json::String(s)) if values.is_empty() || values.contains(&s.as_str()));
            match has("type", &["citeproc"]) || (has("type", &["json", "lua"]) && has("path", &[])) {
                true => Ok(()),
                false => Failure::mismatch("parsing Filter failed, ", "String", v),
            }
        }
        v => Failure::mismatch("parsing Filter failed, ", "String", v),
    }
}

fn math_method(v: &Json) -> Option<panoxide_core::HtmlMathMethod> {
    let string = |v: Option<&Json>| v.and_then(|v| v.to_tag().ok().map(str::to_string));
    match v {
        Json::String(name) => crate::opts::math_method(name, None),
        Json::Object(o) => crate::opts::math_method(&string(o.get("method"))?, string(o.get("url"))),
        _ => None,
    }
}

fn meta_value(v: &Json) -> Decoded<MetaValue> {
    const TAGS: [&str; 6] = ["MetaMap", "MetaList", "MetaBool", "MetaString", "MetaInlines", "MetaBlocks"];
    let expected = |m: String| Failure::new(format!("When parsing Text.Pandoc.Definition.MetaValue expected {m}."));
    let Json::Object(o) = v else { return expected(format!("Object but got {}", v.kind())) };
    let tag = field(o, "t", Json::to_text)?;
    if !TAGS.contains(&tag.as_str()) {
        let tags = TAGS.join(", ");
        return expected(format!("an Object with a tag field where the value is one of [{tags}], but got {tag}"));
    }
    if tag == "MetaString" {
        return field(o, "c", Ok)?.to_text().map(MetaValue::MetaString);
    }
    field(o, "c", |_| Ok(()))?;
    serde_json::from_str(&v.encode()).or_else(|e| Failure::new(e.to_string()))
}

/// Applies `$apply` to the values of fields that are present.
macro_rules! fields {
    ($object:expr; $($key:literal $decode:expr => $target:expr;)*) => {
        $(if let Some(v) = optional($object, $key, $decode)? { $target = v; })*
    };
}

impl Params {
    /// Reads the object. Unknown fields are ignored.
    pub fn from_json(v: &Json) -> Decoded<Params> {
        let map = v.to_object("Params")?;
        let opts = options(map)?;
        Ok(Params {
            opts,
            text: field(map, "text", Json::to_text)?,
            files: optional(map, "files", files)?.unwrap_or_default(),
            citeproc: optional(map, "citeproc", bool_of)?.unwrap_or(false),
        })
    }
}

/// Decodes base64 like the `decodeLenient` of base64-bytestring: other
/// characters are skipped, as is padding where it cannot be.
pub fn decode_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut group, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' if n >= 2 => break,
            _ => continue,
        };
        group = group << 6 | u32::from(v);
        n += 1;
        if n == 4 {
            out.extend(&group.to_be_bytes()[1..]);
            (group, n) = (0, 0);
        }
    }
    match n {
        2 => out.push((group >> 4) as u8),
        3 => out.extend(&((group >> 2) as u16).to_be_bytes()),
        _ => {}
    }
    out
}

/// Contents are base64, in which characters outside of the alphabet do not count.
fn files(v: &Json) -> Decoded<BTreeMap<String, Vec<u8>>> {
    let map = v.to_object("Map")?;
    map.keys()
        .map(|name| {
            field(map, name, |v| match v {
                Json::String(s) => Ok((normal_path(name), decode_base64(s))),
                v => Failure::mismatch("parsing Blob failed, ", "String", v),
            })
        })
        .collect()
}

/// The fields in the order in which pandoc checks them. Those without an
/// effect on the server are only checked.
fn options(map: &Object) -> Decoded<Opts> {
    let mut o = Opts::default();
    let some_path = |v: &Json| path(v).map(Some);
    let some_text = |v: &Json| v.to_text().map(Some);
    let location = |v: &Json| choice(REFERENCE_LOCATIONS, "Unknown reference location", v);
    let caption = |v: &Json| choice(CAPTION_POSITIONS, "Unknown caption position", v);
    let pairs = |v: &Json| v.to_list(pair);
    let verbosity = |v: &Json| choice(VERBOSITY, "", v).or_else(|_| Failure::new("mzero"));
    let line_ending = |v: &Json| {
        let name = tagged(&["crlf", "lf", "native"], "LineEnding", v)?;
        Ok(EOL.iter().find(|e| e.0 == name).map_or(panoxide_core::Eol::Native, |e| e.2))
    };
    let ipynb_output = |v: &Json| {
        let tag = tagged(&["IpynbOutputAll", "IpynbOutputNone", "IpynbOutputBest"], "IpynbOutput", v)?;
        Ok(tag["IpynbOutput".len()..].to_lowercase())
    };
    let variables = |v: &Json| match v {
        Json::Object(_) => Ok(serde_json::from_str(&v.encode()).unwrap_or_default()),
        _ => Failure::new("Expecting MapVal"),
    };
    let metadata = |v: &Json| {
        let map = v.to_object("Map ~Text")?;
        map.keys().map(|k| Ok((k.clone(), field(map, k, meta_value)?))).collect()
    };
    fields! { map;
        "tab-stop" Json::to_int => o.tab_stop;
        "preserve-tabs" bool_of => o.preserve_tabs;
        "standalone" bool_of => o.standalone;
        "from" some_text => o.from;
        "to" some_text => o.to;
        "table-of-contents" bool_of => o.toc;
        "list-of-figures" bool_of => o.lof;
        "list-of-tables" bool_of => o.lot;
        "shift-heading-level-by" Json::to_int => o.shift_heading_level_by;
        "template" some_path => o.template;
        "variables" variables => o.variables;
        "metadata" metadata => o.metadata;
        "metadata-files" paths => o.metadata_files;
        "output-file" some_path => o.output;
        "input-files" |v| paths(v).map(Some) => o.inputs;
        "number-sections" bool_of => o.number_sections;
        "number-offset" |v: &Json| v.to_list(Json::to_int) => o.number_offset;
        "section-divs" bool_of => o.section_divs;
        "incremental" bool_of => o.incremental;
        "self-contained" bool_of => o.self_contained;
        "embed-resources" bool_of => o.embed_resources;
        "link-images" bool_of => o.link_images;
        "html-q-tags" bool_of => o.html_q_tags;
        "syntax-definitions" paths => o.syntax_definitions;
        "syntax-highlighting" Json::to_text => o.syntax_highlighting;
        "top-level-division" |v| choice(DIVISIONS, "Unknown top level division", v) => o.top_level_division;
    }
    for key in ["html-math-method", "math-method"] {
        if let Some(m) = map.get(key).and_then(math_method) {
            o.math_method = m;
        }
    }
    fields! { map;
        "abbreviations" some_path => o.abbreviations;
        "reference-doc" some_path => o.reference_doc;
        "chunk-template" some_text => o.chunk_template;
        "epub-subdirectory" path => o.epub_subdirectory;
        "epub-metadata" some_path => o.epub_metadata;
        "epub-fonts" paths => o.epub_fonts;
        "epub-cover-image" some_path => o.epub_cover_image;
        "epub-title-page" bool_of => o.epub_title_page;
        "toc-depth" Json::to_int => o.toc_depth;
        "dump-args" bool_of => o.dump_args;
        "ignore-args" bool_of => o.ignore_args;
        "verbosity" verbosity => o.verbosity;
        "trace" bool_of => o.trace;
        "log-file" some_path => o.log_file;
        "fail-if-warnings" bool_of => o.fail_if_warnings;
        "reference-links" bool_of => o.reference_links;
        "reference-location" location => o.reference_location;
        "figure-caption-position" caption => o.figure_caption_position;
        "table-caption-position" caption => o.table_caption_position;
        "dpi" Json::to_int => o.dpi;
        "wrap" |v| choice(WRAP, "Unknown wrap method", v) => o.wrap;
        "columns" Json::to_int => o.columns;
    }
    optional(map, "filters", |v| v.to_list(filter))?;
    fields! { map;
        "email-obfuscation" |v| choice(OBFUSCATION, "Unknown obfuscation method", v) => o.email_obfuscation;
        "identifier-prefix" Json::to_text => o.identifier_prefix;
        "indented-code-classes" texts => o.indented_code_classes;
        "data-dir" some_path => o.data_dir;
        "cite-method" |v| choice(CITE_METHODS, "Unknown citation method:", v) => o.cite_method;
        "pdf-engine" some_path => o.pdf_engine;
        "pdf-engine-opts" paths => o.pdf_engine_opts;
        "slide-level" |v: &Json| v.to_int().map(Some) => o.slide_level;
        "setext-headers" bool_of => o.setext_headers;
        "list-tables" bool_of => o.list_tables;
        "ascii" bool_of => o.ascii;
        "default-image-extension" Json::to_text => o.default_image_extension;
        "extract-media" some_path => o.extract_media;
        "track-changes" |v| choice(TRACK_CHANGES, "Unknown track changes method", v) => o.track_changes;
        "file-scope" bool_of => o.file_scope;
        "title-prefix" some_text => o.title_prefix;
        "css" paths => o.css;
        "ipynb-output" ipynb_output => o.ipynb_output;
        "include-before-body" paths => o.include_before_body;
        "include-after-body" paths => o.include_after_body;
        "include-in-header" paths => o.include_in_header;
        "resource-path" paths => o.resource_path;
        "request-headers" pairs => o.request_headers;
        "no-check-certificate" bool_of => o.no_check_certificate;
        "eol" line_ending => o.eol;
        "strip-comments" bool_of => o.strip_comments;
        "csl" some_path => o.csl;
        "bibliography" paths => o.bibliography;
        "citation-abbreviations" some_path => o.citation_abbreviations;
        "sandbox" bool_of => o.sandbox;
        "typst-inputs" pairs => o.typst_inputs;
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoxide_data::json::parse;

    fn read(s: &str) -> Result<Params, String> {
        Params::from_json(&parse(s).unwrap().0).map_err(|e| e.describe())
    }

    #[test]
    fn fields_and_defaults() {
        let p = read(r#"{"text":"a","wrap":"none","to":null,"foo":1,"files":{"./a/../b":"aG k="}}"#).unwrap();
        assert_eq!((p.opts.wrap, p.opts.to, p.citeproc), (panoxide_core::WrapOption::None, None, false));
        assert_eq!(p.files["b"], b"hi");
        assert_eq!(
            ["Y", "YWI", "=YWJj=YWJj", "YWI=YWJj", "Y-_W"].map(decode_base64),
            [&b""[..], b"ab", b"abcabc", b"ab", b"a"]
        );
    }

    #[test]
    fn errors_name_the_field() {
        let e = |s| read(s).err().unwrap();
        assert_eq!(e("{}"), "Error in $: key \"text\" not found");
        assert_eq!(
            e(r#"{"tab-stop":"x"}"#),
            "Error in $['tab-stop']: parsing Int failed, expected Number, but encountered String"
        );
        assert_eq!(e(r#"{"wrap":"x"}"#), "Error in $.wrap: Unknown wrap method \"x\"");
    }
}
