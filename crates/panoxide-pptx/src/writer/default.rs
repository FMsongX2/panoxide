//! The built-in reference presentation: a plain 16:9 theme with the layouts
//! the writer uses. Everything is generated from the tables below.

use super::emit::NAMESPACES;
use super::reference::Archive;
use super::xml::DECL;
use std::fmt::Write as _;

/// Position and size in EMU: x, y, width, height.
type Area = [i64; 4];

const SLIDE: (i64, i64) = (9_144_000, 5_143_500);
const TITLE: Area = [548_640, 274_320, 8_046_720, 731_520];
const CONTENT: Area = [548_640, 1_143_000, 8_046_720, 3_474_720];
const DATE: Area = [548_640, 4_754_880, 1_828_800, 228_600];
const FOOTER: Area = [2_743_200, 4_754_880, 3_657_600, 228_600];
const NUMBER: Area = [6_766_560, 4_754_880, 1_828_800, 228_600];

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const GROUP: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
    <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";
const COLOR_MAP: &str = "bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" \
    accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"";
const NUMBER_FIELD: &str = "<a:fld id=\"{3E9A61C7-52D8-4B0F-A6E4-91C7D05B28F3}\" type=\"slidenum\"><a:rPr lang=\"en-US\"/><a:t>‹#›</a:t></a:fld>";
const DATE_FIELD: &str =
    "<a:fld id=\"{B84D02F6-7A1E-4C95-8D3B-60F2A9E7154C}\" type=\"datetimeFigureOut\"><a:rPr lang=\"en-US\"/><a:t>1/1/2025</a:t></a:fld>";

/// Text of each outline level in placeholders.
const LEVELS: [&str; 5] = ["Edit the text styles", "Second level", "Third level", "Fourth level", "Fifth level"];

/// A placeholder with its sample text.
struct Shape {
    name: &'static str,
    /// Attributes of `p:ph`.
    ph: &'static str,
    area: Option<Area>,
    /// Attributes of `a:bodyPr`.
    body: &'static str,
    /// Contents of `a:lstStyle`.
    style: String,
    text: Text,
}

#[derive(Clone, Copy)]
enum Text {
    Title,
    Subtitle,
    /// Outline with the given number of levels.
    Outline(usize),
    Date,
    Empty,
    Number,
    SlideImage,
}

fn shape(name: &'static str, ph: &'static str, area: Option<Area>, text: Text) -> Shape {
    Shape { name, ph, area, body: "", style: String::new(), text }
}

impl Shape {
    fn body(self, body: &'static str) -> Self {
        Shape { body, ..self }
    }

    fn style(self, style: impl Into<String>) -> Self {
        Shape { style: style.into(), ..self }
    }

    fn write(&self, id: usize, out: &mut String) {
        let Shape { name, ph, body, style, .. } = self;
        let locks = if matches!(self.text, Text::SlideImage) { " noRot=\"1\" noChangeAspect=\"1\"" } else { "" };
        let _ = write!(
            out,
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name} {}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"{locks}/></p:cNvSpPr>\
             <p:nvPr><p:ph{ph}/></p:nvPr></p:nvSpPr>",
            id - 1
        );
        match self.area {
            Some([x, y, w, h]) => {
                let _ = write!(
                    out,
                    "<p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm>\
                     <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>"
                );
            }
            None => out.push_str("<p:spPr/>"),
        }
        if !matches!(self.text, Text::SlideImage) {
            let _ = write!(out, "<p:txBody><a:bodyPr{body}/><a:lstStyle>{style}</a:lstStyle>");
            let line = |s: &str| format!("<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>{s}</a:t></a:r></a:p>");
            match self.text {
                Text::Title => out.push_str(&line("Edit the title style")),
                Text::Subtitle => out.push_str(&line("Edit the subtitle style")),
                Text::Outline(levels) => {
                    for (n, text) in LEVELS.iter().take(levels).enumerate() {
                        let _ = write!(
                            out,
                            "<a:p><a:pPr lvl=\"{n}\"/><a:r><a:rPr lang=\"en-US\"/><a:t>{text}</a:t></a:r></a:p>"
                        );
                    }
                }
                Text::Date => {
                    let _ = write!(out, "<a:p>{DATE_FIELD}</a:p>");
                }
                Text::Number => {
                    let _ = write!(out, "<a:p>{NUMBER_FIELD}</a:p>");
                }
                Text::Empty | Text::SlideImage => out.push_str("<a:p><a:endParaRPr lang=\"en-US\"/></a:p>"),
            }
            out.push_str("</p:txBody>");
        }
        out.push_str("</p:sp>");
    }
}

/// A `p:cSld` with the given placeholders.
fn slide_data(name: Option<&str>, background: &str, shapes: &[Shape]) -> String {
    let name = name.map_or_else(String::new, |n| format!(" name=\"{n}\""));
    let mut out = format!("<p:cSld{name}>{background}<p:spTree>{GROUP}");
    for (n, s) in shapes.iter().enumerate() {
        s.write(n + 2, &mut out);
    }
    out.push_str("</p:spTree></p:cSld>");
    out
}

/// Paragraph properties of one outline level.
fn level(tag: &str, margin: i64, indent: i64, attrs: &str, bullet: &str, size: u32, run: &str) -> String {
    format!(
        "<a:{tag} marL=\"{margin}\" indent=\"{indent}\"{attrs} defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\">\
         {bullet}<a:defRPr sz=\"{size}\" kern=\"1200\"{run}</a:defRPr></a:{tag}>"
    )
}

fn run_fill(color: &str, font: &str) -> String {
    format!(
        "><a:solidFill><a:schemeClr val=\"{color}\"/></a:solidFill><a:latin typeface=\"+{font}-lt\"/>\
         <a:ea typeface=\"+{font}-ea\"/><a:cs typeface=\"+{font}-cs\"/>"
    )
}

/// Text levels without bullets, each indented by `step`.
fn plain_levels(step: i64, size: u32) -> String {
    let run = run_fill("tx1", "mn");
    let levels = (0..9).map(|n| level(&format!("lvl{}pPr", n + 1), step * n, 0, " algn=\"l\"", "", size, &run));
    std::iter::once("<a:defPPr><a:defRPr lang=\"en-US\"/></a:defPPr>".to_string()).chain(levels).collect()
}

fn small(align: &str) -> String {
    format!(
        "<a:lvl1pPr algn=\"{align}\"><a:defRPr sz=\"1000\"><a:solidFill><a:schemeClr val=\"tx2\"/></a:solidFill></a:defRPr></a:lvl1pPr>"
    )
}

/// The first level without a bullet, in the given size.
fn unmarked(size: u32, more: &str) -> String {
    format!("<a:lvl1pPr marL=\"0\" indent=\"0\"><a:buNone/><a:defRPr sz=\"{size}\"{more}/></a:lvl1pPr>")
}

fn layouts() -> Vec<(&'static str, &'static str, Vec<Shape>)> {
    let title = || shape("Title", " type=\"title\"", None, Text::Title);
    let [x, y, w, h] = CONTENT;
    let gap = 228_600;
    let half = (w - gap) / 2;
    let right = x + half + gap;
    let head = 457_200;
    let column = |name, ph, area| shape(name, ph, Some(area), Text::Outline(5));
    let heading = |ph, x| {
        shape("Text Placeholder", ph, Some([x, y, half, head]), Text::Outline(1))
            .body(" anchor=\"b\"")
            .style(unmarked(1800, " b=\"1\""))
    };
    let below = y + head + 45_720;
    let side = 2_834_640;
    let mut all = vec![
        (
            "Title Slide",
            " type=\"title\"",
            vec![
                shape("Title", " type=\"ctrTitle\"", Some([914_400, 1_188_720, 7_315_200, 1_280_160]), Text::Title)
                    .body(" anchor=\"b\"")
                    .style("<a:lvl1pPr algn=\"ctr\"><a:defRPr sz=\"4000\"/></a:lvl1pPr>"),
                shape("Subtitle", " type=\"subTitle\" idx=\"1\"", Some([914_400, 2_606_040, 7_315_200, 1_097_280]), Text::Subtitle)
                    .style("<a:lvl1pPr marL=\"0\" indent=\"0\" algn=\"ctr\"><a:buNone/><a:defRPr sz=\"2000\"><a:solidFill><a:schemeClr val=\"tx2\"/></a:solidFill></a:defRPr></a:lvl1pPr>"),
            ],
        ),
        ("Title and Content", " type=\"obj\"", vec![title(), shape("Content Placeholder", " idx=\"1\"", None, Text::Outline(5))]),
        (
            "Section Header",
            " type=\"secHead\"",
            vec![
                shape("Title", " type=\"title\"", Some([x, 1_600_200, w, 1_143_000]), Text::Title)
                    .body(" anchor=\"b\"")
                    .style("<a:lvl1pPr algn=\"l\"><a:defRPr sz=\"3600\"/></a:lvl1pPr>"),
                shape("Text Placeholder", " type=\"body\" idx=\"1\"", Some([x, 2_834_640, w, 914_400]), Text::Outline(1))
                    .style(unmarked(1800, "")),
            ],
        ),
        (
            "Two Content",
            " type=\"twoObj\"",
            vec![
                title(),
                column("Content Placeholder", " sz=\"half\" idx=\"1\"", [x, y, half, h]),
                column("Content Placeholder", " sz=\"half\" idx=\"2\"", [right, y, half, h]),
            ],
        ),
        (
            "Comparison",
            " type=\"twoTxTwoObj\"",
            vec![
                title(),
                heading(" type=\"body\" idx=\"1\"", x),
                column("Content Placeholder", " sz=\"half\" idx=\"2\"", [x, below, half, y + h - below]),
                heading(" type=\"body\" sz=\"quarter\" idx=\"3\"", right),
                column("Content Placeholder", " sz=\"quarter\" idx=\"4\"", [right, below, half, y + h - below]),
            ],
        ),
        ("Blank", " type=\"blank\"", vec![]),
        (
            "Content with Caption",
            " type=\"objTx\"",
            vec![
                shape("Title", " type=\"title\"", Some([x, 274_320, side, 868_680]), Text::Title)
                    .body(" anchor=\"b\"")
                    .style("<a:lvl1pPr algn=\"l\"><a:defRPr sz=\"2000\"/></a:lvl1pPr>"),
                column("Content Placeholder", " idx=\"1\"", [x + side + gap, 274_320, w - side - gap, y + h - 274_320]),
                shape("Text Placeholder", " type=\"body\" sz=\"half\" idx=\"2\"", Some([x, 1_188_720, side, y + h - 1_188_720]), Text::Outline(1))
                    .style(unmarked(1400, "")),
            ],
        ),
    ];
    for (_, _, shapes) in &mut all {
        shapes.push(shape("Date Placeholder", " type=\"dt\" sz=\"half\" idx=\"10\"", None, Text::Date));
        shapes.push(shape("Footer Placeholder", " type=\"ftr\" sz=\"quarter\" idx=\"11\"", None, Text::Empty));
        shapes.push(shape(
            "Slide Number Placeholder",
            " type=\"sldNum\" sz=\"quarter\" idx=\"12\"",
            None,
            Text::Number,
        ));
    }
    all
}

fn slide_master(layouts: usize) -> String {
    let shapes = [
        shape("Title Placeholder", " type=\"title\"", Some(TITLE), Text::Title).body(" anchor=\"ctr\""),
        shape("Text Placeholder", " type=\"body\" idx=\"1\"", Some(CONTENT), Text::Outline(5)),
        shape("Date Placeholder", " type=\"dt\" sz=\"half\" idx=\"2\"", Some(DATE), Text::Date)
            .body(" anchor=\"ctr\"")
            .style(small("l")),
        shape("Footer Placeholder", " type=\"ftr\" sz=\"quarter\" idx=\"3\"", Some(FOOTER), Text::Empty)
            .body(" anchor=\"ctr\"")
            .style(small("ctr")),
        shape("Slide Number Placeholder", " type=\"sldNum\" sz=\"quarter\" idx=\"4\"", Some(NUMBER), Text::Number)
            .body(" anchor=\"ctr\"")
            .style(small("r")),
    ];
    let mut out = format!(
        "{DECL}<p:sldMaster {NAMESPACES}>{}<p:clrMap {COLOR_MAP}/><p:sldLayoutIdLst>",
        slide_data(None, "<p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>", &shapes)
    );
    for n in 1..=layouts {
        let _ = write!(out, "<p:sldLayoutId id=\"{}\" r:id=\"rId{n}\"/>", 2_147_483_648 + n as u64);
    }
    let title = level(
        "lvl1pPr",
        0,
        0,
        " algn=\"l\"",
        "<a:spcBef><a:spcPct val=\"0\"/></a:spcBef><a:buNone/>",
        3000,
        &run_fill("tx2", "mj"),
    );
    let body: String = [2200, 2000, 1800, 1600, 1600, 1600, 1600, 1600, 1600]
        .into_iter()
        .enumerate()
        .map(|(n, size)| {
            let bullet =
                "<a:spcBef><a:spcPct val=\"25000\"/></a:spcBef><a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/>";
            let margin = 320_040 * (n as i64 + 1);
            level(&format!("lvl{}pPr", n + 1), margin, -274_320, " algn=\"l\"", bullet, size, &run_fill("tx1", "mn"))
        })
        .collect();
    let _ = write!(
        out,
        "</p:sldLayoutIdLst><p:txStyles><p:titleStyle>{title}</p:titleStyle><p:bodyStyle>{body}</p:bodyStyle>\
         <p:otherStyle>{}</p:otherStyle></p:txStyles></p:sldMaster>",
        plain_levels(320_040, 1800)
    );
    out
}

fn notes_master() -> String {
    let shapes = [
        shape(
            "Slide Image Placeholder",
            " type=\"sldImg\" idx=\"2\"",
            Some([685_800, 1_143_000, 5_486_400, 3_086_100]),
            Text::SlideImage,
        ),
        shape(
            "Notes Placeholder",
            " type=\"body\" sz=\"quarter\" idx=\"3\"",
            Some([685_800, 4_480_560, 5_486_400, 3_840_480]),
            Text::Outline(5),
        ),
        shape(
            "Slide Number Placeholder",
            " type=\"sldNum\" sz=\"quarter\" idx=\"5\"",
            Some([3_886_200, 8_686_800, 2_971_800, 457_200]),
            Text::Number,
        )
        .body(" anchor=\"b\"")
        .style(small("r")),
    ];
    let data = slide_data(None, "<p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>", &shapes);
    let style = plain_levels(320_040, 1200);
    format!("{DECL}<p:notesMaster {NAMESPACES}>{data}<p:clrMap {COLOR_MAP}/><p:notesStyle>{style}</p:notesStyle></p:notesMaster>")
}

fn theme() -> String {
    let color = |(name, rgb): (&str, &str)| format!("<a:{name}><a:srgbClr val=\"{rgb}\"/></a:{name}>");
    let colors: String = [
        ("dk1", "1A1A1A"),
        ("lt1", "FFFFFF"),
        ("dk2", "2F4050"),
        ("lt2", "EEF1F4"),
        ("accent1", "2B6CB0"),
        ("accent2", "C05621"),
        ("accent3", "2F855A"),
        ("accent4", "6B46C1"),
        ("accent5", "0987A0"),
        ("accent6", "B7791F"),
        ("hlink", "2B6CB0"),
        ("folHlink", "6B46C1"),
    ]
    .into_iter()
    .map(color)
    .collect();
    let font = |tag: &str| {
        format!("<a:{tag}><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:{tag}>")
    };
    let solid = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    let line = |w: u32| {
        format!("<a:ln w=\"{w}\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\">{solid}<a:prstDash val=\"solid\"/></a:ln>")
    };
    format!(
        "{DECL}<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Panoxide\"><a:themeElements>\
         <a:clrScheme name=\"Panoxide\">{colors}</a:clrScheme>\
         <a:fontScheme name=\"Panoxide\">{}{}</a:fontScheme>\
         <a:fmtScheme name=\"Panoxide\"><a:fillStyleLst>{fills}</a:fillStyleLst>\
         <a:lnStyleLst>{}{}{}</a:lnStyleLst>\
         <a:effectStyleLst>{effects}</a:effectStyleLst>\
         <a:bgFillStyleLst>{fills}</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>",
        font("majorFont"),
        font("minorFont"),
        line(6350),
        line(12700),
        line(19050),
        fills = solid.repeat(3),
        effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3),
    )
}

fn presentation() -> String {
    format!(
        "{DECL}<p:presentation {NAMESPACES} saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:notesMasterIdLst><p:notesMasterId r:id=\"rId2\"/></p:notesMasterIdLst><p:sldIdLst/>\
         <p:sldSz cx=\"{}\" cy=\"{}\" type=\"screen16x9\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/>\
         <p:defaultTextStyle>{}</p:defaultTextStyle></p:presentation>",
        SLIDE.0,
        SLIDE.1,
        plain_levels(320_040, 1800)
    )
}

/// Relationships numbered in order, as `(type, target)`.
fn relationships<'a>(items: impl IntoIterator<Item = (&'a str, String)>) -> String {
    let mut out = format!("{DECL}<Relationships xmlns=\"{RELATIONSHIPS}\">");
    for (n, (kind, target)) in items.into_iter().enumerate() {
        let _ = write!(
            out,
            "<Relationship Id=\"rId{}\" Type=\"{OFFICE_RELATIONSHIPS}/{kind}\" Target=\"{target}\"/>",
            n + 1
        );
    }
    out.push_str("</Relationships>");
    out
}

fn content_types(layouts: usize) -> String {
    let part = |name: &str, kind: &str| {
        format!(
            "<Override PartName=\"/{name}\" ContentType=\"application/vnd.openxmlformats-officedocument.{kind}+xml\"/>"
        )
    };
    let mut out = format!(
        "{DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>"
    );
    for (name, kind) in [
        ("docProps/app.xml", "extended-properties"),
        ("ppt/presentation.xml", "presentationml.presentation.main"),
        ("ppt/presProps.xml", "presentationml.presProps"),
        ("ppt/viewProps.xml", "presentationml.viewProps"),
        ("ppt/tableStyles.xml", "presentationml.tableStyles"),
        ("ppt/theme/theme1.xml", "theme"),
        ("ppt/theme/theme2.xml", "theme"),
        ("ppt/slideMasters/slideMaster1.xml", "presentationml.slideMaster"),
        ("ppt/notesMasters/notesMaster1.xml", "presentationml.notesMaster"),
    ] {
        out.push_str(&part(name, kind));
    }
    for n in 1..=layouts {
        out.push_str(&part(&format!("ppt/slideLayouts/slideLayout{n}.xml"), "presentationml.slideLayout"));
    }
    out.push_str("</Types>");
    out
}

pub fn reference() -> Archive {
    let layouts = layouts();
    let count = layouts.len();
    let mut files = vec![
        ("[Content_Types].xml".to_string(), content_types(count)),
        (
            "_rels/.rels".into(),
            relationships([
                ("officeDocument", "ppt/presentation.xml".into()),
                ("extended-properties", "docProps/app.xml".into()),
            ]),
        ),
        (
            "docProps/app.xml".into(),
            format!(
                "{DECL}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\
                 <PresentationFormat>On-screen Show (16:9)</PresentationFormat></Properties>"
            ),
        ),
        ("ppt/presentation.xml".into(), presentation()),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            relationships([
                ("slideMaster", "slideMasters/slideMaster1.xml".into()),
                ("notesMaster", "notesMasters/notesMaster1.xml".into()),
                ("presProps", "presProps.xml".into()),
                ("viewProps", "viewProps.xml".into()),
                ("theme", "theme/theme1.xml".into()),
                ("tableStyles", "tableStyles.xml".into()),
            ]),
        ),
        ("ppt/presProps.xml".into(), format!("{DECL}<p:presentationPr {NAMESPACES}/>")),
        (
            "ppt/viewProps.xml".into(),
            format!("{DECL}<p:viewPr {NAMESPACES}><p:gridSpacing cx=\"76200\" cy=\"76200\"/></p:viewPr>"),
        ),
        (
            "ppt/tableStyles.xml".into(),
            format!(
                "{DECL}<a:tblStyleLst xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                 def=\"{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}\"/>"
            ),
        ),
        ("ppt/theme/theme1.xml".into(), theme()),
        ("ppt/theme/theme2.xml".into(), theme()),
        ("ppt/slideMasters/slideMaster1.xml".into(), slide_master(count)),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            relationships(
                (1..=count)
                    .map(|n| ("slideLayout", format!("../slideLayouts/slideLayout{n}.xml")))
                    .chain([("theme", "../theme/theme1.xml".to_string())]),
            ),
        ),
        ("ppt/notesMasters/notesMaster1.xml".into(), notes_master()),
        (
            "ppt/notesMasters/_rels/notesMaster1.xml.rels".into(),
            relationships([("theme", "../theme/theme2.xml".into())]),
        ),
    ];
    for (n, (name, attrs, shapes)) in layouts.iter().enumerate() {
        files.push((
            format!("ppt/slideLayouts/slideLayout{}.xml", n + 1),
            format!(
                "{DECL}<p:sldLayout {NAMESPACES}{attrs} preserve=\"1\">{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>",
                slide_data(Some(name), "", shapes)
            ),
        ));
        files.push((
            format!("ppt/slideLayouts/_rels/slideLayout{}.xml.rels", n + 1),
            relationships([("slideMaster", "../slideMasters/slideMaster1.xml".into())]),
        ));
    }
    Archive(files.into_iter().map(|(name, data)| (name, data.into_bytes())).collect())
}
