//! pptx writer. The document becomes a list of slides ([`slides`]), whose
//! markup ([`emit`]) is combined with a reference presentation
//! ([`reference`]) into a package.

mod default;
mod emit;
mod model;
mod properties;
mod reference;
mod slides;
mod xml;

use emit::{Emitter, Media, SlidePart, Target};
use panoxide_core::ast::Pandoc;
use panoxide_core::media::mime_type_for;
use panoxide_core::util::stringify_meta;
use panoxide_core::{time, Env, Error, Output, Result, WriterOptions};
use reference::{layout_file, Archive, Reference};
use std::io::Write;
use xml::{escape, Elem, Node, DECL};

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

pub fn default_reference_doc() -> Result<Vec<u8>> {
    zip(&default::reference().0)
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let default = match env.data_file("reference.pptx") {
        Some(data) => Archive::open(&data)?,
        None => default::reference(),
    };
    let custom = match &opts.reference_doc {
        Some(path) => Some(Archive::open(&panoxide_core::resource::fetch(path, env)?.0)?),
        None => None,
    };
    let reference = Reference::load(custom, default, env)?;
    let presentation = slides::presentation(doc, opts, env);

    let code_font = opts
        .variables
        .get("monofont")
        .and_then(|v| v.as_str().map(str::to_string))
        .or_else(|| doc.meta.get("monofont").map(stringify_meta))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Courier".into());
    let first_media = reference.names().filter_map(image_number).max().map_or(1, |n| n + 1);
    let mut emitter = Emitter::new(&reference, &presentation, env, opts.dpi as i64, code_font, first_media);
    let parts = (0..presentation.slides.len()).map(|i| emitter.slide(i)).collect::<Result<Vec<_>>>()?;
    let media = emitter.media;

    package(doc, &reference, &parts, &media).map(Output::Bytes)
}

/// The number in `ppt/media/image12.png`.
fn image_number(name: &str) -> Option<usize> {
    let digits = name.strip_prefix("ppt/media/image")?;
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    digits[..end].parse().ok()
}

/// Files copied without change; slides, notes and layouts have content types of their own.
fn is_copied(name: &str, notes: bool) -> bool {
    let matches = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix).is_some_and(|rest| rest.ends_with(suffix) && !rest.contains('/'))
    };
    matches!(name, "docProps/app.xml" | "ppt/presProps.xml" | "ppt/tableStyles.xml")
        || matches("ppt/slideLayouts/slideLayout", ".xml")
        || matches("ppt/slideLayouts/_rels/slideLayout", ".rels")
        || matches("ppt/theme/theme", ".xml")
        || matches("ppt/theme/_rels/theme", ".rels")
        || matches("ppt/fonts/", "")
        || matches("ppt/media/image", "")
        || (notes
            && (matches("ppt/notesMasters/notesMaster", ".xml")
                || matches("ppt/notesMasters/_rels/notesMaster", ".rels")))
}

struct Relationship {
    id: String,
    kind: String,
    target: String,
    external: bool,
}

impl Relationship {
    fn new(id: usize, kind: &str, target: impl Into<String>) -> Self {
        Relationship { id: format!("rId{id}"), kind: format!("{REL}/{kind}"), target: target.into(), external: false }
    }
}

fn relationships(rels: &[Relationship]) -> String {
    let mut s = format!("{DECL}<Relationships xmlns=\"{PACKAGE_REL}\"");
    if rels.is_empty() {
        return s + " />";
    }
    s.push('>');
    for r in rels {
        s += &format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"",
            escape(&r.id),
            escape(&r.kind),
            escape(&r.target)
        );
        if r.external {
            s += " TargetMode=\"External\"";
        }
        s += " />";
    }
    s + "</Relationships>"
}

fn slide_relationships(part: &SlidePart) -> String {
    let mut rels = Vec::with_capacity(part.rels.len());
    let mut images = Vec::new();
    for (id, target) in &part.rels {
        match target {
            Target::Layout(f) => rels.push(Relationship::new(*id, "slideLayout", format!("../slideLayouts/{f}"))),
            Target::Notes(n) => {
                rels.push(Relationship::new(*id, "notesSlide", format!("../notesSlides/notesSlide{n}.xml")))
            }
            Target::Slide(i) => rels.push(Relationship::new(*id, "slide", format!("slide{}.xml", i + 1))),
            Target::Url(u) => {
                rels.push(Relationship { external: true, ..Relationship::new(*id, "hyperlink", u.clone()) })
            }
            Target::Image(f) => images.push(Relationship::new(*id, "image", format!("../media/{f}"))),
        }
    }
    rels.extend(images.into_iter().rev());
    relationships(&rels)
}

fn package(doc: &Pandoc, reference: &Reference, parts: &[SlidePart], media: &[Media]) -> Result<Vec<u8>> {
    let has_notes = parts.iter().any(|p| p.notes_xml.is_some());
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add = |name: String, data: Vec<u8>| files.push((name, data));
    for (i, p) in parts.iter().enumerate() {
        add(format!("ppt/slides/slide{}.xml", i + 1), p.xml.clone().into_bytes());
    }
    for (i, p) in parts.iter().enumerate() {
        add(format!("ppt/slides/_rels/slide{}.xml.rels", i + 1), slide_relationships(p).into_bytes());
    }
    let notes = || parts.iter().enumerate().filter_map(|(i, p)| Some((i, p.notes_xml.as_ref()?))).enumerate();
    for (n, (_, xml)) in notes() {
        add(format!("ppt/notesSlides/notesSlide{}.xml", n + 1), xml.clone().into_bytes());
    }
    for (n, (slide, _)) in notes() {
        let rels = [
            Relationship::new(2, "slide", format!("../slides/slide{}.xml", slide + 1)),
            Relationship::new(1, "notesMaster", "../notesMasters/notesMaster1.xml"),
        ];
        add(format!("ppt/notesSlides/_rels/notesSlide{}.xml.rels", n + 1), relationships(&rels).into_bytes());
    }
    for m in media {
        add(format!("ppt/media/{}", m.file), m.data.clone());
    }

    let (master, master_rels) = master(reference)?;
    add("ppt/slideMasters/slideMaster1.xml".into(), master.document());
    add("ppt/slideMasters/_rels/slideMaster1.xml.rels".into(), master_rels.document());
    let copied: Vec<&str> = reference.names().filter(|n| is_copied(n, has_notes)).collect();
    add("[Content_Types].xml".into(), content_types(&copied, parts, media).into_bytes());
    add("docProps/core.xml".into(), properties::core(&doc.meta).into_bytes());
    add("docProps/custom.xml".into(), properties::custom(&doc.meta).into_bytes());
    let top = [
        Relationship::new(1, "officeDocument", "ppt/presentation.xml"),
        Relationship {
            kind: format!("{PACKAGE_REL}/metadata/core-properties"),
            ..Relationship::new(2, "", "docProps/core.xml")
        },
        Relationship {
            kind: format!("{PACKAGE_REL}/metadata/extended-properties"),
            ..Relationship::new(3, "", "docProps/app.xml")
        },
        Relationship::new(4, "custom-properties", "docProps/custom.xml"),
    ];
    add("_rels/.rels".into(), relationships(&top).into_bytes());
    let (pres, pres_rels) = presentation(reference, parts.len(), has_notes)?;
    add("ppt/presentation.xml".into(), pres.document());
    add("ppt/_rels/presentation.xml.rels".into(), relationships(&pres_rels).into_bytes());
    // The view the reference was last edited in does not matter here.
    let mut view = reference.xml("ppt/viewProps.xml")?;
    view.attrs.retain(|(k, _)| k != "lastView");
    add("ppt/viewProps.xml".into(), view.document());
    for name in copied {
        let added = layout_file(name).and_then(|f| reference.added_layouts.iter().find(|(n, _)| n == f));
        let data = match added {
            Some((_, data)) => data.clone(),
            None => reference.file(name)?.to_vec(),
        };
        add(name.into(), data);
    }
    zip(&files)
}

fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let failed = |e: zip::result::ZipError| Error::Io(e.to_string());
    let (y, mo, d, h, mi, s) = time::civil(time::timestamp());
    let date =
        zip::DateTime::from_date_and_time(y.clamp(0, 9999) as u16, mo as u8, d as u8, h as u8, mi as u8, s as u8)
            .unwrap_or_default();
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(date);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        if name.ends_with('/') {
            z.add_directory(name.as_str(), options).map_err(failed)?;
        } else {
            z.start_file(name.as_str(), options).map_err(failed)?;
            z.write_all(data)?;
        }
    }
    Ok(z.finish().map_err(failed)?.into_inner())
}

/// The slide master and its relationships, with the layouts added that the
/// reference presentation lacks.
fn master(reference: &Reference) -> Result<(Elem, Elem)> {
    let mut master = reference.master.clone();
    let mut rels = reference.xml("ppt/slideMasters/_rels/slideMaster1.xml.rels")?;
    let known = |f: &str| {
        let target = format!("../slideLayouts/{f}");
        rels.elems().any(|r| r.attr("Target") == Some(&target))
    };
    let added: Vec<&str> = reference.added_layouts.iter().map(|(f, _)| f.as_str()).filter(|f| !known(f)).collect();
    if added.is_empty() {
        return Ok((master, rels));
    }
    let max_rel = rels.elems().filter_map(|r| rel_number(r.attr("Id")?)).max().unwrap_or(0);
    let list = "p:sldLayoutIdLst";
    let ids = master.child(list).into_iter().flat_map(|l| l.elems());
    let max_id = ids.filter_map(|e| e.attr("id")?.parse::<u64>().ok()).max().unwrap_or(0);
    for (i, file) in added.iter().enumerate() {
        let n = added.len() - i;
        let rel = format!("rId{}", max_rel + n);
        rels.kids.push(Node::Elem(Elem::new(
            "Relationship",
            &[("Id", &rel), ("Type", &format!("{REL}/slideLayout")), ("Target", &format!("../slideLayouts/{file}"))],
        )));
        if let Some(l) = master.child_mut(list) {
            let id = (max_id + n as u64).to_string();
            l.kids.push(Node::Elem(Elem::new("p:sldLayoutId", &[("id", &id), ("r:id", &rel)])));
        }
    }
    Ok((master, rels))
}

fn rel_number(id: &str) -> Option<usize> {
    id.strip_prefix("rId")?.parse().ok()
}

/// `ppt/presentation.xml` and its relationships. Slides are numbered after
/// the slide master; everything numbered higher in the reference moves behind them.
fn presentation(reference: &Reference, slides: usize, has_notes: bool) -> Result<(Elem, Vec<Relationship>)> {
    let old = reference.xml("ppt/_rels/presentation.xml.rels")?;
    let old: Vec<(usize, &str, &str)> =
        old.elems().filter_map(|r| Some((rel_number(r.attr("Id")?)?, r.attr("Type")?, r.attr("Target")?))).collect();
    let is = |t: &str, kind: &str| t.rsplit('/').next() == Some(kind);
    let base = old.iter().filter(|r| is(r.1, "slideMaster")).map(|r| r.0).max().unwrap_or(0);
    let others: Vec<_> = old.iter().filter(|r| !is(r.1, "slide") && !is(r.1, "notesMaster")).collect();
    let first_other = others.iter().map(|r| r.0).filter(|&n| n > base).min().unwrap_or(0);
    let next = base + slides + has_notes as usize + 1;

    let mut rels: Vec<Relationship> =
        (1..=slides).map(|i| Relationship::new(base + i, "slide", format!("slides/slide{i}.xml"))).collect();
    if has_notes {
        rels.push(Relationship::new(next - 1, "notesMaster", "notesMasters/notesMaster1.xml"));
    }
    for (n, kind, target) in others {
        let id = if *n > base { n - first_other + next } else { *n };
        rels.push(Relationship {
            id: format!("rId{id}"),
            kind: kind.to_string(),
            target: target.to_string(),
            external: false,
        });
    }

    let mut slide_list = Elem::new("p:sldIdLst", &[]);
    for i in 0..slides {
        let (id, rel) = ((256 + i).to_string(), format!("rId{}", base + i + 1));
        slide_list.kids.push(Node::Elem(Elem::new("p:sldId", &[("id", &id), ("r:id", &rel)])));
    }
    let mut root = reference.presentation.clone();
    // Handouts are not written.
    let dropped = ["p:notesMasterIdLst", "p:handoutMasterIdLst"];
    root.kids.retain(|n| !matches!(n, Node::Elem(e) if dropped.contains(&e.name.as_str())));
    let masters = root.kids.iter().position(|n| matches!(n, Node::Elem(e) if e.name == "p:sldMasterIdLst"));
    let after_masters = masters.map_or(0, |i| i + 1);
    match root.child_mut("p:sldIdLst") {
        Some(l) => *l = slide_list,
        None => root.kids.insert(after_masters, Node::Elem(slide_list)),
    }
    if has_notes {
        let mut l = Elem::new("p:notesMasterIdLst", &[]);
        let id = format!("rId{}", next - 1);
        l.kids.push(Node::Elem(Elem::new("p:notesMasterId", &[("r:id", &id)])));
        root.kids.insert(after_masters, Node::Elem(l));
    }
    Ok((root, rels))
}

fn content_types(copied: &[&str], parts: &[SlidePart], media: &[Media]) -> String {
    const PRESENTATION: &str = "application/vnd.openxmlformats-officedocument.presentationml";
    let mut defaults: Vec<(String, String)> = vec![
        ("xml".into(), "application/xml".into()),
        ("rels".into(), "application/vnd.openxmlformats-package.relationships+xml".into()),
    ];
    let mut add_default = |file: &str, mime: Option<&str>| {
        if let (Some((_, ext)), Some(mime)) = (file.rsplit_once('.'), mime) {
            let entry = (ext.to_string(), mime.to_string());
            if !defaults[2..].contains(&entry) {
                defaults.push(entry);
            }
        }
    };
    let images = parts.iter().flat_map(|p| p.rels.iter().rev()).filter_map(|(_, t)| match t {
        Target::Image(file) => media.iter().find(|m| m.file == *file),
        _ => None,
    });
    for m in images {
        add_default(&m.file, Some(m.mime.as_deref().unwrap_or("application/octet-stream")));
    }
    for f in copied.iter().filter(|n| n.starts_with("ppt/media/")) {
        add_default(f, mime_type_for(f));
    }
    for f in copied.iter().filter(|n| n.starts_with("ppt/fonts/") && n.ends_with(".fntdata")) {
        add_default(f, Some("application/x-fontdata"));
    }

    let mut overrides: Vec<(String, String)> = Vec::new();
    let mut add = |name: &str, mime: String| overrides.push((name.to_string(), mime));
    let pick = |prefix: &str| -> Vec<&str> {
        copied.iter().copied().filter(|n| n.starts_with(prefix) && n.ends_with(".xml")).collect()
    };
    add("docProps/app.xml", "application/vnd.openxmlformats-officedocument.extended-properties+xml".into());
    pick("ppt/slideLayouts/").iter().for_each(|n| add(n, format!("{PRESENTATION}.slideLayout+xml")));
    add("ppt/slideMasters/slideMaster1.xml", format!("{PRESENTATION}.slideMaster+xml"));
    for n in pick("ppt/theme/") {
        add(n, "application/vnd.openxmlformats-officedocument.theme+xml".into());
    }
    add("ppt/presProps.xml", format!("{PRESENTATION}.presProps+xml"));
    add("ppt/tableStyles.xml", format!("{PRESENTATION}.tableStyles+xml"));
    pick("ppt/notesMasters/").iter().for_each(|n| add(n, format!("{PRESENTATION}.notesMaster+xml")));
    add("docProps/core.xml", "application/vnd.openxmlformats-package.core-properties+xml".into());
    add("docProps/custom.xml", "application/vnd.openxmlformats-officedocument.custom-properties+xml".into());
    add("ppt/presentation.xml", format!("{PRESENTATION}.presentation.main+xml"));
    add("ppt/viewProps.xml", format!("{PRESENTATION}.viewProps+xml"));
    for i in 1..=parts.len() {
        add(&format!("ppt/slides/slide{i}.xml"), format!("{PRESENTATION}.slide+xml"));
    }
    for i in 1..=parts.iter().filter(|p| p.notes_xml.is_some()).count() {
        add(&format!("ppt/notesSlides/notesSlide{i}.xml"), format!("{PRESENTATION}.notesSlide+xml"));
    }

    let mut s = format!("{DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">");
    for (ext, mime) in &defaults {
        s += &format!("<Default Extension=\"{}\" ContentType=\"{}\" />", escape(ext), escape(mime));
    }
    for (name, mime) in &overrides {
        s += &format!("<Override PartName=\"/{}\" ContentType=\"{mime}\" />", escape(name));
    }
    s + "</Types>"
}

#[cfg(test)]
mod default_test;
