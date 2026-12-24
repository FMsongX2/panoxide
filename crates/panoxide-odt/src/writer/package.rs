//! `odt` packages and their flat form `fodt`.

use super::{flat, opendocument, reference};
use panoxide_core::ast::*;
use panoxide_core::image::{image_size, Dimension, ImageSize};
use panoxide_core::lang::{document_lang, Lang};
use panoxide_core::media::{extension_for_mime, mime_type_for};
use panoxide_core::resource::{fetch, FetchError};
use panoxide_core::util::stringify;
use panoxide_core::walk::{walk_doc, walk_inline, Visitor};
use panoxide_core::xml::{self, Element, Node};
use panoxide_core::{time, Env, Highlighting, Output, Result, WrapOption, WriterOptions};
use panoxide_highlight::{TokenStyle, TokenType};
use panoxide_layout::{cr, literal, nest, Doc};
use panoxide_native::value::show_double;
use panoxide_writer::meta::authors;
use panoxide_writer::{make_identifiers_valid, Archive};
use std::fmt::Write as _;

/// Marks formulas in the content; the kind of display is part of the mark, so
/// that paragraphs can be split around displayed formulas.
const DISPLAY_FRAME: &str = "<draw:frame draw:style-name=\"fr2\" text:anchor-type=\"paragraph\">";
const INLINE_FRAME: &str = "<draw:frame draw:style-name=\"fr1\" text:anchor-type=\"as-char\">";

/// Turns formulas and images into files of the package.
struct Embedder<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    /// Files added so far; their number names the next one.
    files: Vec<(String, Vec<u8>)>,
    flat: bool,
}

impl Visitor for Embedder<'_> {
    fn block(&mut self, b: &mut Block) {
        if let Block::Para(v) | Block::Plain(v) = b {
            if v.len() > 1 && v.iter().any(is_display) {
                *b = split_at_displays(std::mem::take(v));
            }
        }
    }

    fn inlines(&mut self, v: &mut Vec<Inline>) {
        for i in v {
            walk_inline(self, i);
        }
    }

    fn inline(&mut self, i: &mut Inline) {
        match i {
            Inline::Math(kind, tex) => {
                if let Some(formula) = self.formula(*kind, tex) {
                    *i = formula;
                }
            }
            Inline::Image(attr, alt, Target(src, title)) => match self.image(attr, src) {
                Some((attr, src)) => *i = Inline::Image(attr, std::mem::take(alt), Target(src, std::mem::take(title))),
                None => *i = Inline::Emph(std::mem::take(alt)),
            },
            Inline::Link(_, _, Target(url, _)) if !self.flat => parent_relative(url),
            _ => {}
        }
    }
}

fn is_display(i: &Inline) -> bool {
    matches!(i, Inline::RawInline(f, s) if f == "opendocument" && s.starts_with(DISPLAY_FRAME))
}

/// Puts displayed formulas in paragraphs of their own.
fn split_at_displays(v: Vec<Inline>) -> Block {
    let mut blocks = Vec::new();
    let mut text = Vec::new();
    let flush = |text: &mut Vec<Inline>, blocks: &mut Vec<Block>| {
        panoxide_core::builder::trim_inlines(text);
        if !text.is_empty() {
            blocks.push(Block::Para(std::mem::take(text)));
        }
    };
    let mut after_display = false;
    for i in v {
        // Formulas without anything between them stay together.
        if is_display(&i) != after_display {
            flush(&mut text, &mut blocks);
            after_display = !after_display;
        }
        text.push(i);
    }
    flush(&mut text, &mut blocks);
    Block::Div(Attr::empty(), blocks)
}

/// Links are resolved relative to the content file inside the package.
fn parent_relative(url: &mut String) {
    if is_path_reference(url) {
        url.insert_str(0, "../");
    }
}

/// Whether `s` is a well-formed relative reference (RFC 3986) with a path and
/// without a host.
fn is_path_reference(s: &str) -> bool {
    let (rest, fragment) = s.split_once('#').unwrap_or((s, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let valid = |s: &str, extra: &str| {
        s.bytes().enumerate().all(|(i, b)| match b {
            b'%' => s.as_bytes().get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)),
            b => {
                b.is_ascii_alphanumeric()
                    || "-._~!$&'()*+,;=:@/".contains(b as char) && b.is_ascii()
                    || extra.contains(b as char)
            }
        })
    };
    !path.is_empty()
        && !path.starts_with("//")
        && !path.split('/').next().unwrap_or_default().contains(':')
        && valid(path, "")
        && valid(query, "?")
        && valid(fragment, "?")
}

/// Rounds to five decimals and drops trailing zeros.
fn short_inches(x: f64) -> String {
    let s = format!("{x:.5}");
    format!("{}in", s.trim_end_matches('0').trim_end_matches('.'))
}

impl Embedder<'_> {
    fn formula(&mut self, kind: MathType, tex: &str) -> Option<Inline> {
        let mathml = super::formula(kind, tex)?;
        let display = kind == MathType::DisplayMath;
        let dir = format!("Formula-{}/", self.files.len());
        let settings = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<office:document-settings xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:config="urn:oasis:names:tc:opendocument:xmlns:config:1.0" xmlns:ooo="http://openoffice.org/2004/office" office:version="1.3">
  <office:settings><config:config-item-set config:name="ooo:configuration-settings"><config:config-item config:name="IsTextMode" config:type="boolean">{}</config:config-item></config:config-item-set></office:settings>
</office:document-settings>"#,
            !display
        );
        self.files.push((format!("{dir}content.xml"), format!("<?xml version='1.0' ?>\n{mathml}\n").into_bytes()));
        self.files.push((format!("{dir}settings.xml"), settings.into_bytes()));
        let frame = if display { DISPLAY_FRAME } else { INLINE_FRAME };
        Some(Inline::RawInline(
            "opendocument".into(),
            format!(
                "{frame}<draw:object xlink:href=\"{dir}\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\" /></draw:frame>"
            ),
        ))
    }

    /// New attributes and source of an image, or `None` if it is unavailable.
    fn image(&mut self, attr: &Attr, src: &str) -> Option<(Attr, String)> {
        let (contents, mime) = match fetch(src, self.env) {
            Ok(r) => r,
            Err(e) => {
                let reason = match &e {
                    FetchError::NotFound(p) => format!("PandocResourceNotFound \"{p}\""),
                    FetchError::Io(p, m) => format!("PandocIOError \"{p}\" {m}"),
                    FetchError::Http(u, m) => format!("PandocHttpError \"{u}\" \"{m}\""),
                };
                self.env.warn(format!("Could not fetch resource {src}: {reason}"));
                return None;
            }
        };
        let size = match image_size(&contents, i64::from(self.opts.dpi)) {
            Ok(s) => Some(s),
            Err(e) => {
                self.env.warn(format!("Could not determine image size for {src}: {e}"));
                None
            }
        };
        let attr = Attr(attr.0.clone(), attr.1.clone(), self.dimensions(attr, size));
        if self.opts.link_images {
            let mut src = src.to_string();
            if !self.flat {
                parent_relative(&mut src);
            }
            return Some((attr, src));
        }
        let path = src.split(['?', '#']).next().unwrap_or_default();
        let extension = path
            .rsplit('/')
            .next()
            .and_then(|f| f.rsplit_once('.'))
            .map(|(_, e)| e.to_string())
            .filter(|_| !src.starts_with("data:"))
            .or_else(|| extension_for_mime(mime.as_deref()?).map(str::to_string));
        let name = match extension {
            Some(e) => format!("Pictures/{}.{e}", self.files.len()),
            None => format!("Pictures/{}", self.files.len()),
        };
        self.files.push((name.clone(), contents));
        Some((attr, name))
    }

    /// Size attributes: a percentage is relative to the text, everything else
    /// is converted to inches, and a missing dimension follows from the image.
    fn dimensions(&self, attr: &Attr, size: Option<ImageSize>) -> Vec<(String, String)> {
        let dpi = i64::from(self.opts.dpi);
        let (natural_width, natural_height) = size.map_or((100.0, 100.0), |s| s.points());
        let ratio = natural_width / natural_height;
        let get = |name| Dimension::from_attr(attr, name);
        let absolute = |d: &Dimension| short_inches(d.inches(dpi));
        let points = |x: f64| show_double(x) + "pt";
        let full = |x: f64| show_double(x) + "in";
        const TEXT_WIDTH: f64 = 6.5;
        let (rel, width, height) = match (get("width"), get("height")) {
            (Some(Dimension::Percent(p)), None) => {
                (Some((show_double(p) + "%", "scale".into())), points(natural_width), points(natural_height))
            }
            (None, Some(Dimension::Percent(p))) => {
                (Some(("scale".to_string(), show_double(p) + "%")), points(natural_width), points(natural_height))
            }
            (Some(Dimension::Percent(p)), Some(_)) => {
                let w = TEXT_WIDTH * p / 100.0;
                (None, short_inches(w), short_inches(w / ratio))
            }
            (Some(w), Some(Dimension::Percent(_))) => (None, absolute(&w), short_inches(w.inches(dpi) / ratio)),
            (Some(w), Some(h)) => (None, absolute(&w), absolute(&h)),
            (Some(w), None) => (None, absolute(&w), full(w.inches(dpi) / ratio)),
            (None, Some(h)) => (None, full(h.inches(dpi) * ratio), absolute(&h)),
            (None, None) => (None, points(natural_width), points(natural_height)),
        };
        let mut out = Vec::with_capacity(4);
        if let Some((w, h)) = rel {
            out.push(("rel-width".to_string(), w));
            out.push(("rel-height".to_string(), h));
        }
        out.push(("width".to_string(), width));
        out.push(("height".to_string(), height));
        out
    }
}

/// Creates the package, without the parts only needed for zipped output.
fn package(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, flat: bool) -> Result<Archive> {
    let reference = match &opts.reference_doc {
        Some(path) => Archive::from_zip(&fetch(path, env)?.0)?,
        None => match env.data_file("reference.odt") {
            Some(bytes) => Archive::from_zip(&bytes)?,
            None => reference::archive(),
        },
    };
    let mut opts = opts.clone();
    opts.wrap = WrapOption::None;
    if opts.template.is_none() {
        opts.template = panoxide_template::load_default_template("opendocument", env);
    }
    let mut doc = doc.clone();
    make_identifiers_valid(&mut doc);
    let mut embedder = Embedder { opts: &opts, env, files: Vec::new(), flat };
    walk_doc(&mut embedder, &mut doc);
    let files = embedder.files;
    let lang = document_lang(&opts, &doc.meta);

    let (body, context) = opendocument::write(&doc, &opts, env)?;
    let Output::Text(content) = panoxide_template::finish(&opts, env, body, context)? else { unreachable!() };
    let mut entries = vec![("content.xml".to_string(), content.into_bytes())];
    entries.extend(files.into_iter().rev());
    entries.extend(reference.entries.into_iter().filter(|(n, _)| n != "content.xml"));
    let mut archive = Archive { entries };

    let styles = styles(&archive.text("styles.xml"), lang.as_deref(), &opts, env)?;
    match archive.entries.iter_mut().find(|(n, _)| n == "styles.xml") {
        Some(entry) => entry.1 = styles.into_bytes(),
        None => archive.entries.push(("styles.xml".into(), styles.into_bytes())),
    }
    let meta = metadata(&doc.meta, lang.as_deref()).into_bytes();
    match archive.entries.iter_mut().find(|(n, _)| n == "meta.xml") {
        Some(entry) => entry.1 = meta,
        None => archive.entries.push(("meta.xml".into(), meta)),
    }
    Ok(archive)
}

pub fn write_odt(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut archive = package(doc, opts, env, false)?;
    let manifest = manifest(&archive).into_bytes();
    let meta = archive.entries.iter().position(|(n, _)| n == "meta.xml").map(|i| archive.entries.remove(i));
    archive.entries.retain(|(n, _)| n != "mimetype" && n != "META-INF/manifest.xml");
    let mut entries = vec![("mimetype".to_string(), reference::MIME_TYPE.as_bytes().to_vec())];
    entries.extend(meta);
    entries.push(("META-INF/manifest.xml".into(), manifest));
    entries.append(&mut archive.entries);
    Ok(Output::Bytes(Archive { entries }.to_zip()?))
}

/// The document used without `--reference-doc`, as a file to start from.
pub fn default_reference_doc() -> Result<Vec<u8>> {
    let opts = WriterOptions { highlighting: Highlighting::None, ..Default::default() };
    match write_odt(&Pandoc::new(Default::default(), Vec::new()), &opts, &mut Env::default())? {
        Output::Bytes(b) => Ok(b),
        Output::Text(_) => Ok(Vec::new()),
    }
}

pub fn write_fodt(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let archive = package(doc, opts, env, true)?;
    flat::flatten(&archive, env).map(Output::Text)
}

/// Parses a file of the package.
pub fn parse(archive: &Archive, name: &str) -> Result<Element> {
    xml::parse(&archive.text(name)).map_err(|e| xml::xml_error(&format!("'{name}'"), &e))
}

/// XML source in which apostrophes are escaped too.
pub fn serialize(e: &Element) -> String {
    e.to_xml().replace('\'', "&#39;")
}

// ---------------------------------------------------------------- styles

fn styles(source: &str, lang: Option<&str>, opts: &WriterOptions, env: &mut Env) -> Result<String> {
    let mut root = xml::parse(source).map_err(|e| xml::xml_error("'styles.xml'", &e))?;
    if let Some(lang) = lang.and_then(|l| Lang::parse_or_warn(l, env)) {
        set_language(&mut root, &lang);
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    if let Highlighting::Style(name) = &opts.highlighting {
        if let Ok(style) = panoxide_highlight::style(name) {
            let plain = TokenStyle::default();
            let look = |t| style.tokens.iter().find(|(x, _)| *x == t).map_or(&plain, |(_, s)| s);
            let tokens: String =
                TokenType::ALL.into_iter().map(|t| token_style(t, look(t), style.default_color.as_deref())).collect();
            let end = "</office:styles>";
            let text = serialize(&root);
            let at = text.find(end).unwrap_or(text.len());
            out.push_str(&text[..at]);
            out.push_str(&tokens);
            out.push_str(&text[at..]);
            return Ok(out);
        }
    }
    out.push_str(&serialize(&root));
    Ok(out)
}

/// Makes every style that sets a language use the document's.
fn set_language(e: &mut Element, lang: &Lang) {
    for a in &mut e.attrs {
        if a.prefix.as_deref() == Some("fo") {
            match a.name.as_str() {
                "language" => a.value = lang.language.clone(),
                "country" => a.value = lang.region.clone().unwrap_or_default(),
                _ => {}
            }
        }
    }
    for n in &mut e.nodes {
        if let Node::Elem(e) = n {
            set_language(e, lang);
        }
    }
}

fn token_style(t: TokenType, s: &TokenStyle, default_color: Option<&str>) -> String {
    let mut props = String::new();
    if let Some(c) = s.color.as_deref().or(default_color) {
        let _ = write!(props, " fo:color=\"{c}\"");
    }
    if let Some(c) = &s.background {
        let _ = write!(props, " fo:background-color=\"{c}\"");
    }
    if s.italic {
        props.push_str(" fo:font-style=\"italic\"");
    }
    if s.bold {
        props.push_str(" fo:font-weight=\"bold\"");
    }
    if s.underline {
        props.push_str(" style:text-underline-style=\"solid\"");
    }
    format!("<style:style style:name=\"{t:?}Tok\" style:family=\"text\"><style:text-properties{props} /></style:style>")
}

// ---------------------------------------------------------------- metadata

/// Text of all inlines in a metadata value; lists and maps have none.
fn plain(v: &MetaValue) -> String {
    match v {
        MetaValue::MetaString(s) => s.clone(),
        MetaValue::MetaInlines(i) => stringify(i),
        MetaValue::MetaBlocks(b) => blocks_text(b),
        MetaValue::MetaBool(b) => if *b { "True" } else { "False" }.into(),
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => String::new(),
    }
}

/// Text of all inlines, without anything between blocks.
fn blocks_text(blocks: &[Block]) -> String {
    struct Text(String);
    impl Visitor for Text {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            self.0.push_str(&stringify(v));
        }
    }
    let mut t = Text(String::new());
    t.blocks(&mut blocks.to_vec());
    t.0
}

fn field(meta: &Meta, key: &str) -> String {
    match meta.get(key) {
        Some(MetaValue::MetaBool(_)) | None => String::new(),
        Some(v) => plain(v),
    }
}

/// Text of the inlines anywhere in a metadata value; strings do not count.
fn inline_text(v: &MetaValue) -> String {
    match v {
        MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_) => plain(v),
        MetaValue::MetaList(l) => l.iter().map(inline_text).collect(),
        MetaValue::MetaMap(m) => m.values().map(inline_text).collect(),
        MetaValue::MetaString(_) | MetaValue::MetaBool(_) => String::new(),
    }
}

/// `meta.xml`: the standard properties, then everything else as custom ones.
fn metadata(meta: &Meta, lang: Option<&str>) -> String {
    let title = match meta.get("title") {
        Some(MetaValue::MetaBlocks(b)) if !matches!(b.as_slice(), [Block::Plain(_) | Block::Para(_)]) => String::new(),
        _ => field(meta, "title"),
    };
    let description = match meta.get("description") {
        Some(MetaValue::MetaBlocks(b)) => {
            b.iter().map(|b| blocks_text(std::slice::from_ref(b))).collect::<Vec<_>>().join("\n")
        }
        _ => field(meta, "description"),
    };
    let keywords = match meta.get("keywords") {
        Some(MetaValue::MetaList(l)) => l.iter().map(inline_text).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    };
    let authors = authors(meta).iter().map(|a| stringify(a)).collect::<Vec<_>>().join("; ");
    let date = time::iso8601(time::timestamp());

    let mut out = Doc::Empty;
    let mut add = |tag: &str, attrs: &[(&str, &str)], text: &str| {
        if !out.is_empty() {
            out += cr();
        }
        out += super::xml::inline(tag, attrs, literal(&super::xml::escape(text)));
    };
    add("meta:generator", &[], &format!("Pandoc/{}", panoxide_core::format_data::REFERENCE_PANDOC_VERSION));
    add("dc:title", &[], &title);
    add("dc:description", &[], &description);
    add("dc:subject", &[], &field(meta, "subject"));
    add("meta:keyword", &[], &keywords);
    if let Some(l) = lang {
        add("dc:language", &[], l);
    }
    add("meta:initial-creator", &[], &authors);
    add("dc:creator", &[], &authors);
    add("meta:creation-date", &[], &date);
    add("dc:date", &[], &date);
    for (key, value) in meta {
        if ["title", "description", "subject", "keywords", "lang", "author"].contains(&key.as_str()) {
            continue;
        }
        // The name is escaped twice, like in pandoc.
        let name = super::xml::escape(key);
        add("meta:user-defined", &[("meta:name", &name), ("meta:value-type", "string")], &plain(value));
    }
    let head = r#"<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:ooo="http://openoffice.org/2004/office" xmlns:grddl="http://www.w3.org/2003/g/data-view#" office:version="1.3">"#;
    let meta = super::xml::block("office:meta", &[], out);
    let doc = literal("<?xml version=\"1.0\" encoding=\"utf-8\"?>")
        .above(literal(head))
        .above(nest(2, meta))
        .above(literal("</office:document-meta>"));
    doc.render(None)
}

// ---------------------------------------------------------------- manifest

const FORMULA_TYPE: &str = "application/vnd.oasis.opendocument.formula";

/// Directory of an embedded formula that a path lies in, with the slash.
fn formula_dir(path: &str) -> Option<&str> {
    path.starts_with("Formula-").then(|| path.find('/').map(|i| &path[..=i]))?
}

fn manifest(archive: &Archive) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\n",
    );
    let mut add = |mime: &str, path: &str, extra: &str| {
        let path = super::xml::escape(path);
        let _ = writeln!(
            out,
            "  <manifest:file-entry manifest:media-type=\"{mime}\" manifest:full-path=\"{path}\"{extra} />"
        );
    };
    add(reference::MIME_TYPE, "/", " manifest:version=\"1.3\"");
    for (name, _) in &archive.entries {
        if name.starts_with("META-INF") {
            continue;
        }
        if name.ends_with('/') {
            if formula_dir(name) == Some(name) {
                add(FORMULA_TYPE, name, "");
            }
        } else if let Some(mime) = mime_type_for(name) {
            add(mime, name, "");
        }
    }
    for dir in archive.entries.iter().filter(|(n, _)| !n.ends_with('/')).filter_map(|(n, _)| formula_dir(n)) {
        add(FORMULA_TYPE, dir, "");
    }
    out.push_str("</manifest:manifest>");
    out
}
