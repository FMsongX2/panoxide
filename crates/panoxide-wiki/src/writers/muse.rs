//! Emacs Muse and Amuse markup.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::image::Dimension;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::heading_identifier;
use panoxide_core::{Env, Output, ReferenceLocation, Result, WriterOptions};
use panoxide_layout::{blankline, blanklines, cr, hang, lblock, literal, nest, nowrap, space, vcat, Doc};
use panoxide_writer::{grid_table, list_markers, SimpleTable};

/// Writes `muse`.
pub fn write_muse(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, notes: Vec::new(), note_count: 0, inside: false, ids: UsedIdentifiers::new(), one_line: false };
    let body = w.document(&doc.blocks, env)?;
    let blank = |v: &MetaValue| matches!(v, MetaValue::MetaString(s) if s.is_empty());
    let mut doc = std::borrow::Cow::Borrowed(doc);
    if doc.meta.values().any(blank) {
        for v in doc.to_mut().meta.values_mut().filter(|v| blank(v)) {
            *v = MetaValue::MetaInlines(Vec::new());
        }
    }
    let inlines = |w: &mut Writer, i: &[Inline], env: &mut Env| {
        Ok(match w.inlines(i, Start::No, env)? {
            Doc::Empty => literal("<verbatim></verbatim>"),
            d => d,
        })
    };
    standalone(&doc, opts, env, &mut w, Writer::blocks, inlines, body, true)
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    /// Notes not written yet with their numbers, and the number of all notes so far.
    notes: Vec<(usize, Vec<Block>)>,
    note_count: usize,
    /// Inside a list item, table cell or note: lists are not indented, and
    /// text that looks like a list item needs to be protected.
    inside: bool,
    /// Heading identifiers assigned so far.
    ids: UsedIdentifiers,
    /// In a heading, term or verse line, which cannot be continued.
    one_line: bool,
}

/// Where a list of inlines begins.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// In the middle of a line.
    No,
    /// At the beginning of a line.
    Line,
    /// At the beginning of a heading or a line of verse, which cannot contain line breaks.
    Heading,
}

/// Inlines after merging and simplification.
#[derive(Debug, Clone, PartialEq)]
enum Item<'a> {
    Text(String),
    Code(String),
    Raw(&'a str, String),
    Styled(Style, Vec<Item<'a>>),
    Space,
    SoftBreak,
    LineBreak,
    Quoted(QuoteType, Vec<Item<'a>>),
    Link(Vec<Item<'a>>, &'a Target),
    Image(&'a Attr, Vec<Item<'a>>, &'a Target),
    Note(&'a [Block]),
    Span(&'a Attr, Vec<Item<'a>>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Style {
    Emph,
    Strong,
    Underline,
    Strikeout,
    Superscript,
    Subscript,
}

impl<'a> Writer<'a> {
    fn document(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let body = self.blocks(bs, env)?;
        Ok(body + self.flush_notes(env)?)
    }

    /// Definitions of the notes collected so far.
    fn flush_notes(&mut self, env: &mut Env) -> Result<Doc> {
        let notes = std::mem::take(&mut self.notes);
        let mut out = Doc::Empty;
        for (n, note) in &notes {
            let marker = format!("[{n}]");
            let outer = std::mem::replace(&mut self.inside, true);
            let text = self.blocks(note, env);
            self.inside = outer;
            out += blankline() + hang(marker.len() + 1, literal(&marker) + literal(" "), text?) + blankline();
        }
        Ok(out)
    }

    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let mut out = Vec::with_capacity(bs.len());
        for (i, b) in bs.iter().enumerate() {
            if self.opts.reference_location == ReferenceLocation::EndOfSection
                && !self.inside
                && matches!(b, Block::Header(..))
            {
                out.push(self.flush_notes(env)?);
            }
            out.push(self.block(b, env)?);
            if self.opts.reference_location == ReferenceLocation::EndOfBlock && !self.inside {
                out.push(self.flush_notes(env)?);
            }
            // Two blank lines keep lists of the same kind apart.
            if bs.get(i + 1).is_some_and(|next| same_kind(b, next)) {
                out.push(blanklines(2));
            }
        }
        Ok(vcat(out))
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, Start::Line, env)?,
            Block::Para(i) => self.inlines(i, Start::Line, env)? + blankline(),
            Block::LineBlock(lines) => {
                let mut out = Vec::with_capacity(lines.len());
                for l in lines {
                    out.push(literal("> ") + nowrap(self.inlines(l, Start::Heading, env)?));
                }
                vcat(out) + blankline()
            }
            Block::CodeBlock(_, code) => {
                literal("<example>") + cr() + literal(code) + cr() + literal("</example>") + blankline()
            }
            Block::RawBlock(f, s) => {
                blankline()
                    + literal(&format!("<literal style=\"{f}\">"))
                    + cr()
                    + literal(s)
                    + cr()
                    + literal("</literal>")
                    + blankline()
            }
            Block::BlockQuote(bs) => {
                blankline() + literal("<quote>") + cr() + self.blocks(bs, env)?.chomp() + cr() + literal("</quote>") + blankline()
            }
            Block::OrderedList(ListAttributes(start, style, _), items) => {
                let style = match style {
                    ListNumberStyle::DefaultStyle | ListNumberStyle::Example => ListNumberStyle::Decimal,
                    s => *s,
                };
                let markers = list_markers(&ListAttributes(*start, style, ListNumberDelim::Period));
                self.list(items.iter().zip(markers), env)?
            }
            Block::BulletList(items) => self.list(items.iter().map(|i| (i, "-".to_string())), env)?,
            Block::DefinitionList(items) => {
                let outer = std::mem::replace(&mut self.inside, true);
                let list = self.definitions(items, env);
                self.inside = outer;
                self.indented(list?) + blankline()
            }
            Block::Header(level, Attr(id, ..), i) => {
                let text = nowrap(self.inlines(i, Start::Heading, env)?);
                let auto = heading_identifier(i, self.opts.extensions)
                    .map(|base| self.ids.unique(&base))
                    .unwrap_or_default();
                let anchor =
                    if id.is_empty() || *id == auto { Doc::Empty } else { literal(&format!("#{id}")) + cr() };
                let stars = if self.inside {
                    Doc::Empty
                } else {
                    literal(&("*".repeat((*level).max(0) as usize) + " "))
                };
                blankline() + anchor + stars + text + blankline()
            }
            Block::HorizontalRule => blankline() + literal("----") + blankline(),
            Block::Table(..) => self.table(b, env)?,
            Block::Div(_, bs) => self.blocks(bs, env)?,
            Block::Figure(_, Caption(_, caption), bs) => self.blocks(bs, env)? + cr() + self.blocks(caption, env)?,
        })
    }

    /// Indents an outermost list, as Muse requires.
    fn indented(&self, d: Doc) -> Doc {
        if self.inside {
            d
        } else {
            nest(1, d)
        }
    }

    fn list<'b>(&mut self, items: impl Iterator<Item = (&'b Vec<Block>, String)>, env: &mut Env) -> Result<Doc> {
        let outer = std::mem::replace(&mut self.inside, true);
        let mut out = Vec::new();
        for (item, marker) in items {
            let text = self.blocks(item, env)?.chomp();
            let sep = if marker == "-" { literal(" ") } else { space() };
            out.push(hang(marker.chars().count() + 1, literal(&marker) + sep, text));
        }
        self.inside = outer;
        Ok(self.indented(vcat(out)) + blankline())
    }

    fn definitions(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)], env: &mut Env) -> Result<Doc> {
        let mut out = Vec::new();
        for (term, defs) in items {
            let term = self.inlines(term, Start::Heading, env)?;
            let width = term.render(None).chars().count();
            let term = nowrap(term);
            if defs.is_empty() {
                out.push(term);
                continue;
            }
            for (i, d) in defs.iter().enumerate() {
                let label = if i == 0 { term.clone() } else { literal(&" ".repeat(width)) };
                let text = self.blocks(d, env)?.chomp();
                out.push(hang(width + 4, label + literal(" :: "), text));
            }
        }
        Ok(vcat(out))
    }

    fn table(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        let t = b.as_table().unwrap();
        let simple = SimpleTable::new(&t);
        let caption = self.inlines(
            &panoxide_core::util::blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]),
            Start::No,
            env,
        )?;
        let fits = simple.alignments.len() > 1
            && simple.widths.iter().all(|w| *w == 0.0)
            && simple.rows.iter().chain([&simple.header]).flatten().all(|c| is_line(c));
        if !fits {
            return self.grid(&t, env);
        }
        let outer = std::mem::replace(&mut self.inside, true);
        let mut rows = Vec::with_capacity(simple.rows.len() + 1);
        for r in simple.has_header().then_some(&simple.header).into_iter().chain(&simple.rows) {
            rows.push(r.iter().map(|c| self.blocks(c, env)).collect::<Result<Vec<_>>>()?);
        }
        self.inside = outer;
        let mut widths = vec![0; simple.alignments.len()];
        for r in &rows {
            for (w, c) in widths.iter_mut().zip(r) {
                *w = (*w).max(c.offset());
            }
        }
        let mut out = Vec::with_capacity(rows.len() + 1);
        for (i, r) in rows.into_iter().enumerate() {
            let sep = match (simple.has_header(), i) {
                (true, 0) => " || ",
                (true, _) => " |  ",
                (false, _) => " | ",
            };
            let mut line = Doc::Empty;
            for (j, (c, w)) in r.into_iter().zip(&widths).enumerate() {
                if j > 0 {
                    line += lblock(sep.len(), literal(sep));
                }
                line += lblock(*w, c.chomp());
            }
            out.push(line);
        }
        if !caption.is_empty() {
            out.push(literal("|+ ") + caption + literal(" +|"));
        }
        Ok(self.indented(vcat(out)) + blankline())
    }

    /// Muse has no header rows in grid tables, so they join the first body.
    fn grid(&mut self, t: &Table, env: &mut Env) -> Result<Doc> {
        let head = TableHead(t.head.0.clone(), Vec::new());
        let mut bodies = t.bodies.to_vec();
        let rows = t.head.1.iter().cloned();
        match bodies.first_mut() {
            Some(b) => {
                b.2.splice(..0, rows);
            }
            None => bodies.push(TableBody(Attr::empty(), 0, Vec::new(), rows.collect())),
        }
        let t = Table { head: &head, bodies: &bodies, ..*t };
        let outer = std::mem::replace(&mut self.inside, true);
        let grid = grid_table(self.opts, &t, true, &mut |bs| self.blocks(bs, env));
        self.inside = outer;
        grid
    }

    fn inlines(&mut self, inl: &[Inline], start: Start, env: &mut Env) -> Result<Doc> {
        let mut items = Vec::new();
        self.normalize(inl, &mut items, env);
        if items.is_empty() && start != Start::No {
            return Ok(literal("<verbatim></verbatim>"));
        }
        self.items(&items, start, false)
    }

    fn normalize<'b>(&self, inl: &'b [Inline], out: &mut Vec<Item<'b>>, env: &mut Env) {
        for i in inl {
            let sub = |x: &'b [Inline], env: &mut Env| {
                let mut v = Vec::new();
                self.normalize(x, &mut v, env);
                v
            };
            // Empty text still counts as content.
            let sub_or_blank = |x: &'b [Inline], env: &mut Env| match sub(x, env) {
                v if v.is_empty() && !x.is_empty() => vec![Item::Text(String::new())],
                v => v,
            };
            let item = match i {
                Inline::Str(s) => Item::Text(s.replace('\n', " ")),
                Inline::Code(_, s) => Item::Code(s.clone()),
                Inline::RawInline(f, s) => Item::Raw(f, s.clone()),
                Inline::Emph(x) | Inline::SmallCaps(x) => Item::Styled(Style::Emph, sub(x, env)),
                Inline::Strong(x) => Item::Styled(Style::Strong, sub(x, env)),
                Inline::Underline(x) => Item::Styled(Style::Underline, sub(x, env)),
                Inline::Strikeout(x) => Item::Styled(Style::Strikeout, sub(x, env)),
                Inline::Superscript(x) => Item::Styled(Style::Superscript, sub(x, env)),
                Inline::Subscript(x) => Item::Styled(Style::Subscript, sub(x, env)),
                Inline::Quoted(q, x) => Item::Quoted(*q, sub(x, env)),
                Inline::Cite(_, x) => {
                    self.normalize(x, out, env);
                    continue;
                }
                Inline::Space => Item::Space,
                Inline::SoftBreak => Item::SoftBreak,
                Inline::LineBreak => Item::LineBreak,
                Inline::Math(kind, tex) => {
                    // The formula's inlines do not outlive this function, so they are converted item by item.
                    for i in math_inlines(*kind, tex, env) {
                        push_item(out, owned(&i));
                    }
                    continue;
                }
                Inline::Link(_, x, t) => Item::Link(sub(x, env), t),
                Inline::Image(a, x, t) => Item::Image(a, sub_or_blank(x, env), t),
                Inline::Note(bs) => Item::Note(bs),
                Inline::Span(a, x) => Item::Span(a, sub_or_blank(x, env)),
            };
            push_item(out, item);
        }
    }

    /// `in_link`: inside a link description, which a bracket would end.
    fn items(&mut self, items: &[Item], start: Start, in_link: bool) -> Result<Doc> {
        if start == Start::Heading && !self.one_line {
            self.one_line = true;
            let out = self.items(items, start, in_link);
            self.one_line = false;
            return out;
        }
        let mut out = Doc::Empty;
        let mut line_start = start != Start::No;
        // Whether light markup would be ambiguous after what precedes.
        let mut tags = false;
        for (n, item) in items.iter().enumerate() {
            if line_start && self.needs_guard(item) {
                out += literal("<verbatim></verbatim>");
            }
            line_start = matches!(item, Item::LineBreak)
                || matches!(item, Item::SoftBreak)
                    && !self.one_line
                    && self.opts.wrap == panoxide_core::WrapOption::Preserve;
            let word_follows = matches!(items.get(n + 1), Some(Item::Text(s))
                if s.starts_with(char::is_alphanumeric) || needs_escape(s, in_link));
            let light = !tags && !word_follows;
            tags = matches!(item, Item::Text(s) if s.ends_with(char::is_alphanumeric) && !needs_escape(s, in_link));
            out += match item {
                Item::Text(s) => literal(&escape(s, in_link)),
                Item::Code(s) => {
                    if light && !s.is_empty() && !s.contains('=') && !spaced(s) {
                        literal(&format!("={s}="))
                    } else {
                        let s = s.replace("</code>", "<</code><code>/code>");
                        literal(&format!("<code>{s}</code>"))
                    }
                }
                Item::Raw(f, s) => literal(&format!("<literal style=\"{f}\">{s}</literal>")),
                Item::Styled(style, x) => {
                    let text = self.items(x, Start::No, in_link)?;
                    let plain = light && !x.is_empty() && !edge_space(x);
                    let (mark, tag) = match style {
                        Style::Emph => ("*", "em"),
                        Style::Strong => ("**", "strong"),
                        Style::Underline => ("_", ""),
                        Style::Strikeout => ("", "del"),
                        Style::Superscript => ("", "sup"),
                        Style::Subscript => ("", "sub"),
                    };
                    if !mark.is_empty() && plain || tag.is_empty() {
                        tags = !x.is_empty() || !tag.is_empty();
                        literal(mark) + text + literal(mark)
                    } else {
                        literal(&format!("<{tag}>")) + text + literal(&format!("</{tag}>"))
                    }
                }
                Item::Quoted(QuoteType::SingleQuote, x) => {
                    literal("‘") + self.items(x, Start::No, in_link)? + literal("’")
                }
                Item::Quoted(QuoteType::DoubleQuote, x) => {
                    literal("“") + self.items(x, Start::No, in_link)? + literal("”")
                }
                Item::Space => space(),
                Item::SoftBreak if self.one_line => space(),
                Item::SoftBreak => soft_break_doc(self.opts),
                Item::LineBreak if self.one_line => literal("<br>"),
                Item::LineBreak => literal("<br>") + cr(),
                Item::Link(x, Target(src, _)) => {
                    let url = escape_brackets(src);
                    let url = if is_image(src) { format!("URL:{url}") } else { url };
                    match &x[..] {
                        [Item::Text(s)] if s == src && escape_uri(src) == *src => literal(&format!("[[{url}]]")),
                        _ => literal(&format!("[[{url}][")) + self.items(x, Start::No, true)? + literal("]]"),
                    }
                }
                Item::Image(attr, x, Target(src, title)) => {
                    let title = title.strip_prefix("fig:").unwrap_or(title);
                    let text = if title.is_empty() {
                        self.items(x, Start::No, true)?
                    } else {
                        literal(&escape(title, true))
                    };
                    let width = match Dimension::from_attr(attr, "width") {
                        Some(Dimension::Percent(p)) => format!(" {}", p.round_ties_even() as i64),
                        _ => String::new(),
                    };
                    let has = |c: &str| attr.1.iter().any(|x| x == c);
                    let align = if has("align-left") {
                        " l"
                    } else if has("align-right") {
                        " r"
                    } else {
                        ""
                    };
                    let src = escape_brackets(src);
                    let text = if title.is_empty() && x.is_empty() { text } else { literal("[") + text + literal("]") };
                    literal(&format!("[[{src}{width}{align}]")) + text + literal("]")
                }
                Item::Note(bs) => {
                    self.note_count += 1;
                    self.notes.push((self.note_count, bs.to_vec()));
                    literal(&format!("[{}]", self.note_count))
                }
                Item::Span(Attr(id, classes, kvs), x) => {
                    let mut text = self.items(x, Start::No, in_link)?;
                    let empty = x.is_empty();
                    let dir = kvs.iter().find(|(k, _)| k == "dir").map(|(_, v)| &v[..]);
                    text = match dir {
                        Some("rtl") => literal("<<<") + text + literal(">>>"),
                        Some("ltr") => literal(">>>") + text + literal("<<<"),
                        _ => text,
                    };
                    let text = match classes.first() {
                        _ if empty && !id.is_empty() => text,
                        Some(c) => literal(&format!("<class name=\"{c}\">")) + text + literal("</class>"),
                        None if dir.is_some() => text,
                        None => literal("<class>") + text + literal("</class>"),
                    };
                    if id.is_empty() {
                        text
                    } else {
                        literal(&format!("#{id}")) + space() + text
                    }
                }
            };
        }
        Ok(out)
    }

    /// Whether `item` at the beginning of a line would be read as markup.
    fn needs_guard(&self, item: &Item) -> bool {
        let s = match item {
            Item::Space | Item::SoftBreak => return true,
            Item::Text(s) => s,
            _ => return false,
        };
        let marker = |m: &str| s.strip_prefix(m).is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace));
        s.starts_with(char::is_whitespace)
            || s.len() >= 4 && s.bytes().all(|b| b == b'-')
            || marker(">")
            || !self.inside && marker(";")
            || self.inside && (marker("-") || is_ordered_marker(s))
    }
}

/// Whether `s` begins with something like `1.`, `iv.` or `B.`
fn is_ordered_marker(s: &str) -> bool {
    let word = s.split(char::is_whitespace).next().unwrap_or("");
    let class = |f: fn(&u8) -> bool, w: &str| w.bytes().all(|b| f(&b));
    word.strip_suffix('.').is_some_and(|w| {
        class(u8::is_ascii_digit, w) || class(u8::is_ascii_lowercase, w) || class(u8::is_ascii_uppercase, w)
    })
}

fn same_kind(a: &Block, b: &Block) -> bool {
    match (a, b) {
        (Block::BulletList(_), Block::BulletList(_)) | (Block::DefinitionList(_), Block::DefinitionList(_)) => true,
        (Block::OrderedList(ListAttributes(_, s, _), _), Block::OrderedList(ListAttributes(_, t, _), _)) => s == t,
        _ => false,
    }
}

/// Appends an item, merging it with a preceding one of the same kind.
fn push_item<'a>(out: &mut Vec<Item<'a>>, item: Item<'a>) {
    if matches!(item, Item::Note(_)) && matches!(out.last(), Some(Item::Space | Item::SoftBreak)) {
        // No line break in front of a note marker.
        out.pop();
        push_item(out, Item::Text(" ".into()));
    }
    match (out.last_mut(), item) {
        (_, Item::Text(s)) if s.is_empty() => {}
        (Some(Item::Text(a)), Item::Text(b)) | (Some(Item::Code(a)), Item::Code(b)) => a.push_str(&b),
        (Some(Item::Raw(f, a)), Item::Raw(g, b)) if *f == g => a.push_str(&b),
        (Some(Item::Styled(s, a)), Item::Styled(t, b)) if *s == t => {
            for x in b {
                push_item(a, x);
            }
        }
        (_, item) => out.push(item),
    }
}

/// Items for the inlines that formulas are made of.
fn owned(i: &Inline) -> Item<'static> {
    let sub = |x: &[Inline]| {
        let mut v = Vec::new();
        x.iter().for_each(|i| push_item(&mut v, owned(i)));
        v
    };
    match i {
        Inline::Emph(x) | Inline::SmallCaps(x) => Item::Styled(Style::Emph, sub(x)),
        Inline::Strong(x) => Item::Styled(Style::Strong, sub(x)),
        Inline::Superscript(x) => Item::Styled(Style::Superscript, sub(x)),
        Inline::Subscript(x) => Item::Styled(Style::Subscript, sub(x)),
        Inline::Strikeout(x) => Item::Styled(Style::Strikeout, sub(x)),
        Inline::Underline(x) => Item::Styled(Style::Underline, sub(x)),
        Inline::Space => Item::Space,
        Inline::LineBreak => Item::LineBreak,
        Inline::Code(_, s) => Item::Code(s.clone()),
        // TeX that could not be converted may span lines.
        i => Item::Text(panoxide_core::util::stringify(std::slice::from_ref(i)).replace('\n', " ")),
    }
}

fn spaced(s: &str) -> bool {
    s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace)
}

fn edge_space(x: &[Item]) -> bool {
    let is_space = |i: Option<&Item>, end: bool| match i {
        Some(Item::Space | Item::SoftBreak) => true,
        Some(Item::Text(s)) if end => s.ends_with(char::is_whitespace),
        Some(Item::Text(s)) => s.starts_with(char::is_whitespace),
        _ => false,
    };
    is_space(x.first(), false) || is_space(x.last(), true)
}

fn is_image(url: &str) -> bool {
    let ext = url.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(ext, "eps" | "gif" | "jpg" | "jpeg" | "pbm" | "png" | "tiff" | "xbm" | "xpm")
}

fn escape_brackets(url: &str) -> String {
    url.replace(']', "%5D")
}

fn needs_escape(s: &str, in_link: bool) -> bool {
    s.contains(['#', '*', '<', '=', '|'])
        || ["::", "~~", "[[", ">>>"].iter().any(|m| s.contains(m))
        || in_link && s.contains(']')
        || has_note_marker(s)
}

/// Encloses text that contains markup in `<verbatim>` tags.
fn escape(s: &str, in_link: bool) -> String {
    if needs_escape(s, in_link) {
        format!("<verbatim>{}</verbatim>", s.replace("</verbatim>", "<</verbatim><verbatim>/verbatim>"))
    } else {
        s.to_string()
    }
}

/// Whether text contains `[1]` or `{1}`.
fn has_note_marker(s: &str) -> bool {
    [('[', ']'), ('{', '}')].iter().any(|&(open, close)| {
        s.split(open).skip(1).any(|r| {
            let rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
            rest.len() < r.len() && rest.starts_with(close)
        })
    })
}
