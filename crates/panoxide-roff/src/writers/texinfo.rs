//! Writer for GNU Texinfo.

use super::roff::fixed;
use panoxide_core::ast::{Attr, Block, Caption, Inline, ListNumberStyle, Pandoc, QuoteType, Table, Target};
use panoxide_core::image::Dimension;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::walk::Visitor;
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{blankline, cr, inside, literal, nowrap, vcat, Doc};
use panoxide_template::Context;
use panoxide_writer::{has_title_block, meta_inlines, SimpleTable};
use std::cell::RefCell;
use std::collections::HashMap;

/// Writes `texinfo`.
pub fn write_texinfo(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Texinfo { opts, ids: HashMap::new(), strikeout: false, node_name: false, argument: false };
    let mut blocks = doc.blocks.clone();
    Nodes { writer: &mut w, uses: HashMap::new() }.blocks(&mut blocks);
    Entries { writer: &mut w }.blocks(&mut blocks);
    let mut ctx = if opts.standalone() {
        let cell = RefCell::new(&mut w);
        panoxide_template::meta_context(&doc.meta, &mut |b| Ok(cell.borrow_mut().blocks(b)), &mut |i| {
            Ok(cell.borrow_mut().inlines(i).chomp())
        })?
    } else {
        Context::new()
    };
    let mut title = meta_inlines(doc.meta.get("title"));
    ctx.define("titlepage", has_title_block(&doc.meta));
    if title.is_empty() {
        title = vec![Inline::Str("Top".into())];
    }
    let body = w.top(&title) + w.section(&blocks, w.menu(0, &blocks));
    ctx.define("toc", opts.table_of_contents);
    ctx.define("strikeout", w.strikeout);
    panoxide_template::finish(opts, env, body, ctx)
}

/// Attributes that hold the node name and menu entry of a heading while writing.
const NODE: &str = "node";
const MENU: &str = "menu";

struct Texinfo<'a> {
    opts: &'a WriterOptions,
    /// Node names by heading identifier.
    ids: HashMap<String, String>,
    /// `@textstrikeout` is used and has to be defined.
    strikeout: bool,
    /// Leave out the characters that are not allowed in node names.
    node_name: bool,
    /// Within the arguments of a command, where commas are separators.
    argument: bool,
}

/// Gives every heading a unique node name.
struct Nodes<'w, 'a> {
    writer: &'w mut Texinfo<'a>,
    uses: HashMap<String, usize>,
}

impl Visitor for Nodes<'_, '_> {
    fn block(&mut self, b: &mut Block) {
        let Block::Header(1..=4, attr, x) = b else { return };
        self.writer.node_name = true;
        let mut name = self.writer.inlines(x).render(None);
        self.writer.node_name = false;
        let n = self.uses.entry(name.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            name += &format!(" {n}");
        }
        self.writer.ids.insert(attr.0.clone(), name.clone());
        attr.2.insert(0, (NODE.into(), name));
    }
}

/// Adds the menu entries of the headings, which can refer to any node.
struct Entries<'w, 'a> {
    writer: &'w mut Texinfo<'a>,
}

impl Visitor for Entries<'_, '_> {
    fn block(&mut self, b: &mut Block) {
        let Block::Header(1..=4, attr, x) = b else { return };
        self.writer.node_name = true;
        let title = self.writer.inlines(x).render(None);
        self.writer.node_name = false;
        let name = node(attr, NODE);
        let entry = if title == name { format!("* {name}::") } else { format!("* {title}: {name}.") };
        attr.2.insert(1, (MENU.into(), entry));
    }
}

fn node<'a>(attr: &'a Attr, key: &str) -> &'a str {
    attr.2.iter().take(2).find(|(k, _)| k == key).map_or("", |(_, v)| v)
}

fn section_command(level: i64) -> Option<&'static str> {
    Some(match level {
        1 => "@chapter ",
        2 => "@section ",
        3 => "@subsection ",
        4 => "@subsubsection ",
        _ => return None,
    })
}

fn not_in_node_name(c: char) -> bool {
    matches!(c, ',' | '.' | ':' | '(' | ')')
}

impl Texinfo<'_> {
    fn text(&self, s: &str) -> Doc {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '@' => out.push_str("@@"),
                '{' => out.push_str("@{"),
                '}' => out.push_str("@}"),
                ',' if self.argument => out.push_str("@comma{}"),
                c if self.node_name && not_in_node_name(c) => {}
                '\u{a0}' => out.push_str("@ "),
                '\u{2013}' => out.push_str("--"),
                '\u{2014}' => out.push_str("---"),
                '\u{2019}' => out.push('\''),
                '\u{2026}' => out.push_str("@dots{}"),
                c => out.push(c),
            }
        }
        literal(&out)
    }

    fn top(&mut self, title: &[Inline]) -> Doc {
        let end = title.iter().rposition(|i| *i != Inline::Space).map_or(0, |i| i + 1);
        literal("@node Top") + cr() + "@top " + nowrap(self.inlines(&title[..end])) + blankline()
    }

    fn blocks(&mut self, blocks: &[Block]) -> Doc {
        self.section(blocks, Doc::Empty)
    }

    /// Writes blocks; the menu of the enclosing node goes before the first heading.
    fn section(&mut self, blocks: &[Block], menu: Doc) -> Doc {
        let docs = blocks.iter().map(|b| self.block(b)).collect();
        self.join(blocks, docs, menu)
    }

    fn join(&self, blocks: &[Block], docs: Vec<Doc>, mut menu: Doc) -> Doc {
        let mut out = Doc::Empty;
        // Written only if something follows.
        let mut separator = Doc::Empty;
        for (i, (b, d)) in blocks.iter().zip(docs).enumerate() {
            if let Block::Header(level, ..) = b {
                out += std::mem::take(&mut separator);
                out += std::mem::replace(&mut menu, self.menu(*level, &blocks[i + 1..]));
            }
            if d.is_empty() {
                continue;
            }
            out += std::mem::take(&mut separator);
            out += d;
            if let Some(next) = blocks.get(i + 1) {
                let paragraph = matches!(b, Block::Para(_)) && !matches!(next, Block::Header(..));
                separator = if paragraph { blankline() } else { cr() };
            }
        }
        out
    }

    /// Lists the headings one level below `level` that start `rest`.
    fn menu(&self, level: i64, rest: &[Block]) -> Doc {
        let mut entries = Doc::Empty;
        if (0..4).contains(&level) {
            for b in rest {
                match b {
                    Block::Header(l, ..) if *l <= level => break,
                    Block::Header(l, attr, _) if *l == level + 1 => entries += literal(node(attr, MENU)) + cr(),
                    _ => {}
                }
            }
        }
        if entries.is_empty() {
            return Doc::Empty;
        }
        blankline() + "@menu" + cr() + entries + "@end menu" + cr()
    }

    fn block(&mut self, block: &Block) -> Doc {
        match block {
            Block::Para(x) if x.iter().all(|i| matches!(i, Inline::Code(..) | Inline::LineBreak)) => {
                let code = vcat(x.iter().filter_map(|i| match i {
                    Inline::Code(_, s) => Some(self.text(s)),
                    _ => None,
                }));
                literal("@example") + cr() + code + cr() + "@end example"
            }
            Block::Plain(x) | Block::Para(x) => self.inlines(x),
            Block::LineBlock(lines) => self.block(&Block::Para(lines.join(&Inline::LineBreak))),
            Block::Div(_, x) => self.blocks(x),
            Block::Figure(_, Caption(_, caption), x) => self.figure(caption, x),
            Block::CodeBlock(_, s) => {
                blankline()
                    + "@verbatim"
                    + cr()
                    + literal(s.trim_end_matches('\n'))
                    + cr()
                    + "@end verbatim"
                    + blankline()
            }
            Block::RawBlock(f, s) => raw(f, s),
            Block::BlockQuote(x) => literal("@quotation") + cr() + self.blocks(x) + cr() + "@end quotation",
            Block::HorizontalRule => {
                literal(
                    "@iftex\n@bigskip@hrule@bigskip\n@end iftex\n@ifnottex\n\
                     ------------------------------------------------------------------------\n@end ifnottex",
                ) + blankline()
            }
            Block::Header(0, _, x) => cr() + self.top(x),
            Block::Header(level, attr, x) => match section_command(*level) {
                Some(command) => blankline() + "@node " + literal(node(attr, NODE)) + cr() + command + self.inlines(x),
                None => self.block(&Block::Para(x.clone())),
            },
            Block::BulletList(items) => literal("@itemize") + cr() + self.items(items) + "@end itemize" + blankline(),
            Block::OrderedList(attrs, items) => {
                let letter = |first: char| char::from_u32((first as i64 + attrs.0 - 1) as u32).map(String::from);
                let start = match attrs.1 {
                    ListNumberStyle::LowerAlpha => letter('a').unwrap_or_default(),
                    ListNumberStyle::UpperAlpha => letter('A').unwrap_or_default(),
                    _ if attrs.0 == 1 => String::new(),
                    _ => attrs.0.to_string(),
                };
                literal(&format!("@enumerate {start}")) + cr() + self.items(items) + "@end enumerate" + blankline()
            }
            Block::DefinitionList(items) => {
                let mut out = literal("@table @asis") + cr();
                for (term, definitions) in items {
                    let body: Doc = definitions.iter().map(|d| self.item(d)).collect();
                    out += literal("@item ") + self.inlines(term);
                    out += if body.is_empty() { cr() } else { blankline() + body };
                }
                out + "@end table" + blankline()
            }
            Block::Table(_, Caption(_, caption), ..) => self.table(&block.as_table().unwrap(), caption),
        }
    }

    fn items(&mut self, items: &[Vec<Block>]) -> Doc {
        let mut out = Doc::Empty;
        for it in items {
            out += literal("@item") + cr() + self.item(it);
        }
        out
    }

    fn item(&mut self, item: &[Block]) -> Doc {
        let body = self.blocks(item);
        if body.is_empty() {
            body
        } else if matches!(item.last(), Some(Block::Para(_))) {
            body + blankline()
        } else {
            body + cr()
        }
    }

    fn figure(&mut self, caption: &[Block], content: &[Block]) -> Doc {
        if let [table @ Block::Table(_, Caption(_, own), ..)] = content {
            return self.table(&table.as_table().unwrap(), if own.is_empty() { caption } else { own });
        }
        let body = self.blocks(content);
        if let [Block::Para(x)] = content {
            // How figures were written before there was an element for them.
            if let [Inline::Image(_, alt, Target(_, title))] = &x[..] {
                if title.starts_with("fig:") {
                    let alt = [Block::Plain(alt.clone())];
                    let caption = if alt[0] == Block::Plain(Vec::new()) { caption } else { &alt };
                    return self.float(" Figure", body, caption);
                }
            }
        }
        self.float("", body, caption)
    }

    fn float(&mut self, kind: &str, body: Doc, caption: &[Block]) -> Doc {
        let caption = self.inlines(&blocks_to_inlines(caption, &[Inline::LineBreak]));
        let caption = if caption.is_empty() { caption } else { inside("@caption{", "}", caption) + cr() };
        literal("@float") + kind + cr() + body + cr() + caption + "@end float"
    }

    fn table(&mut self, table: &Table, caption: &[Block]) -> Doc {
        let t = SimpleTable::new(table);
        let columns = t.alignments.len();
        // The widest cell of each column, as a template for its width.
        let mut widest: Vec<(usize, String)> = vec![Default::default(); columns];
        let mut row = |command: &str, cells: &[Vec<Block>]| {
            let mut line = Doc::Empty;
            for (cell, widest) in cells.iter().zip(&mut widest) {
                let docs: Vec<Doc> = cell.iter().map(|b| self.block(b)).collect();
                let sample = docs.iter().cloned().sum::<Doc>().render(None);
                let length = sample.chars().count();
                if length >= widest.0 {
                    *widest = (length, sample);
                }
                let cell = self.join(cell, docs, Doc::Empty);
                if line.is_empty() {
                    line = cell;
                } else {
                    line += cr() + " @tab " + cell;
                }
            }
            literal(command) + cr() + line + cr()
        };
        let mut rows = if t.has_header() { row("@headitem ", &t.header) } else { Doc::Empty };
        for r in &t.rows {
            rows += row("@item ", r);
        }
        let mut out = String::from("@multitable ");
        if t.widths.iter().any(|w| *w > 0.0) {
            out += "@columnfractions ";
            for w in &t.widths {
                out += &(fixed(*w, 2) + " ");
            }
        } else if t.has_header() || !t.rows.is_empty() {
            for (_, sample) in &widest {
                out += &format!("{{{sample}}} ");
            }
        }
        let out = literal(&out) + cr() + rows + "@end multitable";
        if caption.is_empty() {
            out + blankline()
        } else {
            self.float(" Table", out, caption)
        }
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Doc {
        inlines.iter().map(|i| self.inline(i)).collect()
    }

    /// Text of a link or an image.
    fn argument(&mut self, x: &[Inline]) -> Doc {
        let old = (self.argument, self.node_name);
        (self.argument, self.node_name) = (true, false);
        let text = self.inlines(x);
        (self.argument, self.node_name) = old;
        text
    }

    fn inline(&mut self, inline: &Inline) -> Doc {
        let mut command = |name: &str, x: &[Inline]| literal(name) + "{" + self.inlines(x) + "}";
        match inline {
            Inline::Str(s) => self.text(s),
            Inline::Emph(x) | Inline::Underline(x) => command("@emph", x),
            Inline::Strong(x) => command("@strong", x),
            Inline::Superscript(x) => command("@sup", x),
            Inline::Subscript(x) => command("@sub", x),
            Inline::SmallCaps(x) => command("@sc", x),
            Inline::Strikeout(x) => {
                let text = command("@textstrikeout", x);
                self.strikeout = true;
                text
            }
            Inline::Code(Attr(_, classes, _), s) if classes.iter().any(|c| c == "variable") => {
                literal("@code{@var{") + self.text(s) + "}}"
            }
            Inline::Code(_, s) => literal("@code{") + self.text(s) + "}",
            Inline::Quoted(QuoteType::SingleQuote, x) => literal("`") + self.inlines(x) + "'",
            Inline::Quoted(QuoteType::DoubleQuote, x) => literal("``") + self.inlines(x) + "''",
            Inline::Cite(_, x) | Inline::Span(_, x) => self.inlines(x),
            Inline::Math(_, tex) => literal(&format!("@math{{{tex}}}")),
            Inline::RawInline(f, s) => raw(f, s),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => cr(),
            Inline::Space | Inline::SoftBreak => Doc::BreakingSpace,
            Inline::LineBreak => literal("@*") + cr(),
            Inline::Link(_, x, Target(url, _)) => self.link(x, url),
            Inline::Image(attr, alt, Target(url, _)) => {
                let name = url.rfind('/').map_or(0, |i| i + 1);
                let (base, extension) = match url[name..].rfind('.') {
                    Some(dot) => (&url[..name + dot], &url[name + dot + 1..]),
                    None => (&url[..], ""),
                };
                let (width, height) = (self.length(attr, "width"), self.length(attr, "height"));
                literal(&format!("@image{{{base},{width},{height},")) + self.argument(alt) + "," + extension + "}"
            }
            Inline::Note(x) => literal("@footnote{") + self.blocks(x) + "}",
        }
    }

    fn link(&mut self, x: &[Inline], url: &str) -> Doc {
        if let Some(id) = url.strip_prefix('#') {
            let node = match self.ids.get(id) {
                Some(n) if !id.is_empty() => literal(n),
                _ => {
                    let id: String = id.chars().filter(|c| !not_in_node_name(*c)).collect();
                    literal("#") + self.text(&id)
                }
            };
            let text = self.argument(x);
            return if matches!(x, [Inline::Str(_)]) && text == node {
                literal("@ref{") + node + "}"
            } else {
                literal("@ref{") + node + ",," + text + "}"
            };
        }
        if matches!(x, [Inline::Str(s)] if escape_uri(s) == url) {
            return literal(&format!("@url{{{url}}}"));
        }
        literal("@uref{") + self.text(url) + "," + self.argument(x) + "}"
    }

    fn length(&self, attr: &Attr, name: &str) -> String {
        let (n, unit) = match Dimension::from_attr(attr, name) {
            Some(d @ Dimension::Pixel(_)) => (d.inches(self.opts.dpi.into()), "in"),
            Some(Dimension::Inch(n)) => (n, "in"),
            Some(Dimension::Centimeter(n)) => (n, "cm"),
            Some(Dimension::Millimeter(n)) => (n, "mm"),
            Some(Dimension::Point(n)) => (n, "pt"),
            Some(Dimension::Pica(n)) => (n, "pc"),
            Some(Dimension::Em(n)) => (n, "em"),
            Some(Dimension::Percent(_)) | None => return String::new(),
        };
        let digits = fixed(n, 5);
        format!("{}{unit}", digits.trim_end_matches('0').trim_end_matches('.'))
    }
}

fn raw(format: &str, s: &str) -> Doc {
    match format {
        "texinfo" => literal(s),
        "tex" | "latex" => literal("@tex") + cr() + literal(s) + cr() + "@end tex",
        _ => Doc::Empty,
    }
}
