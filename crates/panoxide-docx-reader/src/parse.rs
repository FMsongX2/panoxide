//! From WordprocessingML to the intermediate model.

use crate::dom::{Elem, Node, Ns};
use crate::fields::FieldStack;
use crate::fonts::symbol;
use crate::model::*;
use crate::numbering::Numbering;
use crate::package::{Package, Target};
use crate::styles::{on_off, Indent, NumRef, RunProps, Styles};
use panoxide_core::ast::Alignment;
use panoxide_core::media::mime_type_for;
use panoxide_core::{ext, Env, Error, ReaderOptions, Result, TrackChanges};
use std::collections::HashMap;

/// Notes or comments of a document by id.
pub type Notes<'a> = HashMap<&'a str, &'a Elem<'a>>;

/// Elements of a notes or comments part named `name`.
pub fn notes<'a>(root: Option<&'a Elem<'a>>, name: &str) -> Notes<'a> {
    let elems = root.into_iter().flat_map(|r| r.children()).filter(|e| e.is(Ns::W, name));
    elems.filter_map(|e| Some((e.attr(Ns::W, "id")?, e))).collect()
}

type Relationships = HashMap<String, Target>;

/// The part being read; it decides where relationship ids are looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    Document = 0,
    Footnote = 1,
    Endnote = 2,
}

/// Notes nested deeper than this can only be a note that contains itself.
const MAX_NOTE_DEPTH: usize = 16;

pub struct Parser<'a> {
    pub package: &'a Package<'a>,
    pub opts: &'a ReaderOptions,
    pub env: &'a mut Env,
    pub styles: Styles,
    pub numbering: Numbering,
    pub footnotes: Notes<'a>,
    pub endnotes: Notes<'a>,
    pub comments: Notes<'a>,
    /// Indexed by [`Location`].
    pub relationships: [Relationships; 3],
    pub location: Location,
    pub fields: FieldStack,
    pub note_depth: usize,
    /// Whether the current paragraph is written from right to left.
    pub bidi: bool,
}

/// Adds `e`, or what it contains if it is a content control or smart tag.
fn flatten_into<'e, 'a>(e: &'e Elem<'a>, out: &mut Vec<&'e Elem<'a>>) {
    if e.is(Ns::W, "sdt") {
        e.child(Ns::W, "sdtContent").into_iter().flat_map(|c| c.children()).for_each(|c| flatten_into(c, out));
    } else if e.is(Ns::W, "smartTag") {
        e.children().for_each(|c| flatten_into(c, out));
    } else {
        out.push(e);
    }
}

/// Child elements, looking through content controls and smart tags.
pub fn unwrapped<'e, 'a>(e: &'e Elem<'a>) -> Vec<&'e Elem<'a>> {
    let mut out = Vec::new();
    e.children().for_each(|c| flatten_into(c, &mut out));
    out
}

/// Content of a run; alternate content is represented by its fallback.
fn run_content<'e, 'a>(run: &'e Elem<'a>) -> &'e Elem<'a> {
    let Some(alternate) = run.child(Ns::Mc, "AlternateContent") else { return run };
    alternate.child(Ns::Mc, "Fallback").unwrap_or(alternate)
}

/// Text box contents of `run`, if it is a run with a VML drawing.
fn text_boxes<'e, 'a>(run: &'e Elem<'a>) -> Vec<&'e Elem<'a>> {
    if !run.is(Ns::W, "r") {
        return Vec::new();
    }
    let Some(pict) = run_content(run).child(Ns::W, "pict") else { return Vec::new() };
    pict.children()
        .filter(|s| s.is(Ns::V, "shape") || s.is(Ns::V, "rect"))
        .flat_map(|s| s.children().filter(|t| t.is(Ns::V, "textbox")))
        .flat_map(|t| t.children().filter(|c| c.is(Ns::W, "txbxContent")))
        .collect()
}

/// Whether a paragraph consists of nothing but a VML rectangle.
fn is_rule<'e, 'a: 'e>(mut children: impl Iterator<Item = &'e Elem<'a>>) -> bool {
    children
        .next()
        .filter(|r| children.next().is_none() && r.is(Ns::W, "r"))
        .and_then(|r| run_content(r).only_child())
        .filter(|p| p.is(Ns::W, "pict"))
        .and_then(Elem::only_child)
        .is_some_and(|s| s.is(Ns::V, "rect"))
}

/// Whether paragraph borders consist of only a bottom border.
fn is_bottom_border(borders: &Elem) -> bool {
    borders.only_child().is_some_and(|b| b.is(Ns::W, "bottom"))
}

impl<'a> Parser<'a> {
    // ------------------------------------------------------------ blocks

    /// The document body, where captions and text boxes are recognized.
    pub fn document(&mut self, body: &Elem) -> Result<Vec<Body>> {
        let mut out = Vec::new();
        for e in unwrapped(body) {
            self.document_element(e, &mut out)?;
        }
        Ok(attach_captions(out, |p| p.style.caption))
    }

    fn document_element(&mut self, e: &Elem, out: &mut Vec<Body>) -> Result<()> {
        if !e.is(Ns::W, "p") {
            return self.body_element(e, out);
        }
        let children: Vec<&Elem> = e.children().filter(|c| !c.is(Ns::W, "pPr")).collect();
        if children.iter().all(|c| text_boxes(c).is_empty()) {
            return self.body_element(e, out);
        }
        // Text boxes split the paragraph; what follows them has no properties.
        let mut split = Vec::new();
        let mut ppr = e.child(Ns::W, "pPr");
        let mut start = 0;
        for (i, c) in children.iter().enumerate() {
            let boxes = text_boxes(c);
            if boxes.is_empty() {
                continue;
            }
            self.piece(ppr.take(), &children[start..i], &mut split)?;
            start = i + 1;
            let mut content = Vec::new();
            for inner in boxes.into_iter().flat_map(unwrapped) {
                self.body_element(inner, &mut content)?;
            }
            split.extend(content.into_iter().flat_map(|b| match b {
                Body::Par(p) => split_pictures(p),
                b => vec![b],
            }));
        }
        self.piece(None, &children[start..], &mut split)?;
        // Any text next to a picture is its caption here.
        out.extend(attach_captions(split, |_| true));
        Ok(())
    }

    /// Part of a paragraph split by text boxes: first its pictures, then the rest.
    fn piece(&mut self, ppr: Option<&Elem>, children: &[&Elem], out: &mut Vec<Body>) -> Result<()> {
        const VISIBLE: [&str; 8] = ["t", "br", "tab", "sym", "fldChar", "instrText", "drawing", "pict"];
        let has_content =
            |r: &&Elem| r.is(Ns::W, "r") && r.children().any(|c| c.ns == Ns::W && VISIBLE.contains(&c.name));
        if !children.iter().any(has_content) {
            return Ok(());
        }
        if ppr.is_none() && is_rule(children.iter().copied()) {
            out.push(Body::Rule);
            return Ok(());
        }
        let mut flat = Vec::new();
        children.iter().for_each(|c| flatten_into(c, &mut flat));
        let par = self.paragraph(ppr, &flat)?;
        out.extend(split_pictures(par));
        Ok(())
    }

    /// Blocks inside cells, notes and comments.
    pub fn nested(&mut self, e: &Elem) -> Result<Vec<Body>> {
        let mut out = Vec::new();
        for c in unwrapped(e) {
            self.body_element(c, &mut out)?;
        }
        Ok(out)
    }

    fn body_element(&mut self, e: &Elem, out: &mut Vec<Body>) -> Result<()> {
        if e.is(Ns::W, "p") {
            let boxed = e.children().any(|c| !text_boxes(c).is_empty());
            if boxed {
                return Ok(());
            }
            let children = unwrapped(e);
            let border = match children[..] {
                [ppr] if ppr.is(Ns::W, "pPr") => ppr.only_child(),
                _ => None,
            };
            if is_rule(e.children()) || border.is_some_and(|b| b.is(Ns::W, "pBdr") && is_bottom_border(b)) {
                out.push(Body::Rule);
                return Ok(());
            }
            let par = self.paragraph(e.child(Ns::W, "pPr"), &children)?;
            out.push(Body::Par(par));
            return Ok(());
        }
        if e.is(Ns::W, "tbl") {
            if let Some(t) = self.table(e)? {
                out.push(Body::Table(t));
            }
        } else if e.is(Ns::M, "oMathPara") {
            let parts = vec![math(true, e)];
            out.push(Body::Par(Par { parts, ..Default::default() }));
        }
        Ok(())
    }

    fn paragraph(&mut self, ppr: Option<&Elem>, children: &[&Elem]) -> Result<Par> {
        let style = ppr.map(|p| self.paragraph_props(p)).unwrap_or_default();
        // The label of a caption is everything up to the simple field that numbers it.
        let label = |e: &&Elem| {
            e.is(Ns::W, "fldSimple")
                && e.attr(Ns::W, "instr").is_some_and(|i| i.split_whitespace().any(|w| w == "Table" || w == "Figure"))
        };
        let numbered = ppr.and_then(NumRef::parse).is_some();
        let label = if style.caption && !numbered { children.iter().position(label) } else { None };
        let bidi = ppr.and_then(|p| p.child(Ns::W, "bidi")).and_then(on_off) == Some(true);
        let outer = std::mem::replace(&mut self.bidi, bidi);
        let mut parts = Vec::new();
        if let Some(end) = label {
            let bookmarks: Vec<&Elem> =
                children[..end].iter().copied().filter(|e| e.is(Ns::W, "bookmarkStart")).collect();
            self.parts(&bookmarks, &mut parts)?;
        }
        self.parts(&children[label.map_or(0, |i| i + 1)..], &mut parts)?;
        // Pandoc does not show open fields at the end of numbered paragraphs.
        if !numbered {
            self.fields.flush(&mut parts);
        }
        self.bidi = outer;
        Ok(Par { style, parts })
    }

    fn paragraph_props(&self, ppr: &Elem) -> ParProps {
        let val = |n| ppr.child(Ns::W, n).and_then(|e| e.val());
        let style = val("pStyle").and_then(|id| self.styles.paragraph.get(id));
        let style_indent = style.and_then(|s| s.indent).unwrap_or_default();
        let indent = Indent::parse(ppr).unwrap_or_default().or(style_indent);
        let num = NumRef::parse(ppr).or_else(|| style?.num.clone());
        let mark = |names: [&str; 2]| {
            let rpr = ppr.child(Ns::W, "rPr")?;
            names.iter().find_map(|n| rpr.child(Ns::W, n).and_then(change))
        };
        ParProps {
            name: style.map(|s| s.name.clone()),
            heading: style.and_then(|s| s.heading),
            quote: style.is_some_and(|s| s.quote),
            indented: num.is_none() && indent.first_line() > style_indent.first_line(),
            code: style.is_some_and(|s| s.code),
            compact: style.is_some_and(|s| s.compact),
            caption: style.is_some_and(|s| s.caption),
            keep_next: ppr.child(Ns::W, "keepNext").is_some(),
            drop_cap: ppr.child(Ns::W, "framePr").and_then(|f| f.attr(Ns::W, "dropCap")).is_some_and(|d| d != "none"),
            rule: ppr.child(Ns::W, "pBdr").is_some_and(is_bottom_border),
            inserted: mark(["ins", "moveTo"]),
            deleted: mark(["del", "moveFrom"]),
            align: val("jc").and_then(|v| match v {
                "left" | "both" => Some(Alignment::AlignLeft),
                "right" => Some(Alignment::AlignRight),
                "center" => Some(Alignment::AlignCenter),
                _ => None,
            }),
            list: match num {
                Some(n) => match self.numbering.level(&n) {
                    Some(level) => ListRole::Item(level),
                    None => ListRole::Continuation(n),
                },
                None => ListRole::None,
            },
        }
    }

    fn note(&mut self, id: Option<&str>, location: Location) -> Result<Vec<Body>> {
        let notes = match location {
            Location::Footnote => &self.footnotes,
            _ => &self.endnotes,
        };
        let Some(&note) = id.and_then(|id| notes.get(id)) else { return Ok(Vec::new()) };
        if self.note_depth == MAX_NOTE_DEPTH {
            return Err(Error::Parse("a note in the document refers to itself".into()));
        }
        self.note_depth += 1;
        let body = self.in_part(location, note);
        self.note_depth -= 1;
        body
    }

    /// Reads `e` from another part, with its own relationships.
    fn in_part(&mut self, location: Location, e: &Elem) -> Result<Vec<Body>> {
        let outer = std::mem::replace(&mut self.location, location);
        let body = self.nested(e);
        self.location = outer;
        body
    }

    // ------------------------------------------------------------ inlines

    fn parts(&mut self, children: &[&Elem], out: &mut Vec<Part>) -> Result<()> {
        for e in children {
            if e.is(Ns::W, "r") {
                let content = run_content(e);
                if let Some(mark) = content.child(Ns::W, "fldChar") {
                    let citations = self.opts.has(ext::CITATIONS);
                    match mark.attr(Ns::W, "fldCharType") {
                        Some("begin") => self.fields.begin(),
                        Some("separate") => self.fields.separate(citations),
                        Some("end") => self.fields.end(citations, out),
                        _ => {}
                    }
                    continue;
                }
                if content.child(Ns::W, "instrText").is_some() {
                    for t in content.children().filter(|t| t.is(Ns::W, "instrText")) {
                        self.fields.instruction(&t.text());
                    }
                    continue;
                }
            }
            // What happens to fields inside of a part of a field's result
            // does not affect that field.
            let outer = self.fields.suspend();
            let mut parts = Vec::new();
            self.part(e, &mut parts)?;
            match outer {
                Some(outer) => self.fields.resume(outer, parts),
                None => out.append(&mut parts),
            }
        }
        Ok(())
    }

    fn hyperlink(&mut self, e: &Elem) -> Result<Option<Part>> {
        let anchor = e.attr(Ns::W, "anchor");
        let url = match (e.attr(Ns::R, "id"), anchor) {
            (Some(id), anchor) => match (self.relationships[self.location as usize].get(id), anchor) {
                (Some(t), Some(a)) => format!("{}#{a}", t.path),
                (Some(t), None) => t.path.clone(),
                (None, _) => String::new(),
            },
            (None, Some(a)) => format!("#{a}"),
            (None, None) => return Ok(None),
        };
        let mut parts = Vec::new();
        self.parts(&unwrapped(e), &mut parts)?;
        let tooltip = e.attr(Ns::W, "tooltip").unwrap_or("").to_string();
        Ok(Some(Part::Link { url, tooltip, parts }))
    }

    /// Parts of inserted or deleted content, where fields are not tracked.
    fn changed(&mut self, e: &Elem) -> Result<Vec<Part>> {
        let mut out = Vec::new();
        for c in unwrapped(e) {
            self.part(c, &mut out)?;
        }
        Ok(out)
    }

    fn part(&mut self, e: &Elem, out: &mut Vec<Part>) -> Result<()> {
        match (e.ns, e.name) {
            (Ns::W, "r") => self.run(e, out)?,
            (Ns::W, "ins" | "moveTo") => {
                if let Some(c) = change(e) {
                    out.push(Part::Inserted(c, self.changed(e)?));
                }
            }
            (Ns::W, "del" | "moveFrom") => {
                if let Some(c) = change(e) {
                    out.push(Part::Deleted(c, self.changed(e)?));
                }
            }
            (Ns::W, "hyperlink") => out.extend(self.hyperlink(e)?),
            (Ns::W, "bookmarkStart") => {
                if let (Some(_), Some(name)) = (e.attr(Ns::W, "id"), e.attr(Ns::W, "name")) {
                    out.push(if name == "_GoBack" { Part::Nothing } else { Part::Bookmark(name.to_string()) });
                }
            }
            (Ns::W, "commentRangeStart") => self.comment(e, out)?,
            (Ns::W, "commentRangeEnd") => {
                if let Some(id) = e.attr(Ns::W, "id") {
                    out.push(Part::CommentEnd(id.to_string()));
                }
            }
            (Ns::M, "oMath") => out.push(math(false, e)),
            (Ns::M, "oMathPara") => out.push(math(true, e)),
            _ => {}
        }
        Ok(())
    }

    fn comment(&mut self, e: &Elem, out: &mut Vec<Part>) -> Result<()> {
        let Some(id) = e.attr(Ns::W, "id") else { return Ok(()) };
        let Some(&comment) = self.comments.get(id) else { return Ok(()) };
        let Some(author) = comment.attr(Ns::W, "author") else { return Ok(()) };
        // Only `--track-changes=all` shows comments.
        let body = if self.opts.track_changes != TrackChanges::All {
            Vec::new()
        } else if self.note_depth == MAX_NOTE_DEPTH {
            return Err(Error::Parse("a comment in the document refers to itself".into()));
        } else {
            self.note_depth += 1;
            // Pandoc looks its pictures and links up where the comment is.
            let body = self.nested(comment)?;
            self.note_depth -= 1;
            body
        };
        let date = comment.attr(Ns::W, "date").map(String::from);
        out.push(Part::CommentStart { id: id.to_string(), author: author.to_string(), date, body });
        Ok(())
    }

    fn run(&mut self, e: &Elem, out: &mut Vec<Part>) -> Result<()> {
        let content = run_content(e);
        let child = |n| content.child(Ns::W, n);
        if let Some(r) = child("footnoteReference") {
            out.push(Part::Note(self.note(r.attr(Ns::W, "id"), Location::Footnote)?));
        } else if let Some(r) = child("endnoteReference") {
            out.push(Part::Note(self.note(r.attr(Ns::W, "id"), Location::Endnote)?));
        } else if let Some(d) = child("drawing") {
            self.drawing(d, out);
        } else if self.vml_image(content, out) || child("pict").is_some() {
            // Text next to it is not shown.
        } else {
            let rpr = child("rPr");
            let pieces = pieces(content, rpr.and_then(|r| r.child(Ns::W, "rFonts")));
            out.push(Part::Run(self.run_style(rpr), pieces));
        }
        Ok(())
    }

    fn run_style(&self, rpr: Option<&Elem>) -> RunStyle {
        let Some(rpr) = rpr else { return RunStyle::default() };
        let mut props = RunProps::parse(rpr);
        let style = rpr.child(Ns::W, "rStyle").and_then(|s| s.val()).and_then(|id| self.styles.character.get(id));
        // With the `styles` extension the style's name stands for its formatting.
        if let Some(s) = style.filter(|_| !self.opts.has(ext::STYLES)) {
            props.inherit(&s.props);
        }
        RunStyle::new(&props, self.bidi, style.map(|s| s.name.clone()), style.is_some_and(|s| s.verbatim))
    }

    /// Path of an embedded picture, which is added to the media bag.
    fn media(&mut self, rel: Option<&str>) -> Option<String> {
        let (name, path) = self.relationships[self.location as usize].get(rel?)?.media()?;
        if self.env.media.get(name).is_none() {
            let contents = self.package.read(&path)?;
            self.env.media.insert(name, mime_type_for(name).unwrap_or("application/octet-stream"), contents);
        }
        Some(name.to_string())
    }

    fn drawing(&mut self, d: &Elem, out: &mut Vec<Part>) {
        let props = d.descendant(Ns::Wp, "docPr");
        let get = |n| props.and_then(|p| p.attr(Ns::None, n)).unwrap_or("").to_string();
        let size = d.descendant(Ns::Wp, "extent").and_then(|x| {
            let inches = |n| x.attr(Ns::None, n)?.parse::<i64>().ok().map(|v| v as f64 / 914_400.0);
            Some((inches("cx")?, inches("cy")?))
        });
        let mut pictures = Vec::new();
        descendants(d, Ns::Pic, "pic", &mut pictures);
        for p in pictures {
            let Some(blip) = p.descendant(Ns::A, "blip") else { continue };
            let svg = blip.descendant(Ns::Asvg, "svgBlip").and_then(|s| s.attr(Ns::R, "embed"));
            if let Some(path) = self.media(svg.or_else(|| blip.attr(Ns::R, "embed"))) {
                out.push(Part::Image { path, title: get("title"), alt: get("descr"), size });
            }
        }
    }

    /// The first VML picture of a run; whether there is one.
    fn vml_image(&mut self, run: &Elem, out: &mut Vec<Part>) -> bool {
        let mut objects = run.children().filter(|c| c.is(Ns::W, "pict") || c.is(Ns::W, "object"));
        let Some(data) = objects.find_map(|o| o.descendant(Ns::V, "imagedata")) else { return false };
        if let Some(path) = self.media(data.attr(Ns::R, "id")) {
            out.push(Part::Image { path, title: String::new(), alt: String::new(), size: None });
        }
        true
    }
}

/// Separates the pictures of a paragraph from the rest of it, so that one can
/// be the caption of the other. Headings and numbered paragraphs stay whole.
fn split_pictures(par: Par) -> Vec<Body> {
    if par.style.list != ListRole::None || par.style.heading.is_some() || par.parts.is_empty() {
        return vec![Body::Par(par)];
    }
    let (pictures, rest): (Vec<_>, Vec<_>) = par.parts.into_iter().partition(|p| matches!(p, Part::Image { .. }));
    let mut out = Vec::new();
    if !pictures.is_empty() {
        out.push(Body::Par(Par { style: par.style.clone(), parts: pictures }));
    }
    if !rest.is_empty() {
        out.push(Body::Par(Par { style: par.style, parts: rest }));
    }
    out
}

/// Joins captions with the table or picture next to them. Of the paragraphs
/// that are not headings or list items, `eligible` ones can be captions.
fn attach_captions(body: Vec<Body>, eligible: fn(&Par) -> bool) -> Vec<Body> {
    let is_caption = |b: &Body| match b {
        Body::Par(p) => p.style.list == ListRole::None && p.style.heading.is_none() && eligible(p),
        _ => false,
    };
    let is_target = |b: &Body| match b {
        Body::Table(_) => true,
        Body::Par(p) => {
            p.style.list == ListRole::None && p.style.heading.is_none() && matches!(p.parts[..], [Part::Image { .. }])
        }
        _ => false,
    };
    let kept_with_next = |b: &Body| matches!(b, Body::Par(p) if p.style.keep_next);
    let mut out: Vec<Body> = Vec::with_capacity(body.len());
    let mut it = body.into_iter().peekable();
    while let Some(b) = it.next() {
        let pair = it.next_if(|next| {
            is_caption(&b) && is_target(next) || is_target(&b) && is_caption(next) && !kept_with_next(next)
        });
        let Some(next) = pair else {
            out.push(b);
            continue;
        };
        let (caption, target) = if is_caption(&b) && is_target(&next) { (b, next) } else { (next, b) };
        if let Body::Par(caption) = caption {
            out.push(Body::Captioned(Box::new(target), caption));
        }
    }
    out
}

fn change(e: &Elem) -> Option<Change> {
    e.attr(Ns::W, "id")?;
    Some(Change { author: e.attr(Ns::W, "author")?.to_string(), date: e.attr(Ns::W, "date").map(String::from) })
}

fn descendants<'e, 'a>(e: &'e Elem<'a>, ns: Ns, name: &str, out: &mut Vec<&'e Elem<'a>>) {
    for c in e.children() {
        if c.is(ns, name) {
            out.push(c);
        } else {
            descendants(c, ns, name, out);
        }
    }
}

fn math(display: bool, formula: &Elem) -> Part {
    let name = if display { "oMathPara" } else { "oMath" };
    let mut omml = format!(
        "<m:{name} xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
         xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">"
    );
    for c in formula.children() {
        c.write_xml(&mut omml);
    }
    omml.push_str(&format!("</m:{name}>"));
    Part::Math { display, omml }
}

/// Text of a run, with symbol fonts mapped to Unicode.
fn pieces(content: &Elem, fonts: Option<&Elem>) -> Vec<Piece> {
    let font = fonts.and_then(|f| f.attr(Ns::W, "ascii").or_else(|| f.attr(Ns::W, "hAnsi")));
    let mut out = Vec::new();
    for e in content.children().filter(|e| e.ns == Ns::W) {
        match e.name {
            "t" | "delText" => out.push(Piece::Text(match font.filter(|f| symbol(f, 'a').is_some()) {
                Some(font) => e.text().chars().map(|c| symbol(font, c).unwrap_or(c)).collect(),
                None => plain_text(e),
            })),
            "sym" => {
                let char = e.attr(Ns::W, "char").and_then(|c| char::from_u32(u32::from_str_radix(c, 16).ok()?));
                let mapped = char.and_then(|c| symbol(e.attr(Ns::W, "font")?, c));
                out.extend(mapped.map(|c| Piece::Text(c.to_string())));
            }
            "br" => out.push(Piece::Break),
            "tab" => out.push(Piece::Tab),
            "noBreakHyphen" => out.push(Piece::Text("\u{2011}".into())),
            "softHyphen" => out.push(Piece::Text("\u{AD}".into())),
            _ => {}
        }
    }
    out
}

fn plain_text(e: &Elem) -> String {
    match &e.nodes[..] {
        [Node::Text(t)] => t.to_string(),
        _ => e.text(),
    }
}
