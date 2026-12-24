//! The conversion pipeline: options, reader, metadata, filters, transformations, writer, output.

use crate::defaults::in_data_dir;
use crate::input::{self, io_error};
use crate::log::{self, Printer};
use crate::opts::*;
use crate::{embed, filters, formats, http, media, pdf, registry, syntax, transform};
use panoxide_ast::{Meta, MetaValue, Pandoc};
use panoxide_core::ext::{self, parse_format_spec, FormatSpec};
use panoxide_core::*;
use panoxide_lua::CustomFormat;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

/// Input formats read as bytes rather than text.
pub const BINARY_READERS: &[&str] = &["docx", "odt", "epub", "pptx", "xlsx"];
/// Output formats that produce bytes.
const BINARY_WRITERS: &[&str] = &["docx", "odt", "epub", "epub2", "epub3", "pptx", "chunkedhtml", "pdf"];
/// Formats whose output is an HTML page.
pub const HTML_FORMATS: &[&str] = &["html", "html4", "html5", "s5", "slidy", "slideous", "dzslides", "revealjs"];

/// Abbreviations after which a period does not end a sentence.
const ABBREVIATIONS: &str = "Apr. Aug. Bros. Capt. Co. Corp. Dec. Dr. Feb. Fr. Gen. Gov. Hon. Inc. Jan. Jr. Jul. \
    Jun. Ltd. M.A. M.D. Mar. Mr. Mrs. Ms. No. Nov. Oct. Ph.D. Pres. Prof. Rep. Rev. Sen. Sep. Sept. Sgt. Sr. St. \
    aet. aetat. al. bk. c. cf. ch. chap. chs. col. cp. d. e.g. ed. eds. esp. f. fasc. ff. fig. fl. fol. fols. i.e. \
    ill. incl. n. n.b. nn. p. pp. pt. q.v. s.v. s.vv. saec. sec. univ. viz. vol. vs.";

/// The default abbreviations as a data file.
pub fn abbreviations_file() -> String {
    let mut words: Vec<&str> = ABBREVIATIONS.split_whitespace().collect();
    words.sort_by_key(|w| w.to_lowercase());
    words.iter().map(|a| format!("{a}\n")).collect()
}

/// A built-in format or a Lua script.
pub enum Format {
    Known(FormatSpec),
    Custom(CustomFormat, String),
}

impl Format {
    /// A built-in format, possibly with extensions.
    pub fn known(spec: &str, reading: bool) -> Result<Format> {
        parse_format_spec(spec, reading).map(Format::Known)
    }

    fn load(spec: &str, reading: bool, env: &mut Env) -> Result<Format> {
        let is_script =
            spec.find(".lua").is_some_and(|i| spec[i + 4..].is_empty() || spec[i + 4..].starts_with(['+', '-']));
        if !is_script {
            return Format::known(spec, reading);
        }
        let data_dir = env.data_dir.clone();
        let resolve = |p: &str| match in_data_dir(data_dir.as_deref(), "custom", p) {
            Some(f) if !Path::new(p).exists() => f.to_string_lossy().into_owned(),
            _ => p.to_string(),
        };
        let custom = CustomFormat::load(spec, resolve, env).map_err(lua_error)?;
        let name = spec[..spec.find(".lua").map_or(spec.len(), |i| i + 4)].to_string();
        Ok(Format::Custom(custom, name))
    }

    pub fn name(&self) -> &str {
        match self {
            Format::Known(s) => &s.name,
            Format::Custom(_, name) => name,
        }
    }

    fn extensions(&self) -> Extensions {
        match self {
            Format::Known(s) => s.extensions,
            Format::Custom(..) => Extensions::empty(),
        }
    }
}

fn lua_error(e: Error) -> Error {
    match e {
        Error::Lua(m) => Error::Lua(format!("Error running Lua:\n{m}")),
        e => e,
    }
}

pub fn run(o: Opts) -> Result<()> {
    let mut env = Env {
        input_files: o.inputs.clone().unwrap_or_else(|| vec!["-".into()]),
        output_file: o.output.clone(),
        resource_path: o.resource_path.iter().map(PathBuf::from).collect(),
        data_dir: crate::defaults::data_dir(&o),
        verbosity: o.verbosity,
        trace: o.trace,
        request_headers: o.request_headers.clone(),
        no_check_certificate: o.no_check_certificate,
        http: Some(http::get),
        lang: o.metadata.get("lang").map(|v| match v {
            MetaValue::MetaList(l) => l.last().map(panoxide_core::util::stringify_meta).unwrap_or_default(),
            v => panoxide_core::util::stringify_meta(v),
        }),
        ..Default::default()
    };
    let mut printer = Printer::default();
    let result = convert(&o, &mut env, &mut printer);
    syntax::warn_missing(&mut env);
    printer.flush(&env);
    if let Some(f) = &o.log_file {
        std::fs::write(f, log::to_json(&env)).map_err(|e| io_error(f, &e))?;
    }
    let (format, out) = result?;
    if o.fail_if_warnings && !env.warnings.is_empty() {
        return Err(Error::Other(3, "Failing because there were warnings.".into()));
    }
    match &o.output {
        // Without an extension, the name is that of a directory.
        Some(dir)
            if format == "chunkedhtml" && dir != "-" && formats::extension(dir.trim_end_matches('/')).is_empty() =>
        {
            unpack(dir, &out)
        }
        path => write_output(path.as_deref(), &out),
    }
}

/// Creates a directory with the files of a zip archive.
fn unpack(dir: &str, zip: &[u8]) -> Result<()> {
    if let Some(parent) = Path::new(dir).parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::create_dir(dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::Io(format!("{dir}: createDirectory: already exists (File exists)")),
        _ => io_error(dir, &e),
    })?;
    let archive = panoxide_core::archive::Archive::open(zip).map_err(Error::Io)?;
    for name in archive.names().filter(|n| !n.ends_with('/')) {
        let path = Path::new(dir).join(name);
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, archive.read(name).unwrap_or_default())?;
    }
    Ok(())
}

/// Returns the output format and the output.
fn convert(o: &Opts, env: &mut Env, printer: &mut Printer) -> Result<(String, Vec<u8>)> {
    let inputs = o.inputs.clone().unwrap_or_else(|| vec!["-".into()]);
    let from = match &o.from {
        Some(f) => f.clone(),
        None => deduce(&inputs, "markdown", env),
    };
    let to = match (&o.to, o.output.as_deref()) {
        (Some(t), _) => t.clone(),
        (None, None | Some("-")) => "html".into(),
        (None, Some(f)) => deduce(&[f.to_string()], "html", env),
    };
    // PDF is produced from an intermediate format that depends on the engine.
    let pdf = pdf::target(o, &to)?;
    let to = pdf.as_ref().map_or(to, |p| p.format.clone());
    let standalone;
    let o = if pdf.is_some() && !o.standalone {
        standalone = Opts { standalone: true, ..o.clone() };
        &standalone
    } else {
        o
    };
    let reader = Format::load(&from, true, env)?;
    let writer = Format::load(&to, false, env)?;
    check_functions(&reader, &writer)?;
    if o.output.is_none() && BINARY_WRITERS.contains(&to.as_str()) && std::io::stdout().is_terminal() {
        return Err(Error::Other(
            4,
            format!(
                "Cannot write {to} output to terminal.\n\
                 Specify an output file using the -o option, or use '-o -' to force output to stdout."
            ),
        ));
    }

    let mut ropts = reader_options(o, &reader, env)?;
    // These are always complete documents.
    ropts.standalone |= pdf.is_some() || BINARY_WRITERS.contains(&writer.name());
    // The table of contents links to the headings.
    if o.toc && !matches!(reader.name(), "commonmark" | "commonmark_x" | "gfm") {
        ropts.extensions.enable(ext::AUTO_IDENTIFIERS);
    }
    let mut wopts = writer_options(o, &writer, &inputs, env)?;
    if let Some(p) = &pdf {
        wopts.variables.insert("pdf-engine".into(), Value::String(p.engine.clone()));
    }
    if let Some(d) = &env.data_dir {
        panoxide_highlight::set_syntax_directory(&d.join("syntax"));
    }
    for f in &o.syntax_definitions {
        if let Err(e) = std::fs::File::open(f) {
            return Err(crate::info::open_error(f, &e));
        }
        panoxide_highlight::add_syntax_definition(Path::new(f)).map_err(Error::Parse)?;
    }
    if o.sandbox {
        restrict(o, &inputs, &wopts, env)?;
    }

    let mut doc = read(&reader, &inputs, o.file_scope, &ropts, env)?;
    printer.flush(env);
    drop_comments(&ropts, &mut doc);
    add_metadata(o, &reader, &ropts, &mut doc, env)?;
    printer.flush(env);

    doc = filters::run(&o.filters, writer.name(), &ropts, &wopts, doc, env, printer)?;
    transform(o, &ropts, writer.name(), &mut doc);
    if let Some(dir) = o.extract_media.as_ref().filter(|_| !o.sandbox) {
        doc = media::extract(doc, dir, env)?;
        printer.flush(env);
    }

    if let Some(p) = &pdf {
        return Ok(("pdf".into(), p.produce(doc, &wopts, o, env, printer)?));
    }
    let out = match &writer {
        Format::Custom(c, _) => c.write(&doc, &wopts, env).map_err(lua_error)?,
        writer => known_writer(writer)?(&doc, &wopts, env)?,
    };
    printer.flush(env);
    let bytes = match out {
        Output::Bytes(b) => b,
        Output::Text(mut s) => {
            if (o.embed_resources || o.self_contained) && HTML_FORMATS.contains(&writer.name()) {
                s = embed::make_self_contained(&s, env)?;
            }
            // A bibliography without entries is an empty file.
            let no_entries = s.is_empty() && matches!(writer.name(), "bibtex" | "biblatex");
            if !o.standalone && !s.ends_with('\n') && !no_entries {
                s.push('\n');
            }
            let crlf = o.eol == Eol::Crlf || (o.eol == Eol::Native && cfg!(windows));
            if crlf { s.replace('\n', "\r\n") } else { s }.into_bytes()
        }
    };
    Ok((writer.name().to_string(), bytes))
}

pub fn known_reader(format: &Format) -> Result<ReadFn> {
    registry::reader(format.name()).ok_or_else(|| Error::UnknownReader(format.name().into()))
}

pub fn known_writer(format: &Format) -> Result<WriteFn> {
    registry::writer(format.name()).ok_or_else(|| Error::UnknownWriter(format.name().into()))
}

/// `--strip-comments` for readers that do not handle it themselves.
pub fn drop_comments(ropts: &ReaderOptions, doc: &mut Pandoc) {
    if ropts.strip_comments && !ropts.format.starts_with("markdown") {
        transform::strip_comments(doc);
    }
}

/// Changes to the document between filters and writer.
pub fn transform(o: &Opts, ropts: &ReaderOptions, to: &str, doc: &mut Pandoc) {
    transform::shift_headings(doc, o.shift_heading_level_by);
    if ropts.has(ext::EAST_ASIAN_LINE_BREAKS) {
        transform::join_east_asian_lines(doc);
    }
    if ropts.format == "ipynb" {
        panoxide_data::filter_ipynb_output(doc, &o.ipynb_output, to);
    }
}

/// Fails if a Lua script does not define a reader or writer although it is used as one.
fn check_functions(reader: &Format, writer: &Format) -> Result<()> {
    if let Format::Custom(c, _) = reader {
        c.is_binary_reader()?;
    }
    if let Format::Custom(c, _) = writer {
        c.is_binary_writer()?;
    }
    Ok(())
}

/// The format given by the first file name with a known extension.
fn deduce(files: &[String], default: &str, env: &mut Env) -> String {
    if files.iter().any(|f| f == "-") && files.len() == 1 {
        return default.into();
    }
    if let Some(f) = files.iter().find_map(|f| formats::from_path(f)) {
        return f.into();
    }
    let extensions: Vec<&str> = files.iter().map(|f| formats::extension(f)).collect();
    env.warn(format!(
        "Could not deduce format from file extension {}\n  Defaulting to {default}",
        extensions.join(" or ")
    ));
    default.into()
}

/// With `--sandbox`, readers and writers only see the files named on the
/// command line and the partials of the template.
fn restrict(o: &Opts, inputs: &[String], w: &WriterOptions, env: &mut Env) -> Result<()> {
    let named = [&o.reference_doc, &o.epub_metadata, &o.epub_cover_image, &o.csl, &o.citation_abbreviations];
    let files = named.into_iter().flatten().chain(inputs).chain(&o.bibliography).chain(&o.epub_fonts);
    let mut files: BTreeMap<String, Vec<u8>> =
        files.filter_map(|f| Some((normal_path(f), std::fs::read(f).ok()?))).collect();
    if let (Some(text), Some(path)) = (&w.template, &w.template_path) {
        let read = |name: &str| std::fs::read_to_string(name).ok();
        let partials = panoxide_template::partials(path, text, env.data_dir.as_deref(), &read)?;
        files.extend(partials.into_iter().map(|(name, text)| (normal_path(&name), text.into_bytes())));
    }
    env.sandbox = Some(files);
    Ok(())
}

pub fn reader_options(o: &Opts, reader: &Format, env: &mut Env) -> Result<ReaderOptions> {
    let abbreviations = match &o.abbreviations {
        Some(f) => option_text(f, env)?.lines().filter(|l| !l.is_empty()).map(String::from).collect(),
        None => ABBREVIATIONS.split_whitespace().map(String::from).collect(),
    };
    Ok(ReaderOptions {
        format: reader.name().to_string(),
        extensions: reader.extensions(),
        standalone: o.standalone,
        columns: usize::try_from(o.columns).unwrap_or(0),
        tab_stop: usize::try_from(o.tab_stop).unwrap_or(0),
        preserve_tabs: o.preserve_tabs,
        indented_code_classes: o.indented_code_classes.clone(),
        abbreviations,
        default_image_extension: o.default_image_extension.clone(),
        track_changes: o.track_changes,
        strip_comments: o.strip_comments,
        typst_inputs: o.typst_inputs.clone(),
    })
}

/// Text of a file given as an option.
fn option_text(name: &str, env: &mut Env) -> Result<String> {
    match env.sandbox {
        Some(_) => match env.read_file(name) {
            Ok(b) => input::decode(name, b),
            Err(_) => Err(Error::Other(99, format!("File '{name}' not found in resource path"))),
        },
        None => input::read_text(name),
    }
}

/// Options that need neither a template nor variables.
pub fn basic_writer_options(o: &Opts, writer: &Format, env: &mut Env) -> Result<WriterOptions> {
    let format = writer.name().to_string();
    let highlighting = match o.syntax_highlighting.as_str() {
        // Typst highlights code itself.
        "default" if format == "typst" => Highlighting::Idiomatic,
        name => highlighting(name, env)?,
    };
    let mut w = WriterOptions {
        extensions: writer.extensions(),
        standalone_requested: o.standalone,
        tab_stop: usize::try_from(o.tab_stop).unwrap_or(0),
        table_of_contents: o.toc,
        toc_depth: o.toc_depth,
        list_of_figures: o.lof,
        list_of_tables: o.lot,
        incremental: o.incremental,
        html_math_method: o.math_method.clone(),
        number_sections: o.number_sections,
        number_offset: o.number_offset.iter().copied().chain(std::iter::repeat(0)).take(6).collect(),
        section_divs: o.section_divs,
        reference_links: o.reference_links,
        dpi: u32::try_from(o.dpi).unwrap_or(0),
        wrap: o.wrap,
        columns: usize::try_from(o.columns).unwrap_or(0),
        email_obfuscation: o.email_obfuscation,
        identifier_prefix: o.identifier_prefix.clone(),
        cite_method: o.cite_method,
        html_q_tags: o.html_q_tags,
        slide_level: o.slide_level,
        top_level_division: o.top_level_division,
        listings: o.syntax_highlighting == "idiomatic",
        highlighting,
        setext_headers: o.setext_headers,
        list_tables: o.list_tables,
        ascii: o.ascii,
        reference_location: o.reference_location,
        figure_caption_position: o.figure_caption_position,
        table_caption_position: o.table_caption_position,
        epub_subdirectory: o.epub_subdirectory.clone(),
        epub_metadata: o.epub_metadata.clone(),
        epub_fonts: o.epub_fonts.clone(),
        epub_chapter_level: o.split_level,
        epub_cover_image: o.epub_cover_image.clone(),
        epub_title_page: o.epub_title_page,
        split_level: o.split_level,
        reference_doc: o.reference_doc.clone(),
        link_images: o.link_images,
        ipynb_output: o.ipynb_output.clone(),
        eol: o.eol,
        ..Default::default()
    };
    if let Some(t) = &o.chunk_template {
        w.chunk_template.clone_from(t);
    }
    w.format = format;
    Ok(w)
}

fn writer_options(o: &Opts, writer: &Format, inputs: &[String], env: &mut Env) -> Result<WriterOptions> {
    let mut w = basic_writer_options(o, writer, env)?;
    if o.filters.contains(&Filter::Citeproc) {
        // Citations are already rendered; writers must not turn them back into citation syntax.
        w.extensions.disable(ext::CITATIONS);
    }
    if o.standalone {
        (w.template, w.template_path) = match &o.template {
            Some(t) => find_template(t, writer.name(), env)?,
            None => default_template(writer, env)?,
        };
    }

    let mut vars = o.variables.clone();
    o.css.iter().for_each(|c| add_variable(&mut vars, "css", c.clone()));
    if let Some(t) = &o.title_prefix {
        vars.insert("title-prefix".into(), Value::String(t.clone()));
    }
    for (key, files) in [
        ("header-includes", &o.include_in_header),
        ("include-before", &o.include_before_body),
        ("include-after", &o.include_after_body),
    ] {
        for f in files {
            let text = input::decode(f, media::require(f, env)?)?;
            add_variable(&mut vars, key, text);
        }
    }
    let mut set = |k: &str, v: Value| {
        vars.entry(k.to_string()).or_insert(v);
    };
    set("sourcefile", Value::Array(inputs.iter().map(|i| Value::String(i.clone())).collect()));
    set("outputfile", Value::String(o.output.clone().unwrap_or_else(|| "-".into())));
    set("pandoc-version", Value::String(format_data::REFERENCE_PANDOC_VERSION.into()));
    set("curdir", Value::String(std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()));
    w.variables = vars;
    Ok(w)
}

fn highlighting(name: &str, env: &mut Env) -> Result<Highlighting> {
    Ok(match name {
        "none" => Highlighting::None,
        "idiomatic" => Highlighting::Idiomatic,
        "default" => Highlighting::Style("pygments".into()),
        s => {
            if env.sandbox.is_some() && s.ends_with(".theme") {
                panoxide_highlight::add_style(s, &option_text(s, env)?).map_err(Error::Option)?;
            } else {
                crate::info::load_style(s)?;
            }
            Highlighting::Style(s.into())
        }
    })
}

pub type Template = (Option<String>, Option<String>);

/// Finds the template given by `--template`.
fn find_template(name: &str, format: &str, env: &mut Env) -> Result<Template> {
    let with_extension =
        if formats::extension(name).is_empty() { format!("{name}.{format}") } else { name.to_string() };
    if with_extension.starts_with("http://") || with_extension.starts_with("https://") {
        let text = input::decode(name, resource::fetch(&with_extension, env)?.0)?;
        return Ok((Some(text), Some(with_extension)));
    }
    let base = with_extension.rsplit(std::path::is_separator).next().unwrap_or(&with_extension);
    let in_data_dir = env.data_dir.as_ref().map(|d| d.join("templates").join(base).to_string_lossy().into_owned());
    for path in [Some(name.to_string()), Some(with_extension.clone()), in_data_dir].into_iter().flatten() {
        if Path::new(&path).is_file() {
            // Files of the user data directory are not mentioned.
            if !env.data_dir.as_ref().is_some_and(|d| Path::new(&path).starts_with(d)) {
                env.info(format!("Loaded {path} from {path}"));
            }
            return Ok((Some(input::read_text(&path)?), Some(path)));
        }
    }
    match panoxide_template::template_file(base) {
        Some(t) => Ok((Some(t.into()), Some(format!("templates/{base}")))),
        None => Err(Error::Other(97, format!("Could not find data file 'templates/{base}'"))),
    }
}

/// The default template of a format, which the user data directory can
/// replace. Formats without one (json, native, ...) ignore `--standalone`.
pub fn default_template(writer: &Format, env: &mut Env) -> Result<Template> {
    let name = match writer {
        Format::Custom(c, _) => return Ok((Some(c.default_template(env).map_err(lua_error)?), None)),
        Format::Known(s) => s.name.as_str(),
    };
    let Some(text) = panoxide_template::default_template(name) else { return Ok((None, None)) };
    // Several formats share a template file.
    let own = format!("default.{name}");
    let file = panoxide_template::TEMPLATE_FILES
        .iter()
        .find(|t| t.0 == own)
        .or_else(|| panoxide_template::TEMPLATE_FILES.iter().find(|t| t.0.starts_with("default.") && t.1 == text));
    if let Some((dir, (file, _))) = env.data_dir.as_ref().zip(file) {
        let path = dir.join("templates").join(file).to_string_lossy().into_owned();
        if Path::new(&path).is_file() {
            return Ok((Some(input::read_text(&path)?), Some(path)));
        }
    }
    Ok((Some(text.into()), None))
}

/// Reads and parses all inputs.
fn read(reader: &Format, inputs: &[String], file_scope: bool, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let spec = match reader {
        Format::Custom(c, _) => {
            let binary = c.is_binary_reader()?;
            let sources = input::read_sources(inputs, binary, env)?;
            return c.read(sources, opts, env).map_err(lua_error);
        }
        Format::Known(spec) => spec,
    };
    let read = registry::reader(&spec.name).ok_or_else(|| Error::UnknownReader(spec.name.clone()))?;
    let binary = BINARY_READERS.contains(&spec.name.as_str());
    let html = spec.name == "html";
    if !binary && !(file_scope && inputs.len() > 1) {
        let (text, sources) = input::read_texts(inputs, html, env)?;
        env.sources = sources;
        return read(&Input::Text(text), opts, env);
    }
    let mut all = Pandoc::new(Meta::new(), vec![]);
    for f in inputs {
        let mut doc = if binary {
            env.sources = vec![];
            read(&Input::Bytes(input::read_source(f, env)?), opts, env)?
        } else {
            let (text, sources) = input::read_texts(std::slice::from_ref(f), html, env)?;
            env.sources = sources;
            read(&Input::Text(text), opts, env)?
        };
        if file_scope && inputs.len() > 1 {
            transform::scope_identifiers(&mut doc, f, inputs);
        }
        all.meta.extend(doc.meta);
        all.blocks.append(&mut doc.blocks);
    }
    Ok(all)
}

/// Combines metadata from files, the document and options, in order of increasing priority.
fn add_metadata(o: &Opts, reader: &Format, ropts: &ReaderOptions, doc: &mut Pandoc, env: &mut Env) -> Result<()> {
    let mut meta = Meta::new();
    if !o.metadata_files.is_empty() {
        // Strings in metadata files are Markdown, in the input's own dialect if it is one.
        let mut opts = ropts.clone();
        if !reader.name().starts_with("markdown") && !reader.name().starts_with("commonmark") && reader.name() != "gfm"
        {
            opts.format = "markdown".into();
            opts.extensions = ext::default_extensions("markdown");
        }
        for f in &o.metadata_files {
            let path = match in_data_dir(env.data_dir.as_deref(), "metadata", f) {
                _ if Path::new(f).is_file() => f.clone(),
                Some(p) => p.to_string_lossy().into_owned(),
                None => return Err(Error::Other(98, format!("Could not find metadata file '{f}'"))),
            };
            let text = input::read_text(&path)?;
            env.sources = vec![(path, 0)];
            meta.extend(panoxide_markdown_reader::parse_yaml_metadata(first_yaml_document(&text), &opts, env)?);
        }
    }
    meta.append(&mut doc.meta);
    meta.extend(o.metadata.clone());
    add_citation_metadata(o, &mut meta);
    doc.meta = meta;
    Ok(())
}

/// Metadata fields for the options that citeproc uses.
pub fn add_citation_metadata(o: &Opts, meta: &mut Meta) {
    if !o.bibliography.is_empty() {
        let files = o.bibliography.iter().cloned().map(MetaValue::MetaString).collect();
        meta.insert("bibliography".into(), MetaValue::MetaList(files));
    }
    for (key, value) in [("csl", &o.csl), ("citation-abbreviations", &o.citation_abbreviations)] {
        if let Some(v) = value {
            meta.insert(key.into(), MetaValue::MetaString(v.clone()));
        }
    }
}

/// Only the first document of a YAML stream counts.
fn first_yaml_document(text: &str) -> &str {
    let mut start = true;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        match line.trim_end() {
            "---" | "..." if !start => return &text[..at],
            l => start &= l.is_empty() || l.starts_with('#'),
        }
        if line.trim_end() == "---" {
            start = false;
        }
        at += line.len();
    }
    text
}

fn write_output(path: Option<&str>, bytes: &[u8]) -> Result<()> {
    match path {
        None | Some("-") => {
            let mut out = std::io::stdout().lock();
            match out.write_all(bytes).and_then(|()| out.flush()) {
                Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.into()),
                _ => Ok(()),
            }
        }
        Some(p) => {
            if let Some(d) = Path::new(p).parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(p, bytes).map_err(|e| io_error(p, &e))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_are_unpacked_into_a_new_directory() {
        let dir = std::env::temp_dir().join(format!("panoxide-unpack-{}", std::process::id()));
        let zip = panoxide_lua::zip_archive(vec![("a.html".into(), b"x".to_vec()), ("m/b.png".into(), b"y".to_vec())]);
        let name = dir.to_string_lossy();
        unpack(&name, &zip).unwrap();
        assert_eq!(std::fs::read(dir.join("m/b.png")).unwrap(), b"y");
        assert!(unpack(&name, &zip).unwrap_err().to_string().ends_with("already exists (File exists)"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_first_yaml_document_counts() {
        assert_eq!(first_yaml_document("---\na: 1\n---\nb: 2\n"), "---\na: 1\n");
        assert_eq!(first_yaml_document("# c\na: 1\n...\n"), "# c\na: 1\n");
        assert_eq!(first_yaml_document("a: 1"), "a: 1");
    }
}
