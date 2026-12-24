//! From the intermediate model to pandoc's AST.

use crate::fields::Field;
use crate::inlines::{content_mut, join};
use crate::lists::{definition_lists, lists, marks, Item};
use crate::model::*;
use crate::numbering::{Counters, ItemLevel};
use crate::styles::VertAlign;
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::util::{auto_identifier, blocks_to_inlines, gfm_identifier};
use panoxide_core::{ext, Env, Error, ReaderOptions, Result, TrackChanges};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Converter<'a> {
    opts: &'a ReaderOptions,
    env: &'a mut Env,
    /// Width of the text area in twips.
    text_width: i64,
    /// The identifiers in `anchors`, which new ones must differ from.
    ids: UsedIdentifiers,
    /// How many bookmarks have each of them.
    id_counts: HashMap<String, usize>,
    /// Identifier each bookmark ended up with.
    pub anchors: HashMap<String, String>,
    /// Name of the bookmark just passed, if no text followed it.
    last_anchor: Option<String>,
    /// Number of links and fields around the current inlines.
    link_depth: usize,
    /// Whether a heading is being converted. Bookmarks in it keep their names
    /// until it is clear which of them refer to the heading itself.
    in_heading: bool,
    counters: Counters,
    /// List items in notes keep pandoc's internal marks in the title block.
    in_metadata: bool,
    drop_cap: Vec<Inline>,
    /// Text of paragraphs whose end was deleted; it joins the next paragraph.
    pending: Vec<Inline>,
    /// Metadata of cited references by id.
    pub references: BTreeMap<String, MetaValue>,
}

fn class_name(style: &str) -> String {
    style.replace(' ', "-")
}

fn is_named(name: &Option<String>, expected: &str) -> bool {
    name.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(expected))
}

pub fn attr(classes: &[&str], pairs: Vec<(&str, &str)>) -> Attr {
    let pairs = pairs.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Attr(String::new(), classes.iter().map(|c| c.to_string()).collect(), pairs)
}

fn change_span(class: &str, c: &Change, content: Vec<Inline>) -> Inline {
    let mut pairs = vec![("author", c.author.as_str())];
    pairs.extend(c.date.as_deref().map(|d| ("date", d)));
    Inline::Span(attr(&[class], pairs), content)
}

fn custom_style(name: &str) -> Attr {
    attr(&[], vec![("custom-style", name)])
}

/// Appends a block, joining block quotes and code blocks with a preceding one.
fn push_block(out: &mut Vec<Block>, new: Block) {
    match (out.last_mut(), new) {
        (Some(Block::BlockQuote(a)), Block::BlockQuote(b)) => a.extend(b),
        (Some(Block::CodeBlock(x, a)), Block::CodeBlock(y, b)) if *x == y => {
            a.push('\n');
            a.push_str(&b);
        }
        (_, new) => out.push(new),
    }
}

fn join_blocks(out: &mut Vec<Block>, new: Vec<Block>, separate: bool) {
    let mut new = new.into_iter();
    if separate {
        out.extend(new.next());
    }
    new.for_each(|b| push_block(out, b));
}

impl<'a> Converter<'a> {
    pub fn new(opts: &'a ReaderOptions, env: &'a mut Env, text_width: i64) -> Self {
        Converter {
            opts,
            env,
            text_width,
            ids: UsedIdentifiers::new(),
            id_counts: HashMap::new(),
            anchors: HashMap::new(),
            last_anchor: None,
            link_depth: 0,
            in_heading: false,
            counters: Counters::default(),
            in_metadata: false,
            drop_cap: Vec::new(),
            pending: Vec::new(),
            references: BTreeMap::new(),
        }
    }

    fn styles(&self) -> bool {
        self.opts.has(ext::STYLES)
    }

    // ------------------------------------------------------------ metadata

    /// Takes the metadata from the title block at the start of the document.
    pub fn metadata(&mut self, body: Vec<Body>) -> Result<(Meta, Vec<Body>)> {
        const FIELDS: [&str; 5] = ["title", "subtitle", "author", "date", "abstract"];
        let mut meta = Meta::new();
        let mut it = body.into_iter().peekable();
        while let Some(Body::Par(p)) = it.peek() {
            if p.style.list != ListRole::None {
                break;
            }
            let field = FIELDS.iter().find(|f| is_named(&p.style.name, f));
            if field.is_none() && (p.style.heading.is_some() || !is_blank(&p.parts)) {
                break;
            }
            let Some(Body::Par(p)) = it.next() else { break };
            let Some(&field) = field else { continue };
            self.in_metadata = true;
            let new = MetaValue::MetaInlines(self.inlines(p.parts)?);
            self.in_metadata = false;
            let new = match (field, meta.remove(field)) {
                ("title" | "subtitle", _) | (_, None) => new,
                (_, Some(old)) => combine_meta(field, old, new),
            };
            meta.insert(field.to_string(), new);
        }
        Ok((meta, it.collect()))
    }

    // ------------------------------------------------------------ blocks

    /// Blocks with lists and definition lists put together.
    pub fn blocks(&mut self, body: Vec<Body>) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        let mut items: Vec<Item> = Vec::new();
        // Numbered paragraphs do not merge with their neighbours.
        let mut separate = false;
        for b in body {
            let mut blocks = Vec::new();
            match b {
                Body::Par(p) if p.style.heading.is_none() && p.style.list != ListRole::None => {
                    let item = self.paragraph(p, &mut blocks)?;
                    let ends_list = item.is_none() && matches!(blocks.last(), Some(Block::HorizontalRule));
                    let rule = if ends_list { blocks.pop() } else { None };
                    match (item, items.last_mut()) {
                        (Some((level, number)), _) => items.push(Item::new(level, number, blocks)),
                        (_, Some(last)) => last.append(blocks),
                        (_, None) => {
                            separate |= !blocks.is_empty();
                            out.append(&mut blocks);
                        }
                    }
                    if let Some(rule) = rule {
                        out.extend(lists(std::mem::take(&mut items)));
                        out.push(rule);
                    }
                    continue;
                }
                b => self.block(b, &mut blocks)?,
            }
            if !blocks.is_empty() {
                out.extend(lists(std::mem::take(&mut items)));
                join_blocks(&mut out, blocks, std::mem::take(&mut separate));
            }
        }
        out.extend(lists(items));
        Ok(definition_lists(out))
    }

    /// Blocks of notes and captions, where list items are plain paragraphs.
    fn flat_blocks(&mut self, body: Vec<Body>) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        let mut separate = false;
        for b in body {
            let numbered = matches!(&b, Body::Par(p) if p.style.list != ListRole::None);
            let mut blocks = Vec::new();
            match b {
                Body::Par(p) => {
                    let item = self.paragraph(p, &mut blocks)?;
                    if let Some((level, number)) = item.filter(|_| self.in_metadata) {
                        blocks = vec![Block::Div(marks(&level, number), blocks)];
                    }
                }
                b => self.block(b, &mut blocks)?,
            }
            join_blocks(&mut out, blocks, separate || numbered);
            separate = numbered;
        }
        Ok(out)
    }

    fn block(&mut self, b: Body, out: &mut Vec<Block>) -> Result<()> {
        match b {
            Body::Par(p) => {
                self.paragraph(p, out)?;
            }
            Body::Rule => out.push(Block::HorizontalRule),
            Body::Table(t) => {
                let caption = match text(&t.title) {
                    t if t.is_empty() => Caption::default(),
                    t => Caption(Some(t.clone()), vec![Block::Plain(t)]),
                };
                let table = self.table(t, caption)?;
                out.push(table);
            }
            Body::Captioned(target, caption) => match *target {
                Body::Table(t) => {
                    let mut table = self.table(t, Caption::default())?;
                    let mut blocks = Vec::new();
                    self.paragraph(caption, &mut blocks)?;
                    if let Block::Table(_, c, ..) = &mut table {
                        c.1 = blocks;
                    }
                    out.push(table);
                }
                target => {
                    let mut figure = Vec::new();
                    self.block(target, &mut figure)?;
                    let mut blocks = Vec::new();
                    self.paragraph(caption, &mut blocks)?;
                    match figure_image(figure) {
                        Some((attr, image)) => {
                            out.push(Block::Figure(attr, Caption(None, blocks), vec![Block::Plain(vec![image])]))
                        }
                        None => out.append(&mut blocks),
                    }
                }
            },
        }
        Ok(())
    }

    /// Converts a paragraph; for list items also returns their level and number.
    fn paragraph(&mut self, p: Par, out: &mut Vec<Block>) -> Result<Option<(ItemLevel, i64)>> {
        let mut style = p.style;
        let item = match std::mem::take(&mut style.list) {
            ListRole::Item(level) => {
                let number = self.counters.next(&level);
                Some((level, number))
            }
            ListRole::Continuation(num) if style.heading.is_some() => {
                self.counters.count_heading(&num);
                None
            }
            ListRole::None | ListRole::Continuation(_) => None,
        };
        if let Some((level, inherited)) = style.heading {
            let header = self.heading(level, style.name.filter(|_| inherited), p.parts)?;
            out.push(header);
            return Ok(item);
        }
        let block = if style.code {
            let mut code = String::new();
            code_text(&p.parts, &mut code);
            Some(Block::CodeBlock(Attr::empty(), code))
        } else {
            self.plain_paragraph(&style, p.parts)?
        };
        let quotes = usize::from(style.quote) + usize::from(style.indented);
        if block.is_none() && quotes > 0 && style.compact && !style.drop_cap && self.opts.has(ext::EMPTY_PARAGRAPHS) {
            out.push(Block::BlockQuote(Vec::new()));
        }
        if let Some(mut block) = block {
            for _ in 0..quotes {
                block = Block::BlockQuote(vec![block]);
            }
            if let Some(name) = &style.name {
                if is_named(&style.name, "definition term") || is_named(&style.name, "definition") {
                    block = Block::Div(attr(&[&class_name(name)], vec![]), vec![block]);
                } else if self.styles() && !style.compact {
                    block = Block::Div(custom_style(name), vec![block]);
                }
            }
            out.push(block);
        }
        if style.rule {
            out.push(Block::HorizontalRule);
        }
        Ok(item)
    }

    fn plain_paragraph(&mut self, style: &ParProps, parts: Vec<Part>) -> Result<Option<Block>> {
        let mut content = self.inlines(parts)?;
        trim_paragraph(&mut content);
        if !self.drop_cap.is_empty() {
            let mut before = std::mem::take(&mut self.drop_cap);
            append_inlines(&mut before, content);
            content = before;
        }
        if style.drop_cap {
            self.drop_cap = content;
            return Ok(None);
        }
        let joined_to_next = match self.opts.track_changes {
            TrackChanges::Accept => style.deleted.is_some(),
            TrackChanges::Reject => style.inserted.is_some(),
            TrackChanges::All => false,
        };
        if !self.pending.is_empty() {
            let mut before = std::mem::take(&mut self.pending);
            push_inline(&mut before, Inline::Space);
            append_inlines(&mut before, content);
            content = before;
        }
        if joined_to_next {
            self.pending = content;
            return Ok(None);
        }
        if content.is_empty() && (style.compact || !self.opts.has(ext::EMPTY_PARAGRAPHS)) {
            return Ok(None);
        }
        if self.opts.track_changes == TrackChanges::All {
            for (change, class) in [(&style.inserted, "paragraph-insertion"), (&style.deleted, "paragraph-deletion")] {
                content.extend(change.as_ref().map(|c| change_span(class, c, Vec::new())));
            }
        }
        Ok(Some(if style.compact { Block::Plain(content) } else { Block::Para(content) }))
    }

    fn heading(&mut self, level: i64, class: Option<String>, parts: Vec<Part>) -> Result<Block> {
        let outer = std::mem::replace(&mut self.in_heading, true);
        let content = self.inlines(parts);
        self.in_heading = outer;
        let mut bookmarks = Vec::new();
        let content = without_anchors(content?, &mut bookmarks);
        let ascii = self.opts.has(ext::ASCII_IDENTIFIERS);
        let base = if self.opts.has(ext::GFM_AUTO_IDENTIFIERS) {
            gfm_identifier(&content, ascii)
        } else {
            auto_identifier(&content, ascii)
        };
        let id = self.ids.unique(&base);
        bookmarks.push(id.clone());
        bookmarks.into_iter().for_each(|b| self.set_anchor(b, id.clone()));
        let classes = class.iter().map(|c| class_name(c)).collect();
        Ok(Block::Header(level, Attr(id, classes, Vec::new()), content))
    }

    fn table(&mut self, t: TableSource, caption: Caption) -> Result<Block> {
        let head = self.rows(t.head)?;
        let body = self.rows(t.body)?;
        let mut specs = vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); t.columns];
        let (align, count) = t.first_columns;
        specs.iter_mut().take(count).for_each(|s| s.0 = align);
        for (s, w) in specs.iter_mut().zip(self.column_widths(&t.grid)) {
            s.1 = w;
        }
        let table_attr = match &t.style {
            Some(s) if self.styles() => custom_style(s),
            _ => Attr::empty(),
        };
        let mut table = panoxide_core::builder::table(
            table_attr,
            caption,
            specs,
            TableHead(Attr::empty(), head),
            vec![TableBody(Attr::empty(), 0, Vec::new(), body)],
            TableFoot(Attr::empty(), Vec::new()),
        );
        if let Block::Table(_, _, _, head, bodies, _) = &mut table {
            let mut rows: Vec<&mut Row> = head.1.iter_mut().chain(bodies.iter_mut().flat_map(|b| &mut b.3)).collect();
            if rows.iter().flat_map(|r| &r.1).all(|c| is_simple(&c.4)) {
                for b in rows.iter_mut().flat_map(|r| &mut r.1).flat_map(|c| &mut c.4) {
                    if let Block::Para(v) = b {
                        *b = Block::Plain(std::mem::take(v));
                    }
                }
            }
        }
        Ok(table)
    }

    fn rows(&mut self, rows: Vec<Vec<CellSource>>) -> Result<Vec<Row>> {
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut cells = Vec::with_capacity(r.len());
            for c in r {
                let align = c.align();
                cells.push(Cell(Attr::empty(), align, c.row_span, c.col_span, self.blocks(c.body)?));
            }
            out.push(Row(Attr::empty(), cells));
        }
        Ok(out)
    }

    /// Column widths as fractions of the text width, less the cell margins.
    fn column_widths(&self, grid: &[Option<i64>]) -> Vec<ColWidth> {
        let total = self.text_width as f64 - 10.0 * (grid.len() as f64 - 1.0);
        let widths: Vec<f64> = grid.iter().flatten().map(|&w| w as f64 / total).collect();
        let sum: f64 = widths.iter().sum();
        let scale = |w: f64| if sum > 1.0 { w / sum } else { w };
        widths
            .iter()
            .map(|&w| if w == 0.0 { ColWidth::ColWidthDefault } else { ColWidth::ColWidth(scale(w)) })
            .collect()
    }

    // ------------------------------------------------------------ inlines

    fn inlines(&mut self, parts: Vec<Part>) -> Result<Vec<Inline>> {
        let mut out = Vec::with_capacity(parts.len());
        for p in parts {
            self.part(p, &mut out)?;
        }
        Ok(join(out))
    }

    /// Content of a link or field, where adjacent bookmarks stay separate.
    fn linked(&mut self, parts: Vec<Part>) -> Result<Vec<Inline>> {
        self.link_depth += 1;
        let content = self.inlines(parts);
        self.link_depth -= 1;
        content
    }

    fn part(&mut self, p: Part, out: &mut Vec<Vec<Inline>>) -> Result<()> {
        let before = out.len();
        self.visible_part(p, out)?;
        if out.len() == before {
            out.push(Vec::new());
        }
        Ok(())
    }

    fn visible_part(&mut self, p: Part, out: &mut Vec<Vec<Inline>>) -> Result<()> {
        if let Part::Bookmark(name) = p {
            if self.in_heading {
                out.push(vec![anchor(&name)]);
                return Ok(());
            }
            let id = match &self.last_anchor {
                // Not its identifier, which may differ.
                Some(last) => last.clone(),
                None => {
                    let id = self.ids.unique(&name);
                    out.push(vec![anchor(&id)]);
                    if self.link_depth == 0 {
                        self.last_anchor = Some(name.clone());
                    }
                    id
                }
            };
            self.set_anchor(name, id);
            return Ok(());
        }
        let changes = self.opts.track_changes;
        if let Part::Link { url, tooltip, parts } = p {
            let content = self.linked(parts)?;
            out.push(vec![Inline::Link(Attr::empty(), content, Target(url, tooltip))]);
            self.end_anchor();
            return Ok(());
        }
        match p {
            Part::Run(style, pieces) => out.push(run(style, pieces, self.styles())),
            Part::Inserted(c, parts) => match changes {
                TrackChanges::Accept => out.push(self.inlines(parts)?),
                TrackChanges::Reject => {}
                TrackChanges::All => {
                    let content = self.inlines(parts)?;
                    out.push(vec![change_span("insertion", &c, content)]);
                }
            },
            Part::Deleted(c, parts) => match changes {
                TrackChanges::Accept => {}
                TrackChanges::Reject => out.push(self.inlines(parts)?),
                TrackChanges::All => {
                    let content = self.inlines(parts)?;
                    out.push(vec![change_span("deletion", &c, content)]);
                }
            },
            Part::CommentStart { id, author, date, body } if changes == TrackChanges::All => {
                let blocks = self.flat_blocks(body)?;
                if !blocks.iter().all(is_paragraph) {
                    self.env.warn(format!("Docx parser warning: Docx comment {id} will not retain formatting"));
                }
                let mut pairs = vec![("comment-id", id.as_str()), ("author", author.as_str())];
                pairs.extend(date.as_deref().map(|d| ("date", d)));
                let content = blocks_to_inlines(&blocks, &[Inline::LineBreak]);
                out.push(vec![Inline::Span(attr(&["comment-start"], pairs), content)]);
            }
            Part::CommentEnd(id) if changes == TrackChanges::All => {
                out.push(vec![Inline::Span(attr(&["comment-end"], vec![("comment-id", &id)]), Vec::new())]);
            }
            Part::Image { path, title, alt, size } => {
                let pairs = size.map(|(w, h)| vec![("width".into(), inches(w)), ("height".into(), inches(h))]);
                let attr = Attr(String::new(), Vec::new(), pairs.unwrap_or_default());
                out.push(vec![Inline::Image(attr, text(&alt), Target(path, title))]);
            }
            Part::Math { display, omml } => {
                let tex =
                    panoxide_math::omml_to_tex(&omml).map_err(|e| Error::not_implemented(format!("OMML: {e}")))?;
                out.push(vec![Inline::Math(if display { MathType::DisplayMath } else { MathType::InlineMath }, tex)]);
            }
            Part::Note(body) => {
                let blocks = self.flat_blocks(body)?;
                out.push(vec![Inline::Note(blocks)]);
            }
            Part::Field(Field::IndexEntry(pairs), _) => {
                out.push(vec![Inline::Span(Attr(String::new(), vec!["indexref".into()], pairs), Vec::new())])
            }
            Part::Field(field, parts) => {
                let content = self.linked(parts)?;
                match field {
                    Field::Link(url) => {
                        out.push(vec![Inline::Link(Attr::empty(), content, Target(url, String::new()))])
                    }
                    Field::Citation(c) => {
                        // Of references with the same id in one field, the first counts.
                        self.references.extend(c.references.into_iter().rev());
                        out.push(vec![Inline::Cite(c.cited, content)]);
                    }
                    Field::Bibliography => {}
                    Field::IndexEntry(_) | Field::Other => out.push(content),
                }
            }
            // Handled above.
            Part::Nothing | Part::CommentStart { .. } | Part::CommentEnd(_) | Part::Bookmark(_) | Part::Link { .. } => {
            }
        }
        self.end_anchor();
        Ok(())
    }

    /// Records the identifier of a bookmark. When its name was used before,
    /// the identifier it had becomes available again.
    fn set_anchor(&mut self, name: String, id: String) {
        *self.id_counts.entry(id.clone()).or_default() += 1;
        self.ids.insert(id.clone());
        let Some(old) = self.anchors.insert(name, id) else { return };
        if let Some(n) = self.id_counts.get_mut(&old) {
            *n -= 1;
            if *n == 0 {
                self.id_counts.remove(&old);
                self.ids.remove(&old);
            }
        }
    }

    /// Text inside of links and fields does not separate bookmarks.
    fn end_anchor(&mut self) {
        if self.link_depth == 0 {
            self.last_anchor = None;
        }
    }
}

fn anchor(id: &str) -> Inline {
    Inline::Span(Attr(id.to_string(), vec!["anchor".into()], Vec::new()), Vec::new())
}

/// Repeated title block fields: authors form a list, the others paragraphs.
fn combine_meta(field: &str, old: MetaValue, new: MetaValue) -> MetaValue {
    if field == "author" {
        return match old {
            MetaValue::MetaList(mut l) => {
                l.push(new);
                MetaValue::MetaList(l)
            }
            old => MetaValue::MetaList(vec![old, new]),
        };
    }
    let mut blocks = match old {
        MetaValue::MetaBlocks(b) => b,
        MetaValue::MetaInlines(i) => vec![Block::Para(i)],
        _ => Vec::new(),
    };
    if let MetaValue::MetaInlines(i) = new {
        blocks.push(Block::Para(i));
    }
    MetaValue::MetaBlocks(blocks)
}

/// Whether the parts are nothing but white space.
fn is_blank(parts: &[Part]) -> bool {
    parts.iter().all(|p| match p {
        Part::Run(_, pieces) => pieces.iter().all(|p| match p {
            Piece::Text(t) => t.bytes().all(|b| b.is_ascii_whitespace()),
            Piece::Tab | Piece::Break => true,
        }),
        _ => false,
    })
}

/// The content of a paragraph without white space and line breaks around it.
fn trimmed(v: &[Inline]) -> &[Inline] {
    let is_text = |i: &Inline| !matches!(i, Inline::Space | Inline::SoftBreak | Inline::LineBreak);
    let start = v.iter().position(is_text).unwrap_or(v.len());
    let end = v.iter().rposition(is_text).map_or(start, |i| i + 1);
    &v[start..end]
}

fn trim_paragraph(v: &mut Vec<Inline>) {
    let start = trimmed(v).as_ptr_range().start;
    let len = trimmed(v).len();
    let lead = v.iter().take_while(|i| !std::ptr::eq(*i, start)).count();
    v.truncate(lead + len);
    v.drain(..lead);
}

/// Text of a source code paragraph.
fn code_text(parts: &[Part], out: &mut String) {
    for p in parts {
        match p {
            Part::Run(_, pieces) => pieces_text(pieces, out),
            Part::Link { parts, .. } => code_text(parts, out),
            _ => {}
        }
    }
}

fn pieces_text(pieces: &[Piece], out: &mut String) {
    for p in pieces {
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Tab => out.push('\t'),
            Piece::Break => out.push('\n'),
        }
    }
}

fn run(style: RunStyle, pieces: Vec<Piece>, styles: bool) -> Vec<Inline> {
    let shift = |content: Vec<Inline>| match style.vert_align {
        Some(VertAlign::Super) => vec![Inline::Superscript(content)],
        Some(VertAlign::Sub) => vec![Inline::Subscript(content)],
        _ => content,
    };
    if style.verbatim {
        let mut code = String::new();
        pieces_text(&pieces, &mut code);
        return shift(vec![Inline::Code(Attr::empty(), code)]);
    }
    let mut v = Vec::new();
    for p in pieces {
        match p {
            Piece::Text(t) => append_inlines(&mut v, text(&t)),
            Piece::Tab => push_inline(&mut v, Inline::Space),
            Piece::Break => push_inline(&mut v, Inline::LineBreak),
        }
    }
    if style.underline {
        v = vec![Inline::Underline(v)];
    }
    v = shift(v);
    if let Some(dir) = style.dir {
        v = vec![Inline::Span(attr(&[], vec![("dir", dir)]), v)];
    }
    if style.strike {
        v = vec![Inline::Strikeout(v)];
    }
    if style.small_caps {
        v = vec![Inline::SmallCaps(v)];
    }
    if style.highlight {
        v = vec![Inline::Span(attr(&["mark"], vec![]), v)];
    }
    if style.bold {
        v = vec![Inline::Strong(v)];
    }
    if style.italic {
        v = vec![Inline::Emph(v)];
    }
    if let Some(name) = style.name.filter(|_| styles) {
        v = vec![Inline::Span(custom_style(&name), v)];
    }
    v
}

/// A length the way Haskell shows floating point numbers.
fn inches(x: f64) -> String {
    let plain = x == 0.0 || (0.1..1e7).contains(&x.abs());
    if plain {
        return format!("{x:?}in");
    }
    let s = format!("{x:e}");
    match s.split_once('e') {
        Some((m, e)) if !m.contains('.') => format!("{m}.0e{e}in"),
        _ => format!("{s}in"),
    }
}

/// The picture of a figure, if the blocks are one paragraph with only that.
fn figure_image(mut blocks: Vec<Block>) -> Option<(Attr, Inline)> {
    match (blocks.pop()?, blocks.is_empty()) {
        (Block::Para(mut v), true) if v.len() == 1 => {
            v.pop().filter(|i| matches!(i, Inline::Image(..))).map(|i| (Attr::empty(), i))
        }
        (Block::Div(a, inner), true) => figure_image(inner).map(|(_, i)| (a, i)),
        (Block::BlockQuote(inner), true) => figure_image(inner),
        _ => None,
    }
}

/// Whether it is a paragraph, possibly with a custom style.
fn is_paragraph(b: &Block) -> bool {
    match b {
        Block::Para(_) | Block::Plain(_) => true,
        Block::Div(_, blocks) => blocks.iter().all(is_paragraph),
        _ => false,
    }
}

/// Whether the blocks, also those of notes in them, are at most a paragraph.
fn is_simple(blocks: &[Block]) -> bool {
    fn notes(v: &[Inline]) -> bool {
        v.iter().all(|i| match i {
            Inline::Note(b) => is_simple(b),
            i => crate::inlines::content(i).is_none_or(notes),
        })
    }
    match blocks {
        [] => true,
        [Block::Para(v) | Block::Plain(v)] => notes(v),
        _ => false,
    }
}

/// Takes out the anchors that are not inside of links and the like, with the
/// names of the bookmarks.
fn without_anchors(content: Vec<Inline>, names: &mut Vec<String>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(content.len());
    for i in content {
        match i {
            Inline::Span(a, content) if a.1 == ["anchor"] => {
                names.push(a.0);
                out.extend(without_anchors(content, names));
            }
            i => out.push(i),
        }
    }
    out
}

/// Replaces anchor spans for which `remove` is true by their content.
fn remove_anchors(v: &mut Vec<Inline>, remove: &impl Fn(&str) -> bool) {
    let mut any = false;
    for i in v.iter_mut() {
        any |= matches!(i, Inline::Span(a, _) if a.1 == ["anchor"] && remove(&a.0));
        if let Some(content) = content_mut(i) {
            remove_anchors(content, remove);
        }
    }
    if any {
        let mut out = Vec::with_capacity(v.len());
        for i in std::mem::take(v) {
            match i {
                Inline::Span(a, content) if a.1 == ["anchor"] && remove(&a.0) => out.extend(content),
                i => out.push(i),
            }
        }
        *v = out;
    }
}

/// Points links to where bookmarks ended up and drops bookmarks nobody links to.
pub fn resolve_anchors(blocks: &mut Vec<Block>, anchors: &HashMap<String, String>) {
    use panoxide_core::walk::{walk_inline, Visitor};
    struct Links<'a> {
        anchors: &'a HashMap<String, String>,
        used: HashSet<String>,
    }
    impl Visitor for Links<'_> {
        fn inline(&mut self, i: &mut Inline) {
            let Inline::Link(_, _, Target(url, _)) = i else { return };
            if let Some(id) = url.strip_prefix('#') {
                if let Some(new) = self.anchors.get(id) {
                    *url = format!("#{new}");
                }
                self.used.insert(url[1..].to_string());
            }
        }
    }
    struct Unused(HashSet<String>);
    impl Visitor for Unused {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            remove_anchors(v, &|id| !self.0.contains(id));
            for i in v {
                walk_inline(self, i);
            }
        }
    }
    let mut links = Links { anchors, used: HashSet::new() };
    links.blocks(blocks);
    Unused(links.used).blocks(blocks);
}
