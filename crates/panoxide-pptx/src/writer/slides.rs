//! Divides the document into slides and turns blocks into shapes.

use super::model::*;
use panoxide_core::ast::*;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::walk::{walk_block, Visitor};
use panoxide_core::{Env, Highlighting, WriterOptions};
use panoxide_highlight::{Style, TokenType};
use panoxide_writer::toc::{toc_to_list, toc_tree};
use panoxide_writer::{make_sections, sections, SectionOptions, SimpleTable};
use std::collections::HashMap;

const QUOTE_SIZE: u32 = 2000;
const NOTE_SIZE: u32 = 1800;
/// Title of the slide with the footnotes.
const ENDNOTES: &str = "Notes";
/// Stands for its identifier in the table of contents.
const ENDNOTES_ID: &str = "\0notes";

pub struct Presentation {
    pub slides: Vec<Slide>,
    /// Slide of each heading identifier.
    pub anchors: HashMap<String, Destination>,
    /// The slide with the footnotes.
    pub endnotes: Option<usize>,
}

/// Where a link to a heading leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    Slide(usize),
    /// There is no such slide, for instance because it was empty. The name is
    /// the one in pandoc's error message.
    Missing(String),
}

/// Turns a document into slides.
pub fn presentation(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Presentation {
    let level = opts.slide_level.unwrap_or_else(|| sections::slide_level(&doc.blocks));
    let style = match &opts.highlighting {
        Highlighting::Style(name) => panoxide_highlight::style(name).ok(),
        _ => None,
    };
    let mut b = Builder {
        opts,
        env,
        level,
        style,
        notes: Vec::new(),
        note_count: 0,
        in_speaker_notes: false,
        keep_formulas: false,
        headings: Vec::new(),
        size: None,
        in_table: false,
    };
    b.build(doc)
}

/// The state inherited by nested blocks.
#[derive(Clone)]
struct Ctx {
    para: ParaProps,
    run: RunProps,
    incremental: bool,
    /// What quoted lists reverse.
    base_incremental: bool,
}

struct Builder<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    level: i64,
    style: Option<Style>,
    /// Contents of the footnotes met so far.
    notes: Vec<Vec<Block>>,
    note_count: usize,
    in_speaker_notes: bool,
    /// In text not from the document's body, displayed formulas stay in their paragraphs.
    keep_formulas: bool,
    /// Identifiers of the headings on the current slide.
    headings: Vec<String>,
    /// Font size of the current slide, if not the usual one.
    size: Option<u32>,
    in_table: bool,
}

/// Blocks of one slide, with the speaker notes taken out.
#[derive(Default)]
struct Group {
    blocks: Vec<Block>,
    notes: Vec<Block>,
    /// Speaker notes inside of other blocks; they come first.
    nested_notes: Vec<Block>,
    /// Whether there are speaker notes, even if they are empty.
    has_notes: bool,
}

/// What a block does to the division into slides.
enum Kind {
    Rule,
    Heading(i64),
    /// An image at the start of a paragraph.
    Picture,
    Table,
    Columns,
    Other,
}

fn has_class(a: &Attr, c: &str) -> bool {
    a.1.iter().any(|x| x == c)
}

fn as_column(b: &Block) -> Option<&[Block]> {
    match b {
        Block::Div(a, bs) if has_class(a, "column") => Some(bs),
        _ => None,
    }
}

/// The image a paragraph starts with, and its link.
fn leading_image(inl: &[Inline]) -> Option<(&Inline, Option<&Target>)> {
    if is_mixed(inl) {
        return None;
    }
    match inl.first()? {
        i @ Inline::Image(..) => Some((i, None)),
        Inline::Link(_, v, t) => match v.first()? {
            i @ Inline::Image(..) => Some((i, Some(t))),
            _ => None,
        },
        _ => None,
    }
}

/// Position of the first picture, figure or table.
fn first_graphic(blocks: &[&Block]) -> Option<usize> {
    blocks.iter().position(|b| match b {
        Block::Para(i) | Block::Plain(i) => leading_image(i).is_some(),
        Block::Table(..) | Block::Figure(..) => true,
        _ => false,
    })
}

fn kind(b: &Block) -> Kind {
    match b {
        Block::HorizontalRule => Kind::Rule,
        Block::Header(n, ..) => Kind::Heading(*n),
        Block::Para(i) | Block::Plain(i) if leading_image(i).is_some() => Kind::Picture,
        Block::Table(..) => Kind::Table,
        Block::Div(a, _) if has_class(a, "columns") => Kind::Columns,
        _ => Kind::Other,
    }
}

/// Divides blocks into slides.
fn split(blocks: Vec<Block>, level: i64) -> Vec<Group> {
    let mut s = Splitter { level, done: Vec::new(), current: Group::default(), text_only: true, open: false };
    for mut b in blocks {
        let mut nested = Vec::new();
        take_nested_notes(&mut b, &mut nested);
        let mut own = None;
        if is_notes(&b) {
            let Block::Div(_, bs) = b else { unreachable!() };
            own = Some(bs);
        } else {
            s.push(b);
        }
        let group = if s.open { s.done.last_mut().unwrap() } else { &mut s.current };
        group.nested_notes.append(&mut nested);
        group.has_notes |= own.is_some();
        group.notes.extend(own.into_iter().flatten());
    }
    s.flush();
    s.done
}

struct Splitter {
    level: i64,
    done: Vec<Group>,
    current: Group,
    /// Whether a picture or table still fits on the current slide.
    text_only: bool,
    /// The last slide of `done` is complete, but still takes speaker notes.
    open: bool,
}

impl Splitter {
    fn flush(&mut self) {
        if !self.current.blocks.is_empty() || self.current.has_notes {
            self.done.push(std::mem::take(&mut self.current));
        }
        self.text_only = true;
    }

    /// Finishes a slide to which only speaker notes may be added.
    fn close(&mut self) {
        self.flush();
        self.open = true;
    }

    fn push(&mut self, b: Block) {
        self.open = false;
        match kind(&b) {
            Kind::Rule => self.flush(),
            Kind::Heading(n) if n <= self.level => {
                self.flush();
                self.current.blocks.push(b);
                if n < self.level {
                    self.close();
                }
            }
            Kind::Picture => {
                if !self.text_only {
                    self.flush();
                }
                let (Block::Para(mut rest) | Block::Plain(mut rest)) = b else { unreachable!() };
                while leading_image(&rest).is_some() {
                    let tail = rest.split_off(1);
                    self.current.blocks.push(Block::Para(rest));
                    self.close();
                    rest = tail;
                }
                if !rest.is_empty() {
                    self.open = false;
                    self.current.blocks.push(Block::Para(rest));
                }
            }
            Kind::Table => {
                if !self.text_only {
                    self.flush();
                }
                self.current.blocks.push(b);
                self.text_only = false;
            }
            Kind::Columns => {
                let is_title = |b: &Block| matches!(b, Block::Header(n, ..) if *n <= self.level || self.level == 0);
                let only_title = match &self.current.blocks[..] {
                    [] => true,
                    [b] => is_title(b),
                    _ => false,
                };
                if self.current.has_notes || !only_title {
                    self.flush();
                }
                self.current.blocks.push(b);
                self.close();
            }
            Kind::Other | Kind::Heading(_) => {
                if matches!(b, Block::Figure(..)) {
                    self.text_only = false;
                }
                self.current.blocks.push(b);
            }
        }
    }
}

fn blank_inline(i: &Inline) -> bool {
    match i {
        Inline::Str(s) => s.chars().all(char::is_whitespace),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => true,
        Inline::Code(_, s) | Inline::Math(_, s) => s.chars().all(char::is_whitespace),
        Inline::Emph(v)
        | Inline::Underline(v)
        | Inline::Strong(v)
        | Inline::Strikeout(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::SmallCaps(v)
        | Inline::Quoted(_, v)
        | Inline::Span(_, v) => v.iter().all(blank_inline),
        Inline::Note(bs) => bs.iter().all(blank_block),
        Inline::RawInline(..) | Inline::Link(..) | Inline::Image(..) | Inline::Cite(..) => false,
    }
}

fn blank_block(b: &Block) -> bool {
    match b {
        Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => i.iter().all(blank_inline),
        Block::LineBlock(ls) => ls.iter().flatten().all(blank_inline),
        Block::CodeBlock(_, s) => s.chars().all(char::is_whitespace),
        Block::BlockQuote(bs) | Block::Div(_, bs) | Block::Figure(_, _, bs) => bs.iter().all(blank_block),
        Block::BulletList(items) | Block::OrderedList(_, items) => items.iter().flatten().all(blank_block),
        Block::DefinitionList(items) => {
            items.iter().all(|(t, ds)| t.iter().all(blank_inline) && ds.iter().flatten().all(blank_block))
        }
        Block::HorizontalRule => true,
        Block::RawBlock(..) | Block::Table(..) => false,
    }
}

fn is_display(i: &Inline) -> bool {
    matches!(i, Inline::Math(MathType::DisplayMath, _))
}

/// Whether there are both displayed formulas and other text.
fn is_mixed(inl: &[Inline]) -> bool {
    inl.windows(2).any(|w| is_display(&w[0]) != is_display(&w[1]))
}

/// Splits mixed text into displayed formulas and what is between them.
/// Adjacent formulas stay together.
fn formula_parts(inl: &[Inline]) -> Vec<&[Inline]> {
    if !is_mixed(inl) {
        return vec![inl];
    }
    let is_space = |i: &Inline| matches!(i, Inline::Space | Inline::SoftBreak);
    inl.chunk_by(|a, b| is_display(a) == is_display(b))
        .filter_map(|part| {
            let start = part.iter().position(|i| !is_space(i))?;
            let end = part.iter().rposition(|i| !is_space(i))?;
            Some(&part[start..=end])
        })
        .collect()
}

fn is_notes(b: &Block) -> bool {
    matches!(b, Block::Div(a, _) if a.1 == ["notes"])
}

/// Collects the contents of speaker notes and removes them.
struct TakeNotes(Vec<Block>);

impl Visitor for TakeNotes {
    fn blocks(&mut self, bs: &mut Vec<Block>) {
        // Notes further down come first, like in pandoc.
        bs.iter_mut().for_each(|b| walk_block(self, b));
        bs.retain_mut(|b| {
            let notes = is_notes(b);
            if let (true, Block::Div(_, bs)) = (notes, b) {
                self.0.append(bs);
            }
            !notes
        });
    }
}

/// Moves the contents of all speaker notes inside a block to `notes`.
fn take_nested_notes(b: &mut Block, notes: &mut Vec<Block>) {
    let mut v = TakeNotes(std::mem::take(notes));
    walk_block(&mut v, b);
    *notes = v.0;
}

/// A value of a single paragraph.
fn meta_inlines(m: &MetaValue) -> Vec<Inline> {
    match m {
        MetaValue::MetaInlines(i) => i.clone(),
        MetaValue::MetaString(s) => vec![Inline::Str(s.clone())],
        MetaValue::MetaBlocks(bs) => match &bs[..] {
            [Block::Plain(i) | Block::Para(i)] => i.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

impl Builder<'_> {
    fn build(&mut self, doc: &Pandoc) -> Presentation {
        // Speaker notes at the start belong to the title slide.
        let (initial, blocks) =
            doc.blocks.split_at(doc.blocks.iter().position(|b| !is_notes(b)).unwrap_or(doc.blocks.len()));
        let mut slides: Vec<Slide> = self.metadata_slide(&doc.meta, initial).into_iter().collect();
        let blocks = if slides.is_empty() { doc.blocks.clone() } else { blocks.to_vec() };
        let toc_at = slides.len();
        // The table of contents precedes everything but the title slide.
        let shift = self.opts.table_of_contents as usize;
        // Headings in the notes of the title slide are not linked correctly by pandoc.
        let missing = Destination::Missing("Default".into());
        let mut anchors: HashMap<_, _> = self.headings.drain(..).map(|id| (id, missing.clone())).collect();
        for (n, g) in split(blocks, self.level).into_iter().enumerate() {
            let slide = self.slide(g);
            let destination = match slide {
                Some(_) => Destination::Slide(slides.len() + shift),
                None => Destination::Missing(format!("BodySlide{}", n + 1)),
            };
            anchors.extend(self.headings.drain(..).map(|id| (id, destination.clone())));
            slides.extend(slide);
        }
        let mut endnotes = None;
        let notes = self.endnotes();
        if !notes.is_empty() {
            let index = slides.len() + shift;
            endnotes = Some(index);
            slides.push(self.endnotes_slide(notes.clone()));
            anchors.extend(self.headings.drain(..).map(|id| (id, Destination::Slide(index))));
        }
        if self.opts.table_of_contents {
            let slide = self.toc_slide(doc, notes);
            slides.insert(toc_at, slide);
        }
        for s in &mut slides {
            s.layout.each_text(&mut |elems| drop_dead_links(elems, &anchors));
        }
        Presentation { slides, anchors, endnotes }
    }

    fn metadata_slide(&mut self, meta: &Meta, initial: &[Block]) -> Option<Slide> {
        let mut get = |k: &str| meta.get(k).map(|v| self.elems(&meta_inlines(v))).unwrap_or_default();
        let title = get("title");
        let subtitle = get("subtitle");
        let date = get("date");
        let authors: Vec<_> = match meta.get("author") {
            Some(MetaValue::MetaList(l)) => l.iter().map(|a| self.elems(&meta_inlines(a))).collect(),
            Some(a @ (MetaValue::MetaInlines(_) | MetaValue::MetaString(_))) => vec![self.elems(&meta_inlines(a))],
            _ => Vec::new(),
        };
        let notes = match meta.get("notes") {
            Some(MetaValue::MetaBlocks(bs)) => bs.clone(),
            Some(v @ (MetaValue::MetaInlines(_) | MetaValue::MetaString(_))) => vec![Block::Para(meta_inlines(v))],
            _ => Vec::new(),
        };
        self.keep_formulas = true;
        let mut notes = self.speaker_notes(&notes);
        self.keep_formulas = false;
        let mut initial = initial.to_vec();
        let mut nested = Vec::new();
        for b in &mut initial {
            take_nested_notes(b, &mut nested);
        }
        nested.append(&mut initial);
        notes.append(&mut self.speaker_notes(&nested));
        let fields = || [&title, &subtitle, &date].into_iter().chain(&authors);
        if fields().all(Vec::is_empty) || (notes.is_empty() && fields().all(|f| blank_text(f))) {
            return None;
        }
        Some(Slide { layout: Layout::Metadata { title, subtitle, authors, date }, background: None, notes })
    }

    fn toc_slide(&mut self, doc: &Pandoc, endnotes: Vec<Block>) -> Slide {
        let title = match doc.meta.get("toc-title").map(meta_inlines) {
            Some(t) if !t.is_empty() => t,
            _ => vec![Inline::Str("Table of Contents".into())],
        };
        let mut blocks = doc.blocks.clone();
        if !endnotes.is_empty() {
            let attr = Attr(ENDNOTES_ID.into(), Vec::new(), Vec::new());
            blocks.push(Block::Header(self.level, attr, vec![Inline::Str(ENDNOTES.into())]));
            blocks.extend(endnotes);
        }
        let options = SectionOptions {
            number_sections: self.opts.number_sections,
            number_offset: self.opts.number_offset.clone(),
            ..SectionOptions::default()
        };
        let toc = toc_to_list(&toc_tree(&make_sections(&options, blocks)), self.opts.toc_depth, true);
        let heading = Block::Header(self.level, Attr::empty(), title);
        self.keep_formulas = true;
        let layout = self.layout(&[&heading, &toc]);
        self.keep_formulas = false;
        Slide { layout, background: None, notes: Vec::new() }
    }

    /// The footnotes with their numbers.
    fn endnotes(&mut self) -> Vec<Block> {
        let mut blocks = Vec::new();
        for (n, mut note) in std::mem::take(&mut self.notes).into_iter().enumerate() {
            let number = Inline::Str(format!("{}.", n + 1));
            match note.first_mut() {
                Some(Block::Para(i)) if !is_mixed(i) => {
                    let mut start = vec![number, Inline::Space];
                    start.append(i);
                    // In a span, displayed formulas stay in the paragraph.
                    *i = vec![Inline::Span(Attr::empty(), start)];
                }
                _ => note.insert(0, Block::Para(vec![number])),
            }
            blocks.append(&mut note);
        }
        blocks
    }

    fn endnotes_slide(&mut self, mut notes: Vec<Block>) -> Slide {
        let mut speaker_notes = TakeNotes(Vec::new());
        speaker_notes.blocks(&mut notes);
        let title = vec![ParaElem::Run(RunProps::default(), ENDNOTES.into())];
        self.size = Some(NOTE_SIZE);
        // Notes within notes are numbered, but not shown.
        let shapes = self.shapes(&notes.iter().collect::<Vec<_>>());
        self.size = None;
        let notes = self.speaker_notes(&speaker_notes.0);
        Slide { layout: Layout::Content { title, shapes }, background: None, notes }
    }

    /// `None` when there is nothing to show.
    fn slide(&mut self, g: Group) -> Option<Slide> {
        let blocks: Vec<&Block> = g.blocks.iter().collect();
        let background = match blocks.first() {
            Some(Block::Header(n, a, _)) if *n <= self.level || self.level == 0 => {
                ["background-image", "data-background-image"]
                    .iter()
                    .find_map(|k| a.2.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone()))
            }
            _ => None,
        };
        let layout = self.layout(&blocks);
        let notes = self.speaker_notes(&[g.nested_notes, g.notes].concat());
        let empty = notes.is_empty()
            && background.is_none()
            && match &layout {
                Layout::Section(t) => blank_text(t),
                Layout::Content { title, shapes } => blank_text(title) && blank_shapes(shapes),
                Layout::Captioned { title, text, content } => {
                    blank_text(title) && blank_shapes(text) && blank_shapes(content)
                }
                Layout::TwoContent { title, columns } => blank_text(title) && columns.iter().all(|c| blank_shapes(c)),
                _ => false,
            };
        (!empty).then_some(Slide { layout, background, notes })
    }

    fn add_heading(&mut self, attr: &Attr) {
        if !attr.0.is_empty() {
            self.headings.push(attr.0.clone());
        }
    }

    fn layout(&mut self, blocks: &[&Block]) -> Layout {
        let (heading, body) = match blocks {
            [Block::Header(n, attr, i), rest @ ..] if *n <= self.level || self.level == 0 => {
                self.add_heading(attr);
                (Some((*n, i)), rest)
            }
            _ => (None, blocks),
        };
        if let (Some((n, i)), []) = (heading, body) {
            if n < self.level {
                return Layout::Section(self.elems(i));
            }
        }
        if let [Block::Div(a, columns)] = body {
            let columns = if has_class(a, "columns") { &columns[..] } else { &[] };
            if let Some(left) = columns.first().and_then(as_column) {
                let title = heading.map(|(_, i)| self.elems(i)).unwrap_or_default();
                if let Some(right) = columns.get(1).and_then(as_column) {
                    return self.two_columns(title, left, right);
                }
                let shapes = self.first_slide(left);
                return Layout::Content { title, shapes };
            }
        }
        let picture = first_graphic(body).filter(|&i| i > 0 && !matches!(body[i], Block::Table(..)));
        if picture.is_none() && blocks.iter().all(|b| blank_block(b)) {
            return Layout::Blank;
        }
        let title = heading.map(|(_, i)| self.elems(i)).unwrap_or_default();
        if let Some(i) = picture {
            let text = self.shapes(&body[..i]);
            return Layout::Captioned { title, text, content: self.shapes(&body[i..]) };
        }
        if body.iter().all(|b| blank_block(b)) {
            return Layout::Content { title, shapes: Vec::new() };
        }
        Layout::Content { title, shapes: self.shapes(body) }
    }

    fn two_columns(&mut self, title: Vec<ParaElem>, left: &[Block], right: &[Block]) -> Layout {
        let blocks = [left, right].map(|c| c.iter().collect::<Vec<&Block>>());
        let graphics = [first_graphic(&blocks[0]), first_graphic(&blocks[1])];
        let has_text_above = |g: Option<usize>| g.is_some_and(|i| i > 0);
        if !graphics.into_iter().any(has_text_above) {
            let columns = [left, right].map(|c| self.first_slide(c));
            return Layout::TwoContent { title, columns };
        }
        let mut parts = |i: usize| {
            let (above, below) = blocks[i].split_at(graphics[i].unwrap_or(blocks[i].len()));
            [self.shapes(above), self.shapes(below)]
        };
        let columns = [parts(0), parts(1)];
        Layout::Comparison { title, columns }
    }

    /// The part of a column that fits on one slide.
    fn first_slide(&mut self, blocks: &[Block]) -> Vec<Shape> {
        match split(blocks.to_vec(), self.level).first() {
            Some(g) => self.shapes(&g.blocks.iter().collect::<Vec<_>>()),
            None => Vec::new(),
        }
    }

    fn speaker_notes(&mut self, blocks: &[Block]) -> Vec<Paragraph> {
        let mut out = Vec::new();
        self.in_speaker_notes = true;
        let ctx = self.ctx();
        self.paragraphs(blocks, &ctx, &mut out);
        self.in_speaker_notes = false;
        // Formulas appear as TeX.
        for e in out.iter_mut().flat_map(|p| &mut p.elems) {
            if let ParaElem::Math(_, tex) = e {
                *e = ParaElem::Run(RunProps::default(), std::mem::take(tex));
            }
        }
        out
    }

    fn ctx(&self) -> Ctx {
        let run = RunProps { size: self.size, ..RunProps::default() };
        let incremental = self.opts.incremental;
        Ctx { para: ParaProps::default(), run, incremental, base_incremental: incremental }
    }

    fn elems(&mut self, inl: &[Inline]) -> Vec<ParaElem> {
        let mut out = Vec::new();
        self.inlines(inl, &RunProps { size: self.size, ..RunProps::default() }, &mut out);
        out
    }

    // ------------------------------------------------------------ shapes

    fn shapes(&mut self, blocks: &[&Block]) -> Vec<Shape> {
        let mut out = Vec::new();
        for b in blocks {
            self.shape(b, &mut out);
        }
        out
    }

    fn shape(&mut self, b: &Block, out: &mut Vec<Shape>) {
        match b {
            Block::Para(i) | Block::Plain(i) if leading_image(i).is_some() => {
                let Some((Inline::Image(_, alt, src), link)) = leading_image(i) else { unreachable!() };
                let caption = self.elems(alt);
                let link = link.map(|t| Link::Url(t.0.clone()));
                out.push(Shape::Picture(Picture { src: src.0.clone(), title: src.1.clone(), caption, link }));
            }
            Block::Table(..) => out.push(Shape::Table(self.table(&b.as_table().unwrap()))),
            Block::Figure(_, _, bs) if bs.len() == 1 => self.shape(&bs[0], out),
            Block::RawBlock(f, s) if f == "openxml" => out.push(Shape::Raw(s.clone())),
            Block::RawBlock(..) => {}
            _ => {
                let ctx = self.ctx();
                let mut paras = Vec::new();
                self.block(b, &ctx, &mut paras);
                if !paras.is_empty() {
                    out.push(Shape::Text(paras));
                }
            }
        }
    }

    fn table(&mut self, t: &Table) -> TableShape {
        let mut lines = Vec::with_capacity(t.caption.1.len());
        for b in &t.caption.1 {
            match b {
                Block::Plain(i) | Block::Para(i) if is_mixed(i) => {
                    lines.extend(formula_parts(i).into_iter().map(|p| Block::Plain(p.to_vec())));
                }
                b => lines.push(b.clone()),
            }
        }
        let caption = self.elems(&blocks_to_inlines(&lines, &[Inline::LineBreak]));
        let has_head = !t.head.1.is_empty() && !t.colspecs.is_empty();
        let t = SimpleTable::new(t);
        self.in_table = true;
        let mut cells = |row: &[Vec<Block>]| -> Vec<Vec<Paragraph>> {
            row.iter()
                .zip(&t.alignments)
                .map(|(bs, align)| {
                    let mut ctx = self.ctx();
                    ctx.para.align = Some(*align).filter(|a| *a != Alignment::AlignDefault);
                    let mut paras = Vec::new();
                    self.paragraphs(bs, &ctx, &mut paras);
                    paras
                })
                .collect()
        };
        let header = if t.has_header() { cells(&t.header) } else { Vec::new() };
        let rows = t.rows.iter().map(|r| cells(r)).collect();
        self.in_table = false;
        TableShape { caption, widths: t.widths.clone(), has_head, header, rows }
    }

    // -------------------------------------------------------- paragraphs

    fn paragraphs(&mut self, blocks: &[Block], ctx: &Ctx, out: &mut Vec<Paragraph>) {
        for b in blocks {
            self.block(b, ctx, out);
        }
    }

    fn block(&mut self, b: &Block, ctx: &Ctx, out: &mut Vec<Paragraph>) {
        match b {
            Block::Plain(i) | Block::Para(i) => self.para(i, ctx, out),
            Block::LineBlock(lines) => {
                let mut elems = Vec::new();
                for (n, l) in lines.iter().enumerate() {
                    if n > 0 {
                        elems.push(ParaElem::Break);
                    }
                    self.inlines(l, &ctx.run, &mut elems);
                }
                out.push(Paragraph { props: ctx.para, elems });
            }
            Block::CodeBlock(attr, code) => {
                let props = ParaProps { margin: Margin::Code, bullet: Bullet::None, incremental: false, ..ctx.para };
                let elems = self
                    .highlighted(attr, code)
                    .unwrap_or_else(|| vec![ParaElem::Run(RunProps { code: true, ..ctx.run.clone() }, code.clone())]);
                out.push(Paragraph { props, elems });
            }
            Block::BlockQuote(bs) => {
                // Lists at the start are not quoted, but reverse whether they are incremental.
                let is_list =
                    |b: &Block| matches!(b, Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_));
                let (lists, bs) = bs.split_at(bs.iter().position(|b| !is_list(b)).unwrap_or(bs.len()));
                self.paragraphs(lists, &Ctx { incremental: !ctx.base_incremental, ..ctx.clone() }, out);
                let mut ctx = ctx.clone();
                ctx.para.margin = Margin::Quote;
                ctx.run.size = Some(QUOTE_SIZE);
                self.paragraphs(bs, &ctx, out);
            }
            Block::Header(_, attr, i) => {
                self.add_heading(attr);
                let props = ParaProps { space_before: true, align: ctx.para.align, ..ParaProps::default() };
                let mut elems = Vec::new();
                self.inlines(i, &RunProps { bold: true, ..ctx.run.clone() }, &mut elems);
                out.push(Paragraph { props, elems });
            }
            Block::BulletList(items) => self.list(Bullet::Inherit, items, ctx, out),
            Block::OrderedList(a, items) => self.list(numbering(a), items, ctx, out),
            Block::DefinitionList(items) => {
                let mut ctx = ctx.clone();
                ctx.para.incremental = ctx.incremental;
                let bold = Ctx { run: RunProps { bold: true, ..ctx.run.clone() }, ..ctx.clone() };
                for (term, defs) in items {
                    let mut elems = Vec::new();
                    self.inlines(term, &bold.run, &mut elems);
                    out.push(Paragraph { props: bold.para, elems });
                    for d in defs {
                        self.block(&Block::BlockQuote(d.clone()), &ctx, out);
                    }
                }
            }
            Block::Figure(_, caption, bs) => {
                let incremental = self.opts.incremental;
                let ctx = Ctx { incremental, base_incremental: incremental, ..ctx.clone() };
                self.paragraphs(bs, &ctx, out);
                self.paragraphs(&caption.1, &ctx, out);
            }
            Block::Div(a, bs) => {
                let mut ctx = ctx.clone();
                ctx.incremental =
                    has_class(a, "incremental") || (self.opts.incremental && !has_class(a, "nonincremental"));
                ctx.base_incremental = ctx.incremental;
                self.paragraphs(bs, &ctx, out);
            }
            Block::RawBlock(..) | Block::HorizontalRule | Block::Table(..) => {}
        }
    }

    fn list(&mut self, bullet: Bullet, items: &[Vec<Block>], ctx: &Ctx, out: &mut Vec<Paragraph>) {
        let mut first = ctx.clone();
        first.para.bullet = bullet;
        first.para.margin = if bullet == Bullet::Inherit { Margin::Inherit } else { Margin::Hanging };
        first.para.incremental = ctx.incremental;
        let mut rest = ctx.clone();
        rest.para.level += 1;
        rest.para.bullet = Bullet::None;
        rest.para.margin = Margin::ListItem;
        rest.para.incremental = ctx.incremental;
        for item in items {
            if let Some((b, bs)) = item.split_first() {
                self.block(b, &first, out);
                self.paragraphs(bs, &rest, out);
            }
        }
    }

    /// A paragraph; displayed formulas get one of their own.
    fn para(&mut self, inl: &[Inline], ctx: &Ctx, out: &mut Vec<Paragraph>) {
        let parts = if self.keep_formulas { vec![inl] } else { formula_parts(inl) };
        for part in parts {
            let mut elems = Vec::new();
            self.inlines(part, &ctx.run, &mut elems);
            out.push(Paragraph { props: ctx.para, elems });
        }
    }

    // ----------------------------------------------------------- inlines

    fn link(&self, url: &str) -> Link {
        match url.strip_prefix('#') {
            Some(ENDNOTES_ID) => Link::Endnotes,
            Some(id) if !self.in_table => Link::Anchor(id.into()),
            _ => Link::Url(url.into()),
        }
    }

    fn inlines(&mut self, inl: &[Inline], run: &RunProps, out: &mut Vec<ParaElem>) {
        for i in inl {
            self.inline(i, run, out);
        }
    }

    fn inline(&mut self, i: &Inline, run: &RunProps, out: &mut Vec<ParaElem>) {
        let mut nested = |v: &[Inline], f: &dyn Fn(&mut RunProps)| {
            let mut run = run.clone();
            f(&mut run);
            self.inlines(v, &run, out);
        };
        match i {
            Inline::Str(s) => push_text(out, run, s),
            Inline::Space | Inline::SoftBreak => push_text(out, run, " "),
            Inline::LineBreak => out.push(ParaElem::Break),
            Inline::Emph(v) => nested(v, &|r| r.italic = true),
            Inline::Strong(v) => nested(v, &|r| r.bold = true),
            Inline::Underline(v) => nested(v, &|r| r.underline = true),
            Inline::Strikeout(v) => nested(v, &|r| r.strike = true),
            Inline::SmallCaps(v) => nested(v, &|r| r.small_caps = true),
            Inline::Superscript(v) => nested(v, &|r| r.baseline = Some(30000)),
            Inline::Subscript(v) => nested(v, &|r| r.baseline = Some(-25000)),
            Inline::Quoted(q, v) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
                    QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
                };
                push_text(out, run, open);
                self.inlines(v, run, out);
                push_text(out, run, close);
            }
            Inline::Cite(_, v) | Inline::Span(_, v) | Inline::Image(_, v, _) => self.inlines(v, run, out),
            Inline::Link(_, v, t) => {
                let link = if self.in_speaker_notes { None } else { Some(self.link(&t.0)) };
                self.inlines(v, &RunProps { link, ..run.clone() }, out);
            }
            Inline::Code(_, s) => push_text(out, &RunProps { code: true, ..run.clone() }, s),
            Inline::Math(kind, tex) => out.push(ParaElem::Math(*kind, tex.clone())),
            Inline::RawInline(f, s) if f == "openxml" => out.push(ParaElem::Raw(s.clone())),
            Inline::RawInline(..) => {}
            Inline::Note(bs) => {
                if !self.in_speaker_notes {
                    self.notes.push(bs.clone());
                    self.note_count += 1;
                    let run = RunProps { baseline: Some(30000), link: Some(Link::Endnotes), ..run.clone() };
                    push_text(out, &run, &self.note_count.to_string());
                }
            }
        }
    }

    /// Code in a language known to the highlighter. Formatting of the context does not apply.
    fn highlighted(&mut self, attr: &Attr, code: &str) -> Option<Vec<ParaElem>> {
        let style = self.style.as_ref()?;
        let lines = match panoxide_highlight::try_tokenize(attr, code) {
            Ok(Some(lines)) => lines,
            // Numbered code counts as highlighted, even in an unknown language.
            Ok(None) if panoxide_highlight::first_line_number(attr).is_some() => {
                code.lines().map(|l| vec![(TokenType::Normal, l.to_string())]).collect()
            }
            Ok(None) => return None,
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                return None;
            }
        };
        let mut out = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            if n > 0 {
                out.push(ParaElem::Break);
            }
            for (token, text) in line {
                push_text(&mut out, &token_props(style, *token), text);
            }
        }
        Some(out)
    }
}

fn token_props(style: &Style, token: TokenType) -> RunProps {
    let token = style.tokens.iter().find(|(t, _)| *t == token).map(|(_, s)| s);
    let color = token.and_then(|s| s.color.as_ref()).or(style.default_color.as_ref());
    RunProps {
        code: true,
        bold: token.is_some_and(|s| s.bold),
        italic: token.is_some_and(|s| s.italic),
        underline: token.is_some_and(|s| s.underline),
        color: color.map(|c| c.trim_start_matches('#').to_uppercase()),
        ..RunProps::default()
    }
}

/// Whether text consists of ordinary spaces only.
fn blank_text(elems: &[ParaElem]) -> bool {
    elems.iter().all(|e| match e {
        ParaElem::Run(_, s) | ParaElem::Math(_, s) => s.chars().all(|c| c.is_ascii_whitespace()),
        ParaElem::Break | ParaElem::Raw(_) => false,
    })
}

fn blank_shapes(shapes: &[Shape]) -> bool {
    shapes.iter().all(|s| matches!(s, Shape::Text(ps) if ps.iter().all(|p| blank_text(&p.elems))))
}

/// Turns links to unknown identifiers into plain text.
fn drop_dead_links(elems: &mut Vec<ParaElem>, anchors: &HashMap<String, Destination>) {
    let dead = |r: &RunProps| matches!(&r.link, Some(Link::Anchor(id)) if !anchors.contains_key(id));
    if !elems.iter().any(|e| matches!(e, ParaElem::Run(r, _) if dead(r))) {
        return;
    }
    let mut out = Vec::with_capacity(elems.len());
    for e in std::mem::take(elems) {
        match e {
            ParaElem::Run(r, s) => {
                let link = if dead(&r) { None } else { r.link.clone() };
                push_text(&mut out, &RunProps { link, ..r }, &s);
            }
            e => out.push(e),
        }
    }
    *elems = out;
}

/// Adds text, extending the last run if its formatting is the same.
fn push_text(out: &mut Vec<ParaElem>, run: &RunProps, text: &str) {
    match out.last_mut() {
        Some(ParaElem::Run(r, s)) if r == run => s.push_str(text),
        _ => out.push(ParaElem::Run(run.clone(), text.into())),
    }
}
