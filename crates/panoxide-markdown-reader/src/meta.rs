//! Metadata: YAML blocks and title blocks.

use crate::parser::{is_blank, Context, Parser};
use crate::state::State;
use panoxide_core::ast::*;
use panoxide_core::builder::{text, trim_inlines};
use panoxide_core::ext::*;
use panoxide_core::util::{blocks_to_inlines, is_alnum};
use panoxide_core::yaml::{self, Yaml};
use panoxide_core::Error;

impl Parser<'_, '_, '_> {
    /// `---` YAML `---` or `...`, merged into the document's metadata.
    pub fn yaml_block(&mut self) -> bool {
        let is_fence = |l: &str, dots: bool| {
            let t = l.trim_end_matches([' ', '\t']);
            t == "---" || (dots && t == "...")
        };
        if !is_fence(self.line(), false) {
            return false;
        }
        let start = self.pos;
        self.next_line();
        if self.at_end() || is_blank(self.line()) {
            self.pos = start;
            return false;
        }
        while !self.at_end() && !is_fence(self.line(), true) {
            self.next_line();
        }
        if self.at_end() {
            self.pos = start;
            return false;
        }
        // The markers are included since error messages depend on them.
        let source = format!("{}...\n", &self.src[start..self.pos]);
        self.next_line();
        match yaml::parse(&source) {
            Ok(p) => match p.value {
                Yaml::Map(m) => {
                    if !p.duplicate_keys.is_empty() {
                        let at = self.position(start);
                        for k in p.duplicate_keys {
                            self.st.warn(format!("YAML warning ({at}): Duplicate key: {k}"));
                        }
                    }
                    let line = self.line_number(start);
                    self.st.chunk = Some(self.st.source_of(line).0.unwrap_or_default() + "_chunk");
                    let meta = yaml_map(self.st, m);
                    self.st.chunk = None;
                    self.st.meta.extend(meta);
                    true
                }
                Yaml::Null => true,
                _ => {
                    self.pos = start;
                    false
                }
            },
            Err(e) => {
                let line = self.line_number(start);
                let (name, line) = self.st.source_of(line);
                let column = start - self.src[..start].rfind('\n').map_or(0, |n| n + 1) + 1;
                let at = yaml_position(name.as_deref(), line, column);
                self.st.error.get_or_insert_with(|| yaml_error(&at, &e));
                self.pos = self.src.len();
                true
            }
        }
    }

    /// `% title`, `% authors`, `% date` at the start of the document.
    pub fn pandoc_title_block(&mut self) {
        let mut fields: Vec<String> = Vec::new();
        while fields.len() < 3 {
            let Some(rest) = self.line().strip_prefix('%').filter(|_| !self.at_end()) else { break };
            let mut field = rest.trim_matches([' ', '\t']).to_string();
            self.next_line();
            while !self.at_end() && self.byte(0) == b' ' && !is_blank(self.line()) {
                field.push('\n');
                field.push_str(self.line().trim_matches([' ', '\t']));
                self.next_line();
            }
            fields.push(field);
        }
        if fields.is_empty() {
            return;
        }
        let title = self.field_inlines(&fields[0]);
        if !title.is_empty() {
            self.st.meta.insert("title".into(), MetaValue::MetaInlines(title));
        }
        if let Some(authors) = fields.get(1) {
            let names = split_authors(authors);
            let list = names.iter().map(|a| MetaValue::MetaInlines(self.field_inlines(a))).collect();
            self.st.meta.insert("author".into(), MetaValue::MetaList(list));
        }
        if let Some(date) = fields.get(2) {
            let date = self.field_inlines(date);
            if !date.is_empty() {
                self.st.meta.insert("date".into(), MetaValue::MetaInlines(date));
            }
        }
    }

    fn field_inlines(&mut self, s: &str) -> Vec<Inline> {
        let mut v = self.sub_inlines(s);
        trim_inlines(&mut v);
        v
    }

    /// MultiMarkdown `Key: value` lines at the start of the document.
    pub fn mmd_title_block(&mut self) {
        let start = self.pos;
        let mut meta = Meta::new();
        while !self.at_end() && !is_blank(self.line()) {
            let line = self.line();
            let Some((key, value)) = line.split_once(':') else {
                self.pos = start;
                return;
            };
            if key.is_empty() || !key.chars().all(|c| is_alnum(c) || matches!(c, '-' | '_' | ' ' | '\t')) {
                self.pos = start;
                return;
            }
            let key: String = key.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
            let mut value = value.trim().to_string();
            self.next_line();
            while !self.at_end() && matches!(self.byte(0), b' ' | b'\t') && !is_blank(self.line()) {
                value.push('\n');
                value.push_str(self.line().trim());
                self.next_line();
            }
            if meta.is_empty() && value.is_empty() {
                self.pos = start;
                return;
            }
            meta.insert(key, MetaValue::MetaInlines(text(value.trim())));
        }
        self.st.meta.extend(meta);
    }
}

/// Authors are separated by semicolons or newlines.
fn split_authors(mut s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while let Some(i) = s.find([';', '\n']) {
        out.push(s[..i].trim());
        s = s[i + 1..].trim_start();
    }
    out.push(s.trim());
    out
}

/// Position of YAML metadata in pandoc's error messages.
pub fn yaml_position(name: Option<&str>, line: usize, column: usize) -> String {
    let name = name.filter(|n| !n.is_empty()).map_or(String::new(), |n| format!("{n:?} "));
    format!("{name}(line {line}, column {column})")
}

pub fn yaml_error(at: &str, e: &yaml::YamlError) -> Error {
    let mut msg = format!("Error parsing YAML metadata at {at}:\n{e}");
    if msg.ends_with("did not find expected key") {
        msg.push_str("\nConsider enclosing the entire field in 'single quotes'");
    }
    Error::Parse(msg)
}

/// Converts YAML entries, skipping keys that end with an underscore.
pub fn yaml_map(st: &mut State, mut entries: Vec<(String, Yaml)>) -> Meta {
    // The order decides about the numbers of repeated identifiers.
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.into_iter().filter(|(k, _)| !k.ends_with('_')).map(|(k, v)| (k, yaml_value(st, v))).collect()
}

fn yaml_value(st: &mut State, y: Yaml) -> MetaValue {
    match y {
        Yaml::Null => MetaValue::MetaString(String::new()),
        Yaml::Bool(b) => MetaValue::MetaBool(b),
        Yaml::Num(n) => MetaValue::MetaInlines(vec![Inline::Str(n)]),
        Yaml::Str(s) => yaml_string(st, &s),
        Yaml::Seq(v) => MetaValue::MetaList(v.into_iter().map(|x| yaml_value(st, x)).collect()),
        Yaml::Map(m) => MetaValue::MetaMap(yaml_map(st, m)),
    }
}

/// Text ending with a newline is block content, other text inline content.
fn yaml_string(st: &mut State, s: &str) -> MetaValue {
    let block = s.ends_with('\n');
    let mut p = Parser::new("", st, Context::default());
    if block {
        return MetaValue::MetaBlocks(p.sub_blocks(&format!("{s}\n\n"), Context::default(), 1));
    }
    let blocks = p.sub_blocks(s, Context { open_end: true, ..Context::default() }, 1);
    MetaValue::MetaInlines(blocks_to_inlines(&blocks, &[Inline::LineBreak]))
}

/// Whether the reader looks for a title block of either kind.
pub fn title_block(p: &mut Parser) {
    if p.has(PANDOC_TITLE_BLOCK) && p.byte(0) == b'%' {
        p.pandoc_title_block();
    } else if p.has(MMD_TITLE_BLOCK) {
        p.mmd_title_block();
    }
}
