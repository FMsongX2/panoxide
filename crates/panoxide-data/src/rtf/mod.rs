//! RTF reader.

mod blocks;
mod charset;
mod lexer;
mod tables;

use blocks::{Lists, Segment, SegmentKind};
use charset::Charset;
use lexer::Tok;
use panoxide_core::ast::*;
use panoxide_core::builder::{simple_cell, table, trim_inlines};
use panoxide_core::media::mime_type_for;
use panoxide_core::sha1::sha1_hex;
use panoxide_core::xml::expand_tabs;
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use panoxide_native::value::show_double;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use tables::{ListTables, Style};

/// Groups may nest this deep; anything deeper is not a real document.
const MAX_DEPTH: usize = 2000;

pub fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let src = expand_tabs(&text, opts);
    let toks = lexer::tokenize(&src, env)?;
    let mut r = Reader {
        env,
        toks: &toks,
        fonts: HashMap::new(),
        styles: HashMap::new(),
        list_tables: ListTables::default(),
        charset: Charset::Ansi,
        props: Props::default(),
        segments: Vec::new(),
        high_surrogate: None,
        skip: 0,
        new_item: false,
        numbered: false,
        lists: Lists::default(),
        tables: Vec::new(),
        out: VecDeque::new(),
        meta: Meta::new(),
        depth: 0,
    };
    r.run(0, toks.len())?;
    r.flush();
    let end = r.close_all();
    r.out.extend(end);
    Ok(Pandoc::new(r.meta, r.out.into()))
}

/// Formatting state, saved and restored around groups.
#[derive(Debug, Clone, PartialEq)]
struct Props {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    superscript: bool,
    subscript: bool,
    small_caps: bool,
    caps: bool,
    hidden: bool,
    /// The font is a fixed-width one.
    code: bool,
    link: Option<Rc<str>>,
    anchor: Option<Rc<str>>,
    outline: Option<i64>,
    list: Option<i64>,
    list_level: Option<i64>,
    in_table: bool,
    table_level: i64,
    /// Number of fallback characters after `\uN`.
    fallback: i64,
}

impl Default for Props {
    fn default() -> Self {
        Props {
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            superscript: false,
            subscript: false,
            small_caps: false,
            caps: false,
            hidden: false,
            code: false,
            link: None,
            anchor: None,
            outline: None,
            list: None,
            list_level: None,
            in_table: false,
            table_level: 0,
            fallback: 1,
        }
    }
}

/// A table under construction.
#[derive(Default)]
struct OpenTable {
    level: i64,
    rows: Vec<Vec<Vec<Block>>>,
    cells: Vec<Vec<Block>>,
    /// Content of the current cell.
    pending: Vec<Block>,
}

struct Reader<'e, 't> {
    env: &'e mut Env,
    toks: &'t [Tok<'t>],
    /// Whether each font of the font table is a fixed-width one.
    fonts: HashMap<i64, bool>,
    /// Token range of each paragraph style.
    styles: HashMap<i64, Style>,
    list_tables: ListTables,
    charset: Charset,
    props: Props,
    /// Content of the current paragraph.
    segments: Vec<Segment>,
    high_surrogate: Option<u32>,
    /// Fallback characters still to be skipped.
    skip: i64,
    /// The next paragraph starts a list item.
    new_item: bool,
    /// Set by an old-style `\pn` group until the next `\pard`: every
    /// paragraph is a list item.
    numbered: bool,
    lists: Lists,
    /// Open tables, outermost first.
    tables: Vec<OpenTable>,
    out: VecDeque<Block>,
    meta: Meta,
    depth: usize,
}

const METADATA: &[&str] = &[
    "title",
    "author",
    "subject",
    "keywords",
    "category",
    "comment",
    "doccomm",
    "hlinkbase",
    "manager",
    "company",
    "operator",
    "generator",
];

const IGNORED_GROUPS: &[&str] = &[
    "colortbl",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "revtbl",
    "themedata",
    "colorschememapping",
    "xmlnstbl",
    "filetbl",
    "latentstyles",
    "datastore",
    "pntxta",
    "pntxtb",
    "nonesttables",
    "wgrffmtfilter",
];

impl Reader<'_, '_> {
    /// Processes the tokens in `from..to`, which hold balanced groups.
    fn run(&mut self, from: usize, to: usize) -> Result<()> {
        let toks = self.toks;
        let mut i = from;
        while i < to {
            match &toks[i] {
                Tok::Open(end) => {
                    self.skip = 0;
                    self.group(i + 1, *end)?;
                    i = *end;
                }
                Tok::Close => {}
                Tok::Word(w, n) => {
                    self.skip = 0;
                    self.word(w, *n)?;
                }
                Tok::Symbol(c) => {
                    self.skip = 0;
                    match c {
                        '\n' | '\r' => self.line_break(),
                        '~' => self.text("\u{a0}"),
                        '-' => self.text("\u{ad}"),
                        '_' => self.text("\u{2011}"),
                        '\\' => self.text("\\"),
                        '{' => self.text("{"),
                        '}' => self.text("}"),
                        _ => {}
                    }
                }
                Tok::Text(t) => {
                    let mut t = &**t;
                    while self.skip > 0 {
                        let Some(c) = t.chars().next() else { break };
                        t = &t[c.len_utf8()..];
                        self.skip -= 1;
                    }
                    self.text(t);
                }
                Tok::Hex(b) => {
                    if self.skip > 0 {
                        self.skip -= 1;
                        self.segments
                            .push(Segment { props: self.props.clone(), kind: SegmentKind::Text(String::new()) });
                    } else {
                        let c = self.charset.decode(*b);
                        self.text(c.encode_utf8(&mut [0; 4]));
                    }
                }
                Tok::Bin(_) => self.skip = 0,
            }
            i += 1;
        }
        Ok(())
    }

    /// Like [`Self::run`], restoring the formatting state afterwards.
    fn scoped(&mut self, from: usize, to: usize) -> Result<()> {
        if self.depth >= MAX_DEPTH {
            return Err(Error::not_implemented("RTF groups nested this deeply"));
        }
        self.depth += 1;
        let saved = self.props.clone();
        self.run(from, to)?;
        self.props = saved;
        self.depth -= 1;
        Ok(())
    }

    /// Processes the contents of a group, `toks[from..to]`.
    fn group(&mut self, from: usize, to: usize) -> Result<()> {
        let toks = self.toks;
        let starred = toks[from] == Tok::Symbol('*');
        let first = from + starred as usize;
        let Tok::Word(word, _) = toks[first] else {
            return if starred { Ok(()) } else { self.scoped(from, to) };
        };
        let rest = first + 1;
        match word {
            "fonttbl" => {
                self.fonts.clear();
                tables::read_fonts(toks, rest, to, &mut self.fonts);
            }
            "stylesheet" => self.styles = tables::read_styles(toks, rest, to),
            "listtable" => self.list_tables.read_lists(toks, rest, to),
            "listoverridetable" => self.list_tables.read_overrides(toks, rest, to),
            "bkmkstart" => {
                if let Tok::Text(t) = &toks[rest] {
                    self.props.anchor = Some(t.trim().into());
                }
            }
            "bkmkend" => self.props.anchor = None,
            "info" => {
                let segments = std::mem::take(&mut self.segments);
                let out = std::mem::take(&mut self.out);
                let lists = std::mem::take(&mut self.lists);
                self.scoped(rest, to)?;
                self.tables.clear();
                self.lists = lists;
                self.new_item = false;
                self.segments = segments;
                self.out = out;
            }
            w if METADATA.contains(&w) => {
                let out = std::mem::take(&mut self.out);
                self.scoped(rest, to)?;
                self.out = out;
                let segments = std::mem::take(&mut self.segments);
                let mut inlines = self.inlines(segments);
                trim_inlines(&mut inlines);
                self.meta.insert(w.to_string(), MetaValue::MetaInlines(inlines));
            }
            "shppict" | "shpinst" => self.scoped(rest, to)?,
            "pn" if starred => {
                self.list_tables.read_legacy(toks, rest, to);
                self.numbered = true;
            }
            "nesttableprops" if starred => {
                if toks[rest..to].iter().any(|t| matches!(t, Tok::Word("nestrow", _))) {
                    self.end_row(self.nested_level());
                }
            }
            w if IGNORED_GROUPS.contains(&w) => {}
            _ if starred => self.hidden(first, to)?,
            "listtext" | "pntext" => {
                self.flush();
                self.new_item = true;
            }
            "footnote" => {
                let segments = std::mem::take(&mut self.segments);
                let out = std::mem::take(&mut self.out);
                let lists = std::mem::take(&mut self.lists);
                self.scoped(rest, to)?;
                self.flush();
                let end = self.close_all();
                self.out.extend(end);
                self.lists = lists;
                let note = std::mem::replace(&mut self.out, out);
                self.segments = segments;
                self.push(SegmentKind::Note(note.into()));
            }
            "field" => self.field(rest, to)?,
            "pict" => self.picture(rest, to),
            "sp" => {
                if let Some((name, value)) = shape_property(toks, rest, to) {
                    if name == "pib" {
                        self.scoped(value.0, value.1)?;
                    }
                } else {
                    self.scoped(rest, to)?;
                }
            }
            _ => self.scoped(from, to)?,
        }
        Ok(())
    }
    /// `{\field{\\*\\fldinst ...}{\\fldrslt ...}}`; anything else is dropped.
    fn field(&mut self, from: usize, to: usize) -> Result<()> {
        let toks = self.toks;
        let mut i = from;
        while matches!(toks[i], Tok::Word("fldedit" | "flddirty" | "fldlock" | "fldpriv", _)) {
            i += 1;
        }
        let Tok::Open(inst_end) = toks[i] else { return Ok(()) };
        if toks[i + 1] != Tok::Symbol('*') || !matches!(toks[i + 2], Tok::Word("fldinst", _)) {
            return Ok(());
        }
        let instruction = match toks[i + 3] {
            Tok::Text(_) => &toks[i + 3..i + 4],
            Tok::Open(end) => &toks[i + 4..end],
            _ => return Ok(()),
        };
        let Tok::Open(result_end) = toks[inst_end + 1] else { return Ok(()) };
        if !matches!(toks[inst_end + 2], Tok::Word("fldrslt", _)) || result_end + 1 != to {
            return Ok(());
        }
        let saved = self.props.link.clone();
        if let Some(url) = hyperlink(instruction) {
            self.props.link = Some(url.into());
        }
        self.scoped(inst_end + 3, result_end)?;
        self.props.link = saved;
        Ok(())
    }

    /// Processes a destination that is not shown. Its text and paragraphs are
    /// dropped, but styles, tables, metadata, pictures and the like stay.
    fn hidden(&mut self, from: usize, to: usize) -> Result<()> {
        let segments = self.segments.clone();
        let out = std::mem::take(&mut self.out);
        self.group(from, to)?;
        self.segments = segments;
        self.out = out;
        Ok(())
    }

    fn picture(&mut self, from: usize, to: usize) {
        let toks = self.toks;
        let (mut ext, mut width, mut height) = (None, None, None);
        let (mut text, mut bin) = ("", None);
        let mut i = from;
        while i < to {
            match &toks[i] {
                Tok::Open(end) => i = *end,
                Tok::Text(t) => text = t,
                Tok::Bin(b) => bin = Some(*b),
                Tok::Word("pngblip", _) => ext = Some("png"),
                Tok::Word("jpegblip", _) => ext = Some("jpg"),
                Tok::Word("emfblip", _) => ext = Some("emf"),
                Tok::Word("picwgoal", n) => width = *n,
                Tok::Word("pichgoal", n) => height = *n,
                _ => {}
            }
            i += 1;
        }
        let Some(ext) = ext else { return };
        let data: Vec<u8> = match bin {
            Some(b) => b.chars().map(|c| c as u8).collect(),
            None => decode_hex(text),
        };
        let name = format!("{}.{ext}", sha1_hex(&data));
        self.env.media.insert(name.clone(), mime_type_for(&name).unwrap_or_default(), data);
        let mut attr = Attr::empty();
        for (key, twips) in [("width", width), ("height", height)] {
            if let Some(n) = twips {
                attr.2.push((key.into(), format!("{}in", show_double(n as f64 / 1440.0))));
            }
        }
        let text = if self.props.caps { "IMAGE" } else { "image" };
        self.push(SegmentKind::Image(attr, text, name));
    }

    fn word(&mut self, word: &str, param: Option<i64>) -> Result<()> {
        let on = param != Some(0);
        match word {
            "par" => self.flush(),
            "line" => self.line_break(),
            "tab" => self.text("\t"),
            "emdash" => self.text("\u{2014}"),
            "endash" => self.text("\u{2013}"),
            "emspace" => self.text("\u{2003}"),
            "enspace" => self.text("\u{2002}"),
            "bullet" => self.text("\u{2022}"),
            "lquote" => self.text("\u{2018}"),
            "rquote" => self.text("\u{2019}"),
            "ldblquote" => self.text("\u{201c}"),
            "rdblquote" => self.text("\u{201d}"),
            "u" => {
                if let Some(n) = param {
                    self.unicode(n);
                }
            }
            "uc" => self.props.fallback = param.unwrap_or(1),
            "ansi" => self.charset = Charset::Ansi,
            "mac" => self.charset = Charset::Mac,
            "pc" => self.charset = Charset::Pc,
            "pca" => self.charset = Charset::Pca,
            "ansicpg" => {
                if let Some(n) = param.filter(|n| *n != 1252) {
                    self.env.warn(format!("Unsupported code page {n}. Text will likely be garbled."));
                }
            }
            "pard" => {
                self.flush();
                self.numbered = false;
                self.props = Props::default();
                self.apply_style(0)?;
            }
            "s" => {
                if let Some(n) = param {
                    self.apply_style(n)?;
                }
            }
            "intbl" => {
                // Lists still open here end up at the start of the document.
                for b in self.lists.close(0).into_iter().rev() {
                    self.out.push_front(b);
                }
                self.flush();
                self.props.in_table = true;
            }
            "itap" => {
                self.flush();
                let level = param.unwrap_or(0);
                self.props.table_level = level;
                self.props.in_table &= level > 0;
                let blocks = self.close_tables(level.max(0));
                self.out.extend(blocks);
            }
            "cell" => self.end_cell(1),
            "nestcell" => self.end_cell(self.nested_level()),
            "row" => self.end_row(1),
            "trowd" => self.end_row(1),
            "nestrow" => self.end_row(self.nested_level()),
            _ => self.property(word, param, on),
        }
        Ok(())
    }

    /// Control words that only change the formatting state.
    fn property(&mut self, word: &str, param: Option<i64>, on: bool) {
        let p = &mut self.props;
        match word {
            "plain" => {
                *p = Props {
                    link: p.link.take(),
                    anchor: p.anchor.take(),
                    outline: p.outline,
                    list: p.list,
                    list_level: p.list_level,
                    in_table: p.in_table,
                    table_level: p.table_level,
                    fallback: p.fallback,
                    ..Props::default()
                }
            }
            "b" => p.bold = on,
            "i" => p.italic = on,
            "ul" | "uld" | "ulw" | "uldb" | "ulth" | "ulwave" | "uldash" => p.underline = on,
            "ulnone" => p.underline = false,
            "strike" | "striked" | "deleted" => p.strike = on,
            "super" => p.superscript = on,
            "sub" => p.subscript = on,
            "up" => p.superscript = on,
            "nosupersub" => (p.superscript, p.subscript) = (!on, !on),
            "scaps" => p.small_caps = on,
            "caps" => p.caps = on,
            "v" => p.hidden = on,
            "f" => {
                if let Some(n) = param {
                    p.code = self.fonts.get(&n) == Some(&true);
                }
            }
            "outlinelevel" => p.outline = param,
            "ls" => p.list = param,
            "ilvl" => p.list_level = param,
            _ => {}
        }
    }

    /// Replays the contents of a style and of the styles it is based on.
    fn apply_style(&mut self, number: i64) -> Result<()> {
        let mut chain: Vec<Style> = Vec::new();
        let mut next = Some(number);
        while let Some(style) = next.and_then(|n| self.styles.get(&n)) {
            if chain.iter().any(|s| s.start == style.start) {
                return Err(Error::not_implemented("RTF styles that are based on each other"));
            }
            chain.push(*style);
            next = style.based_on;
        }
        // Styles do not apply other styles while they are replayed.
        let styles = std::mem::take(&mut self.styles);
        for s in chain.into_iter().rev() {
            self.run(s.start, s.end)?;
        }
        self.styles = styles;
        Ok(())
    }

    fn unicode(&mut self, n: i64) {
        let code = n.rem_euclid(0x10000) as u32;
        match code {
            0xD800..=0xDBFF => self.high_surrogate = Some(code),
            0xDC00..=0xDFFF => {
                if let Some(high) = self.high_surrogate.take() {
                    let c = char::from_u32(0x10000 + ((high - 0xD800) << 10) + (code - 0xDC00));
                    self.text(c.unwrap_or('\u{fffd}').encode_utf8(&mut [0; 4]));
                }
            }
            _ => {
                let c = char::from_u32(code).unwrap_or('\u{fffd}');
                self.text(c.encode_utf8(&mut [0; 4]));
            }
        }
        self.skip = self.props.fallback;
    }

    fn text(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        let t = if self.props.caps { t.to_uppercase() } else { t.to_string() };
        self.push(SegmentKind::Text(t));
    }

    fn line_break(&mut self) {
        self.push(SegmentKind::Text("\n".into()));
    }

    fn push(&mut self, kind: SegmentKind) {
        self.high_surrogate = None;
        self.segments.push(Segment { props: self.props.clone(), kind });
    }

    /// Ends the current paragraph, adding its blocks to the output.
    fn flush(&mut self) {
        let blocks = self.flush_blocks();
        self.out.extend(blocks);
    }

    /// The table that `\nestcell` and `\nestrow` refer to.
    fn nested_level(&self) -> i64 {
        match self.props.table_level {
            n if n > 0 => n,
            _ if self.props.in_table => 1,
            _ => 2,
        }
    }

    fn end_cell(&mut self, level: i64) {
        // Text outside of a table that is ended by \cell is lost.
        self.flush_blocks();
        self.close_tables(level);
        let t = self.table_at(level);
        t.cells.push(std::mem::take(&mut t.pending));
    }

    fn end_row(&mut self, level: i64) {
        let t = self.table_at(level);
        t.pending.clear();
        if !t.cells.is_empty() {
            t.rows.push(std::mem::take(&mut t.cells));
        }
    }

    /// The table at `level`, opened if necessary.
    fn table_at(&mut self, level: i64) -> &mut OpenTable {
        let i = self.tables.partition_point(|t| t.level < level);
        if self.tables.get(i).is_none_or(|t| t.level != level) {
            self.tables.insert(i, OpenTable { level, ..OpenTable::default() });
        }
        &mut self.tables[i]
    }

    /// Closes the tables nested deeper than `level`. Each becomes content of
    /// the table around it; the result is what remains for the document.
    fn close_tables(&mut self, level: i64) -> Vec<Block> {
        while self.tables.last().is_some_and(|t| t.level > level) {
            let Some(block) = self.tables.pop().and_then(OpenTable::finish) else { continue };
            let parent = self.tables.last().map_or(0, |t| t.level).max(level);
            if parent == 0 {
                return vec![block];
            }
            self.table_at(parent).pending.push(block);
        }
        Vec::new()
    }

    /// Closes all tables and lists.
    fn close_all(&mut self) -> Vec<Block> {
        let mut blocks = self.close_tables(0);
        blocks.extend(self.lists.close(0));
        blocks
    }
}

impl OpenTable {
    fn finish(mut self) -> Option<Block> {
        if !self.cells.is_empty() {
            self.rows.push(self.cells);
        }
        let width = self.rows.iter().map(Vec::len).max()?;
        let row = |cells: Vec<Vec<Block>>| Row(Attr::empty(), cells.into_iter().map(simple_cell).collect());
        Some(table(
            Attr::empty(),
            Caption::default(),
            vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width],
            TableHead(Attr::empty(), Vec::new()),
            vec![TableBody(Attr::empty(), 0, Vec::new(), self.rows.into_iter().map(row).collect())],
            TableFoot(Attr::empty(), Vec::new()),
        ))
    }
}

/// `{\\sp{\\sn name}{\\sv value}}`: the name and the token range of the value.
fn shape_property<'t>(toks: &'t [Tok], from: usize, to: usize) -> Option<(&'t str, (usize, usize))> {
    let Tok::Open(name_end) = toks[from] else { return None };
    let (Tok::Word("sn", _), Tok::Text(name)) = (&toks[from + 1], &toks[from + 2]) else { return None };
    let Tok::Open(value_end) = toks[name_end + 1] else { return None };
    let matches = name_end == from + 3 && matches!(toks[name_end + 2], Tok::Word("sv", _)) && value_end + 1 == to;
    matches.then_some((name, (name_end + 3, value_end)))
}

/// The target of a `HYPERLINK` field instruction; `None` for other fields.
fn hyperlink(toks: &[Tok]) -> Option<String> {
    let mut depth = 0;
    let first = toks.iter().position(|t| {
        match t {
            Tok::Open(_) => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Text(t) => return depth == 0 && !t.trim().is_empty(),
            _ => {}
        }
        false
    })?;
    let mut rest = toks[first..].iter();
    let Some(Tok::Text(text)) = rest.next() else { return None };
    let url = unquote(text.trim_start().strip_prefix("HYPERLINK")?);
    if url.is_empty() && rest.next() == Some(&Tok::Symbol('\\')) {
        if let Some(Tok::Text(t)) = rest.next() {
            let target = t.strip_prefix("l ").map_or("", unquote);
            if !target.is_empty() {
                return Some(format!("#{target}"));
            }
        }
    }
    Some(url.to_string())
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"')
}

/// Decodes pairs of hexadecimal digits; anything else counts as zero.
fn decode_hex(s: &str) -> Vec<u8> {
    let digit = |c: char| c.to_digit(16).map(|d| d as u8);
    let mut chars = s.chars();
    let mut out = Vec::with_capacity(s.len() / 2);
    while let Some(a) = chars.next() {
        out.push(match (digit(a), chars.next().map(digit)) {
            (Some(a), Some(Some(b))) => a << 4 | b,
            (Some(a), None) => a,
            _ => 0,
        });
    }
    out
}
