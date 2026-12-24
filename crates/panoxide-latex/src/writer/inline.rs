//! Inline elements.

use super::block::without_line_breaks;
use super::escape::{file_name, label, url, Context as Esc};
use super::*;
use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_core::resource::percent_decode;
use panoxide_core::util::{fixed_decimals, stringify};
use panoxide_core::{CiteMethod, WrapOption};
use panoxide_layout::{braces, cr, hsep, literal, nest, space};
use unicode_normalization::UnicodeNormalization;

/// What is left out of a short title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    /// Footnotes.
    Notes,
    /// Footnotes, images and anchors.
    Heading,
}

/// Environments that contain a displayed formula and must not be put in `\[..\]`.
const MATH_ENVIRONMENTS: &[&str] = &[
    "align",
    "align*",
    "alignat",
    "alignat*",
    "displaymath",
    "eqnarray",
    "equation",
    "equation*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "multline",
    "multline*",
    "dmath",
    "dmath*",
    "dgroup",
    "dgroup*",
    "darray",
    "darray*",
    "subequations",
];

impl Writer<'_> {
    pub(super) fn inlines(&mut self, v: &[Inline]) -> Doc {
        if self.cell == CellMode::Simple && v.contains(&Inline::LineBreak) {
            return self.stacked_lines(v);
        }
        let mut doc = Doc::Empty;
        let leading = v.iter().take_while(|i| **i == Inline::LineBreak).count();
        for _ in 0..leading {
            doc += literal("\\hfill\\break") + cr();
        }
        if leading > 0 {
            self.empty_line = false;
        }
        let mut previous: Option<&Inline> = None;
        for i in &v[leading..] {
            match (previous, i) {
                (Some(Inline::LineBreak), Inline::Str(s)) if s.starts_with('\u{A0}') => doc += "\\strut ",
                (Some(Inline::Str(s)), Inline::Quoted(..)) if s.ends_with(is_quote) => doc += "\\,",
                (Some(Inline::Quoted(..)), Inline::Str(s)) if s.starts_with(is_quote) => doc += "\\,",
                _ => {}
            }
            if is_span(i, "csl-right-inline") {
                doc += "%";
            }
            doc += self.inline(i);
            previous = Some(i);
        }
        doc
    }

    /// Lines in a table cell where `\\` would end the row.
    fn stacked_lines(&mut self, v: &[Inline]) -> Doc {
        let mut lines = Vec::new();
        let mut rest = v;
        while !rest.is_empty() {
            let end = rest.iter().position(|i| *i == Inline::LineBreak).unwrap_or(rest.len());
            lines.push(&rest[..end]);
            let breaks = rest[end..].iter().take_while(|i| **i == Inline::LineBreak).count();
            rest = &rest[end + breaks..];
        }
        if let [line] = lines[..] {
            return self.inlines(line);
        }
        let lines: Doc =
            lines.into_iter().map(|l| literal("\\hbox") + braces(literal("\\strut ") + self.inlines(l))).collect();
        literal("\\vtop") + braces(lines)
    }

    pub(super) fn command(&mut self, name: &str, v: &[Inline]) -> Doc {
        literal(name) + braces(self.inlines(v))
    }

    /// A command of the soul package, whose argument must not contain some
    /// commands outside of boxes.
    fn soul_command(&mut self, name: &str, v: &[Inline]) -> Doc {
        self.features.strikeout = true;
        with!(self.in_soul = true, self.command(name, v))
    }

    fn boxed(&self, doc: Doc) -> Doc {
        if self.in_soul {
            literal("\\mbox") + braces(doc)
        } else {
            doc
        }
    }

    fn inline(&mut self, i: &Inline) -> Doc {
        match i {
            Inline::Space => return space(),
            Inline::SoftBreak => {
                return if self.opts.wrap == WrapOption::Preserve { cr() } else { space() };
            }
            Inline::LineBreak => {
                let prefix = if self.empty_line { "\\strut \\\\" } else { "\\\\" };
                self.empty_line = true;
                return literal(prefix) + cr();
            }
            Inline::RawInline(format, _) if !self.is_raw(format) => return Doc::Empty,
            Inline::Image(_, _, Target(src, _)) if src.starts_with("data:") => {}
            Inline::Str(_) | Inline::Math(..) | Inline::RawInline(..) | Inline::Image(..) => self.empty_line = false,
            _ => {}
        }
        match i {
            Inline::Str(s) => literal(&self.escaper.escape(Esc::Text, s)),
            Inline::Emph(_) | Inline::Strong(_) | Inline::Underline(_) | Inline::Strikeout(_)
                if !self.beamer && has_block_note(i) =>
            {
                self.inlines(&split_at_notes(i))
            }
            Inline::Emph(v) => self.command("\\emph", v),
            Inline::Strong(v) => self.command("\\textbf", v),
            Inline::Underline(v) => self.soul_command("\\ul", v),
            Inline::Strikeout(v) => self.soul_command("\\st", v),
            Inline::Superscript(v) => self.command("\\textsuperscript", v),
            Inline::Subscript(v) => self.command("\\textsubscript", v),
            Inline::SmallCaps(v) => self.command("\\textsc", v),
            Inline::Quoted(kind, v) => self.quoted(*kind, v),
            Inline::Code(attr, s) => {
                let code = self.inline_code(attr, s);
                self.boxed(code)
            }
            Inline::Math(kind, tex) => self.math(*kind, tex),
            Inline::RawInline(_, s) => literal(s),
            Inline::Link(attr, v, Target(dest, _)) => self.link(attr, v, dest),
            Inline::Image(attr, alt, Target(src, _)) => self.image(attr, alt, src),
            Inline::Note(bs) => self.note(bs),
            Inline::Span(attr, v) => self.span(attr, v),
            Inline::Cite(cs, v) => match self.opts.cite_method {
                CiteMethod::Natbib => self.natbib(cs),
                CiteMethod::Biblatex => self.biblatex(cs),
                CiteMethod::Citeproc => with!(self.in_cite = true, self.inlines(v)),
            },
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => unreachable!(),
        }
    }

    fn quoted(&mut self, kind: QuoteType, v: &[Inline]) -> Doc {
        if self.csquotes {
            return self.command(if kind == QuoteType::DoubleQuote { "\\enquote" } else { "\\enquote*" }, v);
        }
        let (open, close) = match (kind, self.escaper.smart) {
            (QuoteType::DoubleQuote, true) => ("``", "''"),
            (QuoteType::SingleQuote, true) => ("`", "'"),
            (QuoteType::DoubleQuote, false) => ("\u{201C}", "\u{201D}"),
            (QuoteType::SingleQuote, false) => ("\u{2018}", "\u{2019}"),
        };
        let mut doc = literal(open);
        if v.first().is_some_and(starts_with_quote) {
            doc += "\\,";
        }
        doc += self.inlines(v);
        if v.last().is_some_and(ends_with_quote) {
            doc += "\\,";
        }
        doc + literal(close)
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Doc {
        self.features.cancel |= ["\\cancel", "\\bcancel", "\\xcancel"]
            .iter()
            .any(|command| tex.split(command).skip(1).any(|rest| !rest.starts_with(char::is_alphabetic)));
        if math_environment(tex).is_some_and(|env| MATH_ENVIRONMENTS.contains(&env)) {
            return literal(tex);
        }
        // A comment must not hide the closing delimiter.
        let tex = if ends_in_comment(tex) { format!("{tex}\n") } else { tex.to_string() };
        if self.in_soul {
            let delimiter = if kind == MathType::DisplayMath { "$$" } else { "$" };
            literal(delimiter) + literal(&tex) + literal(delimiter)
        } else if kind == MathType::InlineMath || matches!(self.cell, CellMode::Simple | CellMode::Wide) {
            literal("\\(") + literal(&tex) + literal("\\)")
        } else {
            literal("\\[") + literal(&tex) + literal("\\]")
        }
    }

    fn note(&mut self, bs: &[Block]) -> Doc {
        if self.skip_notes {
            return literal("{}");
        }
        let external = self.external_notes;
        self.empty_line = false;
        let contents = with!(self.in_note = true, with!(self.external_notes = true, self.blocks(bs)));
        if external {
            self.notes.push(nest(2, contents));
            literal("\\footnotemark{}")
        } else {
            let options = match (self.beamer, self.incremental) {
                (false, _) => "",
                (true, true) => "<.->[frame]",
                (true, false) => "<\\value{beamerpauses}->[frame]",
            };
            literal(&format!("\\footnote{options}")) + braces(nest(2, contents))
        }
    }

    fn span(&mut self, attr: &Attr, v: &[Inline]) -> Doc {
        let Attr(id, classes, kvs) = attr;
        if id.is_empty() && kvs.is_empty() && classes.len() == 1 && classes[0] == "mark" {
            return self.soul_command("\\hl", v);
        }
        let mut commands: Vec<String> = Vec::new();
        for c in classes {
            commands.push(
                match c.as_str() {
                    "csl-no-emph" => "\\textup",
                    "csl-no-strong" | "csl-no-smallcaps" => "\\textnormal",
                    "csl-block" => "\\CSLBlock",
                    "csl-left-margin" => "\\CSLLeftMargin",
                    "csl-right-inline" => "\\CSLRightInline",
                    "csl-indent" => "\\CSLIndent",
                    _ => continue,
                }
                .into(),
            );
        }
        let get = |key: &str| kvs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        match get("dir") {
            Some("rtl") => commands.push("\\RL".into()),
            Some("ltr") => commands.push("\\LR".into()),
            _ => {}
        }
        if let Some(lang) = get("lang").and_then(|l| self.babel(l)) {
            commands.push(format!("\\foreignlanguage{{{lang}}}"));
        }
        let mut doc = self.inlines(v);
        if commands.is_empty() {
            doc = braces(doc);
        }
        for c in commands.iter().rev() {
            doc = literal(c) + braces(doc);
        }
        doc = self.anchor(id) + doc;
        let has = |c: &str| classes.iter().any(|x| x == c);
        if has("csl-block") || has("csl-left-margin") || has("csl-right-inline") || has("csl-indent") {
            cr() + doc
        } else {
            doc
        }
    }

    // ------------------------------------------------------------ links and images

    fn url(&self, dest: &str) -> String {
        self.escaper.note_joiner(dest);
        if self.escaper.ascii && !dest.is_ascii() {
            url(&dest.nfd().collect::<String>())
        } else {
            url(dest)
        }
    }

    fn link(&mut self, attr: &Attr, v: &[Inline], dest: &str) -> Doc {
        let anchor = self.anchor(&attr.0);
        if let Some(id) = dest.strip_prefix('#') {
            let text = self.inlines(v);
            let command = if self.in_cite && id.starts_with("ref-") {
                format!("\\citeproc{{{}}}", label(id))
            } else if self.beamer {
                format!("\\hyperlink{{{}}}", label(id))
            } else {
                format!("\\hyperref[{}]", label(id))
            };
            return anchor + literal(&command) + braces(text);
        }
        let doc = match v {
            [Inline::Str(s)] if s.is_ascii() && percent_decode(s) == percent_decode(dest) => {
                literal(&format!("\\url{{{}}}", self.url(dest)))
            }
            [Inline::Str(s)]
                if dest.strip_prefix("mailto:").is_some_and(|a| percent_decode(a) == percent_decode(s)) =>
            {
                self.empty_line = false;
                literal(&format!(
                    "\\href{{{}}}{{\\nolinkurl{{{}}}}}",
                    self.url(dest),
                    self.escaper.escape(Esc::Text, s)
                ))
            }
            _ => literal(&format!("\\href{{{}}}", self.url(dest))) + braces(self.inlines(v)),
        };
        anchor + self.boxed(doc)
    }

    fn image(&mut self, attr: &Attr, alt: &[Inline], src: &str) -> Doc {
        if src.starts_with("data:") {
            return Doc::Empty;
        }
        self.features.graphics = true;
        let get = |key: &str| attr.2.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let width = Dimension::from_attr(attr, "width").map(|d| self.length(d, "\\linewidth"));
        let height = Dimension::from_attr(attr, "height").map(|d| self.length(d, "\\textheight"));
        let mut options = Vec::new();
        let sized = width.is_some() || height.is_some();
        let complete = width.is_some() && height.is_some();
        if sized {
            options.push(literal(&format!("width={}", width.as_deref().unwrap_or("\\linewidth"))));
            options.push(literal(&format!("height={}", height.as_deref().unwrap_or("\\textheight"))));
        }
        if !complete {
            options.push(literal("keepaspectratio"));
        }
        for key in ["page", "trim"] {
            if let Some(v) = get(key) {
                options.push(literal(&format!("{key}={v}")));
            }
        }
        let mut path = if panoxide_core::uri::is_absolute_uri(src) { src.to_string() } else { percent_decode(src) };
        if self.escaper.ascii && !path.is_ascii() {
            path = path.nfd().collect();
        }
        let is_svg = src.rsplit('.').next().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        if !is_svg && (get("alt").is_some() || !alt.is_empty()) {
            let text = get("alt").map(str::to_string).unwrap_or_else(|| match self.cell {
                CellMode::Simple => stringify(&without_line_breaks(alt)),
                _ => stringify(alt),
            });
            let words: Vec<&str> = text.split([' ', '\t', '\n']).filter(|w| !w.is_empty()).collect();
            let text = self.escaper.escape(Esc::Text, &words.join(" "));
            options.push(literal("alt=") + braces(hsep(text.split(' ').map(literal))));
        }
        if get("clip").is_some() {
            options.push(literal("clip"));
        }
        let command = if is_svg {
            self.features.svg = true;
            "\\includesvg"
        } else {
            "\\includegraphics"
        };
        let mut doc = literal(command) + literal("[");
        for (i, option) in options.into_iter().enumerate() {
            if i > 0 {
                doc += ",";
            }
            doc += option;
        }
        doc += "]";
        doc += literal(&format!("{{{}}}", file_name(&path)));
        if !sized {
            doc = literal("\\pandocbounded") + braces(doc);
        }
        if self.in_heading {
            doc = literal("\\protect") + doc;
        }
        doc
    }

    /// A length, relative to `full` if it is a percentage.
    fn length(&self, d: Dimension, full: &str) -> String {
        match d {
            Dimension::Percent(p) => format!("{}{full}", decimal(p / 100.0)),
            Dimension::Pixel(_) => format!("{}in", decimal(d.inches(self.opts.dpi as i64))),
            Dimension::Inch(n) => format!("{}in", decimal(n)),
            Dimension::Centimeter(n) => format!("{}cm", decimal(n)),
            Dimension::Millimeter(n) => format!("{}mm", decimal(n)),
            Dimension::Point(n) => format!("{}pt", decimal(n)),
            Dimension::Pica(n) => format!("{}pc", decimal(n)),
            Dimension::Em(n) => format!("{}em", decimal(n)),
        }
    }
}

/// A number with at most five decimal places.
pub(super) fn decimal(n: f64) -> String {
    let s = fixed_decimals(n, 5);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Whether a footnote with more than a paragraph is within the emphasis.
pub(super) fn has_block_note(i: &Inline) -> bool {
    match i {
        Inline::Note(bs) => !matches!(bs.as_slice(), [Block::Plain(_) | Block::Para(_)]),
        Inline::Emph(v) | Inline::Strong(v) | Inline::Underline(v) | Inline::Strikeout(v) => {
            v.iter().any(has_block_note)
        }
        _ => false,
    }
}

/// Ends emphasis before such footnotes and begins it again after them.
pub(super) fn split_at_notes(i: &Inline) -> Vec<Inline> {
    let (wrap, v): (fn(Vec<Inline>) -> Inline, _) = match i {
        Inline::Emph(v) => (Inline::Emph, v),
        Inline::Strong(v) => (Inline::Strong, v),
        Inline::Underline(v) => (Inline::Underline, v),
        Inline::Strikeout(v) => (Inline::Strikeout, v),
        other => return vec![other.clone()],
    };
    let mut out = Vec::new();
    let mut run = Vec::new();
    for piece in v.iter().flat_map(split_at_notes) {
        if has_block_note(&piece) {
            out.extend([wrap(std::mem::take(&mut run)), piece]);
        } else {
            run.push(piece);
        }
    }
    out.push(wrap(run));
    out
}

fn is_quote(c: char) -> bool {
    matches!(c, '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' | '\'' | '"')
}

fn is_span(i: &Inline, class: &str) -> bool {
    matches!(i, Inline::Span(Attr(_, classes, _), _) if classes.iter().any(|c| c == class))
}

fn starts_with_quote(i: &Inline) -> bool {
    match i {
        Inline::Quoted(..) => true,
        Inline::Str(s) => s.starts_with('`'),
        Inline::Span(_, v) => v.first().is_some_and(starts_with_quote),
        _ => false,
    }
}

fn ends_with_quote(i: &Inline) -> bool {
    match i {
        Inline::Quoted(..) => true,
        Inline::Str(s) => s.ends_with('\''),
        Inline::Span(_, v) => v.last().is_some_and(ends_with_quote),
        _ => false,
    }
}

/// Name of the environment a formula consists of.
fn math_environment(tex: &str) -> Option<&str> {
    let tex = tex.trim();
    let (name, rest) = tex.strip_prefix("\\begin{")?.split_once('}')?;
    rest.ends_with(&format!("\\end{{{name}}}")).then_some(name)
}

/// Whether the last line contains an unescaped percent sign.
fn ends_in_comment(tex: &str) -> bool {
    let line = tex.rsplit('\n').next().unwrap_or(tex);
    let mut escaped = false;
    line.chars().any(|c| {
        let comment = c == '%' && !escaped;
        escaped = c == '\\' && !escaped;
        comment
    })
}
