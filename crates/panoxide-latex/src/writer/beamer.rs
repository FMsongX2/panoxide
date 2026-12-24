//! Slides.

use super::escape::label;
use super::query::{any_block, Node};
use super::*;
use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_layout::{braces, literal, vcat, vsep};
use panoxide_writer::sections::{slide_level, EMPTY_SLIDE_TITLE};
use panoxide_writer::{make_sections, SectionOptions};

/// Classes and attributes of headings that become options of the frame.
const FRAME_OPTIONS: &[&str] = &[
    "allowdisplaybreaks",
    "allowframebreaks",
    "b",
    "c",
    "containsverbatim",
    "environment",
    "fragile",
    "label",
    "noframenumbering",
    "plain",
    "s",
    "shrink",
    "squeeze",
    "standout",
    "t",
];

impl Writer<'_> {
    pub(super) fn slides(&mut self, mut blocks: Vec<Block>) -> Doc {
        self.slide_level = self.opts.slide_level.unwrap_or_else(|| slide_level(&blocks));
        // The heading of a bibliography at the end begins a slide of its own.
        if let Some(Block::Div(Attr(id, ..), bs)) = blocks.last_mut() {
            if id == "refs" && matches!(bs.first(), Some(Block::Header(..))) {
                let heading = bs.remove(0);
                blocks.insert(blocks.len() - 1, heading);
            }
        }
        let options = SectionOptions { slide_level: Some(self.slide_level), ..Default::default() };
        let blocks = make_sections(&options, blocks);
        self.blocks(&blocks)
    }

    /// A `Div` with a meaning in beamer.
    pub(super) fn beamer_div(&mut self, attr: &Attr, bs: &[Block]) -> Option<Doc> {
        let Attr(id, classes, kvs) = attr;
        let has = |c: &str| classes.iter().any(|x| x == c);
        if classes.first().is_some_and(|c| c == "section") {
            if let Some((Block::Header(level, header_attr, title), contents)) = bs.split_first() {
                let incremental =
                    if *level < self.slide_level { self.incremental_in(classes) } else { self.incremental };
                return Some(with!(
                    self.incremental = incremental,
                    self.section(attr, *level, header_attr, title, contents)
                ));
            }
        }
        if has("notes") {
            return Some(literal("\\note") + braces(self.div_contents(attr, bs)));
        }
        if !["incremental", "nonincremental", "columns", "column"].iter().any(|c| has(c)) {
            return None;
        }
        let incremental = self.incremental_in(classes);
        let contents = with!(self.incremental = incremental, self.div_contents(attr, bs));
        Some(vcat([self.block_anchor(id), columns(classes, kvs, contents)]))
    }

    /// Whether lists in a block with these classes appear step by step.
    fn incremental_in(&self, classes: &[String]) -> bool {
        let has = |c: &str| classes.iter().any(|x| x == c);
        has("incremental") || self.incremental && !has("nonincremental")
    }

    fn section(&mut self, attr: &Attr, level: i64, header: &Attr, title: &[Inline], contents: &[Block]) -> Doc {
        let Attr(id, classes, kvs) = attr;
        let title_is_marker = matches!(title, [Inline::Str(s)] if s == EMPTY_SLIDE_TITLE);
        let options = |id: &str| Attr(id.to_string(), classes[1..].to_vec(), kvs.clone());
        if level < self.slide_level {
            let heading = if header.0.is_empty() || *id == header.0 {
                self.header(level, &options(id), title)
            } else {
                vcat([self.anchor(id), self.header(level, &options(&header.0), title)])
            };
            let starts_slide = |b: &Block| match b {
                Block::Div(Attr(_, c, _), bs) if c.first().is_some_and(|c| c == "section") => {
                    !matches!(bs.first(), Some(Block::Header(l, ..)) if *l > self.slide_level)
                }
                _ => false,
            };
            let split = contents.iter().position(starts_slide).unwrap_or(contents.len());
            let (initial, sections) = contents.split_at(split);
            let is_notes = |b: &Block| matches!(b, Block::Div(Attr(_, c, _), _) if c.iter().any(|c| c == "notes"));
            let slide = if initial.iter().all(is_notes) {
                self.blocks(initial)
            } else {
                self.frame(&options(""), Some(title), initial)
            };
            let mut section = vsep([heading, slide, self.blocks(sections)]);
            if classes.iter().any(|c| c == "csl-bib-body") {
                section = self.bibliography_environment(attr, section);
            }
            let section = columns(&classes[1..], kvs, self.localized(kvs, section));
            return if classes.iter().any(|c| c == "notes") { literal("\\note") + braces(section) } else { section };
        }
        if level == self.slide_level {
            if title_is_marker {
                return self.frame(&Attr::empty(), None, contents);
            }
            return self.frame(&options(id), Some(title), contents);
        }
        let has = |c: &str| classes.iter().any(|x| x == c);
        let env = if has("example") {
            "exampleblock"
        } else if has("alert") {
            "alertblock"
        } else {
            "block"
        };
        self.empty_line = true;
        let title = self.inlines(title);
        let contents = self.blocks(contents);
        let block = vcat([
            literal(&format!("\\begin{{{env}}}")) + braces(title),
            self.anchor(id),
            contents,
            literal(&format!("\\end{{{env}}}")),
        ]);
        columns(&classes[1..], kvs, self.localized(kvs, block))
    }

    fn frame(&mut self, Attr(id, classes, kvs): &Attr, title: Option<&[Inline]>, contents: &[Block]) -> Doc {
        let mut options: Vec<String> = Vec::new();
        let has_code = any_block(contents, &mut |n| {
            matches!(n, Node::Block(Block::CodeBlock(..)) | Node::Inline(Inline::Code(..)))
        });
        if has_code && !classes.iter().chain(kvs.iter().map(|(k, _)| k)).any(|c| c == "fragile") {
            options.push("fragile".into());
        }
        options.extend(classes.iter().filter(|c| FRAME_OPTIONS.contains(&c.as_str())).cloned());
        for (k, v) in kvs {
            if FRAME_OPTIONS.contains(&k.as_str()) {
                options.push(format!("{k}={v}"));
            }
        }
        options.extend(kvs.iter().filter(|(k, _)| k == "frameoptions").map(|(_, v)| v.clone()));
        let options = if options.is_empty() { String::new() } else { format!("[{}]", options.join(",")) };
        self.empty_line = true;
        let title = title.map_or(Doc::Empty, |t| braces(self.inlines(t)));
        let contents = self.blocks(contents);
        let contents = columns(classes, kvs, self.localized(kvs, contents));
        let anchor = if id.is_empty() {
            Doc::Empty
        } else {
            literal(&format!("\\protect\\phantomsection\\label{{{}}}", label(id)))
        };
        vcat([literal(&format!("\\begin{{frame}}{options}")) + title, anchor, contents, literal("\\end{frame}")])
    }
}

/// Adds the environments for columns around the contents of a block.
fn columns(classes: &[String], kvs: &[(String, String)], mut contents: Doc) -> Doc {
    let has = |c: &str| classes.iter().any(|x| x == c);
    let get = |key: &str| kvs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    if has("column") {
        let width = get("width").unwrap_or("48%");
        let width = match Dimension::parse(width.trim()) {
            Some(Dimension::Percent(p)) => inline::decimal(p / 100.0),
            _ => width.to_string(),
        };
        let align = get("align").map(|a| format!("[{}]", alignment(a))).unwrap_or_default();
        contents = vcat([
            literal(&format!("\\begin{{column}}{align}{{{width}\\linewidth}}")),
            contents,
            literal("\\end{column}"),
        ]);
    }
    if has("columns") {
        let mut options = vec![alignment(get("align").unwrap_or("top")).to_string()];
        if let Some(w) = get("totalwidth") {
            options.push(format!("totalwidth={w}"));
        }
        if has("onlytextwidth") {
            options.push("onlytextwidth".into());
        }
        contents =
            vcat([literal(&format!("\\begin{{columns}}[{}]", options.join(","))), contents, literal("\\end{columns}")]);
    }
    contents
}

/// Vertical alignment of columns.
fn alignment(name: &str) -> &str {
    match name {
        "top" => "T",
        "top-baseline" => "t",
        "center" => "c",
        "bottom" => "b",
        other => other,
    }
}
