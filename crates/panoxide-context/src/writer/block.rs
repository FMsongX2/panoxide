//! Block elements.

use super::escape::label;
use super::inline::is_raw;
use super::{language, Writer};
use panoxide_core::ast::*;
use panoxide_core::lang::Lang;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Highlighting, TopLevelDivision};
use panoxide_highlight::Target;
use panoxide_layout::{blankline, braces, cr, flush, literal, nest, vcat, vsep, Doc};

impl Writer<'_> {
    pub(super) fn blocks(&mut self, bs: &[Block]) -> Doc {
        vcat(bs.iter().map(|b| self.block(b)).collect::<Vec<_>>())
    }

    fn block(&mut self, b: &Block) -> Doc {
        match b {
            Block::Plain(v) => {
                let contents = self.inlines(v);
                if self.tagging {
                    literal("\\bpar{}") + contents + literal("\\epar{}")
                } else {
                    contents
                }
            }
            Block::Para(v) => {
                let contents = self.inlines(v);
                if self.tagging {
                    vcat([literal("\\bpar"), contents, literal("\\epar")]) + blankline()
                } else {
                    contents + blankline()
                }
            }
            Block::LineBlock(lines) => {
                let line = |l: &Vec<Inline>| {
                    let line = self.inlines(l);
                    if line.is_empty() {
                        blankline()
                    } else {
                        line
                    }
                };
                let lines = vcat(lines.iter().map(line).collect::<Vec<_>>());
                vcat([literal("\\startlines"), lines, literal("\\stoplines")]) + blankline()
            }
            Block::BlockQuote(bs) => {
                let contents = self.blocks(bs).chomp();
                vcat([literal("\\startblockquote"), contents, literal("\\stopblockquote")]) + blankline()
            }
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, s) if is_raw(format) => literal(s) + blankline(),
            Block::RawBlock(..) => Doc::Empty,
            Block::BulletList(items) => {
                let options = if is_tight_list(items) { "[packed]" } else { "" };
                self.list("itemize", options, items)
            }
            Block::OrderedList(attrs, items) => self.ordered_list(attrs, items),
            Block::DefinitionList(items) => {
                let mut doc = Doc::Empty;
                for (term, defs) in items {
                    let term = self.inlines(term);
                    let defs: Vec<Doc> = defs.iter().map(|d| self.blocks(d)).collect();
                    doc += vcat([
                        literal("\\startdescription") + braces(term),
                        nest(2, vsep(defs).chomp()),
                        literal("\\stopdescription"),
                    ]) + blankline();
                }
                doc
            }
            Block::HorizontalRule => literal("\\thinrule") + blankline(),
            Block::Header(level, attr, title) => self.header(*level, attr, title),
            Block::Table(..) => self.table(&b.as_table().unwrap()),
            Block::Figure(attr, caption, bs) => self.figure(attr, caption, bs),
            Block::Div(attr, bs) => self.div(attr, bs),
        }
    }

    fn code_block(&mut self, attr: &Attr, code: &str) -> Doc {
        if matches!(self.opts.highlighting, Highlighting::Style(_)) {
            if let Some(text) = self.highlighted(Target::ContextBlock, attr, code) {
                return flush(literal(&text)) + blankline();
            }
        }
        flush(literal("\\starttyping") + cr() + literal(code) + cr() + literal("\\stoptyping")) + blankline()
    }

    pub(super) fn highlighted(&mut self, target: Target, attr: &Attr, code: &str) -> Option<String> {
        match panoxide_highlight::try_format(target, attr, code, "") {
            Ok(text) => {
                self.state.highlighting |= text.is_some();
                text
            }
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                None
            }
        }
    }

    // ------------------------------------------------------------ lists

    fn list(&mut self, env: &str, options: &str, items: &[Vec<Block>]) -> Doc {
        let mut lines = vec![literal(&format!("\\start{env}{options}"))];
        for i in items {
            lines.push(literal("\\item"));
            lines.push(nest(2, self.blocks(i).chomp()));
        }
        lines.push(literal(&format!("\\stop{env}")));
        vcat(lines) + blankline()
    }

    fn ordered_list(&mut self, ListAttributes(start, style, delim): &ListAttributes, items: &[Vec<Block>]) -> Doc {
        let saved = self.state.clone();
        self.state.list_level += 1;
        let mut options = String::from(match style {
            ListNumberStyle::LowerRoman => "[r",
            ListNumberStyle::UpperRoman => "[R",
            ListNumberStyle::LowerAlpha => "[a",
            ListNumberStyle::UpperAlpha => "[A",
            ListNumberStyle::DefaultStyle => ["[n", "[a", "[r", "[g"][(self.state.list_level - 1) % 4],
            ListNumberStyle::Example | ListNumberStyle::Decimal => "[n",
        });
        options.push_str(if is_tight_list(items) { ",packed]" } else { "]" });
        let mut settings = Vec::new();
        if *start != 1 {
            settings.push(format!("start={start}"));
        }
        match delim {
            ListNumberDelim::DefaultDelim => {}
            ListNumberDelim::Period => settings.push("stopper=.".into()),
            ListNumberDelim::OneParen => settings.push("stopper=)".into()),
            ListNumberDelim::TwoParens => settings.push("left=(,stopper=)".into()),
        }
        if !settings.is_empty() {
            options.push_str(&format!("[{}]", settings.join(",")));
        }
        let doc = self.list("enumerate", &options, items);
        self.state = saved;
        doc
    }

    // ------------------------------------------------------------ headings

    /// Name of a heading command; `None` for the generic section levels.
    fn heading_name(&self, level: i64, unlisted: bool) -> Option<String> {
        let level = match self.opts.top_level_division {
            TopLevelDivision::Default if !unlisted => return None,
            TopLevelDivision::Default | TopLevelDivision::Section => level,
            TopLevelDivision::Chapter => level - 1,
            TopLevelDivision::Part => level - 2,
        };
        Some(match level {
            -1 => "part".into(),
            0 => if unlisted { "title" } else { "chapter" }.into(),
            n if n > 0 => "sub".repeat(n as usize - 1) + if unlisted { "subject" } else { "section" },
            _ => String::new(),
        })
    }

    fn heading_options(&mut self, id: &str, classes: &[String], title: &[Inline]) -> Doc {
        let title = self.inlines(title);
        let mut options = Vec::new();
        if !title.is_empty() {
            options.push(literal("title=") + braces(title));
        }
        if !id.is_empty() {
            options.push(literal(&format!("reference={{{}}}", label(id))));
        }
        if classes.iter().any(|c| c == "unnumbered") {
            options.push(literal("number=no,incrementnumber=no"));
        }
        bracketed(options, false)
    }

    /// A heading that does not start a section, as in lists.
    fn header(&mut self, level: i64, Attr(id, classes, _): &Attr, title: &[Inline]) -> Doc {
        let options = self.heading_options(id, classes, title);
        match self.heading_name(level, classes.iter().any(|c| c == "unlisted")) {
            Some(name) => literal(&format!("\\{name}")) + options + blankline(),
            None => literal("\\") + blankline(),
        }
    }

    fn section(&mut self, Attr(id, classes, _): &Attr, level: i64, title: &[Inline], contents: &[Block]) -> Doc {
        let name =
            self.heading_name(level, classes.iter().any(|c| c == "unlisted")).unwrap_or_else(|| "sectionlevel".into());
        let options = self.heading_options(id, classes, title);
        let contents = self.blocks(contents);
        let start = literal(&format!("\\start{name}")) + options + blankline();
        start + contents + cr() + literal(&format!("\\stop{name}")) + blankline()
    }

    // ------------------------------------------------------------ figures and divs

    fn figure(&mut self, attr: &Attr, Caption(short, long): &Caption, bs: &[Block]) -> Doc {
        let title = self.inlines(&blocks_to_inlines(long, &[Inline::LineBreak]));
        let mut options = Vec::new();
        if !attr.0.is_empty() {
            options.push(literal(&format!("reference={}", label(&attr.0))));
        }
        if !title.is_empty() {
            options.push(literal("title=") + braces(title));
        }
        if let Some(short) = short.as_ref().filter(|s| !s.is_empty()) {
            options.push(literal("list=") + braces(self.inlines(short)));
        }
        let contents = self.blocks(bs);
        let contents = if has_figure(bs) {
            vcat([literal("\\startfloatcombination"), contents, literal("\\stopfloatcombination")])
        } else {
            contents
        };
        vcat([literal("\\startplacefigure") + bracketed(options, true), contents, literal("\\stopplacefigure")])
            + blankline()
    }

    fn div(&mut self, attr: &Attr, bs: &[Block]) -> Doc {
        let Attr(id, classes, kvs) = attr;
        if classes.first().is_some_and(|c| c == "section") {
            if let Some((Block::Header(level, _, title), contents)) = bs.split_first() {
                return self.section(attr, *level, title, contents);
            }
        }
        if id == "refs" {
            self.state.csl_refs = Some(classes.iter().any(|c| c == "hanging-indent"));
            let contents = self.blocks(bs);
            return vcat([literal("\\startcslreferences"), contents, literal("\\stopcslreferences")]);
        }
        let mut contents = self.blocks(bs);
        if !id.is_empty() {
            contents = literal(&format!("\\reference[{}]{{}}%", label(id))) + cr() + contents;
        }
        blankline() + self.localized(kvs, contents) + blankline()
    }

    /// Switches to the language and direction given by attributes.
    fn localized(&mut self, kvs: &[(String, String)], mut contents: Doc) -> Doc {
        let get = |key: &str| kvs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let direction = match get("dir") {
            Some("rtl") => Some("righttoleft"),
            Some("ltr") => Some("lefttoright"),
            _ => None,
        };
        if let Some(d) = direction {
            contents = vcat([literal(&format!("\\startalignment[{d}]")), contents, literal("\\stopalignment")]);
        }
        if let Some(lang) = get("lang").and_then(|l| Lang::parse_or_warn(l, self.env)) {
            contents = vcat([literal(&format!("\\start\\language[{}]", language(&lang))), contents, literal("\\stop")]);
        }
        contents
    }
}

/// `[a,b]`, or nothing without options unless `always` is set.
pub(super) fn bracketed(options: Vec<Doc>, always: bool) -> Doc {
    if options.is_empty() && !always {
        return Doc::Empty;
    }
    let mut doc = literal("[");
    for (i, o) in options.into_iter().enumerate() {
        if i > 0 {
            doc += ",";
        }
        doc += o;
    }
    doc + literal("]")
}

/// Whether list items are printed without additional space between them.
fn is_tight_list(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match i.first() {
        None | Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items) | Block::OrderedList(_, items)) => i.len() == 1 && is_tight_list(items),
        _ => false,
    })
}

fn has_figure(bs: &[Block]) -> bool {
    bs.iter().any(|b| match b {
        Block::Figure(..) => true,
        Block::BlockQuote(bs) | Block::Div(_, bs) => has_figure(bs),
        Block::BulletList(items) | Block::OrderedList(_, items) => items.iter().any(|i| has_figure(i)),
        Block::DefinitionList(items) => items.iter().any(|(_, d)| d.iter().any(|d| has_figure(d))),
        Block::Table(_, _, _, head, bodies, foot) => {
            let rows = head.1.iter().chain(bodies.iter().flat_map(|b| b.2.iter().chain(&b.3))).chain(&foot.1);
            rows.flat_map(|r| &r.1).any(|c| has_figure(&c.4))
        }
        _ => false,
    })
}
