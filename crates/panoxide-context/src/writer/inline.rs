//! Inline elements.

use super::escape::{label, text, url};
use super::{language, Writer};
use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_core::lang::Lang;
use panoxide_core::resource::percent_decode;
use panoxide_core::uri::is_absolute_uri;
use panoxide_core::util::fixed_decimals;
use panoxide_core::{Highlighting, WrapOption};
use panoxide_highlight::Target;
use panoxide_layout::{braces, cr, literal, nest, space, Doc};

impl Writer<'_> {
    pub(super) fn inlines(&mut self, v: &[Inline]) -> Doc {
        let mut doc = Doc::Empty;
        let mut after_break = false;
        for i in v {
            // Spaces at the start of a line would be dropped.
            let blank = match i {
                Inline::Space => true,
                Inline::Str(s) => s.starts_with('\u{A0}'),
                _ => false,
            };
            if after_break && blank {
                doc += "\\strut ";
            }
            doc += self.inline(i);
            after_break = matches!(i, Inline::LineBreak);
        }
        doc
    }

    /// Emphasis by a switch in a group, or for tagged output by a command.
    fn emphasis(&mut self, switch: &'static str, command: &'static str, v: &[Inline]) -> Doc {
        if self.tagging {
            if !self.state.emphasis.iter().any(|(name, _)| *name == command) {
                self.state.emphasis.push((command, switch));
            }
            literal(&format!("\\{command}")) + braces(self.inlines(v))
        } else {
            braces(literal(switch) + space() + self.inlines(v))
        }
    }

    fn command(&mut self, name: &str, v: &[Inline]) -> Doc {
        literal(name) + braces(self.inlines(v))
    }

    fn inline(&mut self, i: &Inline) -> Doc {
        match i {
            Inline::Str(s) => literal(&text(s, self.smart)),
            Inline::Space => space(),
            Inline::SoftBreak => match self.opts.wrap {
                WrapOption::Preserve => cr(),
                _ => space(),
            },
            Inline::LineBreak => literal("\\crlf") + cr(),
            Inline::Emph(v) => self.emphasis("\\em", "emph", v),
            Inline::Strong(v) => self.emphasis("\\bf", "strong", v),
            Inline::SmallCaps(v) => self.emphasis("\\setsmallcaps", "smallcaps", v),
            Inline::Underline(v) => self.command("\\underbar", v),
            Inline::Strikeout(v) => self.command("\\overstrikes", v),
            Inline::Superscript(v) => self.command("\\high", v),
            Inline::Subscript(v) => self.command("\\low", v),
            Inline::Quoted(QuoteType::DoubleQuote, v) => self.command("\\quotation", v),
            Inline::Quoted(QuoteType::SingleQuote, v) => self.command("\\quote", v),
            Inline::Cite(_, v) => self.inlines(v),
            Inline::Code(attr, s) => self.code(attr, s),
            Inline::Math(MathType::InlineMath, s) => literal(&format!("${s}$")),
            Inline::Math(MathType::DisplayMath, s) => {
                literal("\\startformula ") + literal(s) + literal(" \\stopformula") + space()
            }
            Inline::RawInline(format, s) if is_raw(format) => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(_, v, Target(dest, _)) => self.link(v, dest),
            Inline::Image(attr, _, Target(src, _)) => self.image(attr, src),
            Inline::Note(bs) => self.note(bs),
            Inline::Span(attr, v) => self.span(attr, v),
        }
    }

    fn code(&mut self, attr: &Attr, s: &str) -> Doc {
        if matches!(self.opts.highlighting, Highlighting::Style(_)) {
            if let Some(text) = self.highlighted(Target::ContextInline, attr, s) {
                return literal(&text);
            }
        }
        if !s.contains(['{', '}']) {
            return literal(&format!("\\type{{{s}}}"));
        }
        if let Some(c) = "\"'`()-+=%,.:;".chars().find(|c| !s.contains(*c)) {
            return literal(&format!("\\type{c}{s}{c}"));
        }
        let s = s
            .replace('{', "\0")
            .replace('}', "/BTEX\\letterclosebrace /ETEX")
            .replace('\0', "/BTEX\\letteropenbrace /ETEX");
        literal(&format!("\\type[escape=yes]{{{s}}}"))
    }

    fn link(&mut self, v: &[Inline], dest: &str) -> Doc {
        if let [Inline::Str(s)] = v {
            if *s == percent_decode(dest) {
                self.state.urls += 1;
                let n = self.state.urls;
                return literal(&format!("\\useURL[url{n}][{}]\\from[url{n}]", url(dest)));
            }
        }
        let contents = self.inlines(v);
        let target = match dest.strip_prefix('#') {
            Some(id) => label(&text(id, self.smart)),
            None => format!("url({})", url(dest)),
        };
        literal("\\goto") + braces(contents) + literal(&format!("[{target}]"))
    }

    fn image(&self, attr: &Attr, src: &str) -> Doc {
        let mut options = String::new();
        if let Some(c) = attr.1.first() {
            options.push_str(&format!("[{c}]"));
        }
        let sizes: Vec<String> = ["width", "height"]
            .iter()
            .filter_map(|name| Some(format!("{name}={}", self.length(Dimension::from_attr(attr, name)?))))
            .collect();
        if !sizes.is_empty() {
            options.push_str(&format!("[{}]", sizes.join(",")));
        }
        let src = if is_absolute_uri(src) { src.to_string() } else { percent_decode(src) }.replace('\\', "/");
        literal(&format!("{{\\externalfigure[{}]{options}}}", src))
    }

    fn length(&self, d: Dimension) -> String {
        let (n, unit) = match d {
            Dimension::Percent(p) => (p / 100.0, "\\textwidth"),
            Dimension::Pixel(_) => (d.inches(self.opts.dpi as i64), "in"),
            Dimension::Inch(n) => (n, "in"),
            Dimension::Centimeter(n) => (n, "cm"),
            Dimension::Millimeter(n) => (n, "mm"),
            Dimension::Point(n) => (n, "pt"),
            Dimension::Pica(n) => (n, "pc"),
            Dimension::Em(n) => (n, "em"),
        };
        let n = fixed_decimals(n, 5);
        format!("{}{unit}", n.trim_end_matches('0').trim_end_matches('.'))
    }

    fn note(&mut self, bs: &[Block]) -> Doc {
        let contents = nest(2, self.blocks(bs).chomp());
        if has_code_block(bs) {
            // Verbatim text is not possible in an argument.
            literal("\\startbuffer ") + contents + literal("\\stopbuffer\\footnote{\\getbuffer}")
        } else {
            literal("\\footnote") + braces(contents)
        }
    }

    fn span(&mut self, Attr(id, _, kvs): &Attr, v: &[Inline]) -> Doc {
        let mut doc = self.inlines(v);
        let get = |key: &str| kvs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        match get("dir") {
            Some("rtl") => doc = braces(literal("\\righttoleft ") + doc),
            Some("ltr") => doc = braces(literal("\\lefttoright ") + doc),
            _ => {}
        }
        if let Some(lang) = get("lang").and_then(|l| Lang::parse_or_warn(l, self.env)) {
            doc = braces(literal(&format!("\\language[{}]", language(&lang))) + doc);
        }
        if id.is_empty() {
            doc
        } else {
            literal(&format!("\\reference[{id}]{{}}")) + doc
        }
    }
}

pub(super) fn is_raw(format: &str) -> bool {
    matches!(format, "tex" | "context")
}

/// Whether blocks contain verbatim text outside of tables and the like.
fn has_code_block(bs: &[Block]) -> bool {
    struct V(bool);
    impl panoxide_core::walk::Visitor for V {
        fn block(&mut self, b: &mut Block) {
            self.0 |= matches!(b, Block::CodeBlock(..));
        }
    }
    let mut v = V(false);
    panoxide_core::walk::Visitor::blocks(&mut v, &mut bs.to_vec());
    v.0
}
