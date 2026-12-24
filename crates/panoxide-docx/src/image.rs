//! Pictures and their files in the package.

use crate::body::Writer;
use crate::xml::escape;
use panoxide_core::ast::{Attr, Block, Inline, Pandoc};
use panoxide_core::image::{image_size, Dimension, ImageSize};
use panoxide_core::media::extension_for_mime;
use panoxide_core::util::stringify;
use panoxide_core::walk::{map_inlines, Visitor};
use panoxide_core::{resource, Env, Result};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};

/// English Metric Units per point.
const EMU: f64 = 12700.0;

/// A file under `word/media`.
#[derive(Debug, Clone)]
pub struct Media {
    /// Relationship identifier, also the name of the file.
    pub id: String,
    pub extension: &'static str,
    pub mime_type: String,
    pub data: Vec<u8>,
    size: ImageSize,
    /// Relationship of the PNG version of an SVG picture; empty if there is none.
    fallback: Option<String>,
}

impl Media {
    /// Path relative to `word/`.
    pub fn path(&self) -> String {
        format!("media/{}.{}", self.id, self.extension)
    }
}

#[derive(Debug, Default)]
pub struct Images {
    /// Contents and MIME type by source.
    resources: HashMap<String, (Vec<u8>, String)>,
    /// Files of the package by source.
    pub used: BTreeMap<String, Media>,
}

impl Images {
    /// Loads the images of a document. Unavailable ones are replaced by their
    /// descriptions, with a warning.
    pub fn load(doc: &mut Pandoc, env: &mut Env) -> Images {
        let mut resources: HashMap<String, (Vec<u8>, String)> = HashMap::new();
        map_inlines(doc, |i| {
            let Inline::Image(attr, alt, target) = i else { return };
            if resources.contains_key(&target.0) {
                return;
            }
            match resource::fetch(&target.0, env) {
                Ok((data, mime)) => {
                    let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
                    resources.insert(target.0.clone(), (data, mime));
                }
                Err(e) => {
                    let warning = e.image_warning(env);
                    env.warn(warning);
                    *i = Inline::Span(std::mem::take(attr), std::mem::take(alt));
                }
            }
        });
        Images { resources, used: BTreeMap::new() }
    }
}

impl Writer<'_> {
    pub(crate) fn image(
        &mut self,
        attr: &Attr,
        alt: &[Inline],
        src: &str,
        title: &str,
        out: &mut String,
    ) -> Result<()> {
        if !self.images.used.contains_key(src) {
            let Some((data, mime_type)) = self.images.resources.remove(src) else { return self.inlines(alt, out) };
            let id = format!("rId{}", self.next_id());
            let Some(extension) = extension_for_mime(&mime_type) else {
                self.images.resources.insert(src.to_string(), (data, mime_type));
                let mut runs = String::new();
                self.inlines(alt, &mut runs)?;
                self.bookmark_runs(&attr.0, &runs, out);
                return Ok(());
            };
            let size = image_size(&data, self.opts.dpi.into()).unwrap_or(ImageSize::UNKNOWN);
            let media = Media { id, extension, mime_type, data, size, fallback: None };
            self.images.used.insert(src.to_string(), media);
        }
        let (doc_id, picture_id) = (self.next_id(), self.next_id());
        let media = &self.images.used[src];
        let (width, height) = extent(attr, &media.size, self.text_width, self.opts.dpi.into());
        // Every use gets a file of its own, but a failure is reported once.
        if media.mime_type == "image/svg+xml" && media.fallback.as_deref() != Some("") {
            self.add_fallback(src);
        }
        let media = &self.images.used[src];
        let blip = match &media.fallback {
            None => format!("<a:blip r:embed=\"{}\" />", media.id),
            Some(png) => {
                let embed = if png.is_empty() { String::new() } else { format!(" r:embed=\"{png}\"") };
                format!(
                    "<a:blip{embed}><a:extLst><a:ext uri=\"{{28A0092B-C50C-407E-A947-70E740481C1C}}\"><a14:useLocalDpi xmlns:a14=\"http://schemas.microsoft.com/office/drawing/2010/main\" val=\"0\" /></a:ext><a:ext uri=\"{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}\"><asvg:svgBlip xmlns:asvg=\"http://schemas.microsoft.com/office/drawing/2016/SVG/main\" r:embed=\"{}\" /></a:ext></a:extLst></a:blip>",
                    media.id
                )
            }
        };
        let mut picture = format!(
            "<w:r><w:drawing><wp:inline><wp:extent cx=\"{width}\" cy=\"{height}\" /><wp:effectExtent b=\"0\" l=\"0\" r=\"0\" t=\"0\" /><wp:docPr descr=\"{}\" title=\"{}\" id=\"{doc_id}\" name=\"Picture\" />",
            escape(&stringify(alt)),
            escape(title)
        );
        let _ = write!(
            picture,
            "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr descr=\"{}\" id=\"{picture_id}\" name=\"Picture\" /><pic:cNvPicPr><a:picLocks noChangeArrowheads=\"1\" noChangeAspect=\"1\" /></pic:cNvPicPr></pic:nvPicPr><pic:blipFill>{blip}<a:stretch><a:fillRect /></a:stretch></pic:blipFill><pic:spPr bwMode=\"auto\"><a:xfrm><a:off x=\"0\" y=\"0\" /><a:ext cx=\"{width}\" cy=\"{height}\" /></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst /></a:prstGeom><a:noFill /><a:ln w=\"9525\"><a:noFill /><a:headEnd /><a:tailEnd /></a:ln></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
            escape(src)
        );
        self.bookmark_runs(&attr.0, &picture, out);
        Ok(())
    }

    /// Adds a PNG version of an SVG picture for programs that need it.
    fn add_fallback(&mut self, src: &str) {
        if self.env.sandbox.is_some() {
            return;
        }
        let data = &self.images.used[src].data;
        match svg_to_png(data, self.opts.dpi) {
            Ok(png) => {
                let id = format!("rId{}", self.next_id());
                let media = Media {
                    id: id.clone(),
                    extension: "png",
                    mime_type: "image/png".into(),
                    data: png,
                    size: ImageSize::UNKNOWN,
                    fallback: None,
                };
                self.images.used.insert(media.path(), media);
                if let Some(m) = self.images.used.get_mut(src) {
                    m.fallback = Some(id);
                }
            }
            Err(e) => {
                self.env.warn(format!("Could not convert image {src}: {e:?}"));
                if let Some(m) = self.images.used.get_mut(src) {
                    m.fallback = Some(String::new());
                }
            }
        }
    }
}

/// Runs `rsvg-convert`, as pandoc does.
fn svg_to_png(svg: &[u8], dpi: u32) -> std::result::Result<Vec<u8>, String> {
    let dpi = dpi.to_string();
    let mut child = Command::new("rsvg-convert")
        .args(["-f", "png", "-a", "--dpi-x", &dpi, "--dpi-y", &dpi])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| {
            let call = if cfg!(target_os = "macos") { "posix_spawnp" } else { "exec" };
            format!(
                "check that rsvg-convert is in path.\nrsvg-convert: createProcess: {call}: does not exist (No such file or directory)"
            )
        })?;
    let mut stdin = child.stdin.take().ok_or("no input")?;
    let svg = svg.to_vec();
    let feeder = std::thread::spawn(move || {
        let _ = stdin.write_all(&svg);
    });
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = feeder.join();
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err("conversion from SVG failed".into())
    }
}

/// Width and height in EMU, at most as wide as the text (in points).
/// Percentages, of width as well as height, are relative to the width of the text.
fn extent(attr: &Attr, size: &ImageSize, text_width: f64, dpi: i64) -> (i64, i64) {
    let (natural_x, natural_y) = size.points();
    let ratio = (size.width as f64 / size.dpi_x as f64) / (size.height as f64 / size.dpi_y as f64);
    let length = |name| {
        Dimension::from_attr(attr, name).map(|d| match d {
            Dimension::Percent(p) => (true, text_width * (p / 100.0)),
            d => (false, d.points(dpi)),
        })
    };
    let (x, y) = match (length("width"), length("height")) {
        (Some((a, x)), Some((b, y))) if a == b => (x, y),
        (Some((true, x)), _) | (Some((_, x)), None) => (x, x / ratio),
        (_, Some((_, y))) => (y * ratio, y),
        (None, None) => (natural_x, natural_y),
    };
    let (x, y) = if x > text_width { (text_width, y * text_width / x) } else { (x, y) };
    ((x * EMU) as i64, (y * EMU) as i64)
}

/// Shrinks the images in one of `n` cells of a figure to their share of the width.
pub fn scale_images(blocks: &mut Vec<Block>, n: usize) {
    struct Scale(f64);
    impl Visitor for Scale {
        fn inline(&mut self, i: &mut Inline) {
            let Inline::Image(attr, ..) = i else { return };
            for name in ["width", "height"] {
                let scaled = match Dimension::from_attr(attr, name) {
                    Some(d) => scale(d, self.0),
                    None if name == "width" => format!("{}%", 100.0 * self.0),
                    None => continue,
                };
                attr.2.retain(|(k, _)| k != name);
                attr.2.push((name.into(), scaled));
            }
        }
    }
    Scale(1.0 / n as f64).blocks(blocks);
}

/// A scaled length in the notation of attributes, rounded to five digits.
fn scale(d: Dimension, by: f64) -> String {
    let (n, unit) = match d {
        Dimension::Pixel(n) => return format!("{}px", (n as f64 * by) as i64),
        Dimension::Percent(n) => return format!("{}%", n * by),
        Dimension::Inch(n) => (n, "in"),
        Dimension::Centimeter(n) => (n, "cm"),
        Dimension::Millimeter(n) => (n, "mm"),
        Dimension::Point(n) => (n, "pt"),
        Dimension::Pica(n) => (n, "pc"),
        Dimension::Em(n) => (n, "em"),
    };
    format!("{:.5}{unit}", n * by)
}
