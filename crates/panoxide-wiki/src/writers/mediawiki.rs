//! MediaWiki markup.

use super::common::*;
use super::pygments::known_language;
use panoxide_core::ast::*;
use panoxide_core::uri::is_absolute_uri;
use panoxide_core::util::stringify;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::{blankline, cr, literal, space, vcat, Doc};
use panoxide_writer::{place_rows, PlacedCell};

/// Writes `mediawiki`.
pub fn write_mediawiki(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, notes: false, prefix: String::new(), html: false, term: false, in_link: false };
    let mut body = w.blocks(&doc.blocks, env)?;
    if w.notes {
        body += cr() + literal("<references />");
    }
    standalone(doc, opts, env, &mut w, Writer::blocks, Writer::inlines, body, false)
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    notes: bool,
    /// Markers of the enclosing wiki lists, e.g. `*#`.
    prefix: String,
    /// Inside a list written with HTML tags.
    html: bool,
    /// Inside a link label, where links cannot be nested.
    in_link: bool,
    /// Inside a definition term, where colons are special.
    term: bool,
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let mut docs = Vec::with_capacity(bs.len());
        for b in bs {
            docs.push(self.block(b, env)?);
        }
        Ok(vcat(docs))
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)?,
            Block::Para(i) if matches!(&i[..], [Inline::Image(_, _, Target(_, title))] if title.starts_with("fig:")) => {
                let [Inline::Image(attr, alt, Target(src, title))] = &i[..] else { unreachable!() };
                self.thumbnail(attr, alt, src, &title[4..], env)? + cr()
            }
            Block::Para(i) => {
                let text = self.inlines(i, env)?;
                self.para(text)
            }
            Block::LineBlock(lines) => {
                let mut text = Doc::Empty;
                for (n, l) in lines.iter().enumerate() {
                    if n > 0 {
                        text += literal("<br />\n");
                    }
                    text += self.inlines(l, env)?;
                }
                self.para(text)
            }
            Block::RawBlock(f, s) if f == "html" || f == "mediawiki" => literal(s),
            Block::RawBlock(..) => Doc::Empty,
            Block::HorizontalRule => blankline() + literal("-----") + blankline(),
            Block::Header(level, Attr(id, ..), i) => {
                let text = self.inlines(i, env)?;
                let eq = "=".repeat(*level as usize);
                // MediaWiki derives this anchor itself.
                let own = |id: &str| stringify(&without_notes(i)).replace(' ', "_") == id;
                let anchor =
                    if id.is_empty() || own(id) { String::new() } else { format!("<span id=\"{id}\"></span>\n") };
                literal(&format!("{anchor}{eq}")) + space() + text + space() + literal(&eq) + blankline()
            }
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::BlockQuote(bs) => {
                let inner = self.blocks(bs, env)?;
                literal("<blockquote>") + inner.chomp() + literal("\n</blockquote>")
            }
            Block::Div(attr, bs) => self.div(attr, bs, env)?,
            Block::Figure(Attr(id, classes, kvs), _, bs) => {
                let classes = std::iter::once("figure".to_string()).chain(classes.iter().cloned()).collect();
                self.div(&Attr(id.clone(), classes, kvs.clone()), bs, env)?
            }
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)?,
            Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_) => {
                if self.html || !is_simple_list(b) {
                    self.html_list(b, env)?
                } else {
                    let list = self.wiki_list(b, env)?;
                    if self.prefix.is_empty() {
                        list + blankline()
                    } else {
                        list
                    }
                }
            }
        })
    }

    fn para(&self, text: Doc) -> Doc {
        if self.html {
            return literal("<p>") + text + literal("</p>");
        }
        let special = starts_with(&text, &['*', '#', ':', ';']);
        let text = if special { literal("<nowiki></nowiki>") + text } else { text };
        if self.prefix.is_empty() {
            text + blankline()
        } else {
            text
        }
    }

    fn div(&mut self, attr: &Attr, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let inner = self.blocks(bs, env)?;
        Ok(literal(&format!("<div{}>", html_attrs(attr))) + cr() + inner + cr() + literal("</div>") + blankline())
    }

    fn code_block(&self, Attr(_, classes, kvs): &Attr, code: &str) -> Doc {
        literal(&match known_language(classes) {
            Some(lang) => {
                let line = if classes.iter().any(|c| c == "numberLines") { " line" } else { "" };
                let start = kvs.iter().find(|(k, _)| k == "startFrom");
                let start = start.map_or(String::new(), |(_, n)| format!(" start=\"{n}\""));
                format!("<syntaxhighlight lang=\"{lang}\"{line}{start}>{code}</syntaxhighlight>")
            }
            None => {
                let class =
                    if classes.is_empty() { String::new() } else { format!(" class=\"{}\"", classes.join(" ")) };
                format!("<pre{class}>{}</pre>", escape_html(code))
            }
        })
    }

    /// `block` with another list prefix.
    fn item(&mut self, prefix: String, item: &[Block], env: &mut Env) -> Result<Doc> {
        let marker = literal(&prefix);
        let outer = std::mem::replace(&mut self.prefix, prefix);
        let doc = self.blocks(item, env);
        self.prefix = outer;
        let doc = doc?;
        Ok(if item.is_empty() { marker } else { marker + space() + doc })
    }

    fn wiki_list(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        let mut out = Vec::new();
        match b {
            Block::BulletList(items) => {
                for it in items {
                    out.push(self.item(format!("{}*", self.prefix), it, env)?);
                }
            }
            Block::OrderedList(_, items) => {
                for it in items {
                    out.push(self.item(format!("{}#", self.prefix), it, env)?);
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    self.prefix.push(';');
                    let term = self.term_text(term, env);
                    self.prefix.pop();
                    let term = term?;
                    out.push(literal(&format!("{};", self.prefix)) + space() + term);
                    for d in defs {
                        let outer = self.prefix.clone();
                        self.prefix.push(';');
                        let d = self.blocks(d, env);
                        self.prefix = outer;
                        out.push(literal(&format!("{}: ", self.prefix)) + d?);
                    }
                }
            }
            _ => unreachable!("not a list"),
        }
        Ok(vcat(out))
    }

    fn term_text(&mut self, term: &[Inline], env: &mut Env) -> Result<Doc> {
        self.term = true;
        let r = self.inlines(term, env);
        self.term = false;
        r
    }

    fn html_list(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        let outer = std::mem::replace(&mut self.html, true);
        let r = self.html_list_inner(b, env);
        self.html = outer;
        Ok(r? + blankline())
    }

    fn html_list_inner(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        let mut out = Vec::new();
        let (open, close) = match b {
            Block::BulletList(items) => {
                for it in items {
                    out.push(literal("<li>") + self.blocks(it, env)?.chomp() + literal("</li>"));
                }
                ("<ul>".to_string(), "</ul>")
            }
            Block::OrderedList(attrs, items) => {
                for it in items {
                    out.push(literal("<li>") + self.blocks(it, env)?.chomp() + literal("</li>"));
                }
                (html_ol(attrs), "</ol>")
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    let term = self.term_text(term, env)?.chomp();
                    let mut docs = Vec::with_capacity(defs.len());
                    for d in defs {
                        docs.push(literal("<dd>") + self.blocks(d, env)?.chomp() + literal("</dd>"));
                    }
                    out.push(literal("<dt>") + term + literal("</dt>") + cr() + vcat(docs));
                }
                ("<dl>".to_string(), "</dl>")
            }
            _ => unreachable!("not a list"),
        };
        Ok(literal(&open) + cr() + vcat(out) + literal(close))
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<Doc> {
        let Attr(id, classes, kvs) = t.attr;
        let classes = std::iter::once("wikitable".to_string()).chain(classes.iter().cloned()).collect();
        let mut out = vec![literal(&format!("{{|{}", html_attrs(&Attr(id.clone(), classes, kvs.clone()))))];
        if !t.caption.1.is_empty() {
            out.push(literal("|+ ") + self.blocks(&t.caption.1, env)?.chomp());
        }
        self.rows(t, &t.head.1, usize::MAX, env, &mut out)?;
        for TableBody(_, row_head, head, rows) in t.bodies {
            self.rows(t, head, usize::MAX, env, &mut out)?;
            self.rows(t, rows, (*row_head).max(0) as usize, env, &mut out)?;
        }
        self.rows(t, &t.foot.1, usize::MAX, env, &mut out)?;
        out.push(literal("|}"));
        Ok(vcat(out) + blankline())
    }

    /// Rows whose first `heads` columns are header cells.
    fn rows(&mut self, t: &Table, rows: &[Row], heads: usize, env: &mut Env, out: &mut Vec<Doc>) -> Result<()> {
        for (Row(attr, _), cells) in rows.iter().zip(place_rows(rows, t.colspecs.len(), heads)) {
            out.push(literal(&format!("|-{}", html_attrs(attr))));
            for c in cells {
                out.push(self.cell(t, c, env)?);
            }
        }
        Ok(())
    }

    fn cell(&mut self, t: &Table, c: PlacedCell, env: &mut Env) -> Result<Doc> {
        let mut attr = c.cell.map(|c| c.0.clone()).unwrap_or_default();
        let mut extra = Vec::new();
        if c.row_span > 1 {
            extra.push(("rowspan".to_string(), c.row_span.to_string()));
        }
        if c.col_span > 1 {
            extra.push(("colspan".to_string(), c.col_span.to_string()));
        }
        let align = match c.cell {
            Some(Cell(_, a, ..)) if *a != Alignment::AlignDefault => *a,
            _ => t.colspecs[c.column].0,
        };
        if let Some(a) = css_align(align) {
            match attr.2.iter_mut().find(|(k, _)| k == "style") {
                Some((_, s)) => *s = format!("text-align: {a}; {};", s.trim_end_matches(';')),
                None => extra.push(("style".to_string(), format!("text-align: {a};"))),
            }
        }
        attr.2.splice(..0, extra);
        let attrs = html_attrs(&attr);
        let mark = if c.is_head { "!" } else { "|" };
        let head = if attrs.is_empty() { mark.to_string() } else { format!("{mark}{attrs}|") };
        let body = self.blocks(c.cell.map_or(&[], |c| &c.4), env)?.chomp();
        Ok(literal(&head) + space() + body)
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for (n, i) in inl.iter().enumerate() {
            out += self.inline(i, env)?;
            // Keeps the bracket from becoming part of a link.
            if let (Inline::Str(s), Some(Inline::Link(..) | Inline::Image(..))) = (i, inl.get(n + 1)) {
                if s.ends_with('[') {
                    out += literal("<nowiki/>");
                }
            }
        }
        Ok(out)
    }

    /// Size and classes of an image.
    fn image_options(&self, attr: &Attr) -> String {
        let mut out = match (pixels(attr, "width", self.opts), pixels(attr, "height", self.opts)) {
            (Some(w), Some(h)) => format!("|{w}x{h}px"),
            (Some(w), None) => format!("|{w}px"),
            (None, Some(h)) => format!("|x{h}px"),
            (None, None) => String::new(),
        };
        if !attr.1.is_empty() {
            out.push_str(&format!("|class={}", attr.1.join(" ")));
        }
        out
    }

    fn thumbnail(&mut self, attr: &Attr, alt: &[Inline], src: &str, title: &str, env: &mut Env) -> Result<Doc> {
        if is_external(src) {
            return Ok(literal(&format!("<nowiki></nowiki>{src}<nowiki></nowiki>")));
        }
        let caption = self.inlines(alt, env)?.render(None);
        let plain = stringify(alt);
        let alt = if title.is_empty() { &plain } else { title };
        let bar = |label: &str, s: &str| if s.is_empty() { String::new() } else { format!("|{label}{s}") };
        let options = self.image_options(attr);
        Ok(literal(&format!("[[File:{src}|thumb|none{options}{}{}]]", bar("alt=", alt), bar("", &caption))))
    }

    fn wrapped(&mut self, open: &str, i: &[Inline], close: &str, env: &mut Env) -> Result<Doc> {
        Ok(literal(open) + self.inlines(i, env)? + literal(close))
    }

    fn text(&self, s: &str) -> String {
        let t = escape_html(s);
        if self.term {
            t.replace(':', "<nowiki>:</nowiki>")
        } else if s.contains("://") {
            format!("<nowiki>{t}</nowiki>")
        } else {
            t.into_owned()
        }
    }

    fn inline(&mut self, i: &Inline, env: &mut Env) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => literal(&self.text(s)),
            Inline::Emph(x) => self.wrapped("''", x, "''", env)?,
            Inline::Strong(x) => self.wrapped("'''", x, "'''", env)?,
            Inline::Underline(x) => self.wrapped("<u>", x, "</u>", env)?,
            Inline::Strikeout(x) => self.wrapped("<s>", x, "</s>", env)?,
            Inline::Superscript(x) => self.wrapped("<sup>", x, "</sup>", env)?,
            Inline::Subscript(x) => self.wrapped("<sub>", x, "</sub>", env)?,
            Inline::SmallCaps(x) | Inline::Cite(_, x) => self.inlines(x, env)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => self.wrapped("‘", x, "’", env)?,
            Inline::Quoted(QuoteType::DoubleQuote, x) => self.wrapped("“", x, "”", env)?,
            Inline::Span(attr, x) => self.wrapped(&format!("<span{}>", html_attrs(attr)), x, "</span>", env)?,
            Inline::Code(_, s) => literal(&format!("<code>{}</code>", escape_html(s))),
            Inline::Space => space(),
            Inline::SoftBreak if !self.prefix.is_empty() => space(),
            Inline::SoftBreak => soft_break_doc(self.opts),
            Inline::LineBreak => literal("<br />\n"),
            Inline::Math(kind, s) => {
                let d = if *kind == MathType::DisplayMath { "block" } else { "inline" };
                literal(&format!("<math display=\"{d}\">{s}</math>"))
            }
            Inline::RawInline(f, s) if f == "html" || f == "mediawiki" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(attr, label, Target(src, _)) => {
                if self.in_link {
                    return self.wrapped(&format!("<span{}>", html_attrs(attr)), label, "</span>", env);
                }
                self.in_link = true;
                let text = self.inlines(label, env);
                self.in_link = false;
                let text = text?.render(None);
                literal(&match &label[..] {
                    [Inline::Str(s)] if s == src && is_external(src) => src.clone(),
                    _ if is_external(src) => format!("[{src} {text}]"),
                    _ => {
                        let page = src.strip_prefix('/').unwrap_or(src);
                        if text == *src {
                            format!("[[{page}]]")
                        } else {
                            format!("[[{page}|{text}]]")
                        }
                    }
                })
            }
            Inline::Image(_, _, Target(src, _)) if is_external(src) => {
                literal(&format!("<nowiki></nowiki>{src}<nowiki></nowiki>"))
            }
            Inline::Image(attr, alt, Target(src, title)) => {
                let alt = self.inlines(alt, env)?.render(None);
                let text = if alt.is_empty() { title } else { &alt };
                let text = if text.is_empty() { String::new() } else { format!("|{text}") };
                literal(&format!("[[File:{src}{}{text}]]", self.image_options(attr)))
            }
            Inline::Note(bs) => {
                let inner = self.blocks(bs, env)?.chomp().render(None);
                self.notes = true;
                literal(&format!("<ref>{inner}</ref>"))
            }
        })
    }
}

/// Whether the first text, after any space, starts with one of `chars`.
fn starts_with(d: &Doc, chars: &[char]) -> bool {
    match d {
        Doc::Text(_, s) => s.starts_with(chars),
        Doc::Concat(v) => {
            let first = v.iter().find(|d| !matches!(d, Doc::BreakingSpace | Doc::CarriageReturn));
            first.is_some_and(|d| starts_with(d, chars))
        }
        _ => false,
    }
}

/// Repeated `#` is accepted, unlike in other URI tests.
fn is_external(src: &str) -> bool {
    is_absolute_uri(&src.replace('#', ""))
}

/// Whether a list can be written with wiki markup rather than HTML tags.
fn is_simple_list(b: &Block) -> bool {
    match b {
        Block::BulletList(items) => items.iter().all(|i| is_simple_item(i)),
        Block::OrderedList(ListAttributes(start, style, _), items) => {
            *start == 1
                && matches!(style, ListNumberStyle::DefaultStyle | ListNumberStyle::Decimal)
                && items.iter().all(|i| is_simple_item(i))
        }
        Block::DefinitionList(items) => items.iter().all(|(_, defs)| defs.iter().all(|d| is_simple_item(d))),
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
