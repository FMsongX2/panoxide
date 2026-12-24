//! Package document and tables of contents.

use super::metadata::{Creator, Metadata};
use super::tree::{elem, escape, Elem};
use super::Version;
use panoxide_core::ast::{Attr, Inline};
use panoxide_core::media::mime_type_for;
use panoxide_core::time;
use panoxide_core::util::stringify;
use panoxide_core::walk::Visitor;
use panoxide_writer::TocEntry;
use std::fmt::Write;

/// A page of the book.
pub struct Page {
    /// Path below the root of the book.
    pub path: String,
    pub contents: String,
}

/// Identifier of a file: its name, with other characters replaced.
pub fn file_id(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ok = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    name.chars().map(|c| if ok(c) { c } else { '_' }).collect()
}

pub struct Package<'a> {
    pub version: Version,
    pub metadata: &'a Metadata,
    /// Whether the document has a title.
    pub has_title: bool,
    pub toc_title: &'a str,
    pub show_toc: bool,
    pub stylesheets: &'a [(String, Vec<u8>)],
    pub cover: Option<&'a Page>,
    /// Path of the image on the cover.
    pub cover_image: Option<&'a str>,
    pub title_page: Option<&'a Page>,
    pub chapters: &'a [Page],
    /// Paths of images and other media, in order of the manifest.
    pub media: &'a [String],
    pub fonts: &'a [(String, Vec<u8>)],
}

impl Package<'_> {
    pub fn write(&self) -> Vec<u8> {
        let v3 = self.version == Version::V3;
        let m = self.metadata;
        elem("package")
            .attr("version", if v3 { "3.0" } else { "2.0" })
            .attr("xmlns", "http://www.idpf.org/2007/opf")
            .attr_opt("xml:lang", v3.then_some(m.language.as_str()))
            .attr("unique-identifier", "epub-id-1")
            .attr_opt(
                "prefix",
                v3.then_some("ibooks: http://vocabulary.itunes.apple.com/rdf/ibooks/vocabulary-extensions-1.0/"),
            )
            .child(self.metadata())
            .child(self.manifest())
            .child(self.spine())
            .child(self.guide())
            .document()
    }

    fn metadata(&self) -> Elem {
        let v3 = self.version == Version::V3;
        let m = self.metadata;
        let mut out = Vec::new();
        for (i, x) in m.identifiers.iter().enumerate() {
            let id = format!("epub-id-{}", i + 1);
            let scheme = x.scheme.as_deref();
            out.push(
                elem("dc:identifier")
                    .attr("id", &id)
                    .attr_opt("opf:scheme", scheme.filter(|_| !v3))
                    .text(&x.text),
            );
            if let (true, Some(scheme)) = (v3, scheme) {
                let code = identifier_code(scheme);
                out.push(refine(&id, "identifier-type").attr("scheme", "onix:codelist5").text(code));
            }
        }
        for (i, x) in m.titles.iter().enumerate() {
            let id = format!("epub-title-{}", i + 1);
            let file_as = x.file_as.as_deref();
            out.push(
                elem("dc:title").attr("id", &id).attr_opt("opf:file-as", file_as.filter(|_| !v3)).text(&x.text),
            );
            if v3 {
                out.extend(file_as.map(|f| refine(&id, "file-as").text(f)));
                out.extend(x.kind.as_ref().map(|k| refine(&id, "title-type").text(k)));
            }
        }
        if v3 {
            out.extend(m.dates.first().map(|d| elem("dc:date").attr("id", "epub-date").text(&d.text)));
        } else {
            for (i, d) in m.dates.iter().enumerate() {
                out.push(
                    elem("dc:date")
                        .attr("id", format!("epub-date-{}", i + 1))
                        .attr_opt("opf:event", d.event.as_deref())
                        .text(&d.text),
                );
            }
        }
        out.push(elem("dc:language").text(&m.language));
        let property = if v3 { "property" } else { "name" };
        for (k, v) in &m.ibooks {
            out.push(elem("meta").attr(property, format!("ibooks:{k}")).text(v));
        }
        let mut creators = |list: &[Creator], name: &'static str, id: &str| {
            for (i, c) in list.iter().enumerate() {
                let id = format!("{id}-{}", i + 1);
                let (file_as, role) = (c.file_as.as_deref(), c.role.as_deref());
                out.push(
                    elem(name)
                        .attr("id", &id)
                        .attr_opt("opf:file-as", file_as.filter(|_| !v3))
                        .attr_opt("opf:role", role.filter(|_| !v3))
                        .text(&c.text),
                );
                if v3 {
                    out.extend(file_as.map(|f| refine(&id, "file-as").text(f)));
                    out.extend(role.map(|r| refine(&id, "role").attr("scheme", "marc:relators").text(r)));
                }
            }
        };
        creators(&m.creators, "dc:creator", "epub-creator");
        creators(&m.contributors, "dc:contributor", "epub-contributor");
        for (i, s) in m.subjects.iter().enumerate() {
            let id = format!("subject-{}", i + 1);
            out.push(elem("dc:subject").attr("id", &id).text(&s.text));
            if let (true, Some(authority)) = (v3, &s.authority) {
                out.push(refine(&id, "authority").text(authority));
                out.extend(s.term.as_ref().map(|t| refine(&id, "term").text(t)));
            }
        }
        for (name, value) in [
            ("dc:description", &m.description),
            ("dc:type", &m.kind),
            ("dc:format", &m.format),
            ("dc:publisher", &m.publisher),
            ("dc:source", &m.source),
            ("dc:relation", &m.relation),
            ("dc:coverage", &m.coverage),
            ("dc:rights", &m.rights),
        ] {
            out.extend(value.as_ref().map(|v| elem(name).text(v)));
        }
        out.extend(self.cover_image.map(|c| elem("meta").attr("name", "cover").attr("content", file_id(c))));
        if v3 {
            let now = time::iso8601(time::timestamp());
            out.push(elem("meta").attr("property", "dcterms:modified").text(now));
        }
        let collection = "epub-collection-1";
        let refine_collection =
            |what: &str| elem("meta").attr("refines", format!("#{collection}")).attr(property, what);
        if let Some(c) = &m.collection {
            out.push(elem("meta").attr(property, "belongs-to-collection").attr("id", collection).text(c));
            out.push(refine_collection("collection-type").text("series"));
        }
        out.extend(m.group_position.as_ref().map(|p| refine_collection("group-position").text(p)));
        if v3 {
            for (name, values) in [
                ("schema:accessMode", &m.access_modes[..]),
                ("schema:accessModeSufficient", &m.access_modes_sufficient),
                ("schema:accessibilityFeature", &m.accessibility_features),
                ("schema:accessibilityHazard", &m.accessibility_hazards),
                ("schema:accessibilitySummary", m.accessibility_summary.as_slice()),
            ] {
                out.extend(values.iter().map(|v| elem("meta").attr("property", name).text(v)));
            }
        }
        elem("metadata")
            .attr("xmlns:dc", "http://purl.org/dc/elements/1.1/")
            .attr("xmlns:opf", "http://www.idpf.org/2007/opf")
            .children(out)
    }

    fn manifest(&self) -> Elem {
        let v3 = self.version == Version::V3;
        let item = |id: String, path: &str, mime: &str| {
            elem("item").attr("id", id).attr("href", path).attr("media-type", mime)
        };
        let page = |p: &Page| {
            let used: Vec<&str> =
                [("<math", "mathml"), ("<svg", "svg")].iter().filter(|(t, _)| p.contents.contains(t)).map(|(_, n)| *n).collect();
            item(file_id(&p.path), &p.path, "application/xhtml+xml")
                .attr_opt("properties", (v3 && !used.is_empty()).then(|| used.join(" ")))
        };
        let media = |path: &String| {
            let known = |m: &&str| ["image/", "audio/", "video/"].iter().any(|t| m.starts_with(t));
            let mime = mime_type_for(path).filter(known).unwrap_or("application/octet-stream");
            let cover = v3 && self.cover_image == Some(path);
            let e = elem("item").attr_opt("properties", cover.then_some("cover-image"));
            e.attr("id", file_id(path)).attr("href", path).attr("media-type", mime)
        };
        elem("manifest")
            .child(item("ncx".into(), "toc.ncx", "application/x-dtbncx+xml"))
            .child(
                item("nav".into(), "nav.xhtml", "application/xhtml+xml")
                    .attr_opt("properties", v3.then_some("nav")),
            )
            .children(self.stylesheets.iter().enumerate().map(|(i, (path, _))| {
                item(format!("stylesheet{}", i + 1), path, "text/css")
            }))
            .children(self.cover.iter().chain(&self.title_page).copied().chain(self.chapters).map(page))
            .children(self.media.iter().map(media))
            .children(self.fonts.iter().map(|(path, _)| {
                item(file_id(path), path, mime_type_for(path).unwrap_or_default())
            }))
    }

    fn spine(&self) -> Elem {
        let item = |p: &Page| elem("itemref").attr("idref", file_id(&p.path));
        elem("spine")
            .attr("toc", "ncx")
            .attr_opt("page-progression-direction", self.metadata.direction.filter(|_| self.version == Version::V3))
            .children(self.cover.map(item))
            .children(self.title_page.map(|p| item(p).attr("linear", if self.has_title { "yes" } else { "no" })))
            .children(self.show_toc.then(|| elem("itemref").attr("idref", "nav")))
            .children(self.chapters.iter().map(item))
    }

    fn guide(&self) -> Elem {
        let reference = |kind: &str, title: &str, path: &str| {
            elem("reference").attr("type", kind).attr("title", title).attr("href", path)
        };
        elem("guide")
            .child(reference("toc", self.toc_title, "nav.xhtml"))
            .children(self.cover.map(|p| reference("cover", "Cover", &p.path)))
    }
}

fn refine(id: &str, property: &str) -> Elem {
    elem("meta").attr("refines", format!("#{id}")).attr("property", property)
}

/// Code for an identifier scheme in ONIX code list 5.
fn identifier_code(scheme: &str) -> &'static str {
    match scheme {
        "ISBN-10" => "02",
        "GTIN-13" => "03",
        "UPC" => "04",
        "ISMN-10" => "05",
        "DOI" => "06",
        "LCCN" => "13",
        "GTIN-14" => "14",
        "ISBN-13" => "15",
        "Legal deposit number" => "17",
        "URN" => "22",
        "OCLC number" => "23",
        "Co-publisher's ISBN-13" | "Co-publisher’s ISBN-13" => "24",
        "ISMN-13" => "25",
        "ISBN-A" => "26",
        "JP e-code" => "27",
        "OLCC number" => "28",
        "JP Magazine ID" => "29",
        "UPC-12+5" => "30",
        "BNF Control number" => "31",
        "ISSN-13" => "34",
        "ARK" => "35",
        "Digital file internal version number" => "36",
        _ => "01",
    }
}

/// The table of contents for EPUB 2.
pub struct Ncx<'a> {
    pub identifier: &'a str,
    pub title: &'a str,
    /// Text and path of the title page.
    pub title_page: Option<(&'a str, &'a str)>,
    /// Identifier of the cover image.
    pub cover: Option<String>,
    pub toc: &'a [TocEntry],
    pub depth: i64,
}

impl Ncx<'_> {
    pub fn write(&self) -> Vec<u8> {
        let meta = |name: &str, content: &str| elem("meta").attr("name", name).attr("content", content);
        let mut number = 0;
        elem("ncx")
            .attr("version", "2005-1")
            .attr("xmlns", "http://www.daisy.org/z3986/2005/ncx/")
            .child(
                elem("head")
                    .child(meta("dtb:uid", self.identifier))
                    .child(meta("dtb:depth", "1"))
                    .child(meta("dtb:totalPageCount", "0"))
                    .child(meta("dtb:maxPageNumber", "0"))
                    .children(self.cover.as_deref().map(|c| meta("cover", c))),
            )
            .child(elem("docTitle").child(elem("text").text(self.title)))
            .child(
                elem("navMap")
                    .children(self.title_page.map(|(title, path)| point(0, title.into(), path)))
                    .children(self.points(self.toc, &mut number)),
            )
            .document()
    }

    fn points(&self, entries: &[TocEntry], number: &mut usize) -> Vec<Elem> {
        let mut out = Vec::new();
        for e in entries.iter().filter(|e| e.level <= self.depth) {
            *number += 1;
            let mut title = e.number.as_ref().map(|n| format!("{n} ")).unwrap_or_default();
            title.push_str(&stringify(&e.title));
            let p = point(*number, title, &format!("text/{}", e.path));
            out.push(p.children(self.points(&e.children, number)));
        }
        out
    }
}

fn point(number: usize, title: String, path: &str) -> Elem {
    elem("navPoint")
        .attr("id", format!("navPoint-{number}"))
        .child(elem("navLabel").child(elem("text").text(title)))
        .child(elem("content").attr("src", path))
}

/// Writes nested lists of links to the entries up to level `depth`. `render`
/// writes headings as XHTML.
pub fn nav_list(
    entries: &[TocEntry],
    depth: i64,
    number: &mut usize,
    render: &mut dyn FnMut(&TocEntry) -> panoxide_core::Result<String>,
    out: &mut String,
) -> panoxide_core::Result<()> {
    let mut any = false;
    for e in entries.iter().filter(|e| e.level <= depth) {
        if !any {
            out.push_str("<ol class=\"toc\">");
            any = true;
        }
        *number += 1;
        let _ = write!(out, "<li id=\"toc-li-{number}\"><a href=\"text/{}\"", escape(&e.path));
        match render(e)? {
            s if s.is_empty() => out.push_str(" />"),
            s => {
                let _ = write!(out, ">{s}</a>");
            }
        }
        nav_list(&e.children, depth, number, render, out)?;
        out.push_str("</li>");
    }
    if any {
        out.push_str("</ol>");
    }
    Ok(())
}

/// A heading for use inside of a link: without links and footnotes.
pub fn link_text(v: &[Inline]) -> Vec<Inline> {
    let mut v = without_notes(v.to_vec());
    let mut links = Replace(|i: &mut Inline| {
        if let Inline::Link(_, v, _) = i {
            *i = Inline::Span(Attr::default(), std::mem::take(v));
        }
    });
    links.inlines(&mut v);
    v
}

pub fn without_notes(mut v: Vec<Inline>) -> Vec<Inline> {
    let mut notes = Replace(|i: &mut Inline| {
        if let Inline::Note(_) = i {
            *i = Inline::Str(String::new());
        }
    });
    notes.inlines(&mut v);
    v
}

struct Replace<F>(F);

impl<F: FnMut(&mut Inline)> Visitor for Replace<F> {
    fn inline(&mut self, i: &mut Inline) {
        (self.0)(i);
    }
}
