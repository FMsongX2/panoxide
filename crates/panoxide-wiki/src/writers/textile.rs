//! Textile markup.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::literal;
use panoxide_writer::SimpleTable;

/// Writes `textile`.
pub fn write_textile(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, notes: Vec::new(), markers: String::new(), html: false, start: None };
    let mut body = w.blocks(&doc.blocks, env)?;
    if !w.notes.is_empty() {
        body.push_str("\n\n");
        body.push_str(&w.notes.join("\n"));
        body.push('\n');
    }
    standalone_text(
        doc,
        opts,
        env,
        &mut w,
        |w, b, e| Ok(literal(w.blocks(b, e)?.trim_end())),
        |w, i, e| Ok(literal(&w.inlines(i, e)?)),
        body,
    )
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    notes: Vec<String>,
    /// Markers of the enclosing lists written with Textile markup.
    markers: String,
    /// Inside a list written with HTML tags.
    html: bool,
    /// Number for the next list item.
    start: Option<i64>,
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        let mut out = String::new();
        for (i, b) in bs.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&self.block(b, env)?);
        }
        Ok(out)
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)?,
            Block::Para(i) => {
                let text = self.inlines(i, env)?;
                if self.html {
                    format!("<p>{text}</p>")
                } else if self.markers.is_empty() {
                    text + "\n"
                } else {
                    text
                }
            }
            Block::LineBlock(lines) => self.block(&Block::Para(joined_lines(lines)), env)?,
            Block::Div(attr, bs) => format!("<div{}>\n\n{}\n\n</div>\n", html_attrs(attr), self.blocks(bs, env)?),
            Block::Figure(attr, Caption(_, caption), bs) => {
                let caption = self.inlines(&blocks_to_inlines(caption, &[Inline::LineBreak]), env)?;
                let caption = if caption.is_empty() {
                    String::new()
                } else {
                    format!("<figcaption>\n\n{caption}\n\n</figcaption>\n\n")
                };
                format!("<figure{}>\n\n{caption}{}\n\n</figure>\n", html_attrs(attr), self.blocks(bs, env)?)
            }
            Block::RawBlock(f, s) if f == "html" || f == "textile" => s.clone(),
            Block::RawBlock(..) => String::new(),
            Block::HorizontalRule => "<hr />\n".into(),
            Block::Header(level, Attr(id, classes, kvs), i) => {
                let mut attr = classes.join(" ");
                if !id.is_empty() {
                    attr.push('#');
                    attr.push_str(id);
                }
                if !attr.is_empty() {
                    attr = format!("({attr})");
                }
                let value = |name| kvs.iter().find(|(k, _)| k == name).map(|(_, v)| v);
                if let Some(style) = value("style") {
                    attr.push_str(&format!("{{{style}}}"));
                }
                if let Some(lang) = value("lang") {
                    attr.push_str(&format!("[{lang}]"));
                }
                format!("h{level}{attr}. {}\n", self.inlines(i, env)?)
            }
            Block::CodeBlock(Attr(_, classes, _), code) => {
                let class = classes.join(" ");
                if code.lines().any(|l| l.trim().is_empty()) {
                    let class = if class.is_empty() { class } else { format!(" class=\"{class}\"") };
                    format!("<pre{class}>\n{}\n</pre>\n", escape_html(code))
                } else {
                    let class = if class.is_empty() { class } else { format!("({class})") };
                    format!("bc{class}. {code}\n\n")
                }
            }
            Block::BlockQuote(bs) => match &bs[..] {
                [Block::Para(_)] => format!("bq. {}\n\n", self.blocks(bs, env)?),
                _ => format!("<blockquote>\n\n{}\n</blockquote>\n", self.blocks(bs, env)?),
            },
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)?,
            Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_) => {
                if self.html || !is_simple_list(b) {
                    let outer = std::mem::replace(&mut self.html, true);
                    let list = self.html_list(b, env);
                    self.html = outer;
                    list? + "\n"
                } else {
                    let end = if self.markers.is_empty() { "\n" } else { "" };
                    self.list(b, env)? + end
                }
            }
        })
    }

    fn list(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        let (marker, items) = match b {
            Block::BulletList(items) => ('*', items),
            Block::OrderedList(ListAttributes(start, ..), items) => {
                self.start = (*start > 1).then_some(*start);
                ('#', items)
            }
            _ => unreachable!("not a simple list"),
        };
        self.markers.push(marker);
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            let text = self.blocks(it, env)?;
            // The number goes to the first item that is complete, even in a nested list.
            let number = self.start.take().map_or(String::new(), |n| n.to_string());
            out.push(format!("{}{number} {text}", self.markers));
        }
        self.markers.pop();
        Ok(out.join("\n"))
    }

    fn html_list(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        let mut out = Vec::new();
        let (open, close) = match b {
            Block::BulletList(items) => {
                for it in items {
                    out.push(format!("<li>{}</li>", self.blocks(it, env)?));
                }
                ("<ul>".to_string(), "</ul>")
            }
            Block::OrderedList(attrs, items) => {
                for it in items {
                    out.push(format!("<li>{}</li>", self.blocks(it, env)?));
                }
                (html_ol(attrs), "</ol>")
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    let term = self.inlines(term, env)?;
                    let defs = defs.iter().map(|d| Ok(format!("<dd>{}</dd>", self.blocks(d, env)?)));
                    out.push(format!("<dt>{term}</dt>\n{}", defs.collect::<Result<Vec<_>>>()?.join("\n")));
                }
                ("<dl>".to_string(), "</dl>")
            }
            _ => unreachable!("not a list"),
        };
        Ok(format!("{open}\n{}\n{close}", out.join("\n")))
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<String> {
        let simple = SimpleTable::new(t);
        let caption = self.inlines(&blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]), env)?;
        if caption.is_empty() && simple.widths.iter().all(|w| *w == 0.0) {
            let mut out = String::new();
            if simple.has_header() {
                for c in &simple.header {
                    out.push_str(&format!("|_. {}", self.blocks(c, env)?.trim_end_matches('\n')));
                }
                out.push_str("|\n");
            }
            for r in &simple.rows {
                for (c, a) in r.iter().zip(&simple.alignments) {
                    let mark = match a {
                        Alignment::AlignLeft => "<. ",
                        Alignment::AlignRight => ">. ",
                        Alignment::AlignCenter => "=. ",
                        Alignment::AlignDefault => "",
                    };
                    out.push_str(&format!("|{mark}{}", self.blocks(c, env)?.trim_end_matches('\n')));
                }
                out.push_str("|\n");
            }
            return Ok(out);
        }
        let mut out = String::from("<table>\n");
        if !caption.is_empty() {
            out.push_str(&format!("<caption>{caption}</caption>\n"));
        }
        if simple.widths.iter().any(|w| *w != 0.0) {
            for w in &simple.widths {
                out.push_str(&format!("<col width=\"{}%\" />\n", (100.0 * w) as i64));
            }
        }
        if simple.has_header() {
            out.push_str("<thead>\n");
            self.html_row(&mut out, "th", &simple.header, &simple.alignments, env)?;
            out.push_str("</thead>\n");
        }
        out.push_str("<tbody>\n");
        for r in &simple.rows {
            self.html_row(&mut out, "td", r, &simple.alignments, env)?;
        }
        out.push_str("</tbody>\n</table>\n");
        Ok(out)
    }

    fn html_row(
        &mut self,
        out: &mut String,
        tag: &str,
        cells: &[Vec<Block>],
        aligns: &[Alignment],
        env: &mut Env,
    ) -> Result<()> {
        out.push_str("<tr>\n");
        for (c, a) in cells.iter().zip(aligns) {
            let align = css_align(*a).unwrap_or("left");
            out.push_str(&format!("<{tag} align=\"{align}\">{}</{tag}>\n", self.blocks(c, env)?));
        }
        out.push_str("</tr>\n");
        Ok(())
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<String> {
        let mut out = String::new();
        for i in inl {
            self.inline(i, &mut out, env)?;
        }
        Ok(out)
    }

    /// Text between `marks`, or in a `tag` when it contains `special` itself.
    fn marked(&mut self, marks: [&str; 2], special: char, tag: &str, i: &[Inline], env: &mut Env) -> Result<String> {
        let text = self.inlines(i, env)?;
        let [open, close] = marks;
        Ok(if text.contains(special) { format!("<{tag}>{text}</{tag}>") } else { format!("{open}{text}{close}") })
    }

    fn inline(&mut self, i: &Inline, out: &mut String, env: &mut Env) -> Result<()> {
        match i {
            Inline::Str(s) => push_escaped(out, s),
            Inline::Emph(x) => out.push_str(&self.marked(["_"; 2], '_', "em", x, env)?),
            Inline::Strong(x) => out.push_str(&self.marked(["*"; 2], '*', "strong", x, env)?),
            Inline::Underline(x) => out.push_str(&self.marked(["+"; 2], '+', "u", x, env)?),
            Inline::Strikeout(x) => out.push_str(&self.marked(["-"; 2], '-', "del", x, env)?),
            Inline::Superscript(x) => out.push_str(&self.marked(["[^", "^]"], '^', "sup", x, env)?),
            Inline::Subscript(x) => out.push_str(&self.marked(["[~", "~]"], '~', "sub", x, env)?),
            Inline::SmallCaps(x) | Inline::Cite(_, x) | Inline::Span(_, x) => out.push_str(&self.inlines(x, env)?),
            Inline::Quoted(kind, x) => {
                let q = if *kind == QuoteType::SingleQuote { '\'' } else { '"' };
                out.push(q);
                out.push_str(&self.inlines(x, env)?);
                out.push(q);
            }
            Inline::Code(_, s) if s.contains('@') => out.push_str(&format!("<tt>{}</tt>", escape_html(s))),
            Inline::Code(_, s) => out.push_str(&format!("@{s}@")),
            Inline::Space => out.push(' '),
            Inline::SoftBreak => out.push(' '),
            Inline::LineBreak => out.push('\n'),
            Inline::Math(_, s) => out.push_str(&format!("<span class=\"math\">{}</span>", escape_html(s))),
            Inline::RawInline(f, s) if f == "html" || f == "textile" => out.push_str(s),
            Inline::RawInline(..) => {}
            Inline::Link(Attr(_, classes, _), label, Target(src, _)) => {
                let auto = matches!(&label[..], [Inline::Str(s) | Inline::Code(_, s)] if s == src);
                let label = if auto { "$".to_string() } else { self.inlines(label, env)? };
                let class = if classes.is_empty() || auto && classes.iter().any(|c| c == "uri") {
                    String::new()
                } else {
                    format!("({})", classes.join(" "))
                };
                out.push_str(&format!("\"{class}{label}\":{src}"));
            }
            Inline::Image(attr, alt, Target(src, title)) => {
                let text = if title.is_empty() { self.inlines(alt, env)? } else { title.clone() };
                let text = if text.is_empty() { text } else { format!("({text})") };
                let class = if attr.1.is_empty() { String::new() } else { format!("({})", attr.1.join(" ")) };
                let size = |name| match Dimension::from_attr(attr, name)? {
                    Dimension::Percent(p) => Some(format!("{p:?}%")),
                    d => Some(format!("{}px", d.pixels(i64::from(self.opts.dpi)))),
                };
                let style = match (size("width"), size("height")) {
                    (None, None) => String::new(),
                    (w, h) => {
                        let auto = || "auto".to_string();
                        format!("{{width:{};height:{};}}", w.unwrap_or_else(auto), h.unwrap_or_else(auto))
                    }
                };
                out.push_str(&format!("!{class}{style}{src}{text}!"));
            }
            Inline::Note(bs) => {
                let n = self.notes.len() + 1;
                let mut inner = Writer {
                    opts: self.opts,
                    notes: Vec::new(),
                    markers: self.markers.clone(),
                    html: self.html,
                    start: None,
                };
                let text = inner.blocks(bs, env)?;
                self.notes.push(format!("fn{n}. {text}\n"));
                out.push_str(&format!("[{n}]"));
            }
        }
        Ok(())
    }
}

fn is_simple_list(b: &Block) -> bool {
    match b {
        Block::BulletList(items) => items.iter().all(|i| is_simple_item(i)),
        Block::OrderedList(ListAttributes(_, style, _), items) => {
            matches!(style, ListNumberStyle::DefaultStyle | ListNumberStyle::Decimal)
                && items.iter().all(|i| is_simple_item(i))
        }
        _ => false,
    }
}

fn is_simple_item(item: &[Block]) -> bool {
    match item {
        [] | [Block::Plain(_) | Block::Para(_)] => true,
        [b] | [Block::Plain(_) | Block::Para(_), b] => is_simple_list(b),
        _ => false,
    }
}

/// Replaces characters with a meaning in Textile by character references, and
/// typographic characters by what Textile turns into them.
fn push_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '*' => out.push_str("&#42;"),
            '_' => out.push_str("&#95;"),
            '@' => out.push_str("&#64;"),
            '+' => out.push_str("&#43;"),
            '-' => out.push_str("&#45;"),
            '|' => out.push_str("&#124;"),
            '—' => out.push_str(" -- "),
            '–' => out.push_str(" - "),
            '’' => out.push('\''),
            '…' => out.push_str("..."),
            c => out.push(c),
        }
    }
}
