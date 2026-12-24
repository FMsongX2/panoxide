//! PresentationML of the slides.

use super::model::*;
use super::reference::{set_text, Area, Layout as RefLayout, LayoutKind, Placeholder, Reference, EMU_PER_POINT};
use super::slides::{Destination, Presentation};
use super::xml::{escape, escape_into, Node, DECL};
use panoxide_core::ast::{Alignment, ListNumberDelim, ListNumberStyle, MathType};
use panoxide_core::image::{image_size, image_type, ImageSize, ImageType};
use panoxide_core::media::{extension_for_mime, mime_type_for};
use panoxide_core::{resource, Env, Error, Result};
use std::collections::HashMap;
use std::fmt::Write;

/// Around shapes with formulas.
const MATH_START: &str = "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\">\
    <mc:Choice xmlns:a14=\"http://schemas.microsoft.com/office/drawing/2010/main\" Requires=\"a14\">";
const MATH_END: &str = "</mc:Choice></mc:AlternateContent>";

pub const NAMESPACES: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
const GROUP: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\" /><p:cNvGrpSpPr /><p:nvPr /></p:nvGrpSpPr>\
    <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\" /><a:ext cx=\"0\" cy=\"0\" /><a:chOff x=\"0\" y=\"0\" />\
    <a:chExt cx=\"0\" cy=\"0\" /></a:xfrm></p:grpSpPr>";
/// Space for the caption below a picture or table, in points.
const CAPTION_HEIGHT: f64 = 40.0;
/// Space between stacked text and tables, in points.
const GAP: f64 = 10.0;
const QUOTE_MARGIN: i64 = 1270000;

/// An image file of the package.
pub struct Media {
    /// `image1.png`
    pub file: String,
    pub mime: Option<String>,
    pub data: Vec<u8>,
    size: Option<ImageSize>,
}

/// Target of a relationship of a slide.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Layout(String),
    /// Index of the notes slide.
    Notes(usize),
    Slide(usize),
    Url(String),
    Image(String),
}

/// One finished slide.
pub struct SlidePart {
    pub xml: String,
    pub rels: Vec<(usize, Target)>,
    pub notes_xml: Option<String>,
}

/// Which footers the slide master shows.
#[derive(Clone, Copy)]
struct Footers {
    date: bool,
    footer: bool,
    number: bool,
    on_title_slide: bool,
}

pub struct Emitter<'a> {
    reference: &'a Reference,
    presentation: &'a Presentation,
    env: &'a mut Env,
    dpi: i64,
    code_font: String,
    footers: Option<Footers>,
    /// Text for date footers, from the metadata.
    date: String,
    pub media: Vec<Media>,
    media_index: HashMap<String, usize>,
    /// Number of the first image file.
    first_media: usize,
    notes_slides: usize,
    slide: SlideState,
}

/// State of the slide being written.
#[derive(Default)]
struct SlideState {
    rels: Vec<(usize, Target)>,
    /// Shapes with incremental paragraphs, as `(shape id, paragraphs)`.
    steps: Vec<(String, Vec<usize>)>,
    /// Ids of the shapes written for the current placeholder.
    ids: Vec<String>,
    /// Incremental paragraphs of the text, pictures and tables they come from.
    pending: Vec<Vec<usize>>,
}

fn emu(points: f64) -> i64 {
    points.round_ties_even() as i64 * EMU_PER_POINT
}

fn xfrm(tag: &str, a: Area) -> String {
    format!(
        "<{tag}><a:off x=\"{}\" y=\"{}\" /><a:ext cx=\"{}\" cy=\"{}\" /></{tag}>",
        emu(a.x),
        emu(a.y),
        emu(a.w),
        emu(a.h)
    )
}

impl<'a> Emitter<'a> {
    pub fn new(
        reference: &'a Reference,
        presentation: &'a Presentation,
        env: &'a mut Env,
        dpi: i64,
        code_font: String,
        first_media: usize,
    ) -> Self {
        let on = |v: Option<&str>| !matches!(v, Some("0" | "false"));
        let footers = reference.master.child("p:hf").map(|hf| Footers {
            date: on(hf.attr("dt")),
            footer: on(hf.attr("ftr")),
            number: on(hf.attr("sldNum")),
            on_title_slide: on(reference.presentation.attr("showSpecialPlsOnTitleSld")),
        });
        let date = match presentation.slides.first().map(|s| &s.layout) {
            Some(Layout::Metadata { date, .. }) => elems_text(date),
            _ => String::new(),
        };
        Emitter {
            reference,
            presentation,
            env,
            dpi,
            code_font,
            footers,
            date,
            media: Vec::new(),
            media_index: HashMap::new(),
            first_media,
            notes_slides: 0,
            slide: SlideState::default(),
        }
    }

    pub fn slide(&mut self, index: usize) -> Result<SlidePart> {
        let slide = &self.presentation.slides[index];
        let kind = match &slide.layout {
            Layout::Metadata { .. } => LayoutKind::TitleSlide,
            Layout::Section(_) => LayoutKind::SectionHeader,
            Layout::Content { .. } => LayoutKind::TitleAndContent,
            Layout::Captioned { .. } => LayoutKind::ContentWithCaption,
            Layout::TwoContent { .. } => LayoutKind::TwoContent,
            Layout::Comparison { .. } => LayoutKind::Comparison,
            Layout::Blank => LayoutKind::Blank,
        };
        let layout = self.reference.layout(kind);
        self.slide = SlideState::default();
        self.relate(Target::Layout(layout.file.clone()));
        let notes_xml = if slide.notes.is_empty() {
            None
        } else {
            self.notes_slides += 1;
            self.relate(Target::Notes(self.notes_slides));
            Some(self.notes(index, &slide.notes)?)
        };

        let background = match &slide.background {
            Some(src) => self.background(src)?,
            None => String::new(),
        };
        let mut tree = String::new();
        self.contents(&slide.layout, layout, &mut tree)?;
        self.footers(kind, layout, &mut tree);
        let mut xml = format!("{DECL}<p:sld {NAMESPACES}><p:cSld>{background}");
        let frame = layout.slide_tree();
        frame.write_start(&mut xml);
        xml.push('>');
        frame.kids.iter().for_each(|k| k.write(&mut xml));
        let _ = write!(xml, "{tree}</p:spTree></p:cSld>");
        self.timing(&mut xml);
        xml.push_str("</p:sld>");
        Ok(SlidePart { xml, rels: std::mem::take(&mut self.slide.rels), notes_xml })
    }

    fn relate(&mut self, target: Target) -> usize {
        let id = self.slide.rels.len() + 1;
        self.slide.rels.push((id, target));
        id
    }

    fn contents(&mut self, slide: &Layout, layout: &RefLayout, out: &mut String) -> Result<()> {
        match slide {
            Layout::Metadata { title, subtitle, authors, date } => {
                self.title(title, Placeholder::MainTitle, layout, out)?;
                let mut elems = subtitle.clone();
                let authors = authors.join(&ParaElem::Break);
                if !elems.is_empty() && !authors.is_empty() {
                    elems.extend([ParaElem::Break, ParaElem::Break]);
                }
                elems.extend(authors);
                self.title(&elems, Placeholder::Subtitle, layout, out)?;
                if !self.footers.is_some_and(|f| f.date) {
                    self.title(date, Placeholder::Date, layout, out)?;
                }
            }
            Layout::Section(title) => self.title(title, Placeholder::Title, layout, out)?,
            Layout::Content { title, shapes } => {
                self.title(title, Placeholder::Title, layout, out)?;
                self.main_content(shapes, layout, out)?;
            }
            Layout::Captioned { title, text, content } => {
                self.title(title, Placeholder::Title, layout, out)?;
                self.shapes(text, Placeholder::Body(0), layout, out)?;
                self.main_content(content, layout, out)?;
            }
            Layout::TwoContent { title, columns } => {
                self.title(title, Placeholder::Title, layout, out)?;
                for (i, c) in columns.iter().enumerate() {
                    self.shapes(c, Placeholder::Object(i), layout, out)?;
                }
            }
            Layout::Comparison { title, columns } => {
                self.title(title, Placeholder::Title, layout, out)?;
                for (i, [above, below]) in columns.iter().enumerate() {
                    self.shapes(above, Placeholder::Body(i), layout, out)?;
                    self.shapes(below, Placeholder::Object(i), layout, out)?;
                }
            }
            Layout::Blank => {}
        }
        Ok(())
    }

    /// A placeholder with a single paragraph; left out if there is no text.
    fn title(&mut self, elems: &[ParaElem], p: Placeholder, layout: &RefLayout, out: &mut String) -> Result<()> {
        if elems.is_empty() {
            return Ok(());
        }
        if layout.placeholder(p).is_err() {
            out.push_str("<p:sp />");
            return Ok(());
        }
        let para = Paragraph { props: ParaProps::default(), elems: elems.to_vec() };
        self.text(&[&para], p, None, layout, out)?;
        self.finish_part();
        Ok(())
    }

    fn main_content(&mut self, shapes: &[Shape], layout: &RefLayout, out: &mut String) -> Result<()> {
        let text = shapes.iter().any(|s| matches!(s, Shape::Text(_)));
        let table = shapes.iter().any(|s| matches!(s, Shape::Table(_)));
        if text && table {
            self.stacked(shapes, layout, out)
        } else {
            self.shapes(shapes, Placeholder::Object(0), layout, out)
        }
    }

    /// Shapes on top of each other in one placeholder.
    fn shapes(&mut self, shapes: &[Shape], place: Placeholder, layout: &RefLayout, out: &mut String) -> Result<()> {
        let mut i = 0;
        while i < shapes.len() {
            let n = run_of_text(&shapes[i..]).max(1);
            match &shapes[i] {
                Shape::Text(_) => self.text(&paragraphs(&shapes[i..i + n]), place, None, layout, out)?,
                Shape::Picture(p) => self.picture(p, place, layout, out)?,
                Shape::Table(t) => self.table(t, self.reference.area(layout, place), out)?,
                Shape::Raw(s) => {
                    self.slide.pending.push(Vec::new());
                    out.push_str(s);
                }
            }
            i += n;
        }
        self.finish_part();
        Ok(())
    }

    /// Text and tables below each other. Other shapes take up space only.
    fn stacked(&mut self, shapes: &[Shape], layout: &RefLayout, out: &mut String) -> Result<()> {
        let main = Placeholder::Object(0);
        let area = self.reference.area(layout, main);
        // Every paragraph gets the same share, and every table row half of it. Pictures are left out, but not their share.
        let share = |s: &Shape| match s {
            Shape::Text(paras) => paras.len() as f64,
            Shape::Picture(_) => 2.0,
            Shape::Table(t) => (t.rows.len().max(1) + 1) as f64 / 2.0,
            Shape::Raw(_) => 1.0,
        };
        let count = shapes.iter().map(share).sum::<f64>();
        let unit = (area.h - count * GAP) / count;
        let mut y = area.y;
        let mut i = 0;
        while i < shapes.len() {
            let n = run_of_text(&shapes[i..]).max(1);
            let shares = shapes[i..i + n].iter().map(share).sum::<f64>();
            let h = (shares * unit + (shares - 1.0) * GAP).round_ties_even();
            let area = Area { y, h, ..area };
            match &shapes[i] {
                Shape::Text(_) => self.text(&paragraphs(&shapes[i..i + n]), main, Some(area), layout, out)?,
                Shape::Table(t) => self.table(t, area, out)?,
                Shape::Picture(_) | Shape::Raw(_) => self.slide.pending.push(Vec::new()),
            }
            y += h + GAP;
            i += n;
        }
        self.finish_part();
        Ok(())
    }

    fn text(
        &mut self,
        paras: &[&Paragraph],
        p: Placeholder,
        area: Option<Area>,
        layout: &RefLayout,
        out: &mut String,
    ) -> Result<()> {
        let shape = layout.placeholder(p)?;
        let math = paras.iter().any(|p| p.elems.iter().any(|e| matches!(e, ParaElem::Math(..))));
        if math {
            out.push_str(MATH_START);
        }
        let mut text = String::new();
        for p in paras {
            self.paragraph(p, &mut text)?;
        }
        shape.write_start(out);
        out.push('>');
        // Text placeholders inherit their position from the layout.
        let positioned = !matches!(p, Placeholder::Body(_) | Placeholder::Object(_));
        for k in &shape.kids {
            match k {
                Node::Elem(e) if e.name == "p:spPr" && !positioned => match area {
                    Some(a) => {
                        let _ = write!(out, "<p:spPr>{}</p:spPr>", xfrm("a:xfrm", a));
                    }
                    None => out.push_str("<p:spPr />"),
                },
                Node::Elem(e) if e.name == "p:txBody" => {
                    let _ = write!(out, "<p:txBody><a:bodyPr /><a:lstStyle />{text}</p:txBody>");
                }
                k => k.write(out),
            }
        }
        out.push_str("</p:sp>");
        if math {
            out.push_str(MATH_END);
        }
        let id = shape.path(&["p:nvSpPr", "p:cNvPr"]).and_then(|e| e.attr("id")).unwrap_or_default();
        self.slide.ids.push(id.to_string());
        self.slide.pending.push((0..paras.len()).filter(|&i| paras[i].props.incremental).collect());
        Ok(())
    }

    /// Assigns the incremental paragraphs of a placeholder to shape ids.
    ///
    /// Both are matched by position. Captions have a shape of their own, so
    /// the animation of text after one refers to the wrong shape, as in pandoc.
    fn finish_part(&mut self) {
        let ids = self.slide.ids.drain(..);
        let steps = ids.zip(self.slide.pending.drain(..)).filter(|(_, p)| !p.is_empty());
        self.slide.steps.extend(steps);
    }

    // -------------------------------------------------------------- text

    fn paragraph(&mut self, p: &Paragraph, out: &mut String) -> Result<()> {
        out.push_str("<a:p>");
        self.paragraph_props(&p.props, out);
        for e in &p.elems {
            match e {
                ParaElem::Run(props, text) => self.run(props, text, out)?,
                ParaElem::Break => out.push_str("<a:br />"),
                ParaElem::Raw(s) => out.push_str(s),
                ParaElem::Math(kind, tex) => self.math(*kind, tex, out)?,
            }
        }
        out.push_str("</a:p>");
        Ok(())
    }

    fn paragraph_props(&self, p: &ParaProps, out: &mut String) {
        let _ = write!(out, "<a:pPr lvl=\"{}\"", p.level);
        let mut margin = |indent: i64, left: Option<i64>| {
            let _ = write!(out, " indent=\"{indent}\"");
            if let Some(l) = left {
                let _ = write!(out, " marL=\"{l}\"");
            }
        };
        match p.margin {
            Margin::Inherit => {}
            Margin::Zero => margin(0, Some(0)),
            Margin::Code => margin(0, None),
            Margin::Quote => margin(0, Some(QUOTE_MARGIN)),
            Margin::ListItem => {
                if let Some((left, _)) = self.reference.indent(p.level) {
                    margin(0, Some(left));
                }
            }
            Margin::Hanging => {
                if let Some((left, next)) = self.reference.indent(p.level) {
                    margin(left - next, Some(next));
                }
            }
        }
        if let Some(a) = p.align {
            out.push_str(match a {
                Alignment::AlignLeft => " algn=\"l\"",
                Alignment::AlignRight => " algn=\"r\"",
                Alignment::AlignCenter => " algn=\"ctr\"",
                Alignment::AlignDefault => "",
            });
        }
        if !p.space_before && p.bullet == Bullet::Inherit {
            out.push_str(" />");
            return;
        }
        out.push('>');
        if p.space_before {
            out.push_str("<a:spcBef><a:spcPts val=\"3000\" /></a:spcBef>");
        }
        match p.bullet {
            Bullet::Inherit => {}
            Bullet::None => out.push_str("<a:buNone />"),
            Bullet::Number((start, style, delim)) => {
                out.push_str("<a:buAutoNum");
                if start != 1 {
                    let _ = write!(out, " startAt=\"{start}\"");
                }
                let style = match style {
                    ListNumberStyle::LowerAlpha => "alphaLc",
                    ListNumberStyle::UpperAlpha => "alphaUc",
                    ListNumberStyle::LowerRoman => "romanLc",
                    ListNumberStyle::UpperRoman => "romanUc",
                    ListNumberStyle::Decimal | ListNumberStyle::DefaultStyle | ListNumberStyle::Example => "arabic",
                };
                let delim = match delim {
                    ListNumberDelim::OneParen => "ParenR",
                    ListNumberDelim::TwoParens => "ParenBoth",
                    ListNumberDelim::Period | ListNumberDelim::DefaultDelim => "Period",
                };
                let _ = write!(out, " type=\"{style}{delim}\" />");
            }
        }
        out.push_str("</a:pPr>");
    }

    fn run(&mut self, p: &RunProps, text: &str, out: &mut String) -> Result<()> {
        out.push_str("<a:r><a:rPr");
        if let Some(s) = p.size {
            let _ = write!(out, " sz=\"{s}\"");
        }
        for (on, attr) in [
            (p.bold, " b=\"1\""),
            (p.italic, " i=\"1\""),
            (p.underline, " u=\"sng\""),
            (p.strike, " strike=\"sngStrike\""),
        ] {
            if on {
                out.push_str(attr);
            }
        }
        if let Some(b) = p.baseline {
            let _ = write!(out, " baseline=\"{b}\"");
        }
        if p.small_caps {
            out.push_str(" cap=\"small\"");
        }
        let link = self.link(p.link.as_ref())?;
        if link.is_none() && p.color.is_none() && !p.code {
            out.push_str(" />");
        } else {
            out.push('>');
            if let Some((id, slide)) = link {
                hyperlink(id, slide, out);
            }
            if let Some(c) = &p.color {
                let _ = write!(out, "<a:solidFill><a:srgbClr val=\"{c}\" /></a:solidFill>");
            }
            if p.code {
                let _ = write!(out, "<a:latin typeface=\"{}\" />", escape(&self.code_font));
            }
            out.push_str("</a:rPr>");
        }
        out.push_str("<a:t>");
        escape_into(text, out);
        out.push_str("</a:t></a:r>");
        Ok(())
    }

    /// Relationship id of a link, and whether it leads to a slide.
    fn link(&mut self, l: Option<&Link>) -> Result<Option<(usize, bool)>> {
        // pandoc fails if the slide is missing, too.
        let missing = |id: &str| {
            Error::Other(
                62,
                format!(
                    "Something we thought was impossible happened!\n\
                     Please report this to pandoc's developers: Slide Id SlideId \"{id}\" not found."
                ),
            )
        };
        let slide = match l {
            Some(Link::Url(u)) => return Ok(Some((self.relate(Target::Url(u.clone())), false))),
            Some(Link::Endnotes) => Some(self.presentation.endnotes.ok_or_else(|| missing("EndNotes"))?),
            Some(Link::Anchor(id)) => match self.presentation.anchors.get(id) {
                Some(Destination::Slide(i)) => Some(*i),
                Some(Destination::Missing(name)) => return Err(missing(name)),
                None => None,
            },
            None => None,
        };
        Ok(slide.map(|i| (self.relate(Target::Slide(i)), true)))
    }

    fn math(&mut self, kind: MathType, tex: &str, out: &mut String) -> Result<()> {
        match panoxide_math::tex_to_omml(kind, tex) {
            Ok(m) => {
                // The namespace is declared on the formula itself.
                let end = m.find(['>', ' ', '/']).unwrap_or(m.len());
                let _ = write!(
                    out,
                    "<a14:m>{} xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"{}</a14:m>",
                    &m[..end],
                    &m[end..]
                );
            }
            Err(e) => {
                self.env.warn(format!("Could not convert TeX math {tex}, rendering as TeX:\n{e}"));
                let delimiter = if kind == MathType::DisplayMath { "$$" } else { "$" };
                self.run(&RunProps::default(), &format!("{delimiter}{tex}{delimiter}"), out)?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------- graphics

    /// Index of the image in the package.
    fn load(&mut self, src: &str) -> Result<usize> {
        if let Some(&i) = self.media_index.get(src) {
            return Ok(i);
        }
        let (data, mime) = resource::fetch(src, self.env)?;
        let mime = mime.or_else(|| mime_type_for(src).map(str::to_string));
        let ext = mime.as_deref().and_then(extension_for_mime).or_else(|| image_type(&data).map(extension));
        let number = self.first_media + self.media.len();
        let file = match ext {
            Some(e) => format!("image{number}.{e}"),
            None => format!("image{number}"),
        };
        let size = image_size(&data, self.dpi).ok();
        self.media.push(Media { file, mime, data, size });
        self.media_index.insert(src.into(), self.media.len() - 1);
        Ok(self.media.len() - 1)
    }

    /// Relationship id and index of an image.
    fn image(&mut self, src: &str) -> Result<(usize, usize)> {
        let i = self.load(src)?;
        let target = Target::Image(self.media[i].file.clone());
        Ok((self.relate(target), i))
    }

    fn picture(&mut self, p: &Picture, place: Placeholder, layout: &RefLayout, out: &mut String) -> Result<()> {
        let (id, index) = self.image(&p.src)?;
        if !self.media[index].file.contains('.') {
            // Not an image; its description takes its place.
            let para = Paragraph { props: ParaProps::default(), elems: p.caption.clone() };
            return self.text(&[&para], place, None, layout, out);
        }
        let area = self.reference.area(layout, place);
        let size = self.media[index].size.unwrap_or(ImageSize::UNKNOWN);
        let inner = if p.caption.is_empty() { area } else { above_caption(area) };
        let ratio = size.width.max(1) as f64 / size.height.max(1) as f64;
        let (w, h) = if inner.w / inner.h < ratio { (inner.w, inner.w / ratio) } else { (inner.h * ratio, inner.h) };
        let place = Area { x: inner.x + (inner.w - w) / 2.0, y: inner.y + (inner.h - h) / 2.0, w, h };
        let description = if p.title.is_empty() { p.src.clone() } else { format!("{}\n\n{}", p.title, p.src) };
        let _ = write!(
            out,
            "<p:pic><p:nvPicPr><p:cNvPr descr=\"{}\" id=\"0\" name=\"Picture 1\"",
            escape(&description)
        );
        match self.link(p.link.as_ref())? {
            Some((id, slide)) => {
                out.push('>');
                hyperlink(id, slide, out);
                out.push_str("</p:cNvPr>");
            }
            None => out.push_str(" />"),
        }
        let _ = write!(
            out,
            "<p:cNvPicPr><a:picLocks noGrp=\"1\" noChangeAspect=\"1\" /></p:cNvPicPr><p:nvPr /></p:nvPicPr>\
             <p:blipFill><a:blip r:embed=\"rId{id}\" /><a:stretch><a:fillRect /></a:stretch></p:blipFill>\
             <p:spPr bwMode=\"auto\">{}<a:prstGeom prst=\"rect\"><a:avLst /></a:prstGeom><a:noFill />\
             <a:ln w=\"9525\"><a:noFill /><a:headEnd /><a:tailEnd /></a:ln></p:spPr></p:pic>",
            xfrm("a:xfrm", place)
        );
        self.slide.ids.push("0".into());
        self.slide.pending.push(Vec::new());
        self.caption(&p.caption, area, out)
    }

    fn caption(&mut self, caption: &[ParaElem], area: Area, out: &mut String) -> Result<()> {
        if caption.is_empty() {
            return Ok(());
        }
        let math = caption.iter().any(|e| matches!(e, ParaElem::Math(..)));
        if math {
            out.push_str(MATH_START);
        }
        let place = Area { y: area.y + area.h - CAPTION_HEIGHT, h: CAPTION_HEIGHT, ..area };
        let _ = write!(
            out,
            "<p:sp><p:nvSpPr><p:cNvPr id=\"1\" name=\"TextBox 3\" /><p:cNvSpPr txBox=\"1\" />\
             <p:nvPr><p:ph idx=\"1\" /></p:nvPr></p:nvSpPr><p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst />\
             </a:prstGeom><a:noFill /></p:spPr><p:txBody><a:bodyPr /><a:lstStyle />",
            xfrm("a:xfrm", place)
        );
        let props = ParaProps { align: Some(Alignment::AlignCenter), ..ParaProps::default() };
        self.paragraph(&Paragraph { props, elems: caption.to_vec() }, out)?;
        out.push_str("</p:txBody></p:sp>");
        if math {
            out.push_str(MATH_END);
        }
        self.slide.ids.push("1".into());
        Ok(())
    }

    fn table(&mut self, t: &TableShape, area: Area, out: &mut String) -> Result<()> {
        let inner = if t.caption.is_empty() { area } else { above_caption(area) };
        let _ = write!(
            out,
            "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"6\" name=\"Content Placeholder 5\" />\
             <p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\" /></p:cNvGraphicFramePr><p:nvPr><p:ph idx=\"1\" />\
             </p:nvPr></p:nvGraphicFramePr>{}<a:graphic>\
             <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl>\
             <a:tblPr firstRow=\"{}\" bandRow=\"1\"><a:tableStyleId>{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}</a:tableStyleId>\
             </a:tblPr>",
            xfrm("p:xfrm", inner),
            t.has_head as u8
        );
        let relative = t.widths.iter().all(|w| *w > 0.0);
        // Columns of unspecified width are derived from the rows.
        let no_rows = !t.has_head && t.rows.is_empty();
        let widths = if no_rows && !relative { &[] } else { &t.widths[..] };
        let total: f64 = widths.iter().sum();
        let mut grid = String::new();
        for w in widths {
            let w = if relative { inner.w * w / total } else { (inner.w / widths.len() as f64).floor() };
            let _ = write!(grid, "<a:gridCol w=\"{}\" />", emu(w));
        }
        element("a:tblGrid", "", &grid, out);
        if t.header.iter().any(|c| !c.is_empty()) {
            self.table_row(&t.header, true, out)?;
        }
        for r in &t.rows {
            self.table_row(r, false, out)?;
        }
        out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        self.slide.ids.push("6".into());
        self.slide.pending.push(Vec::new());
        self.caption(&t.caption, area, out)
    }

    fn table_row(&mut self, cells: &[Vec<Paragraph>], header: bool, out: &mut String) -> Result<()> {
        let mut row = String::new();
        for c in cells {
            row.push_str("<a:tc><a:txBody><a:bodyPr /><a:lstStyle />");
            if c.is_empty() {
                row.push_str("<a:p><a:endParaRPr /></a:p>");
            }
            for p in c {
                self.paragraph(p, &mut row)?;
            }
            row.push_str("</a:txBody>");
            if header {
                row.push_str("<a:tcPr />");
            }
            row.push_str("</a:tc>");
        }
        element("a:tr", " h=\"0\"", &row, out);
        Ok(())
    }

    /// An image that covers the slide; parts beyond its edges are cut off.
    fn background(&mut self, src: &str) -> Result<String> {
        let (id, index) = self.image(src)?;
        let crop = self.media[index].size.map(|s| self.background_crop(s)).unwrap_or_default();
        Ok(format!(
            "<p:bg><p:bgPr><a:blipFill dpi=\"0\" rotWithShape=\"1\"><a:blip r:embed=\"rId{id}\"><a:lum /></a:blip>\
             <a:srcRect /><a:stretch><a:fillRect{crop} /></a:stretch></a:blipFill><a:effectsLst /></p:bgPr></p:bg>"
        ))
    }

    /// How far an image that covers the slide extends beyond its edges.
    fn background_crop(&self, size: ImageSize) -> String {
        let slide = self.reference.slide_area();
        let image = size.width.max(1) as f64 / size.height.max(1) as f64;
        let excess = |a: f64, b: f64| ((a / b - 1.0) / 2.0 * 100.0).round_ties_even() as i64 * -1000;
        let ratio = slide.w / slide.h;
        let (e, sides) = if image < ratio {
            (excess(slide.w / image, slide.h), ["t", "b"])
        } else if image > ratio {
            (excess(slide.h * image, slide.w), ["l", "r"])
        } else {
            return String::new();
        };
        sides.map(|s| format!(" {s}=\"{e}\"")).concat()
    }

    // ----------------------------------------------- footers, animation

    fn footers(&self, kind: LayoutKind, layout: &RefLayout, out: &mut String) {
        let Some(f) = self.footers else { return };
        if kind == LayoutKind::TitleSlide && !f.on_title_slide {
            return;
        }
        if f.date {
            if let Some(shape) = layout.footer("dt") {
                if self.date.is_empty() {
                    shape.write(out);
                } else {
                    let mut shape = shape.clone();
                    set_text(&mut shape, &self.date);
                    shape.write(out);
                }
            }
        }
        for (on, name) in [(f.footer, "ftr"), (f.number, "sldNum")] {
            if let Some(shape) = layout.footer(name).filter(|_| on) {
                shape.write(out);
            }
        }
    }

    /// Shows incremental paragraphs one by one on click.
    fn timing(&self, out: &mut String) {
        if self.slide.steps.is_empty() {
            return;
        }
        out.push_str(
            "<p:timing><p:tnLst><p:par><p:cTn id=\"1\" dur=\"indefinite\" restart=\"never\" nodeType=\"tmRoot\">\
             <p:childTnLst><p:seq concurrent=\"1\" nextAc=\"seek\"><p:cTn id=\"2\" dur=\"indefinite\" nodeType=\"mainSeq\">\
             <p:childTnLst>",
        );
        let start = "<p:stCondLst><p:cond delay=\"0\" /></p:stCondLst>";
        let mut id = 3;
        for (shape, paras) in &self.slide.steps {
            for p in paras {
                let _ = write!(
                    out,
                    "<p:par><p:cTn id=\"{id}\" fill=\"hold\"><p:stCondLst><p:cond delay=\"indefinite\" /></p:stCondLst>\
                     <p:childTnLst><p:par><p:cTn id=\"{}\" fill=\"hold\">{start}<p:childTnLst><p:par>\
                     <p:cTn id=\"{}\" presetID=\"1\" presetClass=\"entr\" presetSubtype=\"0\" fill=\"hold\" grpId=\"0\" \
                     nodeType=\"clickEffect\">{start}<p:childTnLst><p:set><p:cBhvr>\
                     <p:cTn id=\"{}\" dur=\"1\" fill=\"hold\">{start}</p:cTn>\
                     <p:tgtEl><p:spTgt spid=\"{shape}\"><p:txEl><p:pRg st=\"{p}\" end=\"{p}\" /></p:txEl></p:spTgt></p:tgtEl>\
                     <p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr>\
                     <p:to><p:strVal val=\"visible\" /></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst>\
                     </p:cTn></p:par></p:childTnLst></p:cTn></p:par>",
                    id + 1,
                    id + 2,
                    id + 3
                );
                id += 4;
            }
        }
        out.push_str(
            "</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt=\"onPrev\" delay=\"0\"><p:tgtEl><p:sldTgt /></p:tgtEl></p:cond>\
             </p:prevCondLst><p:nextCondLst><p:cond evt=\"onNext\" delay=\"0\"><p:tgtEl><p:sldTgt /></p:tgtEl></p:cond>\
             </p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst>",
        );
        for (shape, _) in &self.slide.steps {
            let _ = write!(out, "<p:bldP spid=\"{shape}\" grpId=\"0\" uiExpand=\"1\" build=\"p\" />");
        }
        out.push_str("</p:bldLst></p:timing>");
    }

    fn notes(&mut self, index: usize, paras: &[Paragraph]) -> Result<String> {
        let number_id = self.reference.notes_number_id.as_deref();
        let number_id = number_id
            .ok_or_else(|| Error::Other(63, "No field id for slide numbers in notesMaster.xml".into()))?;
        let mut out = format!(
            "{DECL}<p:notes {NAMESPACES}><p:cSld><p:spTree>{GROUP}<p:sp><p:nvSpPr>\
             <p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\" /><p:cNvSpPr>\
             <a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\" /></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\" /></p:nvPr>\
             </p:nvSpPr><p:spPr /></p:sp><p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\" /><p:cNvSpPr>\
             <a:spLocks noGrp=\"1\" /></p:cNvSpPr><p:nvPr><p:ph type=\"body\" idx=\"1\" /></p:nvPr></p:nvSpPr><p:spPr />\
             <p:txBody><a:bodyPr /><a:lstStyle />"
        );
        for (i, p) in paras.iter().enumerate() {
            self.paragraph(p, &mut out)?;
            if i + 1 < paras.len() {
                self.paragraph(&Paragraph { props: ParaProps::default(), elems: Vec::new() }, &mut out)?;
            }
        }
        let _ = write!(
            out,
            "</p:txBody></p:sp><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Slide Number Placeholder 3\" /><p:cNvSpPr>\
             <a:spLocks noGrp=\"1\" /></p:cNvSpPr><p:nvPr><p:ph type=\"sldNum\" sz=\"quarter\" idx=\"10\" /></p:nvPr>\
             </p:nvSpPr><p:spPr /><p:txBody><a:bodyPr /><a:lstStyle /><a:p>\
             <a:fld id=\"{}\" type=\"slidenum\"><a:rPr lang=\"en-US\" />\
             <a:t>{}</a:t></a:fld><a:endParaRPr lang=\"en-US\" /></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>",
            escape(number_id),
            index + 1
        );
        Ok(out)
    }
}

/// Writes an element with the given attributes and contents.
fn element(name: &str, attrs: &str, contents: &str, out: &mut String) {
    let _ = if contents.is_empty() {
        write!(out, "<{name}{attrs} />")
    } else {
        write!(out, "<{name}{attrs}>{contents}</{name}>")
    };
}

fn hyperlink(id: usize, slide: bool, out: &mut String) {
    let _ = write!(out, "<a:hlinkClick r:id=\"rId{id}\"");
    if slide {
        out.push_str(" action=\"ppaction://hlinksldjump\"");
    }
    out.push_str(" />");
}

fn extension(t: ImageType) -> &'static str {
    match t {
        ImageType::Png => "png",
        ImageType::Gif => "gif",
        ImageType::Jpeg => "jpeg",
        ImageType::Svg => "svg",
        ImageType::Pdf => "pdf",
        ImageType::Eps => "eps",
        ImageType::Emf => "emf",
        ImageType::Tiff => "tiff",
        ImageType::Webp => "webp",
    }
}

fn above_caption(a: Area) -> Area {
    Area { h: a.h - CAPTION_HEIGHT, ..a }
}

/// Number of text shapes at the start.
fn run_of_text(shapes: &[Shape]) -> usize {
    shapes.iter().take_while(|s| matches!(s, Shape::Text(_))).count()
}

fn paragraphs(shapes: &[Shape]) -> Vec<&Paragraph> {
    shapes.iter().filter_map(|s| if let Shape::Text(p) = s { Some(p) } else { None }).flatten().collect()
}

fn elems_text(elems: &[ParaElem]) -> String {
    let mut s = String::new();
    for e in elems {
        match e {
            ParaElem::Run(_, t) => s.push_str(t),
            ParaElem::Break => s.push(' '),
            ParaElem::Math(..) | ParaElem::Raw(_) => {}
        }
    }
    s
}
