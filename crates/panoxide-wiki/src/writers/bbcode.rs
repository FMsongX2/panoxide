//! BBCode in the dialects of several forum programs.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::stringify;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::{blankline, cr, literal, space, Doc};
use panoxide_writer::SimpleTable;

#[derive(Clone, Copy, PartialEq)]
enum Flavor {
    Standard,
    FluxBb,
    Hubzilla,
    PhpBb,
    Steam,
    Xenforo,
}

use Flavor::*;

macro_rules! writers {
    ($($f:ident => $flavor:expr, $name:literal;)*) => {$(
        #[doc = concat!("Writes `", $name, "`.")]
        pub fn $f(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
            write(doc, opts, env, $flavor)
        }
    )*};
}

writers! {
    write_bbcode => Standard, "bbcode";
    write_bbcode_fluxbb => FluxBb, "bbcode_fluxbb";
    write_bbcode_hubzilla => Hubzilla, "bbcode_hubzilla";
    write_bbcode_phpbb => PhpBb, "bbcode_phpbb";
    write_bbcode_steam => Steam, "bbcode_steam";
    write_bbcode_xenforo => Xenforo, "bbcode_xenforo";
}

fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, flavor: Flavor) -> Result<Output> {
    let mut w = Writer { flavor, notes: Vec::new(), in_list: false };
    let mut body = w.blocks(&doc.blocks, env)?;
    if !w.notes.is_empty() {
        body += blankline() + w.rule();
        for note in std::mem::take(&mut w.notes) {
            body += blankline() + note;
        }
    }
    standalone(doc, opts, env, &mut w, Writer::blocks, Writer::inlines, body, false)
}

struct Writer {
    flavor: Flavor,
    notes: Vec<Doc>,
    in_list: bool,
}

/// `[tag=value]doc[/tag]`.
fn tag(name: &str, value: Option<&str>, doc: Doc) -> Doc {
    let open = match value {
        Some(v) => format!("[{name}={v}]"),
        None => format!("[{name}]"),
    };
    literal(&open) + doc + literal(&format!("[/{name}]"))
}

impl Writer {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for b in bs {
            out += self.block(b, env)?;
        }
        Ok(out)
    }

    fn rule(&self) -> Doc {
        literal(match self.flavor {
            Standard | FluxBb | PhpBb => "* * *",
            Hubzilla | Steam | Xenforo => "[hr]",
        })
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) | Block::Para(i) => self.inlines(i, env)? + blankline(),
            Block::LineBlock(lines) => self.inlines(&joined_lines(lines), env)? + blankline(),
            Block::CodeBlock(Attr(_, classes, _), code) => {
                let lang = classes.first().filter(|_| self.flavor != FluxBb).map(|c| &c[..]);
                tag("code", lang, literal(code) + cr()) + blankline()
            }
            Block::RawBlock(f, s) if f == "bbcode" => literal(s) + blankline(),
            Block::RawBlock(..) => Doc::Empty,
            Block::BlockQuote(_) if self.flavor == FluxBb && self.in_list => Doc::Empty,
            Block::BlockQuote(bs) => {
                let text = trim_blank(self.blocks(bs, env)?);
                literal("[quote]") + cr() + text + cr() + literal("[/quote]") + blankline()
            }
            Block::Header(level, _, i) => {
                let text = self.inlines(i, env)?;
                self.heading((*level).max(1), text) + blankline()
            }
            Block::HorizontalRule => blankline() + self.rule() + blankline(),
            Block::BulletList(items) => {
                let name = if self.flavor == Hubzilla { "ul" } else { "list" };
                self.list(name, None, items, env)? + blankline()
            }
            Block::OrderedList(ListAttributes(_, style, _), items) => {
                let (name, value) = self.list_type(*style);
                self.list(name, value, items, env)? + blankline()
            }
            Block::DefinitionList(items) => self.definitions(items, env)? + blankline(),
            Block::Figure(_, Caption(_, caption), bs) => {
                self.blocks(bs, env)?.chomp() + cr() + self.blocks(caption, env)? + blankline()
            }
            Block::Div(attr, bs) => {
                let text = trim_blank(self.blocks(bs, env)?);
                self.attributes(attr, true, text) + blankline()
            }
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)? + blankline(),
        })
    }

    fn heading(&self, level: i64, text: Doc) -> Doc {
        match (self.flavor, level) {
            (Standard | FluxBb | PhpBb, 1) => tag("u", None, tag("b", None, text)),
            (Standard | FluxBb | PhpBb, 2) => tag("b", None, text),
            (Standard | FluxBb | PhpBb, 3) => tag("u", None, text),
            (Standard | FluxBb | PhpBb, _) => text,
            (Hubzilla, n) => tag(&format!("h{}", n.min(6)), None, text),
            (Steam, n) => tag(&format!("h{}", n.min(3)), None, text),
            (Xenforo, n) => tag("heading", Some(&n.to_string()), text),
        }
    }

    fn list_type(&self, style: ListNumberStyle) -> (&'static str, Option<&'static str>) {
        use ListNumberStyle::*;
        match (self.flavor, style) {
            (Steam, _) => ("olist", None),
            (Hubzilla, DefaultStyle | Example) => ("ol", None),
            (Standard | PhpBb, Example) => ("list", None),
            (FluxBb, LowerAlpha | UpperAlpha) => ("list", Some("a")),
            (FluxBb | Xenforo, _) => ("list", Some("1")),
            (_, LowerAlpha) => ("list", Some("a")),
            (_, UpperAlpha) => ("list", Some("A")),
            (_, LowerRoman) => ("list", Some("i")),
            (_, UpperRoman) => ("list", Some("I")),
            (_, DefaultStyle | Decimal) => ("list", Some("1")),
        }
    }

    fn list(&mut self, name: &str, value: Option<&str>, items: &[Vec<Block>], env: &mut Env) -> Result<Doc> {
        let outer = std::mem::replace(&mut self.in_list, true);
        let mut out = cr();
        for it in items {
            out += literal("[*]") + trim_blank(self.blocks(it, env)?) + cr();
        }
        self.in_list = outer;
        Ok(tag(name, value, out))
    }

    fn definitions(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        if self.flavor != Hubzilla {
            for (term, defs) in items {
                let term = match self.inlines(term, env)? {
                    Doc::Empty => Doc::Empty,
                    t => t + cr(),
                };
                out += term + self.list("list", None, defs, env)? + cr();
            }
            return Ok(out);
        }
        for (term, defs) in items {
            out += literal("[*= ") + self.inlines(term, env)? + literal("]") + cr();
            for d in defs {
                out += trim_blank(self.blocks(d, env)?) + cr();
            }
        }
        Ok(literal("[dl terms=\"b\"]") + cr() + out + literal("[/dl]"))
    }

    /// Encloses text in the tags for the classes and attributes of an element, in alphabetical order.
    fn attributes(&self, Attr(_, classes, kvs): &Attr, block: bool, text: Doc) -> Doc {
        let f = self.flavor;
        let class = |c: &str| classes.iter().any(|x| x == c);
        let value = |k: &str| kvs.iter().find(|(x, _)| x == k).map(|(_, v)| &v[..]);
        let aligned = |c: &str| block && class(c) && matches!(f, Standard | Hubzilla | Xenforo);
        let mut text = text;
        let spoiler = value("spoiler").filter(|_| block);
        if spoiler.is_some() || class("spoiler") {
            match f {
                Standard | Hubzilla | Xenforo if block => {
                    let name = spoiler.map(|s| s.replace(['[', ']'], ""));
                    text = tag("spoiler", name.as_deref(), text);
                }
                Steam if block => text = tag("spoiler", None, text),
                Xenforo => text = tag("ispoiler", None, text),
                _ => {}
            }
        }
        if let Some(size) = value("size").filter(|s| is_positive(s)) {
            if matches!(f, Standard | Hubzilla | Xenforo) {
                text = tag("size", Some(size), text);
            }
        }
        for side in ["right", "left"] {
            if aligned(side) && f != Hubzilla {
                text = tag(side, None, text);
            }
        }
        if let (Some(font), Hubzilla | Xenforo) = (value("font"), f) {
            text = tag("font", Some(font), text);
        }
        if let (Some(color), true) = (value("color"), f != Steam) {
            text = tag("color", Some(color), text);
        }
        if aligned("center") {
            text = tag("center", None, trim_start(text));
        }
        text
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<Doc> {
        let caption = match self.blocks(&t.caption.1, env)?.chomp() {
            Doc::Empty => Doc::Empty,
            c => c + cr(),
        };
        if matches!(self.flavor, FluxBb | PhpBb) {
            return Ok(caption + literal("(TABLE)"));
        }
        let header = !t.head.1.is_empty();
        let t = SimpleTable::new(t);
        if !t.rows.iter().chain([&t.header]).flatten().all(|c| is_line(c)) {
            env.warn("Not rendering table with cells that contain more than a line of text");
            return Ok(caption);
        }
        let mut out = cr();
        if header {
            out += self.row("th", &t.header, env)?;
        }
        for r in &t.rows {
            out += self.row("td", r, env)?;
        }
        Ok(caption + tag("table", None, out))
    }

    fn row(&mut self, name: &str, cells: &[Vec<Block>], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for c in cells {
            out += tag(name, None, self.blocks(c, env)?.chomp());
        }
        Ok(tag("tr", None, out) + cr())
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for i in inl {
            out += self.inline(i, env)?;
        }
        Ok(out)
    }

    fn verbatim(&self, s: &str) -> Doc {
        match self.flavor {
            Standard | FluxBb | PhpBb => literal(s),
            Hubzilla => tag("code", None, literal(s)),
            Steam => tag("noparse", None, literal(s)),
            Xenforo => tag("icode", None, literal(s)),
        }
    }

    fn inline(&mut self, i: &Inline, env: &mut Env) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => literal(&to_ascii_punctuation(s)),
            Inline::Emph(x) => tag("i", None, self.inlines(x, env)?),
            Inline::Strong(x) => tag("b", None, self.inlines(x, env)?),
            Inline::Underline(x) => tag("u", None, self.inlines(x, env)?),
            Inline::Strikeout(x) => {
                let name = if self.flavor == Steam { "strike" } else { "s" };
                tag(name, None, self.inlines(x, env)?)
            }
            Inline::Superscript(x) | Inline::Subscript(x) | Inline::SmallCaps(x) | Inline::Cite(_, x) => {
                self.inlines(x, env)?
            }
            Inline::Quoted(QuoteType::SingleQuote, x) => literal("'") + self.inlines(x, env)? + literal("'"),
            Inline::Quoted(QuoteType::DoubleQuote, x) => literal("\"") + self.inlines(x, env)? + literal("\""),
            Inline::Span(attr, x) => {
                let text = self.inlines(x, env)?;
                self.attributes(attr, false, text)
            }
            Inline::Code(_, s) => self.verbatim(s),
            Inline::Space => space(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => cr(),
            Inline::Math(MathType::InlineMath, s) => self.verbatim(&format!("${s}$")),
            Inline::Math(MathType::DisplayMath, s) => {
                let lang = (self.flavor != FluxBb).then_some("latex");
                tag("code", lang, literal(&format!("$${s}$$")) + cr())
            }
            Inline::RawInline(f, s) if f == "bbcode" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(_, label, Target(src, _)) => {
                let text = self.inlines(label, env)?;
                let plain = matches!(&label[..], [Inline::Str(_)]);
                let mail = src.strip_prefix("mailto:").filter(|_| !matches!(self.flavor, Hubzilla | Steam));
                match mail {
                    Some(m) if plain && stringify(label) == m => tag("email", None, literal(m)),
                    Some(m) => tag("email", Some(m), text),
                    None if src.is_empty() => tag("url", None, text),
                    None if plain && escape_uri(&stringify(label)) == *src => tag("url", None, literal(src)),
                    None => tag("url", Some(src), text),
                }
            }
            Inline::Image(attr, alt, Target(src, title)) => {
                let alt = match self.flavor {
                    FluxBb => self.inlines(alt, env)?.render(None),
                    _ => to_ascii_punctuation(&stringify(alt)),
                };
                self.image(attr, alt.trim_matches(' '), src, title)
            }
            Inline::Note(bs) => {
                let marker = format!("({})", self.notes.len() + 1);
                let text = trim_blank(self.blocks(bs, env)?);
                self.notes.push(literal(&marker) + space() + text);
                literal(&marker)
            }
        })
    }

    fn image(&self, Attr(_, _, kvs): &Attr, alt: &str, src: &str, title: &str) -> Doc {
        let mut params = String::new();
        match self.flavor {
            Steam => return Doc::Empty,
            PhpBb => {}
            FluxBb => {
                let alt = alt.replace(['[', ']'], "");
                if !alt.is_empty() {
                    params = format!("={alt}");
                }
            }
            Standard | Hubzilla | Xenforo => {
                let mut put = |k: &str, v: &str| {
                    if !v.is_empty() {
                        params.push_str(&format!(" {k}=\"{v}\""));
                    }
                };
                put("alt", alt);
                put("title", title);
                if self.flavor != Xenforo {
                    for (k, v) in kvs {
                        if (k == "width" || k == "height") && v.bytes().all(|b| b.is_ascii_digit()) {
                            put(k, v);
                        }
                    }
                }
            }
        }
        literal(&format!("[img{params}]{src}[/img]"))
    }
}

/// Whether `s` is a positive integer: decimal, hexadecimal, octal or binary,
/// with optional spaces and parentheses around it.
fn is_positive(s: &str) -> bool {
    let mut s = s.trim();
    while let Some(r) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        s = r.trim();
    }
    let lower = s.to_ascii_lowercase();
    let (digits, radix) = match lower.get(..2) {
        Some("0x") => (&lower[2..], 16),
        Some("0o") => (&lower[2..], 8),
        Some("0b") => (&lower[2..], 2),
        _ => (&lower[..], 10),
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)) && digits.chars().any(|c| c != '0')
}
