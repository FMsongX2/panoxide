//! EPUB writers.

mod media;
mod metadata;
mod package;
mod relators;
mod tree;

use media::Media;
use metadata::Metadata;
use package::{file_id, link_text, nav_list, without_notes, Ncx, Package, Page};
use panoxide_core::ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::resource::FetchError;
use panoxide_core::util::{auto_identifier, escape_xml, stringify};
use panoxide_core::{image, xml, Env, Error, Output, ReaderOptions, Result, WrapOption, WriterOptions};
use panoxide_html::{write_epub_page, Flavor};
use panoxide_template::load_default_template;
use panoxide_writer::{make_identifiers_valid, split_into_chunks, Archive, Chunk, TocEntry};
use serde_json::Value;
use tree::{elem, escape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V2,
    V3,
}

pub const DEFAULT_CSS: &str = include_str!("epub.css");

pub fn write(doc: &Pandoc, opts: &WriterOptions, version: Version, env: &mut Env) -> Result<Output> {
    let root = &opts.epub_subdirectory;
    if !root.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Error::Other(31, format!("EPUB subdirectory name '{root}' contains illegal characters")));
    }
    let xml = match &opts.epub_metadata {
        Some(path) => {
            let text = read_file(path, "withBinaryFile", env)?;
            let opts = ReaderOptions { preserve_tabs: true, ..Default::default() };
            xml::parse_nodes(&String::from_utf8_lossy(&text), &opts, false)
                .map_err(|e| match e {
                    Error::Other(_, m) => xml::xml_error("epub metadata", m.trim_start_matches("Invalid XML:\n")),
                    e => e,
                })?
        }
        None => Vec::new(),
    };
    let metadata = Metadata::new(&doc.meta, &xml, opts);
    let mut stylesheets = Vec::new();
    for path in stylesheet_paths(&doc.meta, opts) {
        stylesheets.push(read_file(&path, "openBinaryFile", env)?);
    }
    if stylesheets.is_empty() {
        stylesheets.push(env.data_file("epub.css").unwrap_or_else(|| DEFAULT_CSS.into()));
    }
    let stylesheets: Vec<(String, Vec<u8>)> = stylesheets
        .into_iter()
        .enumerate()
        .map(|(i, css)| (format!("styles/stylesheet{}.css", i + 1), css))
        .collect();

    let title = metadata::main_title(&doc.meta);
    let plain_title = stringify(&title);
    let reader_title = match metadata.titles.first() {
        _ if !plain_title.is_empty() => plain_title.as_str(),
        Some(t) => t.text.as_str(),
        None => "UNTITLED",
    };
    let toc_title = match doc.meta.get("toc-title") {
        Some(v) => metadata::text(v),
        None => reader_title.to_string(),
    };

    let mut doc = doc.clone();
    let has_heading = match doc.blocks.first() {
        Some(Block::Header(level, ..)) => *level == 1,
        Some(Block::Div(_, inner)) => matches!(inner.first(), Some(Block::Header(..))),
        _ => false,
    };
    if !has_heading {
        let attr = Attr(String::new(), vec!["unnumbered".into()], Vec::new());
        doc.blocks.insert(0, Block::Header(1, attr, title.clone()));
    }
    add_identifiers(&mut doc.blocks);
    make_identifiers_valid(&mut doc);
    let mut media = Media::default();
    media.embed(&mut doc, &opts.html_math_method, env);

    let pages = Pages::new(opts, version, &metadata.language, &stylesheets, env);
    let cover = match opts.epub_cover_image.clone().or_else(|| doc.meta.get("cover-image").map(metadata::text)) {
        Some(src) => {
            let path = media.add(&src, env).map_err(|e| match e {
                FetchError::NotFound(p) => missing(&p, "openBinaryFile"),
                e => e.into(),
            })?;
            let page = pages.cover(&doc.meta, reader_title, &src, &path, &media, env)?;
            Some((src, path, page))
        }
        None => None,
    };
    let title_page = match opts.epub_title_page {
        true => Some(pages.title_page(&doc.meta, reader_title, env)?),
        false => None,
    };
    let has_title = doc.meta.contains_key("title");
    let chunked = split_into_chunks("ch%n.xhtml", opts.number_sections, None, opts.split_level, doc);
    let chapters: Vec<Page> =
        chunked.chunks.into_iter().map(|c| pages.chapter(c, env)).collect::<Result<_>>()?;
    let nav = pages.nav(&title, &toc_title, &chunked.toc, title_page.as_ref(), cover.is_some(), env)?;

    let mut fonts = Vec::new();
    for pattern in &opts.epub_fonts {
        for path in glob(pattern, env) {
            let name = path.rsplit('/').next().unwrap_or(&path);
            fonts.push((format!("fonts/{name}"), read_file(&path, "openBinaryFile", env)?));
        }
    }
    fonts.reverse();

    // The files of the document in reverse order, and then the cover.
    let mut files = media.files;
    let cover_file = cover.as_ref().and_then(|_| files.pop());
    files.reverse();
    files.extend(cover_file);
    let paths: Vec<String> = files.iter().map(|(path, _)| path.clone()).collect();

    let package = Package {
        version,
        metadata: &metadata,
        has_title,
        toc_title: &toc_title,
        show_toc: opts.table_of_contents,
        stylesheets: &stylesheets,
        cover: cover.as_ref().map(|(_, _, page)| page),
        cover_image: cover.as_ref().map(|(_, path, _)| path.as_str()),
        title_page: title_page.as_ref(),
        chapters: &chapters,
        media: &paths,
        fonts: &fonts,
    };
    let ncx = Ncx {
        identifier: metadata.identifiers.first().map_or("", |i| &i.text),
        title: reader_title,
        title_page: title_page.as_ref().map(|p| (plain_title.as_str(), p.path.as_str())),
        cover: cover.as_ref().map(|(src, ..)| file_id(src)),
        toc: &chunked.toc,
        depth: opts.toc_depth,
    };
    let below_root = |path: &str| match root.as_str() {
        "" => path.to_string(),
        root => format!("{root}/{path}"),
    };
    let mut entries = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        ("META-INF/container.xml".to_string(), container(&below_root("content.opf"))),
        ("META-INF/com.apple.ibooks.display-options.xml".to_string(), display_options()),
        (below_root("content.opf"), package.write()),
        (below_root("toc.ncx"), ncx.write()),
        (below_root(&nav.path), nav.contents.into_bytes()),
    ];
    let page = |p: Page| (below_root(&p.path), p.contents.into_bytes());
    let file = |(path, contents): (String, Vec<u8>)| (below_root(&path), contents);
    entries.extend(title_page.map(page));
    entries.extend(stylesheets.into_iter().map(file));
    entries.extend(files.into_iter().map(file));
    entries.extend(cover.map(|(_, _, p)| page(p)));
    entries.extend(chapters.into_iter().map(page));
    entries.extend(fonts.into_iter().map(file));
    Ok(Output::Bytes(Archive { entries }.to_zip()?))
}

/// Writer of pages with options shared by all of them.
struct Pages {
    opts: WriterOptions,
    flavor: Flavor,
    stylesheets: Vec<String>,
}

impl Pages {
    fn new(
        opts: &WriterOptions,
        version: Version,
        lang: &str,
        stylesheets: &[(String, Vec<u8>)],
        env: &Env,
    ) -> Pages {
        let mut opts = opts.clone();
        let (flavor, name) = match version {
            Version::V2 => (Flavor::Epub2, "epub2"),
            Version::V3 => (Flavor::Epub3, "epub3"),
        };
        if opts.template.is_none() {
            opts.template = load_default_template(name, env);
        }
        // Lines of pages are never filled.
        opts.wrap = WrapOption::None;
        opts.number_offset.clear();
        opts.variables.insert("lang".into(), lang.into());
        if let Some(path) = &opts.epub_cover_image {
            opts.variables.insert("epub-cover-image".into(), path.as_str().into());
        }
        Pages {
            opts,
            flavor,
            stylesheets: stylesheets.iter().map(|(path, _)| path.clone()).collect(),
        }
    }

    /// Writes a page with the given variables for the template.
    fn page(
        &self,
        path: String,
        meta: &Meta,
        blocks: &[Block],
        variables: &[(&str, Value)],
        env: &mut Env,
    ) -> Result<Page> {
        let mut opts = self.opts.clone();
        let up = if path.contains('/') { "../" } else { "" };
        let css: Vec<Value> = self.stylesheets.iter().map(|s| format!("{up}{s}").into()).collect();
        opts.variables.insert("css".into(), css.into());
        // Pages without a title get the default of HTML documents.
        for (name, value) in variables.iter().filter(|(_, v)| v.as_str() != Some("")) {
            opts.variables.insert(name.to_string(), value.clone());
        }
        match write_epub_page(meta, blocks, &opts, self.flavor, env)? {
            Output::Text(contents) => Ok(Page { path, contents }),
            Output::Bytes(_) => Err(Error::Other(1, "HTML writer produced binary output".into())),
        }
    }

    fn cover(
        &self,
        meta: &Meta,
        title: &str,
        src: &str,
        path: &str,
        media: &Media,
        env: &mut Env,
    ) -> Result<Page> {
        let contents = media.files.last().map_or(&[][..], |(_, c)| c);
        let (width, height) = match image::image_size(contents, i64::from(self.opts.dpi)) {
            Ok(size) => (size.width, size.height),
            Err(e) => {
                env.warn(format!("Could not determine image size for {src}: {e}"));
                (0, 0)
            }
        };
        let variables = [
            ("coverpage", true.into()),
            ("pagetitle", escape_xml(title, true).into()),
            ("cover-image", path.rsplit('/').next().unwrap_or_default().into()),
            ("cover-image-width", width.to_string().into()),
            ("cover-image-height", height.to_string().into()),
        ];
        self.page("text/cover.xhtml".into(), meta, &[], &variables, env)
    }

    fn title_page(&self, meta: &Meta, title: &str, env: &mut Env) -> Result<Page> {
        let variables = [
            ("titlepage", true.into()),
            ("body-type", "frontmatter".into()),
            ("pagetitle", escape_xml(title, true).into()),
        ];
        self.page("text/title_page.xhtml".into(), meta, &[], &variables, env)
    }

    fn chapter(&self, mut chunk: Chunk, env: &mut Env) -> Result<Page> {
        semantics_first(&mut chunk.contents);
        let variables = [("body-type", body_type(&chunk.contents).into()), ("pagetitle", chunk.path.as_str().into())];
        let meta = Meta::from([("title".to_string(), MetaValue::MetaInlines(without_notes(chunk.heading)))]);
        self.page(format!("text/{}", chunk.path), &meta, &chunk.contents, &variables, env)
    }

    fn nav(
        &self,
        title: &[Inline],
        toc_title: &str,
        toc: &[TocEntry],
        title_page: Option<&Page>,
        cover: bool,
        env: &mut Env,
    ) -> Result<Page> {
        let mut opts = self.opts.clone();
        opts.template = None;
        opts.ascii = false;
        let verbatim = ReaderOptions { preserve_tabs: true, ..Default::default() };
        let mut heading = |e: &TocEntry| -> Result<String> {
            let mut text = Vec::new();
            if let Some(n) = &e.number {
                let class = vec!["section-header-number".to_string()];
                text.push(Inline::Span(Attr(String::new(), class, Vec::new()), vec![Inline::Str(n.clone())]));
                text.push(Inline::Str("\u{a0}".into()));
            }
            text.extend(link_text(&e.title));
            // White space at the end counts, but not the final newline of the fragment.
            const END: char = '\u{e000}';
            text.push(Inline::Str(END.into()));
            let html = write_epub_page(&Meta::new(), &[Block::Plain(text)], &opts, self.flavor, env)?;
            let Output::Text(html) = html else { return Ok(String::new()) };
            let html = html.rfind(END).map_or(html.as_str(), |i| &html[..i]);
            // Raw HTML may not be well-formed.
            let mut nodes = xml::parse_nodes(html, &verbatim, true).unwrap_or_default();
            // A single element is read as a document, where white space around it is ignored.
            if nodes.iter().filter(|n| !n.is_blank()).count() == 1 && nodes.iter().any(|n| n.elem().is_some()) {
                nodes.retain(|n| n.elem().is_some());
            }
            Ok(nodes.iter().map(node_to_xml).collect())
        };
        let mut list = String::new();
        nav_list(toc, opts.toc_depth, &mut 0, &mut heading, &mut list)?;
        if list.is_empty() {
            list.push_str("<ol class=\"toc\" />");
        }
        let v3 = self.flavor == Flavor::Epub3;
        let (open, close) = match v3 {
            true => ("<nav epub:type=\"toc\" role=\"doc-toc\" id=\"toc\">", "</nav>"),
            false => ("<div id=\"toc\">", "</div>"),
        };
        let html = |s: String| Block::RawBlock("html".into(), s);
        let mut blocks =
            vec![html(format!("{open}<h1 id=\"toc-title\">{}</h1>{list}{close}", escape(toc_title)))];
        if v3 {
            let landmark = |path: &str, kind: &str, text: &str| {
                elem("li").child(elem("a").attr("href", path).attr("epub:type", kind).text(text))
            };
            let mut landmarks = Vec::new();
            landmarks.extend(title_page.map(|p| landmark(&p.path, "titlepage", "Title Page")));
            landmarks.extend(cover.then(|| landmark("text/cover.xhtml", "cover", "Cover")));
            landmarks.extend(self.opts.table_of_contents.then(|| landmark("#toc", "toc", "Table of Contents")));
            if !landmarks.is_empty() {
                let mut out = String::new();
                elem("nav")
                    .attr("epub:type", "landmarks")
                    .attr("id", "landmarks")
                    .attr("hidden", "hidden")
                    .child(elem("ol").children(landmarks))
                    .write(0, &mut out);
                blocks.push(html(out));
            }
        }
        let meta = Meta::from([("title".to_string(), MetaValue::MetaInlines(without_notes(title.to_vec())))]);
        let variables =
            [("body-type", "frontmatter".into()), ("pagetitle", escape_xml(&stringify(title), true).into())];
        self.page("nav.xhtml".into(), &meta, &blocks, &variables, env)
    }
}

/// Gives headings outside of other blocks identifiers in the order of the document.
fn add_identifiers(blocks: &mut [Block]) {
    let mut used = UsedIdentifiers::new();
    for b in blocks {
        let Block::Header(_, Attr(id, ..), text) = b else { continue };
        if id.is_empty() {
            *id = used.unique(&auto_identifier(text, false));
        } else {
            used.insert(id.clone());
        }
    }
}

fn node_to_xml(n: &xml::Node) -> String {
    match n {
        xml::Node::Elem(e) => e.to_xml(),
        xml::Node::Text(t) => escape(t),
    }
}

/// In the tags of sections, `epub:type` and `role` precede other attributes.
fn semantics_first(blocks: &mut [Block]) {
    for b in blocks {
        if let Block::Div(Attr(_, classes, kvs), inner) = b {
            if classes.iter().any(|c| c == "section") {
                kvs.sort_by_key(|(k, _)| k != "epub:type" && k != "role");
            }
            semantics_first(inner);
        }
    }
}

/// `epub:type` of a page, from that of its first section.
fn body_type(contents: &[Block]) -> &'static str {
    let kind = match contents.first() {
        Some(Block::Div(Attr(_, _, kvs), _) | Block::Header(_, Attr(_, _, kvs), _)) => {
            kvs.iter().find(|(k, _)| k == "epub:type").map(|(_, v)| v.as_str())
        }
        _ => None,
    };
    match kind.unwrap_or_default() {
        "prologue" | "abstract" | "acknowledgments" | "copyright-page" | "dedication" | "credits" | "keywords"
        | "imprint" | "contributors" | "other-credits" | "errata" | "revision-history" | "titlepage"
        | "halftitlepage" | "seriespage" | "foreword" | "preface" | "frontispiece" | "frontmatter" => "frontmatter",
        "appendix" | "colophon" | "bibliography" | "index" | "backmatter" => "backmatter",
        _ => "bodymatter",
    }
}

fn container(package: &str) -> Vec<u8> {
    elem("container")
        .attr("version", "1.0")
        .attr("xmlns", "urn:oasis:names:tc:opendocument:xmlns:container")
        .child(
            elem("rootfiles").child(
                elem("rootfile").attr("full-path", package).attr("media-type", "application/oebps-package+xml"),
            ),
        )
        .document()
}

fn display_options() -> Vec<u8> {
    elem("display_options")
        .child(elem("platform").attr("name", "*").child(elem("option").attr("name", "specified-fonts").text("true")))
        .document()
}

/// Style sheets of the metadata and then those of the options.
fn stylesheet_paths(meta: &Meta, opts: &WriterOptions) -> Vec<String> {
    let mut out: Vec<String> = ["css", "stylesheet"]
        .iter()
        .find_map(|k| meta.get(*k))
        .map(|v| match v {
            MetaValue::MetaList(l) => l.iter().map(metadata::text).collect(),
            v => vec![metadata::text(v)],
        })
        .unwrap_or_default();
    match opts.variables.get("css") {
        Some(Value::Array(l)) => out.extend(l.iter().filter_map(Value::as_str).map(str::to_string)),
        Some(Value::String(s)) => out.push(s.clone()),
        _ => {}
    }
    out
}

fn missing(path: &str, function: &str) -> Error {
    Error::Io(format!("{path}: {function}: does not exist (No such file or directory)"))
}

/// Reads a file named in the options. `function` is what pandoc's message names.
fn read_file(path: &str, function: &str, env: &Env) -> Result<Vec<u8>> {
    env.read_file(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => missing(path, function),
        std::io::ErrorKind::PermissionDenied => {
            Error::Io(format!("{path}: {function}: permission denied (Permission denied)"))
        }
        _ => Error::Io(format!("{path}: {e}")),
    })
}

/// Files matching a pattern whose last part may contain wildcards.
fn glob(pattern: &str, env: &mut Env) -> Vec<String> {
    let found = match &env.sandbox {
        Some(files) => {
            let pattern: Vec<Vec<char>> = pattern.split('/').map(|p| p.chars().collect()).collect();
            let fits = |f: &&String| {
                let names: Vec<Vec<char>> = f.split('/').map(|n| n.chars().collect()).collect();
                names.len() == pattern.len() && pattern.iter().zip(&names).all(|(p, n)| matches(p, n))
            };
            files.keys().filter(fits).cloned().collect()
        }
        None => glob_files(pattern),
    };
    if found.is_empty() {
        env.warn(format!("Could not fetch resource {pattern}: glob did not match any font files"));
    }
    found
}

fn glob_files(pattern: &str) -> Vec<String> {
    let mut found = vec![String::new()];
    for (i, part) in pattern.split('/').enumerate() {
        let join = |dir: &str, name: &str| match dir {
            "" if i == 0 => name.to_string(),
            "/" | "" => format!("/{name}"),
            dir => format!("{dir}/{name}"),
        };
        if !part.contains(['*', '?', '[']) {
            for dir in &mut found {
                *dir = join(dir, part);
            }
            continue;
        }
        let part: Vec<char> = part.chars().collect();
        let mut next = Vec::new();
        for dir in &found {
            let Ok(names) = std::fs::read_dir(if dir.is_empty() { "." } else { dir }) else { continue };
            let names: Vec<_> = names.flatten().collect();
            for name in names.iter().rev() {
                let name = name.file_name().to_string_lossy().into_owned();
                let hidden = name.starts_with('.') && part.first() != Some(&'.');
                if !hidden && matches(&part, &name.chars().collect::<Vec<_>>()) {
                    next.push(join(dir, &name));
                }
            }
        }
        found = next;
    }
    found.retain(|path| std::path::Path::new(path).exists());
    found
}

/// Matches a file name against a pattern with `*`, `?` and `[...]`.
fn matches(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // Where to go on after the last `*` takes one more character.
    let mut retry = None;
    while n < name.len() {
        let step = match pattern.get(p) {
            Some('*') => {
                retry = Some((p + 1, n));
                p += 1;
                continue;
            }
            Some('?') => Some(1),
            Some('[') => class(&pattern[p..], name[n]),
            Some(c) => (*c == name[n]).then_some(1),
            None => None,
        };
        match (step, retry) {
            (Some(k), _) => {
                p += k;
                n += 1;
            }
            (None, Some((after, start))) => {
                retry = Some((after, start + 1));
                (p, n) = (after, start + 1);
            }
            (None, None) => return false,
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Length of the character class at the start of `pattern` if it contains `c`.
fn class(pattern: &[char], c: char) -> Option<usize> {
    let negated = matches!(pattern.get(1), Some('!' | '^'));
    let start = 1 + usize::from(negated);
    let end = start + 1 + pattern.get(start + 1..)?.iter().position(|c| *c == ']')?;
    let set = &pattern[start..end];
    let mut found = false;
    let mut i = 0;
    while i < set.len() {
        if i + 2 < set.len() && set[i + 1] == '-' {
            found |= (set[i]..=set[i + 2]).contains(&c);
            i += 3;
        } else {
            found |= set[i] == c;
            i += 1;
        }
    }
    (found != negated).then_some(end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_patterns() {
        let m = |p: &str, n: &str| matches(&p.chars().collect::<Vec<_>>(), &n.chars().collect::<Vec<_>>());
        assert!(m("*.ttf", "a.ttf") && m("*", "") && m("a*b*c", "aXbXbYc") && m("?é", "xé"));
        assert!(m("[a-c]x", "bx") && m("[!a-c]x", "dx") && m("[]]", "]"));
        assert!(!m("*.ttf", "a.ttx") && !m("a?", "a") && !m("[a-c]", "d") && !m("[a", "a"));
    }
}
