//! PPTX reader: a heading per slide, followed by its text boxes, tables,
//! pictures and diagrams.

mod diagram;

use panoxide_core::archive::Archive;
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::media::mime_type_for;
use panoxide_core::xml::{self, Element};
use panoxide_core::{Env, Error, Input, Result};
use std::collections::HashMap;

/// Prefix of relationship ids. Like pandoc, the reader goes by the prefix, as
/// strict and transitional files bind it to different namespaces.
const RELATIONSHIPS: &str = "r";

type Res<T> = std::result::Result<T, String>;

pub fn read(input: &Input, env: &mut Env) -> Result<Pandoc> {
    let archive =
        Archive::open(input.bytes()).map_err(|e| Error::Parse(format!("Failed to unpack PPTX archive: {e}")))?;
    let blocks = slides(&archive, env).map_err(|e| Error::Parse(format!("Failed to parse PPTX: {e}")))?;
    Ok(Pandoc::new(Meta::new(), blocks))
}

fn parse(src: &str) -> Res<Element> {
    xml::parse_with_bom(src).map_err(|e| e.strip_prefix("Invalid XML:\n").map(str::to_string).unwrap_or(e))
}

fn part(archive: &Archive, path: &str) -> Res<Element> {
    parse(&archive.text_with_bom(path).ok_or_else(|| format!("Entry not found: {path}"))?)
}

/// Relationship targets by id; none if the part does not exist.
struct Relationships(HashMap<String, String>);

impl Relationships {
    fn read(archive: &Archive, path: &str) -> Res<Self> {
        let mut map = HashMap::new();
        if let Some(src) = archive.text_with_bom(path) {
            for r in parse(&src)?.elements() {
                if let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) {
                    map.insert(id.to_string(), target.to_string());
                }
            }
        }
        Ok(Relationships(map))
    }

    /// Path of the part a relationship of a slide refers to.
    fn slide_target(&self, id: &str) -> Option<String> {
        self.0.get(id).map(|t| format!("ppt/{}", t.strip_prefix("../").unwrap_or(t)))
    }
}

fn slides(archive: &Archive, env: &mut Env) -> Res<Vec<Block>> {
    if !archive.contains("_rels/.rels") {
        return Err("Missing _rels/.rels".into());
    }
    let root = part(archive, "_rels/.rels")?;
    let path = root.elements().filter_map(|r| r.attr("Target")).find(|t| t.contains("presentation.xml"));
    let Some(path) = path else {
        let n = root.elements().count();
        return Err(format!("No presentation.xml relationship found. Found {n} relationships."));
    };
    let presentation = part(archive, path)?;
    let relationships = Relationships::read(archive, "ppt/_rels/presentation.xml.rels")?;
    let mut out = Vec::new();
    for (i, s) in presentation.child("sldIdLst").into_iter().flat_map(|l| l.children("sldId")).enumerate() {
        let n = i + 1;
        let id = s.attr_prefixed(RELATIONSHIPS, "id").ok_or_else(|| format!("Missing r:id in slide {n}"))?;
        let target = relationships.0.get(id).ok_or_else(|| format!("Relationship not found: {id}"))?;
        let slide = part(archive, &format!("ppt/{target}"))?;
        let (dir, file) = target.rsplit_once('/').unwrap_or(("", target));
        let mut reader = SlideReader {
            archive,
            relationships: Relationships::read(archive, &format!("ppt/{dir}/_rels/{file}.rels"))?,
            env: &mut *env,
        };
        let shapes: Vec<&Element> =
            slide.child("cSld").and_then(|c| c.child("spTree")).into_iter().flat_map(Element::elements).collect();
        let title = shapes.iter().find(|s| is_title(s)).map(|s| shape_text(s)).filter(|t| !t.is_empty());
        let title = title.unwrap_or_else(|| format!("Slide {n}"));
        let attr = Attr(format!("slide-{n}"), Vec::new(), Vec::new());
        out.push(Block::Header(2, attr, vec![Inline::Str(title)]));
        for s in shapes.into_iter().filter(|s| !is_title(s)) {
            reader.shape(s, &mut out);
        }
    }
    Ok(out)
}

fn is_title(shape: &Element) -> bool {
    let placeholder = shape.child("nvSpPr").and_then(|p| p.child("nvPr")).and_then(|p| p.child("ph"));
    shape.is("sp") && matches!(placeholder.and_then(|p| p.attr("type")), Some("title" | "ctrTitle"))
}

/// The paragraphs of a shape, table cell or diagram node.
fn paragraphs(body: Option<&Element>) -> impl Iterator<Item = &Element> {
    body.into_iter().flat_map(|b| b.children("p"))
}

/// Nonempty texts of the runs of a paragraph, joined with spaces.
fn paragraph_text(p: &Element) -> String {
    fn collect(e: &Element, out: &mut Vec<String>) {
        for c in e.elements() {
            if c.is("t") {
                out.push(c.own_text());
            }
            collect(c, out);
        }
    }
    let mut texts = Vec::new();
    collect(p, &mut texts);
    texts.retain(|t| !t.is_empty());
    texts.join(" ")
}

fn body_text(body: Option<&Element>) -> String {
    paragraphs(body).map(paragraph_text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

fn shape_text(shape: &Element) -> String {
    body_text(shape.child("txBody"))
}

/// The list level of a paragraph with an explicit bullet. A run set in a
/// symbol font counts as a bullet as well.
fn bullet_level(p: &Element) -> Option<i64> {
    let props = p.child("pPr");
    let explicit = props.is_some_and(|x| x.child("buChar").is_some());
    let symbol = || {
        p.children("r").filter_map(|r| r.child("rPr")?.child("sym")?.attr("typeface")).any(|f| f.contains("Wingdings"))
    };
    if !explicit && !symbol() {
        return None;
    }
    Some(props.and_then(|x| x.attr("lvl")).and_then(|l| l.trim().parse().ok()).unwrap_or(0))
}

struct SlideReader<'a> {
    archive: &'a Archive<'a>,
    relationships: Relationships,
    env: &'a mut Env,
}

impl SlideReader<'_> {
    fn shape(&mut self, shape: &Element, out: &mut Vec<Block>) {
        match shape.name.as_str() {
            "sp" => text_blocks(shape.child("txBody"), out),
            "pic" => out.extend(self.picture(shape)),
            "graphicFrame" => {
                let data = shape.child("graphic").and_then(|g| g.child("graphicData"));
                if let Some(data) = data {
                    out.extend(self.graphic(data));
                }
            }
            _ => {}
        }
    }

    fn picture(&mut self, pic: &Element) -> Option<Block> {
        let props = pic.child("nvPicPr")?.child("cNvPr")?;
        let id = pic.child("blipFill")?.child("blip")?.attr_prefixed(RELATIONSHIPS, "embed")?;
        let path = self.relationships.slide_target(id)?;
        let data = self.archive.read(&path)?;
        self.env.media.insert(path.clone(), mime_type_for(&path).unwrap_or("application/octet-stream"), data);
        let alt = props.attr("descr").filter(|d| !d.is_empty()).map(|d| Inline::Str(d.into()));
        let target = Target(path, props.attr_or_empty("name").into());
        Some(Block::Para(vec![Inline::Image(Attr::empty(), alt.into_iter().collect(), target)]))
    }

    fn graphic(&mut self, data: &Element) -> Option<Block> {
        let note = |s: String| Some(Block::Para(vec![Inline::Str(s)]));
        match data.attr("uri") {
            None => note("[Graphic: no-uri]".into()),
            Some(uri) if uri.contains("table") => data.child("tbl").and_then(table),
            Some(uri) if uri.contains("diagram") => {
                let Some(ids) = data.child("relIds") else { return note("[Graphic: diagram-no-relIds]".into()) };
                let attr = |name| ids.attr_prefixed(RELATIONSHIPS, name);
                let (Some(data), Some(layout)) = (attr("dm"), attr("lo")) else {
                    return note("[Graphic: diagram-missing-rels]".into());
                };
                match diagram::read(self.archive, &self.relationships, data, layout) {
                    Ok(block) => Some(block),
                    Err(e) => note(format!("[Diagram parse error: {e}]")),
                }
            }
            Some(uri) => note(format!("[Graphic: other: {uri}]")),
        }
    }
}

/// Paragraphs, with consecutive bullets of the same level grouped into lists.
fn text_blocks(body: Option<&Element>, out: &mut Vec<Block>) {
    let mut previous = None;
    for p in paragraphs(body) {
        let level = bullet_level(p);
        let text = vec![Inline::Str(paragraph_text(p))];
        if level.is_none() {
            out.push(Block::Para(text));
        } else {
            let item = vec![Block::Plain(text)];
            match out.last_mut() {
                Some(Block::BulletList(items)) if previous == Some(level) => items.push(item),
                _ => out.push(Block::BulletList(vec![item])),
            }
        }
        previous = Some(level);
    }
}

/// Rows keep their own number of cells; the first one is the header.
fn table(tbl: &Element) -> Option<Block> {
    let mut rows = tbl.children("tr").map(|tr| {
        let cells = tr
            .children("tc")
            .map(|tc| simple_cell(vec![Block::Plain(vec![Inline::Str(body_text(tc.child("txBody")))])]));
        Row(Attr::empty(), cells.collect())
    });
    let head = rows.next()?;
    Some(Block::Table(
        Attr::empty(),
        Caption::default(),
        vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); head.1.len()],
        TableHead(Attr::empty(), vec![head]),
        vec![TableBody(Attr::empty(), 0, Vec::new(), rows.collect())],
        TableFoot(Attr::empty(), Vec::new()),
    ))
}
