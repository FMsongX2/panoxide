//! Image types, pixel sizes and the length attributes of images.

use crate::ast::Attr;
use crate::xml;
use std::io::Read;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageType {
    Png,
    Gif,
    Jpeg,
    Svg,
    Pdf,
    Eps,
    Emf,
    Tiff,
    Webp,
}

/// Size in pixels and resolution in dots per inch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSize {
    pub width: i64,
    pub height: i64,
    pub dpi_x: i64,
    pub dpi_y: i64,
}

impl ImageSize {
    /// What pandoc assumes for images it cannot measure.
    pub const UNKNOWN: ImageSize = ImageSize { width: 300, height: 200, dpi_x: 72, dpi_y: 72 };

    /// Natural size in points (1/72 inch).
    pub fn points(&self) -> (f64, f64) {
        (
            self.width as f64 * 72.0 / self.dpi_x as f64,
            self.height as f64 * 72.0 / self.dpi_y as f64,
        )
    }
}

/// Type of an image, judging by its first bytes.
pub fn image_type(b: &[u8]) -> Option<ImageType> {
    let text = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    Some(match b {
        [0x89, b'P', b'N', b'G', ..] => ImageType::Png,
        [b'G', b'I', b'F', b'8', ..] => ImageType::Gif,
        [0xFF, 0xD8, 0xFF, 0xDB | 0xE0..=0xEF, ..] => ImageType::Jpeg,
        [b'%', b'P', b'D', b'F', ..] => ImageType::Pdf,
        [b'%', b'!', b'P', b'S', ..] if first_line(b).windows(4).any(|w| w == b"EPSF") => ImageType::Eps,
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => ImageType::Tiff,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageType::Webp,
        [1, 0, 0, 0, ..] if b.get(40..44) == Some(b" EMF") => ImageType::Emf,
        _ if text.starts_with(b"<svg") || text.starts_with(b"<?xm") => ImageType::Svg,
        _ => return None,
    })
}

/// Size of an image. `dpi` applies to formats without a resolution (SVG, WebP).
pub fn image_size(b: &[u8], dpi: i64) -> Result<ImageSize, String> {
    let ty = image_type(b).ok_or("could not determine image type")?;
    let (size, name) = match ty {
        ImageType::Png => (png(b), "PNG"),
        ImageType::Gif => (gif(b), "GIF"),
        ImageType::Jpeg => (jpeg(b), "JPEG"),
        ImageType::Svg => (svg(b, dpi), "SVG"),
        ImageType::Pdf => (pdf(b), "PDF"),
        ImageType::Eps => (eps(b), "EPS"),
        ImageType::Emf => (emf(b), "EMF"),
        ImageType::Tiff => (tiff(b).and_then(|t| t.size), "TIFF"),
        ImageType::Webp => (webp(b, dpi), "WebP"),
    };
    size.ok_or_else(|| format!("could not determine {name} size"))
}

const fn at_72(width: i64, height: i64) -> ImageSize {
    ImageSize { width, height, dpi_x: 72, dpi_y: 72 }
}

fn first_line(b: &[u8]) -> &[u8] {
    b.split(|&c| c == b'\n').next().unwrap_or(b)
}

/// Bytes in a given order, read at absolute offsets.
struct Bytes<'a>(&'a [u8], bool);

impl Bytes<'_> {
    fn u16(&self, at: usize) -> Option<i64> {
        let v: [u8; 2] = self.0.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.1 { u16::from_le_bytes(v) } else { u16::from_be_bytes(v) } as i64)
    }
    fn u32(&self, at: usize) -> Option<i64> {
        let v: [u8; 4] = self.0.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.1 { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) } as i64)
    }
    fn i32(&self, at: usize) -> Option<i64> {
        self.u32(at).map(|v| v as u32 as i32 as i64)
    }
}

fn png(b: &[u8]) -> Option<ImageSize> {
    let r = Bytes(b, false);
    if b.get(12..16)? != b"IHDR" {
        return None;
    }
    let mut size = at_72(r.u32(16)?, r.u32(20)?);
    let mut at = 33;
    while let (Some(len), Some(kind)) = (r.u32(at), b.get(at + 4..at + 8)) {
        if kind == b"pHYs" {
            if let (Some(x), Some(y), Some(1)) = (r.u32(at + 8), r.u32(at + 12), b.get(at + 16)) {
                if x > 0 && y > 0 {
                    size.dpi_x = x * 254 / 10000;
                    size.dpi_y = y * 254 / 10000;
                }
            }
            break;
        }
        if kind == b"IDAT" {
            break;
        }
        at += 12 + len as usize;
    }
    Some(size).filter(|s| s.dpi_x > 0 && s.dpi_y > 0)
}

/// Requires a complete file, since pandoc decodes GIF images.
fn gif(b: &[u8]) -> Option<ImageSize> {
    let r = Bytes(b, true);
    let size = at_72(r.u16(6)?, r.u16(8)?);
    let table = |flags: u8| if flags & 0x80 != 0 { 3 << ((flags & 7) + 1) } else { 0usize };
    let global = table(*b.get(10)?);
    let mut at = 13 + global;
    let sub_blocks = |mut at: usize| loop {
        match *b.get(at)? {
            0 => return Some(at + 1),
            n => at += 1 + n as usize,
        }
    };
    let mut images = 0;
    loop {
        match b.get(at)? {
            0x3B => return (images > 0).then_some(size),
            0x21 => at = sub_blocks(at + 2)?,
            0x2C => {
                let local = table(*b.get(at + 9)?);
                if global + local == 0 {
                    return None;
                }
                images += 1;
                at = sub_blocks(at + 10 + local + 1)?;
            }
            _ => return None,
        }
    }
}

fn jpeg(b: &[u8]) -> Option<ImageSize> {
    let r = Bytes(b, false);
    let (mut jfif, mut exif) = (None, None);
    let mut at = 2;
    loop {
        while b.get(at..at + 2)? == [0xFF, 0xFF] {
            at += 1;
        }
        let (0xFF, marker) = (b[at], b[at + 1]) else { return None };
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            at += 2;
            continue;
        }
        let len = r.u16(at + 2)? as usize;
        let data = b.get(at + 4..at + 2 + len.max(2))?;
        match marker {
            0xE0 if data.starts_with(b"JFIF\0") => {
                let d = Bytes(data, false);
                jfif = match (data.get(7)?, d.u16(8)?, d.u16(10)?) {
                    (_, 0, _) | (_, _, 0) => None,
                    (1, x, y) => Some((x, y)),
                    (2, x, y) => Some((x * 254 / 100, y * 254 / 100)),
                    _ => None,
                };
            }
            0xE1 if data.starts_with(b"Exif\0\0") => exif = tiff(&data[6..]).and_then(|t| t.dpi),
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                let (dpi_x, dpi_y) = exif.or(jfif).unwrap_or((72, 72));
                return Some(ImageSize { width: r.u16(at + 7)?, height: r.u16(at + 5)?, dpi_x, dpi_y });
            }
            _ => {}
        }
        at += 2 + len;
    }
}

struct Tiff {
    size: Option<ImageSize>,
    dpi: Option<(i64, i64)>,
}

/// First directory of a TIFF file, also used for Exif metadata.
fn tiff(b: &[u8]) -> Option<Tiff> {
    let r = Bytes(b, b.first()? == &b'I');
    let dir = r.u32(4)? as usize;
    let (mut width, mut height, mut unit, mut data) = (None, None, 2, false);
    let (mut res_x, mut res_y) = (None, None);
    let rational = |at: usize| {
        let at = r.u32(at)? as usize;
        let (n, d) = (r.u32(at)?, r.u32(at + 4)?);
        (n > 0 && d > 0).then_some(n as f64 / d as f64)
    };
    for i in 0..r.u16(dir)? as usize {
        let e = dir + 2 + 12 * i;
        let int = || if r.u16(e + 2)? == 3 { r.u16(e + 8) } else { r.u32(e + 8) };
        match r.u16(e)? {
            256 => width = int(),
            257 => height = int(),
            259 if matches!(int(), Some(6 | 7)) => return None,
            273 | 324 => data = true,
            282 => res_x = rational(e + 8),
            283 => res_y = rational(e + 8),
            296 => unit = int().unwrap_or(2),
            _ => {}
        }
    }
    let to_inch = if unit == 3 { 2.54 } else { 1.0 };
    let dpi = res_x.zip(res_y).filter(|_| unit != 1).map(|(x, y)| ((x * to_inch) as i64, (y * to_inch) as i64));
    let dpi = dpi.filter(|d| d.0 > 0 && d.1 > 0);
    let (dpi_x, dpi_y) = dpi.unwrap_or((72, 72));
    let size = width.zip(height).filter(|_| data).map(|(width, height)| ImageSize { width, height, dpi_x, dpi_y });
    Some(Tiff { size, dpi })
}

fn webp(b: &[u8], dpi: i64) -> Option<ImageSize> {
    let r = Bytes(b, true);
    let (width, height) = match b.get(12..16)? {
        b"VP8 " => (r.u16(26)? & 0x3FFF, r.u16(28)? & 0x3FFF),
        b"VP8L" => {
            let v = r.u32(21)?;
            ((v & 0x3FFF) + 1, (v >> 14 & 0x3FFF) + 1)
        }
        b"VP8X" => ((r.u32(24)? & 0xFF_FFFF) + 1, (r.u32(26)? >> 8) + 1),
        _ => return None,
    };
    Some(ImageSize { width, height, dpi_x: dpi, dpi_y: dpi })
}

fn emf(b: &[u8]) -> Option<ImageSize> {
    let r = Bytes(b, true);
    // The frame is given in 1/100 mm, the reference device in pixels and mm.
    let (frame_x, frame_y) = (r.i32(32)? - r.i32(24)?, r.i32(36)? - r.i32(28)?);
    let (dev_x, dev_y, mm_x, mm_y) = (r.u32(72)?, r.u32(76)?, r.u32(80)?, r.u32(84)?);
    if mm_x == 0 || mm_y == 0 {
        return None;
    }
    Some(ImageSize {
        width: frame_x * dev_x / (mm_x * 100),
        height: frame_y * dev_y / (mm_y * 100),
        dpi_x: dev_x * 254 / (mm_x * 10),
        dpi_y: dev_y * 254 / (mm_y * 10),
    })
    .filter(|s| s.dpi_x > 0 && s.dpi_y > 0)
}

fn eps(b: &[u8]) -> Option<ImageSize> {
    let line = b.split(|&c| c == b'\n').find_map(|l| l.strip_prefix(b"%%BoundingBox:"))?;
    let v: Vec<i64> = std::str::from_utf8(line).ok()?.split_whitespace().map(|w| w.parse().ok()).collect::<Option<_>>()?;
    match v[..] {
        [x0, y0, x1, y1, ..] => Some(at_72(x1 - x0, y1 - y0)),
        _ => None,
    }
}

fn pdf(b: &[u8]) -> Option<ImageSize> {
    media_box(b).or_else(|| {
        // Page dictionaries may be stored in compressed object streams.
        find_all(b, b"stream").filter(|&at| !b[..at].ends_with(b"end")).find_map(|at| {
            let dict = b[..at].windows(2).rposition(|w| w == b"<<").map(|i| &b[i..at])?;
            if !find_all(dict, b"ObjStm").any(|_| true) {
                return None;
            }
            let data = &b[at + 6..];
            let data = data.strip_prefix(b"\r").unwrap_or(data);
            let data = data.strip_prefix(b"\n").unwrap_or(data);
            let mut text = Vec::new();
            // Whatever precedes a decoding error is still useful.
            let _ = flate2::read::ZlibDecoder::new(data).take(1 << 26).read_to_end(&mut text);
            media_box(&text)
        })
    })
}

fn find_all<'a>(b: &'a [u8], pat: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let first = pat[0];
    b.iter().enumerate().filter(move |&(i, &c)| c == first && b[i..].starts_with(pat)).map(|(i, _)| i)
}

fn media_box(b: &[u8]) -> Option<ImageSize> {
    find_all(b, b"/MediaBox").find_map(|at| {
        let rest = b[at + 9..].trim_ascii_start().strip_prefix(b"[")?;
        let end = rest.iter().position(|&c| c == b']')?;
        let nums = std::str::from_utf8(&rest[..end]).ok()?.split_ascii_whitespace();
        let v: Vec<i64> = nums.map(|w| decimal(w).filter(|r| r.1.is_empty()).map(|r| r.0 as i64)).collect::<Option<_>>()?;
        match v[..] {
            [x0, y0, x1, y1] => Some(at_72(x1 - x0, y1 - y0)),
            _ => None,
        }
    })
}

fn svg(b: &[u8], dpi: i64) -> Option<ImageSize> {
    let root = xml::parse(&String::from_utf8_lossy(b)).ok()?;
    if !root.is("svg") {
        return None;
    }
    let view_box = root.attr("viewBox").and_then(|v| {
        let v: Vec<f64> = v
            .split([' ', ',', '\n', '\t', '\r'])
            .filter(|w| !w.is_empty())
            .map(view_box_number)
            .collect::<Option<_>>()?;
        match v[..] {
            [_, _, w, h] => Some((w as i64, h as i64)),
            _ => None,
        }
    });
    let length = |name| match Dimension::parse(root.attr(name)?)? {
        Dimension::Percent(_) => None,
        d => Some(d.pixels(dpi)),
    };
    let width = length("width").or(view_box.map(|v| v.0))?;
    let height = length("height").or(view_box.map(|v| v.1))?;
    Some(ImageSize { width, height, dpi_x: dpi, dpi_y: dpi })
}

/// A number as pandoc reads it: with digits before and after a decimal point and without a plus sign.
fn view_box_number(s: &str) -> Option<f64> {
    let (_, rest) = decimal(s.strip_prefix('-').unwrap_or(s))?;
    (rest.is_empty() || rest.starts_with(['e', 'E'])).then(|| s.parse().ok())?
}

/// A length given in a `width` or `height` attribute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dimension {
    Pixel(i64),
    Inch(f64),
    Centimeter(f64),
    Millimeter(f64),
    Point(f64),
    Pica(f64),
    Em(f64),
    Percent(f64),
}

/// Leading `digits[.digits]` and the text after it.
fn decimal(s: &str) -> Option<(f64, &str)> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let mut n = digits(s);
    if n == 0 {
        return None;
    }
    if s[n..].starts_with('.') {
        let frac = digits(&s[n + 1..]);
        if frac == 0 {
            return None;
        }
        n += 1 + frac;
    }
    Some((s[..n].parse().ok()?, &s[n..]))
}

impl Dimension {
    /// `10`, `10px`, `1.5 in`, `50%`, ...
    pub fn parse(s: &str) -> Option<Dimension> {
        let (n, unit) = decimal(s)?;
        Some(match unit.trim_start() {
            "" if unit.is_empty() => Dimension::Pixel(n as i64),
            "px" => Dimension::Pixel(n as i64),
            "in" | "inch" => Dimension::Inch(n),
            "cm" => Dimension::Centimeter(n),
            "mm" => Dimension::Millimeter(n),
            "pt" => Dimension::Point(n),
            "pc" => Dimension::Pica(n),
            "em" => Dimension::Em(n),
            "%" => Dimension::Percent(n),
            _ => return None,
        })
    }

    /// The dimension in the attribute `name` (`width` or `height`).
    pub fn from_attr(attr: &Attr, name: &str) -> Option<Dimension> {
        Dimension::parse(&attr.2.iter().find(|(k, _)| k == name)?.1)
    }

    /// Length in inches; 0 for percentages, which depend on the context.
    pub fn inches(&self, dpi: i64) -> f64 {
        // pandoc's rounded factor; exact values would change the last digit of results.
        const CM: f64 = 0.3937007874;
        match *self {
            Dimension::Pixel(n) => n as f64 / dpi as f64,
            Dimension::Inch(n) => n,
            Dimension::Centimeter(n) => n * CM,
            Dimension::Millimeter(n) => n * CM / 10.0,
            Dimension::Point(n) => n / 72.0,
            Dimension::Pica(n) => n / 6.0,
            Dimension::Em(n) => n * 11.0 / 64.0,
            Dimension::Percent(_) => 0.0,
        }
    }

    pub fn points(&self, dpi: i64) -> f64 {
        self.inches(dpi) * 72.0
    }

    /// Length in whole pixels, rounded down.
    pub fn pixels(&self, dpi: i64) -> i64 {
        match *self {
            Dimension::Pixel(n) => n,
            _ => (self.inches(dpi) * dpi as f64).floor() as i64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions() {
        assert_eq!(Dimension::parse("10.6px"), Some(Dimension::Pixel(10)));
        assert_eq!(Dimension::parse("1.5 in"), Some(Dimension::Inch(1.5)));
        for bad in [".5in", "10.", "+5", "10PX", "10ex", " 10", "10px "] {
            assert_eq!(Dimension::parse(bad), None, "{bad}");
        }
        assert_eq!(Dimension::Millimeter(25.4).pixels(96), 95);
    }

    #[test]
    fn sizes() {
        let svg = |a: &str| image_size(format!("<svg {a}/>").as_bytes(), 96).map(|s| (s.width, s.height)).ok();
        assert_eq!(svg("width='60' viewBox='0,0,30.7,40'"), Some((60, 40)));
        assert_eq!(svg("width='60'"), None);
        assert_eq!(svg("viewBox='-0.3 0 1e2 50'"), Some((100, 50)));
        assert_eq!(svg("viewBox='-.3 0 100 50'"), None);
        let pdf = image_size(b"%PDF-1.4 <</MediaBox 3 0 R/MediaBox [10 10 200.5 100.7]>>", 96).unwrap();
        assert_eq!(pdf, at_72(190, 90));
        assert!(image_size(b"GIF89a\x64\0\x32\0\0\0\0;", 96).is_err());
    }
}
