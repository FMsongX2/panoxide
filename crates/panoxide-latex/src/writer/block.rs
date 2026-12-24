//! Block elements.

use super::escape::label;
use super::inline::{has_block_note, split_at_notes, Removed};
use super::query::{any_block, any_inline, Node};
use super::*;
use panoxide_core::ast::*;
use panoxide_core::util::{blocks_to_inlines, stringify};
use panoxide_core::{CaptionPosition, TopLevelDivision};
use panoxide_layout::{blankline, braces, cr, literal, nest, vcat, vsep};

impl Writer<'_> {
    pub(super) fn blocks(&mut self, bs: &[Block]) -> Doc {
        vsep(bs.iter().map(|b| self.block(b)).collect::<Vec<_>>())
    }

    /// A block followed by the texts of its footnotes, if they could not be
    /// printed where they belong.
    pub(super) fn block(&mut self, b: &Block) -> Doc {
        let doc = self.bare_block(b);
        if self.external_notes {
            doc
        } else {
            self.flush_notes(doc)
        }
    }

    /// Adds the `\footnotetext` commands for the footnote marks printed so far.
    pub(super) fn flush_notes(&mut self, doc: Doc) -> Doc {
        if self.notes.is_empty() {
            return doc;
        }
        let notes = std::mem::take(&mut self.notes);
        let mut lines = vec![doc];
        if notes.len() > 1 {
            lines.push(literal(&format!("\\addtocounter{{footnote}}{{-{}}}", notes.len() - 1)));
        }
        for (i, text) in notes.into_iter().enumerate() {
            if i > 0 {
                lines.push(literal("\\addtocounter{footnote}{1}"));
            }
            lines.push(literal("\\footnotetext") + braces(text));
        }
        vcat(lines)
    }

    fn bare_block(&mut self, b: &Block) -> Doc {
        self.empty_line = true;
        match b {
            Block::Para(v) if self.beamer && is_pause(v) => literal("\\pause"),
            Block::Plain(v) | Block::Para(v) => self.paragraph(v),
            Block::LineBlock(lines) => {
                let in_cell = self.cell == CellMode::Simple;
                if let ([line], true) = (lines.as_slice(), in_cell) {
                    return self.paragraph(line);
                }
                let line = |l: &Vec<Inline>| {
                    let breaks = l.iter().rev().take_while(|i| in_cell && **i == Inline::LineBreak).count();
                    l[..l.len() - breaks].to_vec()
                };
                let v: Vec<Inline> = lines
                    .iter()
                    .map(line)
                    .reduce(|mut a, b| {
                        a.push(Inline::LineBreak);
                        a.extend(b);
                        a
                    })
                    .unwrap_or_default();
                let cell = if in_cell { CellMode::None } else { self.cell };
                with!(self.cell = cell, self.paragraph(&v))
            }
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, text) => {
                if self.is_raw(format) {
                    literal(text)
                } else {
                    Doc::Empty
                }
            }
            Block::BlockQuote(bs) => self.block_quote(bs),
            Block::OrderedList(attrs, items) => self.ordered_list(attrs, items),
            Block::BulletList(items) => self.bullet_list(items),
            Block::DefinitionList(items) => self.definition_list(items),
            Block::Header(level, attr, v) => self.header(*level, attr, v),
            Block::HorizontalRule => literal("\\begin{center}\\rule{0.5\\linewidth}{0.5pt}\\end{center}"),
            Block::Table(..) => self.table(&b.as_table().unwrap()),
            Block::Figure(attr, caption, bs) => self.figure(attr, caption, bs),
            Block::Div(attr, bs) => self.div(attr, bs),
        }
    }

    pub(super) fn is_raw(&self, format: &str) -> bool {
        matches!(format, "latex" | "tex") || self.beamer && format == "beamer"
    }

    fn paragraph(&mut self, v: &[Inline]) -> Doc {
        self.empty_line = true;
        self.inlines(v)
    }

    /// The label of a `Div`; entries of bibliographies have identifiers
    /// starting with `ref-`.
    pub(super) fn block_anchor(&self, id: &str) -> Doc {
        if id.starts_with("ref-") {
            literal(&format!("\\bibitem[\\citeproctext]{{{}}}", label(id)))
        } else {
            self.anchor(id)
        }
    }

    fn block_quote(&mut self, bs: &[Block]) -> Doc {
        if self.beamer {
            if let [Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_)] = bs {
                return with!(self.incremental = !self.incremental, self.blocks(bs));
            }
        }
        let contents = with!(self.in_quote = true, self.blocks(bs));
        let env = if self.csquotes { "displayquote" } else { "quote" };
        vcat([literal(&format!("\\begin{{{env}}}")), contents, literal(&format!("\\end{{{env}}}"))])
    }

    /// `\protect\phantomsection\label{id}`
    pub(super) fn anchor(&self, id: &str) -> Doc {
        if id.is_empty() {
            Doc::Empty
        } else if self.in_heading {
            literal(&format!("\\protect\\hypertarget{{{}}}{{}}", label(id)))
        } else {
            literal(&format!("\\protect\\phantomsection\\label{{{}}}", label(id)))
        }
    }

    // ------------------------------------------------------------ lists

    fn overlay(&self) -> &'static str {
        if self.beamer && self.incremental {
            "[<+->]"
        } else {
            ""
        }
    }

    /// What comes before a list: at the start of a definition, something that
    /// keeps the first item off the line of the term.
    fn list_start(&self) -> Vec<Doc> {
        if self.starts_definition {
            vec![literal("\\hfill")]
        } else {
            Vec::new()
        }
    }

    fn bullet_list(&mut self, items: &[Vec<Block>]) -> Doc {
        if items.is_empty() {
            return Doc::Empty;
        }
        let mut lines = self.list_start();
        lines.push(literal(&format!("\\begin{{itemize}}{}", self.overlay())));
        if is_tight_list(items) {
            lines.push(literal("\\tightlist"));
        }
        lines.extend(items.iter().map(|i| self.item(i, true)).collect::<Vec<_>>());
        lines.push(literal("\\end{itemize}"));
        vcat(lines)
    }

    fn ordered_list(&mut self, attrs: &ListAttributes, items: &[Vec<Block>]) -> Doc {
        if items.is_empty() {
            return Doc::Empty;
        }
        let ListAttributes(start, style, delim) = *attrs;
        self.enumerate_level += 1;
        let level = self.enumerate_level;
        let counter = format!("enum{}", panoxide_writer::lists::roman(level as i64).to_lowercase());
        let mut lines = self.list_start();
        lines.push(literal(&format!("\\begin{{enumerate}}{}", self.overlay())));
        let has_style = style != ListNumberStyle::DefaultStyle || delim != ListNumberDelim::DefaultDelim;
        if has_style {
            if self.beamer {
                if (style, delim) != (ListNumberStyle::Decimal, ListNumberDelim::Period) {
                    lines.push(literal(&format!("[{}]", panoxide_writer::list_marker(1, style, delim))));
                }
            } else {
                let number = match style {
                    ListNumberStyle::LowerRoman => "\\roman",
                    ListNumberStyle::UpperRoman => "\\Roman",
                    ListNumberStyle::LowerAlpha => "\\alph",
                    ListNumberStyle::UpperAlpha => "\\Alph",
                    _ => "\\arabic",
                };
                let number = format!("{number}{{{counter}}}");
                let label = match delim {
                    ListNumberDelim::OneParen => format!("{number})"),
                    ListNumberDelim::TwoParens => format!("({number})"),
                    _ => format!("{number}."),
                };
                lines.push(literal(&format!("\\def\\label{counter}{{{label}}}")));
            }
        }
        if start != 1 && level <= 4 {
            lines.push(literal(&format!("\\setcounter{{{counter}}}{{{}}}", start - 1)));
        }
        if is_tight_list(items) {
            lines.push(literal("\\tightlist"));
        }
        lines.extend(items.iter().map(|i| self.item(i, false)).collect::<Vec<_>>());
        lines.push(literal("\\end{enumerate}"));
        self.enumerate_level -= 1;
        vcat(lines)
    }

    fn item(&mut self, bs: &[Block], bullet: bool) -> Doc {
        if bullet {
            if let Some((checked, rest)) = task_item(bs) {
                let mark = if checked { "\\item[$\\boxtimes$]" } else { "\\item[$\\square$]" };
                return vcat([literal(mark), nest(2, self.blocks(&rest))]);
            }
        }
        // A heading cannot come directly after \item.
        let mark = if matches!(bs.first(), Some(Block::Header(..))) { "\\item ~" } else { "\\item" };
        vcat([literal(mark), nest(2, self.blocks(bs))])
    }

    fn definition_list(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) -> Doc {
        if items.is_empty() {
            return Doc::Empty;
        }
        let tight = items.iter().all(|(_, defs)| is_tight_list(defs));
        let mut lines = vec![literal(&format!("\\begin{{description}}{}", self.overlay()))];
        if tight {
            lines.push(literal("\\tightlist"));
        }
        for (term, defs) in items {
            lines.push(self.definition(term, defs));
        }
        lines.push(literal("\\end{description}"));
        vcat(lines)
    }

    fn definition(&mut self, term: &[Inline], defs: &[Vec<Block>]) -> Doc {
        let mut mark = with!(self.external_notes = true, with!(self.in_term = true, self.inlines(term)));
        // \hyperref takes an optional argument in brackets.
        let is_internal = |i: &Inline| matches!(i, Inline::Link(_, _, Target(url, _)) if url.starts_with('#'));
        if term.iter().any(is_internal) {
            mark = braces(mark);
        }
        let mark = literal("\\item[") + mark + literal("]");
        let mut blocks = defs.iter().flatten();
        let Some(first) = blocks.next() else { return mark };
        self.starts_definition = true;
        let first_doc = match first {
            Block::Plain(v) | Block::Para(v) => self.inlines(v),
            b => self.bare_block(b),
        };
        self.starts_definition = false;
        let rest: Vec<Doc> = blocks.map(|b| self.block(b)).collect();
        let contents = vsep(std::iter::once(first_doc).chain(rest));
        if let Some([Block::Header(..) | Block::CodeBlock(..), ..]) = defs.first().map(Vec::as_slice) {
            mark + literal(" ~ ") + cr() + contents
        } else {
            mark + cr() + contents
        }
    }

    // ------------------------------------------------------------ headings

    /// The sectioning command for a heading level.
    fn sectioning_command(&self, level: i64) -> Option<&'static str> {
        let level = match self.opts.top_level_division {
            TopLevelDivision::Part | TopLevelDivision::Chapter if self.beamer => {
                if level <= 1 {
                    level - 2
                } else {
                    level - 1
                }
            }
            TopLevelDivision::Part => level - 2,
            TopLevelDivision::Chapter => level - 1,
            _ if self.chapters => level - 1,
            _ => level,
        };
        Some(match level {
            -1 => "part",
            0 => "chapter",
            1 => "section",
            2 => "subsection",
            3 => "subsubsection",
            4 => "paragraph",
            5 => "subparagraph",
            l if l < -1 => "",
            _ => return None,
        })
    }

    pub(super) fn header(&mut self, level: i64, attr: &Attr, v: &[Inline]) -> Doc {
        let Attr(id, classes, _) = attr;
        let Some(command) = self.sectioning_command(level) else {
            return with!(self.in_heading = true, self.paragraph(v));
        };
        let split;
        let v = if !self.beamer && v.iter().any(has_block_note) {
            split = v.iter().flat_map(split_at_notes).collect::<Vec<_>>();
            &split
        } else {
            v
        };
        let has = |c: &str| classes.iter().any(|x| x == c);
        let unnumbered = has("unnumbered");
        let saved = std::mem::replace(&mut self.in_heading, true);
        self.empty_line = true;
        let title = self.inlines(v);
        let plain = if self.cell == CellMode::Simple { stringify(&without_line_breaks(v)) } else { stringify(v) };
        let plain = self.escaper.escape(escape::Context::Text, &plain);
        let contents = if title.render(None) == plain {
            title
        } else {
            literal("\\texorpdfstring") + braces(title) + braces(literal(&plain))
        };
        let mut doc = Doc::Empty;
        if self.in_quote {
            // Otherwise \begin{quote}\section{..} would be printed in the margin.
            doc += literal("\\mbox{}%") + cr();
        }
        doc += literal(&format!("\\{command}"));
        let short: Vec<Inline> = v.iter().filter(|i| !contains(i, Removed::Heading)).cloned().collect();
        if unnumbered {
            doc += "*";
        } else if short.len() != v.len() && !short.is_empty() {
            doc += literal("[") + self.inlines(&short) + literal("]");
        }
        doc += braces(contents);
        if !id.is_empty() {
            doc += literal(&format!("\\label{{{}}}", label(id)));
        }
        if unnumbered && !has("unlisted") {
            let short: Vec<Inline> = short
                .into_iter()
                .map(|i| match i {
                    Inline::Link(_, v, _) => Inline::Span(Attr::empty(), v),
                    i => i,
                })
                .collect();
            doc += cr() + literal(&format!("\\addcontentsline{{toc}}{{{command}}}")) + braces(self.inlines(&short));
        }
        self.in_heading = saved;
        doc
    }

    // ------------------------------------------------------------ figures

    /// The caption text and its short version for lists of figures, needed if
    /// it contains footnotes.
    pub(super) fn caption(&mut self, Caption(short, long): &Caption) -> (Doc, Doc) {
        let blocks = long;
        let long = blocks_to_inlines(blocks, &[Inline::LineBreak]);
        let saved = (std::mem::replace(&mut self.in_caption, true), std::mem::replace(&mut self.external_notes, true));
        self.empty_line = true;
        let text = if self.cell == CellMode::Simple && blocks.len() > 1 {
            // Only the lines within a block are stacked.
            let mut text = Doc::Empty;
            for (i, b) in blocks.iter().enumerate() {
                if i > 0 {
                    text += literal("\\\\") + cr();
                }
                let piece = self.inlines(&blocks_to_inlines(std::slice::from_ref(b), &[Inline::LineBreak]));
                text += if i + 1 < blocks.len() { piece.chomp() } else { piece };
            }
            text
        } else {
            self.inlines(&long)
        };
        let short = match short {
            Some(s) => literal("[") + self.inlines(&without_notes(s)) + literal("]"),
            None if long.iter().any(|i| contains(i, Removed::Notes)) => {
                let s = without_notes(&long);
                literal("[") + self.inlines(&s) + literal("]")
            }
            None => Doc::Empty,
        };
        (self.in_caption, self.external_notes) = saved;
        (text, short)
    }

    fn figure(&mut self, attr: &Attr, caption: &Caption, bs: &[Block]) -> Doc {
        if self.cell == CellMode::Minipage {
            let (text, _) = self.caption(caption);
            let contents = if let [b] = bs { self.block(b) } else { self.subfigures(bs) };
            let contents = if contents.is_empty() { text } else { contents + blankline() + text };
            return vcat([literal("\\begin{center}"), contents, literal("\\end{center}")]);
        }
        let contents = self.figure_contents(attr, caption, bs);
        if self.in_figure || has_table(bs) {
            self.features.subfigure |= self.in_figure;
            return cr() + contents;
        }
        let placement =
            attr.2.iter().find(|(k, _)| k == "latex-placement").map(|(_, v)| format!("[{v}]")).unwrap_or_default();
        cr() + vcat([literal(&format!("\\begin{{figure}}{placement}")), contents, literal("\\end{figure}")])
    }

    fn figure_contents(&mut self, attr: &Attr, caption: &Caption, bs: &[Block]) -> Doc {
        let (text, short) = with!(self.in_figure = false, self.caption(caption));
        let mut caption = literal("\\caption") + short + braces(text);
        if !attr.0.is_empty() {
            caption += literal(&format!("\\label{{{}}}", label(&attr.0)));
        }
        let nested = std::mem::replace(&mut self.in_figure, true);
        let contents = match bs {
            [Block::Figure(attr, caption, bs)] => {
                self.features.subfigure = true;
                self.figure_contents(attr, caption, bs)
            }
            [b] => self.bare_block(b),
            _ => self.subfigures(bs),
        };
        self.in_figure = nested;
        if has_table(bs) {
            return contents;
        }
        let (above, below) = match self.opts.figure_caption_position {
            CaptionPosition::Above => (caption, Doc::Empty),
            CaptionPosition::Below => (Doc::Empty, caption),
        };
        vcat([literal("\\centering"), above, contents, below])
    }

    /// Several figures or other blocks side by side.
    fn subfigures(&mut self, bs: &[Block]) -> Doc {
        let width = inline::decimal(0.9 / bs.len() as f64);
        let parts: Vec<Doc> = bs
            .iter()
            .map(|b| {
                let (env, contents) = match b {
                    Block::Figure(attr, caption, bs) => {
                        self.features.subfigure = true;
                        ("subfigure", self.figure_contents(attr, caption, bs))
                    }
                    b => ("minipage", self.bare_block(b)),
                };
                vcat([
                    literal(&format!("\\begin{{{env}}}[t]{{{width}\\linewidth}}")),
                    contents,
                    literal(&format!("\\end{{{env}}}")),
                ])
            })
            .collect();
        let mut lines = Vec::new();
        for (i, p) in parts.into_iter().enumerate() {
            if i > 0 {
                lines.push(literal("\\hfill"));
            }
            lines.push(p);
        }
        vcat(lines)
    }

    // ------------------------------------------------------------ divs

    fn div(&mut self, attr: &Attr, bs: &[Block]) -> Doc {
        let Attr(id, _, kvs) = attr;
        if self.beamer {
            if let Some(doc) = self.beamer_div(attr, bs) {
                return doc;
            }
        }
        // The identifier of a section belongs to its heading.
        if let [Block::Header(level, Attr(header_id, header_classes, header_kvs), title), rest @ ..] = bs {
            if header_id.is_empty() && !id.is_empty() {
                let header = self.header(*level, &Attr(id.clone(), header_classes.clone(), header_kvs.clone()), title);
                let header = self.flush_notes(header);
                let mut contents = vsep([header, self.blocks(rest)]);
                if attr.1.iter().any(|c| c == "csl-bib-body") {
                    contents = self.bibliography_environment(attr, contents);
                }
                return self.localized(kvs, contents);
            }
        }
        let anchor = self.block_anchor(id);
        vcat([anchor, self.div_contents(attr, bs)])
    }

    pub(super) fn div_contents(&mut self, attr: &Attr, bs: &[Block]) -> Doc {
        let Attr(id, classes, kvs) = attr;
        let contents = if id == "refs" || classes.iter().any(|c| c == "csl-bib-body") {
            self.bibliography(attr, bs)
        } else {
            self.blocks(bs)
        };
        self.localized(kvs, contents)
    }

    /// Wraps blocks in the environments for `lang` and `dir` attributes.
    pub(super) fn localized(&mut self, kvs: &[(String, String)], mut contents: Doc) -> Doc {
        let get = |key: &str| kvs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        if let Some(lang) = get("lang").and_then(|l| self.babel(l)) {
            contents = literal(&format!("\\begin{{otherlanguage}}{{{lang}}}"))
                + blankline()
                + contents
                + blankline()
                + literal("\\end{otherlanguage}");
        }
        let env = match get("dir") {
            Some("rtl") => "RTL",
            Some("ltr") => "LTR",
            _ => return contents,
        };
        vcat([literal(&format!("\\begin{{{env}}}")), contents, literal(&format!("\\end{{{env}}}"))])
    }

    pub(super) fn babel(&mut self, tag: &str) -> Option<&'static str> {
        let lang = panoxide_core::lang::Lang::parse_or_warn(tag, self.env)?;
        lang::babel(&lang).map(|(name, _)| name)
    }

    fn bibliography(&mut self, attr: &Attr, bs: &[Block]) -> Doc {
        if bs.is_empty() {
            return Doc::Empty;
        }
        let entries = self.blocks(bs);
        self.bibliography_environment(attr, entries)
    }

    pub(super) fn bibliography_environment(&mut self, attr: &Attr, entries: Doc) -> Doc {
        self.features.csl_refs = true;
        let hanging = u8::from(attr.1.iter().any(|c| c == "hanging-indent"));
        let spacing = attr.2.iter().find(|(k, _)| k == "entry-spacing").map_or("1", |(_, v)| v);
        let entries = if entries.is_empty() { entries } else { entries + blankline() };
        vcat([
            literal(&format!("\\begin{{CSLReferences}}{{{hanging}}}{{{spacing}}}")),
            entries,
            literal("\\end{CSLReferences}"),
        ])
    }
}

/// Whether an inline contains something that is left out of short titles.
pub(super) fn contains(i: &Inline, what: Removed) -> bool {
    any_inline(std::slice::from_ref(i), &mut |n| match n {
        Node::Inline(Inline::Note(_)) => true,
        Node::Inline(Inline::Image(..)) => what == Removed::Heading,
        Node::Inline(Inline::Span(Attr(id, ..), _)) => what == Removed::Heading && !id.is_empty(),
        _ => false,
    })
}

/// In table cells, the lines are stacked, and plain text has no trace of them.
pub(super) fn without_line_breaks(v: &[Inline]) -> Vec<Inline> {
    struct V;
    impl panoxide_core::walk::Visitor for V {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            v.retain(|i| *i != Inline::LineBreak);
            v.iter_mut().for_each(|i| panoxide_core::walk::walk_inline(self, i));
        }
    }
    let mut v = v.to_vec();
    panoxide_core::walk::Visitor::inlines(&mut V, &mut v);
    v
}

fn without_notes(v: &[Inline]) -> Vec<Inline> {
    struct V;
    impl panoxide_core::walk::Visitor for V {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            for i in v {
                if let Inline::Note(_) = i {
                    *i = Inline::Str(String::new());
                }
                panoxide_core::walk::walk_inline(self, i);
            }
        }
    }
    let mut v = v.to_vec();
    panoxide_core::walk::Visitor::inlines(&mut V, &mut v);
    v
}

/// A paragraph `. . .`
fn is_pause(v: &[Inline]) -> bool {
    let dot = |i: &Inline| matches!(i, Inline::Str(s) if s == ".");
    matches!(v, [a, Inline::Space, b, Inline::Space, c] if dot(a) && dot(b) && dot(c))
}

/// Whether list items are printed without additional space between them.
pub(super) fn is_tight_list(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match i.first() {
        None | Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items) | Block::OrderedList(_, items)) => i.len() == 1 && is_tight_list(items),
        _ => false,
    })
}

/// Tables cannot be in a `figure` environment.
fn has_table(bs: &[Block]) -> bool {
    any_block(bs, &mut |n| matches!(n, Node::Block(Block::Table(..))))
}

/// State and remaining contents of a task list item.
fn task_item(bs: &[Block]) -> Option<(bool, Vec<Block>)> {
    let (Block::Plain(v) | Block::Para(v)) = bs.first()? else { return None };
    let checked = match v.first()? {
        Inline::Str(s) if s == "☐" => false,
        Inline::Str(s) if s == "☒" => true,
        _ => return None,
    };
    let rest = match &v[1..] {
        [] => Vec::new(),
        [Inline::Space, rest @ ..] => rest.to_vec(),
        _ => return None,
    };
    let mut blocks = bs.to_vec();
    blocks[0] = if matches!(bs[0], Block::Plain(_)) { Block::Plain(rest) } else { Block::Para(rest) };
    Some((checked, blocks))
}
