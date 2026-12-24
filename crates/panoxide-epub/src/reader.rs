//! EPUB reader: the spine's documents one after another, with links between
//! them turned into links within the resulting document.

use panoxide_core::ast::*;
use panoxide_core::media::mime_type_for;
use panoxide_core::resource::percent_decode;
use panoxide_core::walk::{walk_doc, Visitor};
use panoxide_core::xml::{parse_document, Element};
use panoxide_core::{ext, Env, Error, Input, ReaderOptions, Result};
use panoxide_html_reader::uri::UriRef;
use std::collections::HashMap;
use std::io::{Cursor, Read};

const OPF: &str = "http://www.idpf.org/2007/opf";
const DC: &str = "http://purl.org/dc/elements/1.1/";

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// Reads `epub`.
pub fn read_epub(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    // Pandoc keeps raw HTML here even when the extension is turned off.
    let extensions = opts.extensions.with(ext::RAW_HTML);
    let opts = &ReaderOptions { preserve_tabs: true, extensions, ..opts.clone() };
    let bytes = input.bytes();
    let mut archive = Archive::new(Cursor::new(bytes)).map_err(|_| {
        let reason =
            if bytes.is_empty() { "not enough bytes" } else { "Did not find end of central directory signature" };
        Error::Parse(format!("Couldn't extract ePub file: {reason}"))
    })?;

    let package_path = package_path(&mut archive, opts)?;
    let root = package_path.rfind('/').map_or("", |n| &package_path[..n]);
    let package = parse_document(&read_text(&mut archive, &package_path)?, opts, &package_path)?;
    let metadata = child(&package, "metadata")?;
    let manifest = Manifest::parse(child(&package, "manifest")?)?;
    let spine = spine(child(&package, "spine")?, &manifest)?;

    let mut blocks = Vec::new();
    if let Some(cover) = cover(metadata, &manifest) {
        blocks.push(Block::Para(vec![image(cover)]));
    }
    for item in &spine {
        let file = file_name(item.href);
        let marker = Attr(file.to_string(), Vec::new(), Vec::new());
        blocks.push(Block::Para(vec![Inline::Span(marker, Vec::new())]));
        match item.media_type {
            "application/xhtml+xml" => {
                let html = read_text(&mut archive, &in_root(root, item.href))?;
                let mut doc = panoxide_html_reader::read_html(&Input::Text(html), opts, env)?;
                doc.meta.clear();
                let dir = item.href.rfind('/').map_or("", |n| &item.href[..n]);
                walk_doc(&mut Localize { file, dir }, &mut doc);
                blocks.extend(doc.blocks);
            }
            "image/gif" | "image/jpeg" | "image/png" => blocks.push(Block::Para(vec![image(item.href)])),
            _ => {}
        }
    }
    let mut doc = Pandoc::new(document_meta(metadata), blocks);
    let files = spine.iter().map(|i| file_name(i.href)).collect();
    let mut finish = Finish { files, root, archive: &mut archive, manifest: &manifest, env };
    finish.blocks(&mut doc.blocks);
    Ok(doc)
}

fn image(url: &str) -> Inline {
    Inline::Image(Attr::empty(), Vec::new(), Target(url.to_string(), String::new()))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Archive path of a manifest reference.
fn in_root(root: &str, href: &str) -> String {
    normalize(root, &percent_decode(href))
}

/// Joins and normalizes paths; leading `..` components are kept.
fn normalize(dir: &str, path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|p| *p != "..") => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

fn read_entry(archive: &mut Archive, path: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(path).ok()?;
    let mut data = Vec::new();
    entry.read_to_end(&mut data).ok()?;
    Some(data)
}

fn read_text(archive: &mut Archive, path: &str) -> Result<String> {
    let data = read_entry(archive, path).ok_or_else(|| Error::Parse(format!("No entry on path: {path}")))?;
    let text = String::from_utf8(data).map_err(|e| {
        let byte = e.as_bytes()[e.utf8_error().valid_up_to()];
        Error::Io(format!("Cannot decode byte '\\x{byte:x}' in {path}: Invalid UTF-8 stream"))
    })?;
    Ok(if text.contains('\r') { text.replace('\r', "") } else { text })
}

fn package_path(archive: &mut Archive, opts: &ReaderOptions) -> Result<String> {
    const CONTAINER: &str = "META-INF/container.xml";
    let container = parse_document(&read_text(archive, CONTAINER)?, opts, CONTAINER)?;
    if container.ns.is_none() {
        return Err(Error::Parse("xmlns not in namespaces".into()));
    }
    let rootfile = container
        .find(&|e| e.is("rootfile") && e.ns == container.ns)
        .ok_or_else(|| missing("rootfile", container.ns.as_deref()))?;
    attr(rootfile, "full-path").map(str::to_string)
}

fn missing(name: &str, ns: Option<&str>) -> Error {
    let ns = ns.map_or("Nothing".to_string(), |n| format!("Just {n:?}"));
    Error::Parse(format!("Unable to find element: QName {{qName = {name:?}, qURI = {ns}, qPrefix = Nothing}}"))
}

fn child<'a>(package: &'a Element, name: &str) -> Result<&'a Element> {
    package.find(&|e| e.is(name) && e.ns.as_deref() == Some(OPF)).ok_or_else(|| missing(name, Some(OPF)))
}

fn attr<'a>(e: &'a Element, name: &str) -> Result<&'a str> {
    e.attr(name).ok_or_else(|| Error::Parse("findAttr".into()))
}

struct Item<'a> {
    href: &'a str,
    media_type: &'a str,
    properties: &'a str,
}

struct Manifest<'a> {
    items: Vec<Item<'a>>,
    by_id: HashMap<&'a str, usize>,
}

impl<'a> Manifest<'a> {
    fn parse(e: &'a Element) -> Result<Self> {
        let mut m = Manifest { items: Vec::new(), by_id: HashMap::new() };
        for i in e.children("item") {
            let id = attr(i, "id")?;
            let item = Item {
                href: attr(i, "href")?,
                media_type: attr(i, "media-type")?,
                properties: i.attr_or_empty("properties"),
            };
            m.by_id.insert(id, m.items.len());
            m.items.push(item);
        }
        Ok(m)
    }

    fn get(&self, id: &str) -> Option<&Item<'a>> {
        self.by_id.get(id).map(|&i| &self.items[i])
    }
}

/// Items in reading order, without those marked as outside of it.
fn spine<'m, 'a>(e: &Element, manifest: &'m Manifest<'a>) -> Result<Vec<&'m Item<'a>>> {
    let mut out = Vec::new();
    for i in e.children("itemref") {
        let Some(id) = i.attr("idref").filter(|_| i.attr("linear").unwrap_or("yes") == "yes") else { continue };
        out.push(manifest.get(id).ok_or_else(|| Error::Parse("parseSpine".into()))?);
    }
    Ok(out)
}

/// Reference to the cover image: `<meta name="cover">` or a manifest property.
fn cover<'a>(metadata: &'a Element, manifest: &Manifest<'a>) -> Option<&'a str> {
    let meta = metadata.children("meta").find(|m| m.attr("name") == Some("cover")).and_then(|m| m.attr("content"));
    if let Some(id) = meta {
        return Some(manifest.get(id).map_or(id, |i| i.href));
    }
    let is_cover = |i: &&Item| i.properties.split_whitespace().any(|p| p == "cover-image");
    manifest.items.iter().find(is_cover).map(|i| i.href)
}

/// Dublin Core elements; repeated ones become a list in reverse order.
fn document_meta(metadata: &Element) -> Meta {
    let mut meta = Meta::new();
    for e in metadata.elements().filter(|e| e.ns.as_deref() == Some(DC)) {
        let name = if e.is("creator") { "author" } else { &e.name };
        let new = MetaValue::MetaInlines(vec![Inline::Str(e.own_text())]);
        match meta.get_mut(name) {
            Some(MetaValue::MetaList(l)) => l.insert(0, new),
            Some(old) => *old = MetaValue::MetaList(vec![new, old.clone()]),
            None => {
                meta.insert(name.to_string(), new);
            }
        }
    }
    meta
}

/// Makes identifiers and references of one document unique in the whole book.
struct Localize<'a> {
    file: &'a str,
    dir: &'a str,
}

impl Localize<'_> {
    fn attr(&self, a: &mut Attr) {
        if !a.0.is_empty() {
            a.0 = format!("{}_{}", self.file, a.0);
        }
        a.2.retain(|(k, _)| k != "epub:type");
    }

    /// `file#id` becomes `file_id`, the identifier it has in the book.
    fn link(&self, url: &str) -> Option<String> {
        let u = UriRef::parse(url).filter(|u| u.is_relative_path() && u.query().is_empty())?;
        let id = u.fragment()?;
        if id.is_empty() {
            return Some(String::new());
        }
        let file = if u.path().is_empty() { self.file } else { file_name(u.path()) };
        Some(format!("{file}_{id}"))
    }
}

impl Visitor for Localize<'_> {
    fn inline(&mut self, i: &mut Inline) {
        match i {
            Inline::Span(a, _) | Inline::Code(a, _) => self.attr(a),
            Inline::Link(a, _, target) => {
                self.attr(a);
                if let Some(url) = self.link(&target.0) {
                    target.0 = url;
                }
            }
            Inline::Image(_, _, target) if !target.0.starts_with(['/']) && !target.0.starts_with("data:") => {
                target.0 = normalize(self.dir, &target.0);
            }
            _ => {}
        }
    }

    fn block(&mut self, b: &mut Block) {
        if let Block::Header(_, a, _) | Block::Div(a, _) | Block::CodeBlock(a, _) = b {
            self.attr(a);
        }
    }
}

/// Marks links to documents of the book as internal and collects the images.
struct Finish<'a, 'z> {
    files: Vec<&'a str>,
    root: &'a str,
    archive: &'a mut Archive<'z>,
    manifest: &'a Manifest<'a>,
    env: &'a mut Env,
}

impl Visitor for Finish<'_, '_> {
    fn inline(&mut self, i: &mut Inline) {
        match i {
            Inline::Link(_, _, Target(url, _)) if self.files.iter().any(|f| url.starts_with(f)) => url.insert(0, '#'),
            Inline::Image(_, _, Target(url, _)) if self.env.media.get(url).is_none() => {
                if let Some(data) = read_entry(self.archive, &in_root(self.root, url)) {
                    let listed = || self.manifest.items.iter().find(|i| i.href == url).map(|i| i.media_type);
                    let mime = mime_type_for(url).or_else(listed).unwrap_or("application/octet-stream");
                    self.env.media.insert(url.clone(), mime, data);
                }
            }
            _ => {}
        }
    }
}
