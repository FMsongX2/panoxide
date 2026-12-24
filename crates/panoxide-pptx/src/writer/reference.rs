//! What the writer takes from the reference presentation: its layouts, the
//! geometry of their placeholders, indentation, and the parts copied as is.

use super::xml::{self, Elem, Node};
use panoxide_core::{Env, Error, Result};
use std::io::Read;

pub const EMU_PER_POINT: i64 = 12700;

/// The layouts used by the writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutKind {
    TitleSlide,
    SectionHeader,
    TitleAndContent,
    TwoContent,
    Comparison,
    ContentWithCaption,
    Blank,
}

const LAYOUTS: [(LayoutKind, &str); 7] = [
    (LayoutKind::TitleSlide, "Title Slide"),
    (LayoutKind::SectionHeader, "Section Header"),
    (LayoutKind::TitleAndContent, "Title and Content"),
    (LayoutKind::TwoContent, "Two Content"),
    (LayoutKind::Comparison, "Comparison"),
    (LayoutKind::ContentWithCaption, "Content with Caption"),
    (LayoutKind::Blank, "Blank"),
];

/// Placeholders are addressed by type and position among those of that type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placeholder {
    /// The title on the title slide.
    MainTitle,
    Title,
    Subtitle,
    Date,
    Body(usize),
    Object(usize),
}

/// Position and size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub struct Layout {
    kind: LayoutKind,
    /// File name in `ppt/slideLayouts`.
    pub file: String,
    root: Elem,
}

/// Files of a zip archive in their order.
pub struct Archive(pub Vec<(String, Vec<u8>)>);

impl Archive {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes).map_err(invalid)
    }

    fn read(bytes: &[u8]) -> zip::result::ZipResult<Self> {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        let mut files = Vec::with_capacity(z.len());
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let mut data = Vec::new();
            f.read_to_end(&mut data)?;
            files.push((f.name().to_string(), data));
        }
        Ok(Archive(files))
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, d)| d.as_slice())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(n, _)| n.as_str())
    }
}

pub struct Reference {
    /// The user's presentation.
    custom: Option<Archive>,
    /// Supplies whatever `custom` lacks.
    default: Archive,
    pub layouts: Vec<Layout>,
    /// Layouts taken from the default presentation, as `(file name, contents)`.
    pub added_layouts: Vec<(String, Vec<u8>)>,
    pub master: Elem,
    pub presentation: Elem,
    /// Left margins of the text levels.
    margins: Vec<Option<i64>>,
    slide_size: (i64, i64),
    /// Identifier of the field with the slide number in the notes master.
    pub notes_number_id: Option<String>,
}

fn invalid(e: impl std::fmt::Display) -> Error {
    Error::Io(format!("Invalid reference presentation: {e}"))
}

impl Reference {
    pub fn load(custom: Option<Archive>, default: Archive, env: &mut Env) -> Result<Self> {
        let mut r = Reference {
            custom,
            default,
            layouts: Vec::new(),
            added_layouts: Vec::new(),
            master: Elem::default(),
            presentation: Elem::default(),
            margins: Vec::new(),
            slide_size: (0, 0),
            notes_number_id: None,
        };
        r.master = r.xml("ppt/slideMasters/slideMaster1.xml")?;
        r.presentation = r.xml("ppt/presentation.xml")?;
        r.margins = margins(&r.master);
        let notes_master = r.xml("ppt/notesMasters/notesMaster1.xml")?;
        r.notes_number_id = slide_number_id(&notes_master).map(str::to_string);
        let size = r.presentation.child("p:sldSz");
        let length = |k: &str| integer(size?.attr(k)?);
        let unknown = || Error::Other(63, "Could not determine presentation size".into());
        r.slide_size = (length("cx").ok_or_else(unknown)?, length("cy").ok_or_else(unknown)?);
        r.find_layouts(env)?;
        Ok(r)
    }

    /// A file of the reference presentation, or else of the default one.
    pub fn file(&self, name: &str) -> Result<&[u8]> {
        self.custom
            .as_ref()
            .and_then(|c| c.get(name))
            .or_else(|| self.default.get(name))
            .ok_or_else(|| Error::Io(format!("{name} missing in reference file")))
    }

    pub fn xml(&self, name: &str) -> Result<Elem> {
        xml::parse(self.file(name)?).map_err(|e| Error::Io(format!("{name}: {e}")))
    }

    /// Names of all files, those of the default presentation last.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let own = |n: &str| self.custom.as_ref().is_some_and(|c| c.get(n).is_some());
        self.custom.iter().flat_map(Archive::names).chain(self.default.names().filter(move |n| !own(n)))
    }

    fn find_layouts(&mut self, env: &mut Env) -> Result<()> {
        let own = named_layouts(self.custom.as_ref().unwrap_or(&self.default))?;
        let mut defaults = None;
        for (kind, name) in LAYOUTS {
            if let Some((file, _, root)) = own.iter().rfind(|(_, n, _)| n.eq_ignore_ascii_case(name)) {
                self.layouts.push(Layout { kind, file: file.clone(), root: root.clone() });
                continue;
            }
            if defaults.is_none() {
                defaults = Some(named_layouts(&self.default)?);
            }
            let found = defaults.iter().flatten().find(|(_, n, _)| n == name);
            let (file, _, root) = found.ok_or_else(|| invalid(format!("no layout named {name}")))?;
            if self.custom.is_some() {
                env.warn(format!(
                    "Powerpoint template warning: Couldn't find layout named \"{name}\" in provided reference doc. \
                     Falling back to the default included with pandoc."
                ));
            }
            let data = self.default.get(&format!("ppt/slideLayouts/{file}")).unwrap_or_default().to_vec();
            self.added_layouts.push((file.clone(), data));
            self.layouts.push(Layout { kind, file: file.clone(), root: root.clone() });
        }
        Ok(())
    }

    pub fn layout(&self, kind: LayoutKind) -> &Layout {
        self.layouts.iter().find(|l| l.kind == kind).expect("every layout is loaded")
    }

    /// Margin and hanging indent at a text level, if the reference has both.
    pub fn indent(&self, level: usize) -> Option<(i64, i64)> {
        Some(((*self.margins.get(level)?)?, (*self.margins.get(level + 1)?)?))
    }

    /// The whole slide.
    pub fn slide_area(&self) -> Area {
        points((0, 0, self.slide_size.0, self.slide_size.1))
    }

    /// The area of a placeholder, taken from the slide master if the layout
    /// does not position it, or else the whole slide.
    pub fn area(&self, layout: &Layout, p: Placeholder) -> Area {
        let shape = layout.placeholder(p).ok();
        let own = shape.and_then(shape_area);
        let master = || {
            let shapes = self.master.path(&["p:cSld", "p:spTree"])?;
            let id = shape_id(shape?)?;
            shapes.elems().find(|e| e.name == "p:sp" && shape_id(e) == Some(id)).and_then(shape_area)
        };
        own.or_else(master).map_or_else(|| self.slide_area(), points)
    }
}

/// Converts from EMU, rounding down.
fn points((x, y, w, h): (i64, i64, i64, i64)) -> Area {
    let points = |v: i64| v.div_euclid(EMU_PER_POINT) as f64;
    Area { x: points(x), y: points(y), w: points(w), h: points(h) }
}

type NamedLayout = (String, String, Elem);

fn named_layouts(a: &Archive) -> Result<Vec<NamedLayout>> {
    let mut out = Vec::new();
    for name in a.names() {
        let Some(file) = layout_file(name) else { continue };
        let root = xml::parse(a.get(name).unwrap()).map_err(|e| Error::Io(format!("{name}: {e}")))?;
        let title = root.child("p:cSld").and_then(|e| e.attr("name")).unwrap_or_default().to_string();
        out.push((file.to_string(), title, root));
    }
    Ok(out)
}

/// `slideLayout1.xml` for `ppt/slideLayouts/slideLayout1.xml`.
pub fn layout_file(name: &str) -> Option<&str> {
    name.strip_prefix("ppt/slideLayouts/").filter(|f| f.starts_with("slideLayout") && f.ends_with(".xml"))
}

/// The number at the start of a text; negative numbers do not count.
fn integer(s: &str) -> Option<i64> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    s[..digits].parse().ok()
}

fn slide_number_id(notes_master: &Elem) -> Option<&str> {
    let shapes = notes_master.path(&["p:cSld", "p:spTree"])?;
    let shape = shapes.elems().find(|e| placeholder_info(e).is_some_and(|p| p.attr("type") == Some("sldNum")))?;
    shape.child("p:txBody")?.elems().find_map(|p| p.child("a:fld")?.attr("id"))
}

fn margins(master: &Elem) -> Vec<Option<i64>> {
    let levels = master.path(&["p:txStyles", "p:otherStyle"]);
    let margin = |n: usize| {
        let level = levels?.child(&format!("a:lvl{n}pPr"))?;
        // 347663 is the schema's default.
        level.attr("marL").map_or(Some(347663), integer)
    };
    (1..=9).map(margin).collect()
}

fn placeholder_info(shape: &Elem) -> Option<&Elem> {
    shape.path(&["p:nvSpPr", "p:nvPr", "p:ph"])
}

fn find_placeholder(shapes: &Elem, p: Placeholder) -> Option<&Elem> {
    let (types, n): (&[&str], usize) = match p {
        Placeholder::MainTitle => (&["ctrTitle"], 0),
        Placeholder::Title => (&["title", "ctrTitle"], 0),
        Placeholder::Subtitle => (&["subTitle"], 0),
        Placeholder::Date => (&["dt"], 0),
        Placeholder::Body(n) => (&["body"], n),
        // These have no type.
        Placeholder::Object(n) => (&[""], n),
    };
    shapes
        .elems()
        .filter(|e| e.name == "p:sp")
        .filter(|e| placeholder_info(e).is_some_and(|ph| types.contains(&ph.attr("type").unwrap_or_default())))
        .nth(n)
}

fn shape_id(shape: &Elem) -> Option<&str> {
    shape.path(&["p:nvSpPr", "p:cNvPr"])?.attr("id")
}

fn shape_area(shape: &Elem) -> Option<(i64, i64, i64, i64)> {
    let xfrm = shape.path(&["p:spPr", "a:xfrm"])?;
    let get = |e: &str, a: &str| integer(xfrm.child(e)?.attr(a)?);
    Some((get("a:off", "x")?, get("a:off", "y")?, get("a:ext", "cx")?, get("a:ext", "cy")?))
}

impl Layout {
    fn shapes(&self) -> Option<&Elem> {
        self.root.path(&["p:cSld", "p:spTree"])
    }

    /// The shape tree for a slide, with the group properties but no shapes of the layout.
    pub fn slide_tree(&self) -> Elem {
        let mut tree = self.shapes().cloned().unwrap_or_else(|| Elem::new("p:spTree", &[]));
        tree.kids.retain(|n| !matches!(n, Node::Elem(e) if e.name != "p:nvGrpSpPr" && e.name != "p:grpSpPr"));
        tree
    }

    /// The shape of a placeholder.
    pub fn placeholder(&self, p: Placeholder) -> Result<&Elem> {
        self.shapes().and_then(|s| find_placeholder(s, p)).ok_or_else(|| {
            let (n, what) = match p {
                Placeholder::Body(n) => (n, "body"),
                Placeholder::Object(n) => (n, "obj (or nothing)"),
                Placeholder::MainTitle | Placeholder::Title => (0, "title"),
                Placeholder::Subtitle => (0, "subTitle"),
                Placeholder::Date => (0, "dt"),
            };
            Error::Other(63, format!("Could not find a {n}th placeholder of type {what}"))
        })
    }

    /// The first placeholder with a literal type such as `ftr`.
    pub fn footer(&self, kind: &str) -> Option<&Elem> {
        self.shapes()?.elems().find(|e| placeholder_info(e).is_some_and(|ph| ph.attr("type") == Some(kind)))
    }
}

/// Replaces the text of the first run or field of a shape.
pub fn set_text(shape: &mut Elem, text: &str) {
    fn visit(e: &mut Elem, text: &str) {
        if e.name == "a:t" {
            e.kids = vec![Node::Text(text.into())];
            return;
        }
        for k in &mut e.kids {
            if let Node::Elem(k) = k {
                visit(k, text);
            }
        }
    }
    visit(shape, text);
}
