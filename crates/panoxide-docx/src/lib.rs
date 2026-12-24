//! Writers: docx.
//!
//! The package is assembled from a reference document (`--reference-doc`, the
//! user's `reference.docx`, or the built-in one), whose styles, headers,
//! footers, settings and page layout are kept, and a new body.

mod body;
mod image;
mod numbering;
mod package;
mod props;
mod reference;
mod settings;
mod styles;
mod table;
mod xml;

use crate::body::{lines, Writer};
use crate::image::Images;
use crate::package::Archive;
use crate::props::meta_inlines;
use crate::styles::{Kind, Styles};
use crate::xml::{escape, pretty, qname, w_attr, DECLARATION};
use panoxide_core::ast::{Block, Inline, MetaValue, Pandoc};
use panoxide_core::lang::{document_lang, Lang};
use panoxide_core::media::mime_type_for;
use panoxide_core::translations::Term;
use panoxide_core::util::stringify_meta;
use panoxide_core::xml::Element;
use panoxide_core::{Env, Highlighting, Output, Result, TopLevelDivision, WriterOptions};
use panoxide_layout::{literal, Doc};
use panoxide_template::{Context as Fields, Val};
use panoxide_writer::{make_sections, SectionOptions};
use std::collections::HashSet;
use std::fmt::Write;

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const WORDPROCESSING: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
/// Namespaces declared by the parts written here.
const NAMESPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:w10=\"urn:schemas-microsoft-com:office:word\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"";

/// The lines above footnotes.
const SEPARATORS: &str = "<w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator /></w:r></w:p></w:footnote><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator /></w:r></w:p></w:footnote>";

/// Parts every document has, in the order of their relationships.
const PARTS: [(&str, &str); 8] = [
    ("numbering", "numbering.xml"),
    ("styles", "styles.xml"),
    ("settings", "settings.xml"),
    ("webSettings", "webSettings.xml"),
    ("fontTable", "fontTable.xml"),
    ("theme", "theme/theme1.xml"),
    ("footnotes", "footnotes.xml"),
    ("comments", "comments.xml"),
];

/// Reference document, with the default one supplying what it lacks.
struct Reference {
    user: Archive,
    default: Archive,
}

impl Reference {
    fn load(opts: &WriterOptions, env: &mut Env) -> Result<Reference> {
        let default = match env.data_file("reference.docx") {
            Some(bytes) => Archive::read(&bytes)?,
            None => reference::builtin(),
        };
        let user = match &opts.reference_doc {
            Some(path) => Archive::read(&panoxide_core::resource::fetch(path, env)?.0)?,
            None => default.clone(),
        };
        Ok(Reference { user, default })
    }

    fn part(&self, path: &str) -> &[u8] {
        self.user.get(path).or_else(|| self.default.get(path)).unwrap_or_default()
    }

    fn xml(&self, path: &str) -> Result<Element> {
        if let Some(e) = self.user.xml(path)? {
            return Ok(e);
        }
        Ok(self.default.xml(path)?.unwrap_or_default())
    }
}

/// The document used without `--reference-doc`, as a file to start from
/// (`--print-default-data-file reference.docx`).
pub fn default_reference_doc() -> Result<Vec<u8>> {
    let Output::Bytes(empty) = write_docx(&Pandoc::new(Default::default(), Vec::new()), &WriterOptions::default(), &mut Env::default())? else {
        return Ok(Vec::new());
    };
    let mut package = Archive::read(&empty)?;
    let sample = reference::builtin();
    for (path, data) in &mut package.entries {
        if path == "word/document.xml" {
            *data = sample.get(path).unwrap_or_default().to_vec();
        }
    }
    package.write()
}

/// Writes `docx`.
pub fn write_docx(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let reference = Reference::load(opts, env)?;
    let layout = reference.xml("word/document.xml")?;
    let section = layout.find(&|e| e.name == "sectPr");
    let style_root = reference.xml("word/styles.xml")?;

    // Headers, footers and their images keep their relationships; new ones are numbered after them.
    let old_links = reference.user.xml("word/_rels/document.xml.rels")?.unwrap_or_default();
    let kept: Vec<&Element> = old_links
        .elements()
        .filter(|r| matches!(link_type(r), "header" | "footer" | "image"))
        .collect();
    let first_id = kept
        .iter()
        .filter_map(|r| r.attr("Id")?.strip_prefix("rId")?.parse::<i64>().ok())
        .max()
        .unwrap_or(0);

    let mut doc = doc.clone();
    let images = Images::load(&mut doc, env);
    body::separate_formulas(&mut doc);
    let mut w = Writer::new(opts, env, Styles::new(&style_root), images, first_id + PARTS.len() as i64);
    w.text_width = section.and_then(text_width).unwrap_or(w.text_width);
    if matches!(opts.top_level_division, TopLevelDivision::Chapter | TopLevelDivision::Part) {
        w.section_break = Some(section.map_or(DEFAULT_SECTION.into(), |s| section_properties(s).to_xml()));
    }
    let lang_tag = document_lang(opts, &doc.meta);
    let lang = lang_tag.as_deref().and_then(|l| Lang::parse_or_warn(l, w.env));
    w.lang = lang_tag.clone().filter(|_| lang.is_some());
    w.ctx.lang = lang_tag;
    w.ctx.rtl = opts.variables.get("dir").and_then(|v| v.as_str()).map(str::to_string)
        .or_else(|| doc.meta.get("dir").map(stringify_meta))
        .is_some_and(|d| d == "rtl");
    w.ctx.refresh();

    let document = document_xml(&doc, &mut w, section)?;

    let comments = w.comments()?;
    let Writer { styles, lists, notes, links, images, .. } = w;
    let mut out = Archive::default();
    let media: Vec<_> = images.used.into_values().collect();
    let extra = extra_parts(&reference.user, &kept);
    out.add("[Content_Types].xml", content_types(&kept, &media, &extra));
    out.add("_rels/.rels", package_links());
    out.add("word/document.xml", document);

    let mut rels = String::new();
    for (i, (kind, target)) in PARTS.iter().enumerate() {
        let id = first_id + (PARTS.len() - i) as i64;
        let _ = write!(rels, "<Relationship Type=\"{RELATIONSHIPS}/{kind}\" Id=\"rId{id}\" Target=\"{target}\" />");
    }
    kept.iter().for_each(|r| rels += &r.to_xml());
    for m in &media {
        let _ = write!(
            rels,
            "<Relationship Type=\"{RELATIONSHIPS}/image\" Id=\"{}\" Target=\"{}\" />",
            m.id,
            m.path()
        );
    }
    let mut external = String::new();
    for (url, id) in &links {
        let _ = write!(
            external,
            "<Relationship Type=\"{RELATIONSHIPS}/hyperlink\" Id=\"{id}\" Target=\"{}\" TargetMode=\"External\" />",
            escape(url)
        );
    }
    out.add("word/_rels/document.xml.rels", relationships(&(rels + &external)));
    out.add("word/_rels/footnotes.xml.rels", relationships(&external));

    out.add("word/numbering.xml", numbering::numbering_xml(&reference.xml("word/numbering.xml")?, &lists));
    let highlighting = match &opts.highlighting {
        Highlighting::None | Highlighting::Idiomatic => None,
        Highlighting::Style(name) => panoxide_highlight::style(name).ok(),
    };
    out.add("word/styles.xml", styles.styles_xml(style_root, highlighting.as_ref(), lang.as_ref()));

    let mut footnotes = String::from(SEPARATORS);
    notes.iter().for_each(|n| footnotes += n);
    out.add("word/footnotes.xml", root("w:footnotes", NAMESPACES, &footnotes));
    out.add("word/comments.xml", root("w:comments", NAMESPACES, &comments));
    out.add("docProps/core.xml", props::core(&doc.meta));
    out.add("docProps/custom.xml", props::custom(&doc.meta));
    out.add(
        "word/settings.xml",
        settings::merge(
            &reference.default.xml("word/settings.xml")?.unwrap_or_default(),
            &reference.user.xml("word/settings.xml")?.unwrap_or_default(),
        ),
    );
    for path in ["docProps/app.xml", "word/theme/theme1.xml", "word/fontTable.xml", "word/webSettings.xml"] {
        out.add(path, reference.part(path));
    }
    for m in media {
        out.add(format!("word/{}", m.path()), m.data);
    }
    for (path, data) in reference.user.entries {
        if extra.contains(&path) {
            out.add(path, data);
        }
    }
    out.write().map(Output::Bytes)
}

/// Section properties of documents whose reference has none.
const DEFAULT_SECTION: &str = "<w:sectPr><w:footnotePr><w:numRestart w:val=\"eachSect\" /></w:footnotePr></w:sectPr>";

/// The section properties without white space between their elements.
fn section_properties(e: &Element) -> Element {
    let mut e = e.clone();
    e.nodes.retain(|n| n.elem().is_some());
    e
}

/// Width between the margins in points.
fn text_width(section: &Element) -> Option<f64> {
    let size = |e: &Element, name| w_attr(e, name)?.parse::<i64>().ok();
    let page = section.child("pgSz")?;
    let margins = section.child("pgMar")?;
    let width = size(page, "w")? - size(margins, "left")? - size(margins, "right")?;
    Some((width / 20) as f64)
}

fn root(name: &str, attrs: &str, content: &str) -> String {
    if content.is_empty() {
        format!("{DECLARATION}<{name} {attrs} />")
    } else {
        format!("{DECLARATION}<{name} {attrs}>{content}</{name}>")
    }
}

fn relationships(content: &str) -> String {
    root("Relationships", &format!("xmlns=\"{PACKAGE_RELATIONSHIPS}\""), content)
}

fn package_links() -> String {
    let links = [
        ("rId1", format!("{RELATIONSHIPS}/officeDocument"), "word/document.xml"),
        ("rId4", format!("{RELATIONSHIPS}/extended-properties"), "docProps/app.xml"),
        ("rId3", format!("{PACKAGE_RELATIONSHIPS}/metadata/core-properties"), "docProps/core.xml"),
        ("rId5", format!("{RELATIONSHIPS}/custom-properties"), "docProps/custom.xml"),
    ];
    let mut s = String::new();
    for (id, kind, target) in links {
        let _ = write!(s, "<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\" />");
    }
    relationships(&s)
}

/// Files of the reference document that are copied: headers and footers, the
/// relationships of parts, and the pictures and fonts they refer to.
fn extra_parts(reference: &Archive, kept: &[&Element]) -> HashSet<String> {
    let mut paths: HashSet<String> =
        kept.iter().filter_map(|r| r.attr("Target")).map(|t| package::resolve("word", t)).collect();
    for (path, _) in &reference.entries {
        let Some(name) = path.strip_prefix("word/") else { continue };
        let links = name.strip_prefix("_rels/").is_some_and(|n| {
            n.ends_with(".xml.rels") && !["document.xml.rels", "footnotes.xml.rels"].contains(&n)
        });
        if links || name.starts_with("media/") || name.starts_with("fonts/") {
            paths.insert(path.clone());
        }
    }
    paths
}

/// Last part of the type of a relationship.
fn link_type(r: &Element) -> &str {
    r.attr("Type").and_then(|t| t.rsplit('/').next()).unwrap_or_default()
}

fn content_types(kept: &[&Element], media: &[image::Media], extra: &HashSet<String>) -> String {
    let mut s = String::from("<Default Extension=\"xml\" ContentType=\"application/xml\" /><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\" /><Default Extension=\"odttf\" ContentType=\"application/vnd.openxmlformats-officedocument.obfuscatedFont\" />");
    let mut part = |path: &str, kind: &str| {
        let _ = write!(s, "<Override PartName=\"/{}\" ContentType=\"{}\" />", escape(path), escape(kind));
    };
    for (path, kind) in [
        ("webSettings.xml", "webSettings"),
        ("numbering.xml", "numbering"),
        ("settings.xml", "settings"),
        ("theme/theme1.xml", ""),
        ("fontTable.xml", "fontTable"),
    ] {
        let kind = match kind {
            "" => "application/vnd.openxmlformats-officedocument.theme+xml".into(),
            k => format!("{WORDPROCESSING}.{k}+xml"),
        };
        part(&format!("word/{path}"), &kind);
    }
    part("docProps/app.xml", "application/vnd.openxmlformats-officedocument.extended-properties+xml");
    part("docProps/core.xml", "application/vnd.openxmlformats-package.core-properties+xml");
    part("docProps/custom.xml", "application/vnd.openxmlformats-officedocument.custom-properties+xml");
    part("word/styles.xml", &format!("{WORDPROCESSING}.styles+xml"));
    part("word/document.xml", &format!("{WORDPROCESSING}.document.main+xml"));
    part("word/comments.xml", &format!("{WORDPROCESSING}.comments+xml"));
    part("word/footnotes.xml", &format!("{WORDPROCESSING}.footnotes+xml"));
    for (kind, r) in ["header", "footer"].iter().flat_map(|k| kept.iter().filter(|r| link_type(r) == *k).map(move |r| (k, r))) {
        part(&format!("word/{}", r.attr_or_empty("Target")), &format!("{WORDPROCESSING}.{kind}+xml"));
    }
    for m in media {
        part(&format!("word/{}", m.path()), &m.mime_type);
    }
    let mut pictures: Vec<_> = extra.iter().filter(|p| p.starts_with("word/media/") && !p.ends_with('/')).collect();
    pictures.sort();
    for p in pictures {
        part(p, mime_type_for(p).unwrap_or("application/octet-stream"));
    }
    root("Types", "xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"", &s)
}

/// `word/document.xml`, through the template.
fn document_xml(doc: &Pandoc, w: &mut Writer, section: Option<&Element>) -> Result<String> {
    let opts = w.opts;
    let mut fields = Fields::new();
    let blocks = match doc.meta.get("abstract") {
        Some(MetaValue::MetaBlocks(bs)) => bs.clone(),
        v => meta_inlines(v).map_or(Vec::new(), |v| vec![Block::Plain(v)]),
    };
    let style = w.styles.id(Kind::Paragraph, "Abstract");
    let mut parts = Vec::new();
    w.scoped(|c| c.para_style = Some(style), |w| w.blocks(&blocks, &mut parts))?;
    fields.set("abstract", literal(&lines(&parts)));
    for name in ["title", "subtitle"] {
        let runs = runs(w, &meta_inlines(doc.meta.get(name)).unwrap_or_default())?;
        fields.set(name, runs);
    }
    let authors = props::authors(&doc.meta).iter().map(|a| runs(w, a)).collect::<Result<Vec<Doc>>>()?;
    fields.set("author", authors);
    fields.set("date", runs(w, &meta_inlines(doc.meta.get("date")).unwrap_or_default())?);

    let blocks = make_sections(
        &SectionOptions {
            number_sections: opts.number_sections,
            number_offset: opts.number_offset.clone(),
            ..Default::default()
        },
        doc.blocks.clone(),
    );
    w.first_para = true;
    let mut body = Vec::new();
    w.blocks(&blocks, &mut body)?;
    // Titles of contents and other fields can be used by templates, but their notes are dropped.
    let (notes, comments) = (w.notes.len(), w.comments.len());
    contents_fields(doc, w, &mut fields)?;
    let mut meta = {
        let w = std::cell::RefCell::new(&mut *w);
        panoxide_template::meta_context(
            &doc.meta,
            &mut |bs| {
                let mut parts = Vec::new();
                w.borrow_mut().blocks(bs, &mut parts)?;
                Ok(literal(&lines(&parts)))
            },
            &mut |v| runs(&mut w.borrow_mut(), v),
        )?
    };
    w.notes.truncate(notes);
    w.comments.truncate(comments);
    meta.0.extend(fields.0);
    let mut fields = meta;

    let default_title = w.term(Term::Abstract);
    let title = match doc.meta.get("abstract-title") {
        Some(v @ (MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_) | MetaValue::MetaString(_))) => stringify_meta(v),
        _ => default_title.to_string(),
    };
    fields.set("abstract-title", escape(&title));
    for (name, style) in [
        ("title", "Title"),
        ("subtitle", "Subtitle"),
        ("author", "Author"),
        ("date", "Date"),
        ("abstract-title", "Abstract Title"),
        ("abstract", "Abstract"),
    ] {
        fields.set(&format!("{name}-style-id"), w.styles.id(Kind::Paragraph, style));
    }
    let section = match section {
        Some(s) => pretty(&section_properties(s), 0),
        None => pretty(&panoxide_core::xml::parse(DEFAULT_SECTION).unwrap_or_default(), 0),
    };
    fields.set("sectpr", literal(&section));

    let opts = &WriterOptions {
        template: opts.template.clone().or_else(|| panoxide_template::default_template("openxml").map(str::to_string)),
        ..opts.clone()
    };
    match panoxide_template::finish(opts, w.env, literal(&lines(&body)), fields)? {
        Output::Text(s) => Ok(s),
        Output::Bytes(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
    }
}

fn runs(w: &mut Writer, v: &[Inline]) -> Result<Doc> {
    let mut out = String::new();
    w.inlines(v, &mut out)?;
    Ok(literal(&out))
}

/// Table of contents and lists of figures and tables: fields that Word fills in.
fn contents_fields(doc: &Pandoc, w: &mut Writer, fields: &mut Fields) -> Result<()> {
    let opts = w.opts;
    if opts.table_of_contents {
        let title = meta_inlines(doc.meta.get("toc-title"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![Inline::Str("Table of Contents".into())]);
        let field = format!("TOC \\o \"1-{}\" \\h \\z \\u", opts.toc_depth);
        fields.set("toc", contents_field(w, "Table of Contents", &title, &field)?);
    }
    for (on, name, term, gallery, caption) in [
        (opts.list_of_figures, "lof", Term::ListOfFigures, "List of Figures", "Image Caption"),
        (opts.list_of_tables, "lot", Term::ListOfTables, "List of Tables", "Table Caption"),
    ] {
        if on {
            let title = [Inline::Str(w.term(term).to_string())];
            let field = format!("TOC \\h \\z \\t \"{caption}\" \\c");
            fields.set(name, contents_field(w, gallery, &title, &field)?);
        }
    }
    Ok(())
}

fn contents_field(w: &mut Writer, gallery: &str, title: &[Inline], field: &str) -> Result<Val> {
    let style = w.styles.id(Kind::Paragraph, "TOC Heading");
    let props = w.para_props(&style, true);
    let runs = runs(w, title)?.render(None);
    Ok(Val::Simple(literal(&format!(
        "<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val=\"{gallery}\" /><w:docPartUnique /></w:docPartObj></w:sdtPr><w:sdtContent><w:p>{props}{runs}</w:p><w:p><w:r><w:fldChar w:fldCharType=\"begin\" w:dirty=\"true\" /><w:instrText xml:space=\"preserve\">{}</w:instrText><w:fldChar w:fldCharType=\"separate\" /><w:fldChar w:fldCharType=\"end\" /></w:r></w:p></w:sdtContent></w:sdt>",
        escape(field)
    ))))
}

/// The element without its children, as start and end tag.
pub(crate) fn shell(e: &Element) -> (String, String) {
    let empty = Element { nodes: Vec::new(), ..e.clone() }.to_xml();
    (format!("{}>", empty.trim_end_matches(" />")), format!("</{}>", qname(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn attributes(e: &Element, name: &str, attr: &str, out: &mut Vec<String>) {
        if e.name == name {
            out.extend(e.attr(attr).map(str::to_string));
        }
        e.elements().for_each(|c| attributes(c, name, attr, out));
    }

    /// Every part is declared and every relationship leads to a part.
    #[test]
    fn default_document_is_a_complete_package() {
        let package = Archive::read(&default_reference_doc().unwrap()).unwrap();
        let paths: HashSet<&str> = package.entries.iter().map(|e| e.0.as_str()).collect();
        let mut declared = Vec::new();
        attributes(&package.xml("[Content_Types].xml").unwrap().unwrap(), "Override", "PartName", &mut declared);
        for part in &declared {
            assert!(paths.contains(part.trim_start_matches('/')), "{part}");
        }
        for (rels, dir) in [("_rels/.rels", ""), ("word/_rels/document.xml.rels", "word")] {
            let mut targets = Vec::new();
            attributes(&package.xml(rels).unwrap().unwrap(), "Relationship", "Target", &mut targets);
            for target in &targets {
                assert!(paths.contains(package::resolve(dir, target).as_str()), "{target}");
            }
        }
        for path in paths.iter().filter(|p| p.ends_with(".xml")) {
            package.xml(path).unwrap();
        }
    }

    /// The styles of the built-in document cover what its text and other styles refer to.
    #[test]
    fn built_in_styles_are_defined() {
        let builtin = reference::builtin();
        let styles = builtin.xml("word/styles.xml").unwrap().unwrap();
        let (mut ids, mut used) = (Vec::new(), Vec::new());
        attributes(&styles, "style", "styleId", &mut ids);
        for name in ["basedOn", "next", "link"] {
            attributes(&styles, name, "val", &mut used);
        }
        attributes(&builtin.xml("word/document.xml").unwrap().unwrap(), "pStyle", "val", &mut used);
        for id in used {
            assert!(ids.contains(&id), "{id}");
        }
    }
}
