//! Defaults files (`--defaults`): options in YAML or JSON form.

use crate::opts::*;
use panoxide_ast::{Meta, MetaValue};
use panoxide_core::yaml::{self, Yaml};
use panoxide_core::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The user data directory: `--data-dir` or the platform's default location.
pub fn data_dir(o: &Opts) -> Option<PathBuf> {
    if let Some(d) = &o.data_dir {
        return Some(d.into());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from);
    let new = xdg.or_else(|| Some(home.as_ref()?.join(".local/share"))).map(|d| d.join("pandoc"));
    match (new, home.map(|h| h.join(".pandoc"))) {
        (Some(new), Some(old)) if !new.is_dir() && old.is_dir() => Some(old),
        (new, _) => new,
    }
}

/// The file `name` in a folder of the user data directory. Names cannot point outside of it.
pub fn in_data_dir(data_dir: Option<&Path>, folder: &str, name: &str) -> Option<PathBuf> {
    let inside = !name.split('/').any(|c| c == "..");
    data_dir.filter(|_| inside).map(|d| d.join(folder).join(name)).filter(|f| f.is_file())
}

/// Finds a defaults file: as named, with the extension `.yaml`, or in the user data directory.
fn find(name: &str, o: &Opts) -> PathBuf {
    let with_extension = |p: PathBuf| if p.extension().is_none() { p.with_extension("yaml") } else { p };
    let path = PathBuf::from(name);
    let candidates = [
        Some(path.clone()),
        Some(with_extension(path.clone())),
        in_data_dir(data_dir(o).as_deref(), "defaults", &with_extension(name.into()).to_string_lossy()),
    ];
    candidates.into_iter().flatten().find(|p| p.is_file()).unwrap_or(path)
}

pub fn apply_defaults_file(o: &mut Opts, name: &str, env: &mut Env) -> Result<()> {
    let path = find(name, o);
    load(o, &path, &mut Vec::new(), env)
}

/// Applies a defaults file and, before it, the files it inherits from.
fn load(o: &mut Opts, path: &Path, parents: &mut Vec<PathBuf>, env: &mut Env) -> Result<()> {
    let shown = path.to_string_lossy().into_owned();
    let text = crate::input::read_text(&shown)?;
    let identity = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if parents.contains(&identity) {
        return Err(Error::Other(63, format!("Error: Circular defaults file reference in '{shown}'")));
    }
    let error = |m: String| Error::Parse(format!("Error parsing {shown}:\n{m}"));
    let parsed = yaml::parse(&text).map_err(|e| error(e.to_string()))?;
    let aeson = |(place, m): Failure| error(format!("Aeson exception:\nError in ${place}: {m}"));
    let Yaml::Map(mut fields) = parsed.value else {
        return Err(aeson((String::new(), "Expected a mapping".into())));
    };
    // Settings take effect in alphabetical order.
    fields.sort_by(|a, b| a.0.cmp(&b.0));

    if let Some((_, v)) = fields.iter().find(|f| f.0 == "data-dir") {
        o.data_dir = Some(text_of(v).map_err(aeson)?);
    }
    let mut paths = Interpolation { dir: identity.parent().map(Path::to_path_buf).unwrap_or_default(), user: None };
    if let Some(d) = &mut o.data_dir {
        *d = paths.expand(d, env);
    }
    paths.user = data_dir(o);
    if let Some((_, v)) = fields.iter().find(|f| f.0 == "defaults") {
        parents.push(identity);
        for name in text_or_list(v).map_err(aeson)? {
            let parent = find(&paths.expand(&name, env), o);
            load(o, &parent, parents, env)?;
        }
        parents.pop();
    }
    for (k, v) in &fields {
        set(o, k, v, &paths, env).map_err(aeson)?;
    }
    Ok(())
}

/// Resolution of `${VAR}` in file paths.
struct Interpolation {
    /// `${.}`
    dir: PathBuf,
    /// `${USERDATA}`
    user: Option<PathBuf>,
}

impl Interpolation {
    fn expand(&self, s: &str, env: &mut Env) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(i) = rest.find("${") {
            let Some(n) = rest[i..].find('}') else { break };
            out.push_str(&rest[..i]);
            match &rest[i + 2..i + n] {
                "." => out.push_str(&self.dir.to_string_lossy()),
                "USERDATA" => out.push_str(&self.user.as_deref().unwrap_or(Path::new("")).to_string_lossy()),
                name => match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => env.warn(format!("Undefined environment variable {name} in defaults file.")),
                },
            }
            rest = &rest[i + n + 1..];
        }
        out + rest
    }
}

/// Position of a wrong value below the field, and a message.
type Failure = (String, String);
type Field<T> = std::result::Result<T, Failure>;

fn fail<T>(m: impl Into<String>) -> Field<T> {
    Err((String::new(), m.into()))
}

fn kind(v: &Yaml) -> &'static str {
    match v {
        Yaml::Null => "Null",
        Yaml::Bool(_) => "Boolean",
        Yaml::Num(_) => "Number",
        Yaml::Str(_) => "String",
        Yaml::Seq(_) => "Array",
        Yaml::Map(_) => "Object",
    }
}

fn text_of(v: &Yaml) -> Field<String> {
    match v {
        Yaml::Str(s) => Ok(s.clone()),
        v => fail(format!("parsing Text failed, expected String, but encountered {}", kind(v))),
    }
}

fn optional_text(v: &Yaml) -> Field<Option<String>> {
    if *v == Yaml::Null { Ok(None) } else { text_of(v).map(Some) }
}

fn bool_of(v: &Yaml) -> Field<bool> {
    match v {
        Yaml::Bool(b) => Ok(*b),
        v => fail(format!("expected Bool, but encountered {}", kind(v))),
    }
}

fn int_of(v: &Yaml) -> Field<i64> {
    match v {
        Yaml::Num(n) => n.parse().or_else(|_| {
            fail(format!("parsing Int failed, value is either floating or will cause over or underflow {n}"))
        }),
        v => fail(format!("parsing Int failed, expected Number, but encountered {}", kind(v))),
    }
}

fn list_of<T>(v: &Yaml, item: impl Fn(&Yaml) -> Field<T>) -> Field<Vec<T>> {
    match v {
        Yaml::Seq(l) => {
            l.iter().enumerate().map(|(i, x)| item(x).map_err(|(p, m)| (format!("[{i}]{p}"), m))).collect()
        }
        v => fail(format!("parsing [] failed, expected Array, but encountered {}", kind(v))),
    }
}

/// A list of strings or a single string.
fn text_or_list(v: &Yaml) -> Field<Vec<String>> {
    list_of(v, text_of).or_else(|_| text_of(v).map(|s| vec![s]))
}

/// Compact JSON of a value, as quoted in error messages.
fn show(v: &Yaml) -> String {
    match v {
        Yaml::Num(n) => n.clone(),
        v => to_json(v).to_string(),
    }
}

/// JSON with numbers as strings, the form of template variables.
fn to_json(v: &Yaml) -> Value {
    match v {
        Yaml::Null => Value::Null,
        Yaml::Bool(b) => Value::Bool(*b),
        Yaml::Num(s) | Yaml::Str(s) => Value::String(s.clone()),
        Yaml::Seq(l) => Value::Array(l.iter().map(to_json).collect()),
        Yaml::Map(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), to_json(v))).collect()),
    }
}

/// Metadata in defaults files is literal text.
fn to_meta(v: &Yaml) -> MetaValue {
    match v {
        Yaml::Null => MetaValue::MetaString(String::new()),
        Yaml::Bool(b) => MetaValue::MetaBool(*b),
        Yaml::Num(s) | Yaml::Str(s) => MetaValue::MetaString(s.clone()),
        Yaml::Seq(l) => MetaValue::MetaList(l.iter().map(to_meta).collect()),
        Yaml::Map(m) => MetaValue::MetaMap(m.iter().map(|(k, v)| (k.clone(), to_meta(v))).collect::<Meta>()),
    }
}

/// Looks up a named value by its short or long name.
fn choice<T: Copy>(table: &[(&str, &str, T)], v: &Yaml, what: &str) -> Field<T> {
    let found = match v {
        Yaml::Str(s) => table.iter().find(|t| t.0 == s || t.1 == s).map(|t| t.2),
        _ => None,
    };
    found.map_or_else(|| fail(format!("Unknown {what} {}", show(v))), Ok)
}

/// Values given by the name of a constructor.
fn tagged<T: Copy>(table: &[(&str, T)], v: &Yaml, what: &str) -> Field<T> {
    let expected = format!("When parsing Text.Pandoc.App.Opt.{what} expected a String with the tag of a constructor but got");
    match v {
        Yaml::Str(s) => {
            table.iter().find(|t| t.0 == s).map_or_else(|| fail(format!("{expected} {s}.")), |t| Ok(t.1))
        }
        v => fail(format!("{expected} {}.", kind(v))),
    }
}

fn filter(v: &Yaml, paths: &Interpolation, env: &mut Env) -> Field<Filter> {
    let mut path = |s: &str| paths.expand(s, env);
    let of = |k| match v.get(k) {
        Some(Yaml::Str(s)) => Some(s.as_str()),
        _ => None,
    };
    Ok(match (v, of("type"), of("path")) {
        (Yaml::Str(s), ..) => Filter::from_path(&path(s)),
        (_, Some("citeproc"), _) => Filter::Citeproc,
        (_, Some("lua"), Some(p)) => Filter::Lua(path(p)),
        (_, Some("json"), Some(p)) => Filter::Json(path(p)),
        _ => return fail(format!("parsing Filter failed, expected String, but encountered {}", kind(v))),
    })
}

fn set(o: &mut Opts, key: &str, v: &Yaml, paths: &Interpolation, env: &mut Env) -> Field<()> {
    let mut path = |s: String| paths.expand(&s, env);
    match key {
        "data-dir" | "defaults" => {}
        "from" | "reader" => o.from = optional_text(v)?,
        "to" | "writer" => o.to = optional_text(v)?,
        "output-file" => o.output = optional_text(v)?.map(path),
        "input-file" if *v == Yaml::Null => {}
        "input-files" if *v == Yaml::Null => {}
        "input-file" => o.inputs.get_or_insert_with(Vec::new).extend(text_or_list(v)?.into_iter().map(path)),
        "input-files" => o.inputs.get_or_insert_with(Vec::new).extend(list_of(v, text_of)?.into_iter().map(path)),
        "metadata" => {
            if let Yaml::Map(m) = v {
                o.metadata.extend(m.iter().map(|(k, v)| (k.clone(), to_meta(v))));
            }
        }
        "metadata-file" => o.metadata_files.extend(text_or_list(v)?.into_iter().map(path)),
        "metadata-files" => o.metadata_files.extend(list_of(v, text_of)?.into_iter().map(path)),
        "variables" => match v {
            Yaml::Map(m) => o.variables.extend(m.iter().map(|(k, v)| (k.clone(), to_json(v)))),
            Yaml::Null => {}
            _ => return fail("Expecting MapVal"),
        },
        "template" => {
            o.template = optional_text(v)?.map(path);
            o.standalone |= o.template.is_some();
        }
        "standalone" => o.standalone = bool_of(v)?,
        "file-scope" => o.file_scope = bool_of(v)?,
        "sandbox" => o.sandbox = bool_of(v)?,
        "ascii" => o.ascii = bool_of(v)?,
        "table-of-contents" | "toc" => o.toc = bool_of(v)?,
        "toc-depth" => o.toc_depth = int_of(v)?,
        "list-of-figures" | "lof" => o.lof = bool_of(v)?,
        "list-of-tables" | "lot" => o.lot = bool_of(v)?,
        "number-sections" => o.number_sections = bool_of(v)?,
        "number-offset" => o.number_offset = list_of(v, int_of)?,
        "top-level-division" => o.top_level_division = choice(DIVISIONS, v, "top level division")?,
        "wrap" => o.wrap = choice(WRAP, v, "wrap method")?,
        "extract-media" => o.extract_media = optional_text(v)?.map(path),
        "resource-path" => {
            let mut p: Vec<String> = list_of(v, text_of)?.into_iter().map(path).collect();
            p.append(&mut o.resource_path);
            o.resource_path = p;
        }
        "include-in-header" | "include-before-body" | "include-after-body" => {
            let files = text_or_list(v)?.into_iter().map(path);
            match key {
                "include-in-header" => &mut o.include_in_header,
                "include-before-body" => &mut o.include_before_body,
                _ => &mut o.include_after_body,
            }
            .extend(files);
            o.standalone = true;
        }
        "syntax-highlighting" | "highlight-style" => o.syntax_highlighting = path(text_of(v)?),
        "listings" => {
            if bool_of(v)? {
                o.syntax_highlighting = "idiomatic".into();
            }
        }
        "syntax-definition" => o.syntax_definitions.extend(text_or_list(v)?.into_iter().map(path)),
        "syntax-definitions" => o.syntax_definitions.extend(list_of(v, text_of)?.into_iter().map(path)),
        "dpi" => o.dpi = int_of(v)?,
        "eol" => {
            let names = [("lf", Eol::Lf), ("crlf", Eol::Crlf), ("native", Eol::Native)];
            o.eol = tagged(&names, v, "LineEnding")?;
        }
        "columns" => o.columns = int_of(v)?,
        "preserve-tabs" => o.preserve_tabs = bool_of(v)?,
        "tab-stop" => o.tab_stop = int_of(v)?,
        "pdf-engine" => o.pdf_engine = optional_text(v)?.map(path),
        "pdf-engine-opt" => o.pdf_engine_opts.extend(text_or_list(v)?),
        "pdf-engine-opts" => o.pdf_engine_opts.extend(list_of(v, text_of)?),
        "reference-doc" => o.reference_doc = optional_text(v)?.map(path),
        "self-contained" => {
            o.self_contained = bool_of(v)?;
            o.standalone |= o.self_contained;
        }
        "embed-resources" => o.embed_resources = bool_of(v)?,
        "link-images" => o.link_images = bool_of(v)?,
        "request-headers" => {
            o.request_headers = list_of(v, |x| {
                let l = list_of(x, text_of)?;
                match <[String; 2]>::try_from(l) {
                    Ok([a, b]) => Ok((a, b)),
                    Err(l) => fail(format!("cannot unpack array of length {} into a tuple of length 2", l.len())),
                }
            })?
        }
        "no-check-certificate" => o.no_check_certificate = bool_of(v)?,
        "abbreviations" => o.abbreviations = optional_text(v)?.map(path),
        "indented-code-classes" => o.indented_code_classes = list_of(v, text_of)?,
        "default-image-extension" => o.default_image_extension = text_of(v)?,
        "filters" => {
            let Yaml::Seq(l) = v else {
                return fail(format!("parsing [] failed, expected Array, but encountered {}", kind(v)));
            };
            for (i, x) in l.iter().enumerate() {
                o.filters.push(filter(x, paths, env).map_err(|(p, m)| (format!("[{i}]{p}"), m))?);
            }
        }
        "citeproc" => {
            if bool_of(v)? {
                o.filters.push(Filter::Citeproc);
            }
        }
        "shift-heading-level-by" => o.shift_heading_level_by = int_of(v)?,
        "track-changes" => o.track_changes = choice(TRACK_CHANGES, v, "track changes method")?,
        "strip-comments" => o.strip_comments = bool_of(v)?,
        "reference-links" => o.reference_links = bool_of(v)?,
        "reference-location" => o.reference_location = choice(REFERENCE_LOCATIONS, v, "reference location")?,
        "figure-caption-position" => o.figure_caption_position = choice(CAPTION_POSITIONS, v, "caption position")?,
        "table-caption-position" => o.table_caption_position = choice(CAPTION_POSITIONS, v, "caption position")?,
        "markdown-headings" => o.setext_headers = optional_text(v)?.as_deref() == Some("setext"),
        "setext-headers" => o.setext_headers = bool_of(v)?,
        "list-tables" => o.list_tables = bool_of(v)?,
        "incremental" => o.incremental = bool_of(v)?,
        "slide-level" => o.slide_level = if *v == Yaml::Null { None } else { Some(int_of(v)?) },
        "section-divs" => o.section_divs = bool_of(v)?,
        "html-q-tags" => o.html_q_tags = bool_of(v)?,
        "email-obfuscation" => o.email_obfuscation = choice(OBFUSCATION, v, "obfuscation method")?,
        "identifier-prefix" => o.identifier_prefix = text_of(v)?,
        "title-prefix" => {
            o.title_prefix = optional_text(v)?;
            o.standalone = true;
        }
        "css" => o.css.extend(text_or_list(v)?.into_iter().map(path)),
        "epub-subdirectory" => o.epub_subdirectory = text_of(v)?,
        "epub-cover-image" => o.epub_cover_image = optional_text(v)?.map(path),
        "epub-title-page" => o.epub_title_page = bool_of(v)?,
        "epub-metadata" => o.epub_metadata = optional_text(v)?.map(path),
        "epub-fonts" => o.epub_fonts.extend(list_of(v, text_of)?.into_iter().map(path)),
        "split-level" | "epub-chapter-level" => o.split_level = int_of(v)?,
        "chunk-template" => o.chunk_template = Some(text_of(v)?),
        "ipynb-output" => {
            let names = [("all", "all"), ("none", "none"), ("best", "best")];
            o.ipynb_output = tagged(&names, v, "IpynbOutput")?.into();
        }
        "bibliography" => o.bibliography.extend(text_or_list(v)?.into_iter().map(path)),
        "csl" => o.csl = optional_text(v)?.map(path),
        "citation-abbreviations" => o.citation_abbreviations = optional_text(v)?.map(path),
        "cite-method" => o.cite_method = choice(CITE_METHODS, v, "citation method:")?,
        "math-method" | "html-math-method" => {
            let (name, url) = match v {
                Yaml::Str(s) => (Some(s.as_str()), None),
                v => match (v.get("method"), v.get("url")) {
                    (Some(Yaml::Str(m)), Some(Yaml::Str(u))) => (Some(m.as_str()), Some(u.clone())),
                    (Some(Yaml::Str(m)), _) => (Some(m.as_str()), None),
                    _ => (None, None),
                },
            };
            o.math_method = match name.and_then(|n| math_method(n, url)) {
                Some(m) => m,
                None => return fail(format!("Unknown HTML math method {}", show(v))),
            };
        }
        "trace" => o.trace = bool_of(v)?,
        "dump-args" => o.dump_args = bool_of(v)?,
        "ignore-args" => o.ignore_args = bool_of(v)?,
        "verbosity" => o.verbosity = choice(VERBOSITY, v, "").or_else(|_| fail("mzero"))?,
        "fail-if-warnings" => o.fail_if_warnings = bool_of(v)?,
        "log-file" => o.log_file = optional_text(v)?.map(path),
        _ => return fail(format!("Unknown option {:?}", key)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_files_apply_first_and_lists_combine() {
        let dir = std::env::temp_dir().join(format!("panoxide-defaults-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("p.yaml"), "css: a\nto: html\nfilters: [p]\ntoc-depth: 2\n").unwrap();
        let child = "defaults: ${.}/p.yaml\ncss: ${.}/b\nto: rst\nciteproc: true\nfilters: [c.lua]\nmetadata: {n: 1}\n";
        std::fs::write(dir.join("c.yaml"), child).unwrap();
        let mut o = Opts::default();
        apply_defaults_file(&mut o, &dir.join("c").to_string_lossy(), &mut Env::default()).unwrap();
        let real = dir.canonicalize().unwrap();
        assert_eq!(o.css, ["a".to_string(), format!("{}/b", real.display())]);
        assert_eq!((o.to.as_deref(), o.toc_depth), (Some("rst"), 2));
        assert_eq!(o.filters, [Filter::Json("p".into()), Filter::Citeproc, Filter::Lua("c.lua".into())]);
        assert_eq!(o.metadata.get("n"), Some(&MetaValue::MetaString("1".into())));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
