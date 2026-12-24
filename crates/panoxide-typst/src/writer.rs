//! Typst writer.

mod properties;
mod tables;
mod text;

use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_core::lang::Lang;
use panoxide_core::translations::{self, Term};
use panoxide_core::util::{stringify, stringify_meta};
use panoxide_core::walk::{walk_inline, walk_meta, Visitor};
use panoxide_core::{ext, resource, CaptionPosition, Env, Highlighting, Output, Result, WrapOption, WriterOptions};
use panoxide_highlight::Target as Highlight;
use panoxide_layout::{blankline, cr, hang, inside, literal, nest, nowrap, space, Doc};
use panoxide_template::{finish, meta_context, Context};
use panoxide_writer::numbers::show_short;
use panoxide_writer::show_dimension;
use properties::{list, Properties};

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    smart: bool,
    /// In the term of a definition list, where colons are escaped.
    in_term: bool,
    /// Classes and entry spacing of the last formatted bibliography.
    bibliography: Option<Attr>,
    /// Code was written with the functions of the highlighter.
    highlighted: bool,
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w =
        Writer { opts, env, smart: opts.has(ext::SMART), in_term: false, bibliography: None, highlighted: false };
    let mut context = Context::new();
    if opts.standalone() {
        let cell = std::cell::RefCell::new(&mut w);
        context = meta_context(&doc.meta, &mut |bs| cell.borrow_mut().blocks(bs), &mut |is| {
            Ok(cell.borrow_mut().inlines(is)?.chomp())
        })?;
    }
    let body = w.blocks(&doc.blocks)?;
    if opts.standalone() {
        w.variables(doc, &mut context)?;
    }
    finish(opts, env, body, context)
}

/// Collects the keys of citations.
#[derive(Default)]
struct Keys(Vec<String>);

impl Visitor for Keys {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        for i in inlines {
            if let Inline::Cite(citations, _) = i {
                self.0.extend(citations.iter().map(|c| c.id.clone()));
            }
            walk_inline(self, i);
        }
    }
}

impl Writer<'_> {
    fn variables(&mut self, doc: &Pandoc, context: &mut Context) -> Result<()> {
        let opts = self.opts;
        let lang = match doc.meta.get("lang") {
            None | Some(MetaValue::MetaList(_) | MetaValue::MetaMap(_)) => None,
            Some(l) => Some(stringify_meta(l)).filter(|l| !l.is_empty()),
        };
        let parsed = lang.as_deref().and_then(|l| Lang::parse_or_warn(l, self.env));
        // Terms are in English if there is no valid language.
        let lang = parsed.as_ref().map(|l| [Some(&l.language), l.script.as_ref(), l.region.as_ref()]);
        let lang = lang.map(|tags| tags.into_iter().flatten().cloned().collect::<Vec<_>>().join("-"));
        if let Some(l) = parsed {
            context.set("lang", l.language);
            if let Some(region) = l.region {
                context.set("region", region);
            }
        }
        if !context.contains("abstract-title") {
            let title = translations::term(self.env, lang.as_deref(), Term::Abstract);
            if !title.is_empty() {
                context.set("abstract-title", title);
            }
        }
        if let Some(nocite @ (MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_))) = doc.meta.get("nocite") {
            let mut keys = Keys::default();
            walk_meta(&mut keys, &mut nocite.clone());
            if keys.0.iter().any(|k| k == "*") {
                context.define("full-bibliography", true);
            }
            keys.0.retain(|k| k != "*");
            context.define("nocite-ids", keys.0);
        }
        if let Some(Attr(_, classes, kvs)) = self.bibliography.take() {
            context.define("csl-settings", true);
            if classes.iter().any(|c| c == "hanging-indent") {
                context.define("csl-hanging-indent", "1.5em");
            }
            if let Some((_, n)) = kvs.iter().find(|(k, n)| k == "entry-spacing" && n.parse::<f64>().is_ok()) {
                context.define("csl-entry-spacing", format!("{n}em"));
            }
        }
        let position = |p| if p == CaptionPosition::Above { "top" } else { "bottom" };
        context.define("table-caption-position", position(opts.table_caption_position));
        context.define("figure-caption-position", position(opts.figure_caption_position));
        context.define("toc", opts.table_of_contents);
        context.define("toc-depth", opts.toc_depth.to_string());
        context.define("smart", self.smart);
        context.define("citations", opts.has(ext::CITATIONS));
        context.define("page-numbering", "1");
        if opts.number_sections {
            context.define("section-numbering", "1.1.1.1.1");
        }
        if self.highlighted {
            if let Highlighting::Style(name) = &opts.highlighting {
                let style = panoxide_highlight::style(name).map_err(panoxide_core::Error::Option)?;
                context.define("highlighting-definitions", panoxide_highlight::style_to_typst(&style));
            }
        }
        Ok(())
    }

    /// The label of an element: its `typst-label` attribute or its identifier.
    fn id<'b>(&self, attr: &'b Attr) -> &'b str {
        attr.2.iter().find(|(k, _)| k == "typst-label").map_or(&attr.0, |(_, v)| v)
    }

    fn blocks(&mut self, blocks: &[Block]) -> Result<Doc> {
        let mut out = Doc::Empty;
        for b in blocks {
            out = out.above(self.block(b)?);
        }
        Ok(out)
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i)?,
            Block::Para(i) => self.inlines(i)? + blankline(),
            Block::LineBlock(lines) => self.inlines(&lines.join(&Inline::LineBreak))? + blankline(),
            Block::HorizontalRule => blankline() + "#divider()" + blankline(),
            Block::Header(level, attr, title) => self.header(*level, attr, title)?,
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, text) if format == "typst" => literal(text),
            Block::RawBlock(..) => Doc::Empty,
            Block::BlockQuote(bs) => {
                let body = self.blocks(bs)?.chomp();
                literal("#quote(block: true)[") + cr() + body + cr() + "]" + blankline()
            }
            Block::BulletList(items) => {
                let body = self.items("-", items)?;
                body + blankline()
            }
            Block::OrderedList(ListAttributes(start, style, delim), items) => {
                let body = self.items("+", items)?;
                let default = *start == 1
                    && matches!(
                        (style, delim),
                        (ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim)
                            | (ListNumberStyle::Decimal, ListNumberDelim::Period)
                    );
                if default {
                    body + blankline()
                } else {
                    let number = match style {
                        ListNumberStyle::DefaultStyle | ListNumberStyle::Example | ListNumberStyle::Decimal => "1",
                        ListNumberStyle::LowerRoman => "i",
                        ListNumberStyle::UpperRoman => "I",
                        ListNumberStyle::LowerAlpha => "a",
                        ListNumberStyle::UpperAlpha => "A",
                    };
                    let numbering = match delim {
                        ListNumberDelim::DefaultDelim | ListNumberDelim::Period => format!("{number}."),
                        ListNumberDelim::OneParen => format!("{number})"),
                        ListNumberDelim::TwoParens => format!("({number})"),
                    };
                    let set = literal(&format!("#set enum(numbering: \"{numbering}\", start: {start})"));
                    literal("#block[") + cr() + set + cr() + body.chomp() + cr() + "]" + blankline()
                }
            }
            Block::DefinitionList(items) => {
                let end = if items.iter().all(|(_, definitions)| is_tight(definitions)) { cr() } else { blankline() };
                let mut out = Doc::Empty;
                for (term, definitions) in items {
                    let outer = std::mem::replace(&mut self.in_term, true);
                    let term = self.inlines(term);
                    self.in_term = outer;
                    let start = literal("/ ") + nowrap(term?) + ": ";
                    if let [d] = &definitions[..] {
                        if let [Block::Plain(i)] = &d[..] {
                            out += hang(4, start, self.inlines(i)?) + end.clone();
                            continue;
                        }
                    }
                    out += start;
                    let mut body = Doc::Empty;
                    for d in definitions {
                        let d = self.blocks(d)?;
                        if !d.is_empty() {
                            body += d.chomp() + blankline();
                        }
                    }
                    let body = body.chomp();
                    out += literal("#block[") + cr() + body + cr() + "]" + end.clone();
                }
                out + blankline()
            }
            Block::Table(..) => match b.as_table() {
                Some(t) => self.table(&t)?,
                None => Doc::Empty,
            },
            Block::Figure(attr, Caption(_, caption), body) => {
                let caption = self.blocks(caption)?.chomp();
                let content = match &body[..] {
                    [Block::Plain(i) | Block::Para(i)] if matches!(i[..], [Inline::Image(..)]) => match &i[0] {
                        Inline::Image(attr, alt, target) => self.image(attr, alt, target),
                        _ => Doc::Empty,
                    },
                    _ => inside("[", "]", self.blocks(body)?),
                };
                let caption = literal("caption: [") + cr() + nest(2, caption) + cr() + "]";
                let label = text::label(self.id(attr));
                let figure = literal("#figure(") + nest(2, content + "," + cr() + caption) + cr() + ")";
                figure.above(label) + blankline()
            }
            Block::Div(attr, body) if matches!(body.first(), Some(Block::Header(_, a, _)) if a.0.is_empty()) => {
                // A section: its heading takes over the identifier.
                let mut out = Doc::Empty;
                if let Some(Block::Header(level, a, title)) = body.first() {
                    out = self.header(*level, &Attr(attr.0.clone(), a.1.clone(), a.2.clone()), title)?;
                }
                out.above(self.blocks(&body[1..])?)
            }
            Block::Div(attr, body) => {
                if attr.1.iter().any(|c| c == "csl-bib-body") {
                    self.bibliography = Some(attr.clone());
                }
                let mut p = Properties::new(attr);
                p.add_lang_first(attr);
                let start = if p.element.is_empty() {
                    literal("#block[")
                } else {
                    literal("#block(") + list(&p.element) + ")["
                };
                let set_text =
                    if p.text.is_empty() { Doc::Empty } else { literal("#set text(") + list(&p.text) + ");" };
                let label = text::label(self.id(attr));
                let end = if label.is_empty() { literal("]") } else { literal("]") + space() + label };
                start + cr() + set_text.above(self.blocks(body)?) + cr() + end
            }
        })
    }

    fn header(&mut self, level: i64, attr: &Attr, title: &[Inline]) -> Result<Doc> {
        let text = self.inlines(title)?;
        let has = |c: &str| attr.1.iter().any(|x| x == c);
        let label = text::label(self.id(attr));
        let mut options = format!("level: {level}");
        if has("unlisted") {
            options.push_str(", outlined: false");
        }
        if has("unnumbered") {
            options.push_str(", numbering: none");
        }
        let heading = if has("unlisted") || has("unnumbered") {
            literal(&format!("#heading({options})[")) + text + "]"
        } else {
            literal(&"=".repeat(level.max(0) as usize)) + " " + nowrap(text)
        };
        Ok(heading + cr() + label)
    }

    fn code_block(&mut self, attr: &Attr, code: &str) -> Doc {
        if let Some(highlighted) = self.highlight(Highlight::TypstBlock, attr, code) {
            return literal(&highlighted);
        }
        let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(if longest >= 3 { longest + 1 } else { 3 });
        let lang = if self.opts.highlighting == Highlighting::None { "" } else { attr.1.first().map_or("", |c| c) };
        literal(&format!("{fence}{lang}")) + cr() + literal(code) + cr() + literal(&fence) + blankline()
    }

    /// Code marked up for a highlighting style, if one was chosen.
    fn highlight(&mut self, target: Highlight, attr: &Attr, code: &str) -> Option<String> {
        if !matches!(self.opts.highlighting, Highlighting::Style(_)) {
            return None;
        }
        match panoxide_highlight::try_format(target, attr, code, "") {
            Ok(s) => {
                self.highlighted |= s.is_some();
                s
            }
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                None
            }
        }
    }

    fn items(&mut self, marker: &str, items: &[Vec<Block>]) -> Result<Doc> {
        let tight = is_tight(items);
        let mut out = Doc::Empty;
        for item in items {
            out += hang(2, literal(marker) + space(), self.blocks(item)?.chomp());
            out += if tight { cr() } else { blankline() };
        }
        Ok(out)
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Result<Doc> {
        let mut out = Doc::Empty;
        let mut after_space = false;
        for (n, i) in inlines.iter().enumerate() {
            out += match i {
                Inline::Str(s) => text::text(s, self.smart, self.in_term, after_space),
                // A label needs something to be attached to.
                Inline::Span(attr, _) if n == 0 && !text::label(self.id(attr)).is_empty() => {
                    literal("\u{200b}") + self.inline(i)?
                }
                i => self.inline(i)?,
            };
            // Only every other one of adjacent spaces counts.
            after_space = !after_space && matches!(i, Inline::Space | Inline::SoftBreak | Inline::LineBreak);
        }
        Ok(out)
    }

    /// `#name[...]`
    fn function(&mut self, name: &str, inlines: &[Inline]) -> Result<Doc> {
        let mut body = self.inlines(inlines)?;
        // Content starts like a line, so that the first character is escaped.
        let first = match &mut body {
            Doc::Concat(v) => &mut v[0],
            d => d,
        };
        if let Doc::AfterBreak(s) = first {
            *first = literal(s);
        }
        Ok(literal(&format!("#{name}[")) + body + "]")
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => text::text(s, self.smart, self.in_term, true),
            Inline::Emph(x) => self.function("emph", x)?,
            Inline::Strong(x) => self.function("strong", x)?,
            Inline::Underline(x) => self.function("underline", x)?,
            Inline::Strikeout(x) => self.function("strike", x)?,
            Inline::Superscript(x) => self.function("super", x)?,
            Inline::Subscript(x) => self.function("sub", x)?,
            Inline::SmallCaps(x) => self.function("smallcaps", x)?,
            Inline::Span(attr, x) => {
                let mut p = Properties::new(attr);
                p.add_lang_first(attr);
                let mut body = self.inlines(x)?;
                if !p.text.is_empty() {
                    body = literal("#text(") + list(&p.text) + ")[" + body + "]";
                }
                if attr.1.iter().any(|c| c == "mark") {
                    body = literal("#highlight[") + body + "]";
                }
                body + text::label(self.id(attr))
            }
            Inline::Quoted(q, x) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote if self.smart => ("'", "'"),
                    QuoteType::DoubleQuote if self.smart => ("\"", "\""),
                    QuoteType::SingleQuote => ("‘", "’"),
                    QuoteType::DoubleQuote => ("“", "”"),
                };
                literal(open) + self.inlines(x)? + close
            }
            Inline::Cite(citations, _) if self.opts.has(ext::CITATIONS) => {
                let mut out = Doc::Empty;
                for c in citations {
                    out += self.citation(c)?;
                }
                out
            }
            Inline::Cite(_, x) => self.inlines(x)?,
            Inline::Code(attr, code) => self.code(attr, code),
            Inline::Space => space(),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => cr(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => space() + "\\" + space(),
            Inline::Math(kind, tex) => self.math(*kind, tex),
            Inline::RawInline(format, text) if format == "typst" => literal(text),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(attr, x, Target(src, _)) => self.link(attr, x, src)?,
            Inline::Image(attr, alt, target) => literal("#box(") + self.image(attr, alt, target) + ")",
            Inline::Note(blocks) => literal("#footnote[") + self.blocks(blocks)?.chomp() + "]",
        })
    }

    fn code(&mut self, attr: &Attr, code: &str) -> Doc {
        if let Some(highlighted) = self.highlight(Highlight::TypstInline, attr, code) {
            return literal(&highlighted);
        }
        let lang = attr.1.first().filter(|_| self.opts.highlighting != Highlighting::None);
        match lang {
            Some(lang) => literal(&format!("#raw(lang:{}, {})", text::string(lang), text::string(code))),
            None if code.contains('`') => literal(&format!("#raw({})", text::string(code))),
            None => literal(&format!("`{code}`")),
        }
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Doc {
        let display = kind == MathType::DisplayMath;
        match panoxide_math::tex_to_typst(kind, tex) {
            Ok(math) => {
                let label = tex.find("\\label{").and_then(|i| {
                    let rest = &tex[i + "\\label{".len()..];
                    rest.find('}').map(|end| text::label(&rest[..end]))
                });
                let math = if display { format!("$ {math} $") } else { format!("${math}$") };
                literal(&math) + label.unwrap_or_default()
            }
            Err(e) => {
                let reason: String = e.lines().map(|l| format!("\n  {l}")).collect();
                let colon = if reason.is_empty() { "" } else { ":" };
                self.env.warn(format!("Could not convert TeX math {tex}, rendering as TeX{colon}{reason}"));
                let dollars = if display { "$$" } else { "$" };
                text::text(&format!("{dollars}{tex}{dollars}"), self.smart, self.in_term, true)
            }
        }
    }

    fn citation(&mut self, c: &Citation) -> Result<Doc> {
        let suffix = match &c.suffix[..] {
            [Inline::Str(comma), Inline::Space, rest @ ..] if comma == "," => rest,
            all => all,
        };
        let supplement = if suffix.is_empty() { None } else { Some(self.inlines(suffix)?) };
        let form = match c.mode {
            CitationMode::NormalCitation => {
                if let Some(key) = text::reference(&c.id) {
                    let supplement = supplement.map_or(Doc::Empty, |s| inside("[", "]", s));
                    return Ok(literal(&key) + supplement);
                }
                ""
            }
            CitationMode::AuthorInText => ", form: \"prose\"",
            CitationMode::SuppressAuthor => ", form: \"year\"",
        };
        let supplement = supplement.map_or(Doc::Empty, |s| inside(", supplement: [", "]", s));
        let cite = literal(&format!("#cite({}{form}", text::label_expr(&c.id))) + supplement + ")";
        Ok(if c.mode == CitationMode::SuppressAuthor { inside("(", ")", cite) } else { cite })
    }

    fn link(&mut self, attr: &Attr, label: &[Inline], src: &str) -> Result<Doc> {
        let is_ref = attr.2.iter().any(|(k, v)| k == "reference-type" && v == "ref");
        let target = match src.strip_prefix('#') {
            Some(id) if is_ref => {
                return Ok(match text::reference(id) {
                    Some(key) => literal(&key),
                    None => literal(&format!("#ref({})", text::label_expr(id))),
                });
            }
            Some(id) => text::label_expr(id),
            None => text::string(src),
        };
        let link = literal(&format!("#link({target})"));
        Ok(match label {
            [Inline::Str(s)] if s == src => link,
            _ => link + "[" + nowrap(self.inlines(label)?) + "]",
        })
    }

    /// A call of `image`, without a hash.
    fn image(&mut self, attr: &Attr, alt: &[Inline], Target(src, _): &Target) -> Doc {
        let source =
            if src.starts_with("data:") { self.bytes(src) } else { text::string(&resource::percent_decode(src)) };
        let mut out = format!("image({source}");
        for name in ["height", "width"] {
            let size = Dimension::from_attr(attr, name).map(|d| match d {
                Dimension::Pixel(n) => format!("{}in", show_short(n as f64 / f64::from(self.opts.dpi))),
                d => show_dimension(&d),
            });
            if let Some(size) = size {
                out.push_str(&format!(", {name}: {size}"));
            }
        }
        let alt = match attr.2.iter().find(|(k, _)| k == "alt") {
            Some((_, alt)) => Some(alt.clone()).filter(|a| !a.is_empty()),
            None if alt.is_empty() => None,
            None => Some(stringify(alt)),
        };
        if let Some(alt) = alt {
            out.push_str(&format!(", alt: {}", text::string(&alt)));
        }
        out.push(')');
        literal(&out)
    }

    /// The contents of a `data:` URI.
    fn bytes(&mut self, uri: &str) -> String {
        let (data, mime) = resource::fetch(uri, self.env).unwrap_or_default();
        if mime.as_deref() == Some("image/svg+xml") {
            if let Ok(svg) = std::str::from_utf8(&data) {
                return format!("bytes({})", text::string(svg));
            }
        }
        let numbers: Vec<String> = data.iter().map(u8::to_string).collect();
        format!("bytes(({}))", numbers.join(","))
    }
}

/// Whether all items start with plain text or are tight lists.
fn is_tight(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match &i[..] {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(x) | Block::OrderedList(_, x)] => is_tight(x),
        _ => false,
    })
}
