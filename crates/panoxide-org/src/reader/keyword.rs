//! Lines of the form `#+key: value`.

use super::block::{key_values, raw_line, Context, Parsed};
use super::headline::is_tag_char;
use super::source::{trim, expand_tabs, is_blank, Source};
use super::{Archived, Drawers, Reader, SubSuperscripts, Tex};
use panoxide_core::ast::*;
use panoxide_core::util::is_alnum;
use panoxide_core::Error;

/// Settings that have no effect on the document.
const IGNORED_OPTIONS: &[&str] = &[
    "-",
    ":",
    "<",
    "c",
    "date",
    "inline",
    "num",
    "pri",
    "prop",
    "stat",
    "tasks",
    "timestamp",
    "title",
    "toc",
];

impl Reader<'_> {
    pub(super) fn keyword(&mut self, src: &Source, i: usize, end: usize) -> Parsed {
        let line = src.lines[i].trim_start();
        let raw = || Some((vec![raw_line(line)], i + 1));
        let Some((key, value)) = line[2..].split_once(':') else {
            return raw();
        };
        let key = key.to_ascii_lowercase();
        let value = trim(value);
        let mut out = Vec::new();
        match key.as_str() {
            "title" | "author" | "description" | "keywords" | "subtitle" | "institute"
            | "nocite" => {
                let content = self.inlines_of(value);
                self.add_line(&key, content);
            }
            "header-includes" => {
                let content = self.inlines_of(value);
                if let Some(MetaValue::MetaList(parts)) = self.meta.get_mut(&key) {
                    let mut joined = Vec::new();
                    for part in std::mem::take(parts) {
                        if let MetaValue::MetaInlines(part) = part {
                            join_line(&mut joined, part);
                        }
                    }
                    self.meta
                        .insert(key.clone(), MetaValue::MetaInlines(joined));
                }
                self.add_line(&key, content);
            }
            "date" => {
                let content = self.inlines_of(value);
                self.meta.insert(key, MetaValue::MetaInlines(content));
            }
            "email" | "creator" => self.set(&key, value),
            "language" => self.set("lang", value),
            "latex_class" => self.set("documentclass", value),
            "latex_class_options" => self.set("classoption", value.trim_matches(['[', ']'])),
            "bibliography" => self.add_item("bibliography", MetaValue::MetaString(value.into())),
            "latex_header" | "latex_header_extra" => self.add_header("latex", value),
            "html_head" | "html_head_extra" => self.add_header("html", value),
            "print_bibliography" => {
                out.push(Block::Div(Attr("refs".into(), vec![], vec![]), vec![]))
            }
            "html" | "latex" | "beamer" | "texinfo" => out.push(Block::RawBlock(key, value.into())),
            "todo" | "seq_todo" | "typ_todo" if !value.is_empty() => self.define_states(value),
            "select_tags" | "exclude_tags" => {
                let tags: Vec<String> = value.split_whitespace().map(String::from).collect();
                if !tags.iter().all(|t| t.chars().all(is_tag_char)) {
                    return raw();
                }
                match key.as_str() {
                    "select_tags" => self.select_tags.get_or_insert_default().extend(tags),
                    _ => self.exclude_tags.get_or_insert_default().extend(tags),
                }
            }
            "macro" => {
                if value.is_empty() {
                    return raw();
                }
                let n = value.find([' ', '\t']).unwrap_or(value.len());
                self.macros
                    .insert(value[..n].into(), trim(&value[n..]).into());
            }
            "link" => {
                let (name, url) = value.split_once([' ', '\t']).unwrap_or((value, ""));
                if !name.starts_with(char::is_alphabetic) {
                    return raw();
                }
                self.link_abbreviations
                    .insert(name.into(), trim(url).into());
            }
            "options" => self.options(value),
            "include" => match self.include(
                i,
                line[2..].split_once(':').map_or("", |l| l.1).trim_start(),
            ) {
                Some(blocks) => out = blocks,
                None => return raw(),
            },
            _ => return raw(),
        }
        debug_assert!(i < end);
        Some((out, i + 1))
    }

    fn set(&mut self, key: &str, value: &str) {
        self.meta
            .insert(key.into(), MetaValue::MetaString(value.into()));
    }

    /// Adds a line to inline metadata.
    fn add_line(&mut self, key: &str, content: Vec<Inline>) {
        match self.meta.get_mut(key) {
            Some(MetaValue::MetaInlines(old)) if !old.is_empty() => {
                old.push(Inline::SoftBreak);
                old.extend(content);
            }
            _ => drop(
                self.meta
                    .insert(key.into(), MetaValue::MetaInlines(content)),
            ),
        }
    }

    /// Adds an element to a list, which a value before it becomes part of.
    fn add_item(&mut self, key: &str, item: MetaValue) {
        let list = match self.meta.remove(key) {
            Some(MetaValue::MetaList(mut list)) => {
                list.push(item);
                list
            }
            Some(old) => vec![old, item],
            None => vec![item],
        };
        self.meta.insert(key.into(), MetaValue::MetaList(list));
    }

    fn add_header(&mut self, format: &str, value: &str) {
        let raw = Inline::RawInline(format.into(), value.into());
        self.add_item("header-includes", MetaValue::MetaInlines(vec![raw]));
    }

    pub(super) fn take_meta(&mut self) -> Meta {
        let mut meta = std::mem::take(&mut self.meta);
        let s = &self.settings;
        for (key, shown) in [
            ("author", s.with_author),
            ("creator", s.with_creator),
            ("email", s.with_email),
        ] {
            if !shown {
                meta.remove(key);
            }
        }
        for (key, value) in self.document_properties.drain(..) {
            meta.insert(key.to_lowercase(), MetaValue::MetaString(value));
        }
        meta
    }

    /// `TODO(t) NEXT | DONE(d@/!)`
    fn define_states(&mut self, value: &str) {
        if !std::mem::replace(&mut self.custom_todo_states, true) {
            self.todo_states.clear();
        }
        let first = self.todo_states.len();
        let mut done = false;
        for word in value.split_whitespace() {
            if word == "|" {
                done = true;
                continue;
            }
            let name = word.split('(').next().unwrap_or(word);
            self.todo_states.push((name.into(), done));
        }
        if !done && self.todo_states.len() > first {
            self.todo_states.last_mut().unwrap().1 = true;
        }
    }

    fn options(&mut self, value: &str) {
        let mut rest = value;
        while !rest.is_empty() {
            let word = &rest[..rest.find([' ', '\t']).unwrap_or(rest.len())];
            let mut len = word.len();
            // The part after a leading colon belongs to the name.
            let colon = word
                .char_indices()
                .skip(1)
                .find(|c| c.1 == ':')
                .map(|c| c.0);
            let (name, value) = colon.map_or((word, None), |n| (&word[..n], Some(&word[n + 1..])));
            let known = match (name, value.filter(|v| !v.is_empty())) {
                (name, Some(value)) => match name {
                    "H" => {
                        let digits = value.bytes().take_while(u8::is_ascii_digit).count();
                        if let Ok(n) = value[..digits].parse() {
                            self.settings.headline_levels = n;
                            len = name.len() + 1 + digits;
                        }
                        digits > 0
                    }
                    "d" => {
                        let list = rest[2..]
                            .starts_with('(')
                            .then(|| drawer_list(&rest[2..]))
                            .flatten();
                        self.settings.drawers = match list {
                            Some((drawers, n)) => {
                                len = 2 + n;
                                drawers
                            }
                            None if is_false(value) => Drawers::Only(vec![]),
                            None => Drawers::Except(vec![]),
                        };
                        true
                    }
                    _ => self.option(name, value),
                },
                _ => false,
            };
            if !known {
                self.env
                    .warn(format!("Ignoring unknown Org export option: {word}"));
            }
            rest = rest[len..].trim_start();
        }
    }

    /// Changes a setting. Returns whether it is known.
    fn option(&mut self, name: &str, value: &str) -> bool {
        let on = !is_false(value);
        let s = &mut self.settings;
        match name {
            "'" => s.smart_quotes = on,
            "*" => s.emphasis = on,
            "-" => s.special_strings = on,
            "\\n" => s.preserve_breaks = on,
            "^" => {
                s.sub_superscripts = match value {
                    "nil" => SubSuperscripts::No,
                    "{}" => SubSuperscripts::Braces,
                    _ => SubSuperscripts::Yes,
                }
            }
            "|" => s.tables = on,
            "arch" => {
                s.archived = match value {
                    "nil" => Archived::No,
                    "headline" => Archived::HeadlineOnly,
                    _ => Archived::Yes,
                }
            }
            "author" => s.with_author = on,
            "creator" => s.with_creator = on,
            "e" => s.entities = on,
            "email" => s.with_email = on,
            "f" => s.footnotes = on,
            "p" => s.planning = on,
            "tags" => s.tags = on,
            "tex" => {
                s.tex = match value {
                    "nil" => Tex::No,
                    "verbatim" => Tex::Verbatim,
                    _ => Tex::Yes,
                }
            }
            "todo" => s.todo = on,
            _ => return IGNORED_OPTIONS.contains(&name),
        }
        true
    }

    /// `#+INCLUDE: "file" src c :lines "1-3"`. `None` if it is malformed.
    fn include(&mut self, i: usize, value: &str) -> Option<Vec<Block>> {
        let (path, rest) = value.strip_prefix('"')?.split_once('"')?;
        let at = if rest.starts_with(':') {
            0
        } else {
            rest.find(" :").map_or(rest.len(), |n| n + 1)
        };
        if !rest.is_empty() && is_blank(rest) {
            return None;
        }
        let words: Vec<&str> = rest[..at].split_whitespace().collect();
        let is_word = |w: &&str| {
            w.starts_with(is_alnum) && w.chars().all(|c| is_alnum(c) || matches!(c, '-' | '_'))
        };
        if !words.iter().all(is_word) {
            return None;
        }
        let params = key_values(rest[at..].trim())?;
        let param = |name: &str| params.iter().find(|p| p.0 == name).map(|p| p.1.as_str());

        let line = i + 2 - self.chunk.unwrap_or(0);
        let source = match self.chunk {
            Some(_) => &format!("{}_chunk ", self.source_name().trim_end()),
            None => &self.source_name(),
        };
        let text = match self.env.read_file(path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).replace('\r', ""),
            Err(_) => {
                self.env.warn(format!(
                    "Could not load include file {path} at {source}line {line} column 1"
                ));
                String::new()
            }
        };
        let text = match param("lines") {
            Some(range) if range.starts_with('"') => select_lines(text, range),
            _ => text,
        };
        match words.as_slice() {
            ["src", language @ ..] => {
                let attr = match language {
                    [language] => Attr(String::new(), vec![language.to_string()], vec![]),
                    _ => Attr::empty(),
                };
                return Some(vec![Block::CodeBlock(attr, text)]);
            }
            ["example", ..] => return Some(vec![Block::CodeBlock(Attr::empty(), text)]),
            ["export", format] => return Some(vec![Block::RawBlock(format.to_string(), text)]),
            ["export"] => return Some(Vec::new()),
            _ => {}
        }
        if self.include_stack.iter().any(|p| p == path) {
            let source = source.trim_end();
            let message = format!("Include file loop at \"{source}\" (line {line}, column 1)");
            self.fail(Error::Parse(message));
            return Some(Vec::new());
        }
        self.include_stack.push(path.into());
        let chunk = self.chunk.take();
        let text = expand_tabs(&text, self.tab_stop);
        self.inline.allowance += super::allowance(&text);
        let mut blocks = self.nested(|r| r.document(&Source::included(&text), Context::Open));
        self.chunk = chunk;
        self.include_stack.pop();
        if std::mem::take(&mut self.broken_include) {
            return None;
        }
        if let Some(level) = param("minlevel").and_then(|l| l.parse().ok()) {
            shift_headings(&mut blocks, level);
        }
        Some(blocks)
    }
}

fn join_line(out: &mut Vec<Inline>, content: Vec<Inline>) {
    if !out.is_empty() {
        out.push(Inline::SoftBreak);
    }
    out.extend(content);
}

fn is_false(value: &str) -> bool {
    matches!(value, "nil" | "{}" | "()")
}

/// `("A" "B")` or `(not "A" "B")` and its length.
fn drawer_list(s: &str) -> Option<(Drawers, usize)> {
    let mut rest = s.strip_prefix('(')?;
    let except = rest.starts_with("not");
    if except {
        rest = rest[3..].trim_start();
    }
    let mut names = Vec::new();
    while let Some(quoted) = rest.strip_prefix('"') {
        let (name, after) = quoted.split_once('"')?;
        names.push(name.to_string());
        rest = after.trim_start();
    }
    let rest = rest.strip_prefix(')')?;
    Some((
        if except {
            Drawers::Except(names)
        } else {
            Drawers::Only(names)
        },
        s.len() - rest.len(),
    ))
}

/// The lines given by `2-5`, where the end is not included.
fn select_lines(text: String, range: &str) -> String {
    let range = range.strip_prefix('"').unwrap_or(range);
    let range = range.strip_suffix('"').unwrap_or(range);
    let (from, to) = range.split_once('-').unwrap_or((range, range));
    let number = |s: &str| s.trim().parse::<usize>().ok();
    let (from, to) = (number(from), number(to));
    if from.is_none() && to.is_none() {
        return text;
    }
    let count = to.map_or(usize::MAX, |to| to.saturating_sub(from.unwrap_or(1)));
    let mut out = String::new();
    for line in text
        .lines()
        .skip(from.unwrap_or(1).saturating_sub(1))
        .take(count)
    {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Moves all headings so that the highest one gets `level`.
fn shift_headings(blocks: &mut [Block], level: i64) {
    let levels = blocks.iter().filter_map(|b| {
        if let Block::Header(l, ..) = b {
            Some(*l)
        } else {
            None
        }
    });
    let Some(highest) = levels.min() else { return };
    for b in blocks {
        if let Block::Header(l, _, content) = b {
            *l += level - highest;
            if *l <= 0 {
                *b = Block::Para(std::mem::take(content));
            }
        }
    }
}
