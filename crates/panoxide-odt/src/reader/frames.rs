//! Frames: formulas, pictures and pictures with a caption.

use super::inlines::relative_to_document;
use super::{is, Reader, DRAW, MATHML, OFFICE, SVG, TEXT, XLINK};
use panoxide_core::ast::*;
use panoxide_core::image::{image_type, ImageType};
use panoxide_core::media::{extension_for_mime, mime_type_for};
use panoxide_core::resource::base64_decode;
use panoxide_core::util::auto_identifier;
use panoxide_core::xml::Element;
use panoxide_core::Result;

/// Title prefix marking a picture that came with a caption.
const FIGURE: &str = "fig:";

impl Reader<'_> {
    /// Reads the first representation of the frame's content that is usable.
    pub fn frame(&mut self, frame: &Element) -> Result<Vec<Inline>> {
        for e in frame.elements().filter(|e| e.ns.as_deref() == Some(DRAW)) {
            let found = match e.name.as_str() {
                "object" => self.formula(e),
                "image" => self.picture(frame, e),
                "text-box" => self.captioned_picture(e)?,
                _ => None,
            };
            if let Some(i) = found {
                return Ok(vec![i]);
            }
        }
        Ok(Vec::new())
    }

    fn formula(&self, object: &Element) -> Option<Inline> {
        let tex = if let Some(math) = object.elements().find(|e| is(e, MATHML, "math")) {
            panoxide_math::mathml_element_to_tex(math).ok()?
        } else {
            let href = object.attr_ns(XLINK, "href")?;
            let path = format!("{}/content.xml", href.strip_prefix("./").unwrap_or(href).trim_end_matches('/'));
            panoxide_math::mathml_to_tex(&self.archive?.text(&path)?).ok()?
        };
        Some(Inline::Math(MathType::DisplayMath, tex))
    }

    fn picture(&mut self, frame: &Element, image: &Element) -> Option<Inline> {
        let src = match image.attr_ns(XLINK, "href") {
            Some("") | None => {
                let data = image.elements().find(|e| is(e, OFFICE, "binary-data"))?;
                self.embedded(image, &data.text())
            }
            Some(href) => {
                let archive = self.archive.filter(|_| href.starts_with("Pictures/"));
                if let Some(bytes) = archive.and_then(|a| a.read(href)) {
                    let mime = mime_type_for(href).unwrap_or("application/octet-stream");
                    self.env.media.insert(href, mime, bytes);
                }
                relative_to_document(href).to_string()
            }
        };
        let title = frame.elements().find(|e| is(e, SVG, "title")).map(|t| title_identifier(&t.own_text()));
        let size = ["width", "height"]
            .into_iter()
            .filter_map(|n| Some((n.into(), frame.attr_ns(SVG, n).filter(|v| !v.is_empty())?.into())))
            .collect();
        let attr = Attr("".into(), Vec::new(), size);
        Some(Inline::Image(attr, Vec::new(), Target(src, title.unwrap_or_default())))
    }

    /// Stores a picture given as Base64 text and returns its path.
    fn embedded(&mut self, image: &Element, data: &str) -> String {
        let bytes = base64_decode(data.as_bytes());
        let declared = image.attrs.iter().find(|a| a.name == "mime-type").map(|a| a.value.as_str());
        let extension = match declared.and_then(extension_for_mime) {
            Some(ext) => ext,
            None => match image_type(&bytes) {
                Some(ImageType::Png) => "png",
                Some(ImageType::Gif) => "gif",
                Some(ImageType::Jpeg) => "jpeg",
                Some(ImageType::Svg) => "svg",
                _ => "bin",
            },
        };
        self.images += 1;
        let path = format!("Pictures/image{}.{extension}", self.images);
        let mime = declared.or_else(|| mime_type_for(&path)).unwrap_or("application/octet-stream");
        self.env.media.insert(path.as_str(), mime, bytes);
        path
    }

    /// Reads a text box whose first paragraph is a picture followed by its
    /// caption; other text boxes are left out.
    fn captioned_picture(&mut self, text_box: &Element) -> Result<Option<Inline>> {
        let mut first = None;
        for (i, p) in text_box.elements().filter(|e| is(e, TEXT, "p")).enumerate() {
            let block = self.nested(|r| r.paragraph(p))?;
            if i == 0 && !self.is_caption(p) {
                first = Some(block);
            }
        }
        let Some(Block::Para(content)) = first else { return Ok(None) };
        let mut rest = content.into_iter().skip_while(|i| !matches!(i, Inline::Image(..)));
        Ok(match rest.next() {
            Some(Inline::Image(attr, _, Target(src, title))) => {
                let title = format!("{FIGURE}{}", title.strip_prefix(FIGURE).unwrap_or(&title));
                Some(Inline::Image(attr, rest.collect(), Target(src, title)))
            }
            _ => None,
        })
    }
}

/// Turns a paragraph consisting of a captioned picture into a figure.
pub fn figure(block: Block) -> Block {
    let Block::Para(content) = &block else { return block };
    let [Inline::Image(attr, alt, Target(src, title))] = content.as_slice() else { return block };
    if !title.starts_with(FIGURE) {
        return block;
    }
    let caption = Caption(None, vec![Block::Plain(without_label(alt).to_vec())]);
    let image = Inline::Image(attr.clone(), alt.clone(), Target(src.clone(), "".into()));
    Block::Figure(Attr::empty(), caption, vec![Block::Plain(vec![image])])
}

/// Drops a label such as `Figure 1: ` from the start of a caption.
fn without_label(caption: &[Inline]) -> &[Inline] {
    if let [Inline::Str(_), Inline::Space, Inline::Str(number), Inline::Space, rest @ ..] = caption {
        let digits = number.strip_suffix(':').unwrap_or("");
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return rest;
        }
    }
    caption
}

/// Titles are reduced to identifiers, which may be empty.
fn title_identifier(title: &str) -> String {
    let id = auto_identifier(&[Inline::Str(title.into())], false);
    if id == "section" && !title.to_lowercase().contains("section") {
        return String::new();
    }
    id
}
