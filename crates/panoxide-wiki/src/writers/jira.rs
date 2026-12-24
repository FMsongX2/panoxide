//! Jira wiki markup.
//!
//! The markup types, the escaping of plain text and the rendering are ported
//! from jira-wiki-markup 1.5.1 (`Text.Jira.Markup`, `Text.Jira.Printer`,
//! `Text.Jira.Parser.PlainText`).
//! Copyright (C) 2019-2023 Albert Krewinkel. License: MIT
//! (see `licenses/jira-wiki-markup.txt`).

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::literal;
use panoxide_writer::SimpleTable;

/// Writes `jira`.
pub fn write_jira(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, notes: Vec::new(), in_panel: false };
    let mut body = render_blocks(&w.blocks(&doc.blocks, env), &mut Place::default());
    for (n, note) in w.notes.iter().enumerate() {
        if n == 0 {
            body.push('\n');
        }
        body.push_str(&format!("\n\\[{}] {}\n", n + 1, render_blocks(note, &mut Place::default())));
    }
    standalone_text(
        doc,
        opts,
        env,
        &mut w,
        |w, b, e| Ok(literal(&render_blocks(&w.blocks(b, e), &mut Place::default()))),
        |w, i, e| Ok(literal(&render_inlines(&w.inlines(i, e)))),
        body,
    )
}

#[derive(Debug, Clone, PartialEq)]
enum Jira {
    Anchor(String),
    Color(String, Vec<Jira>),
    Image(Vec<(String, String)>, String),
    LineBreak,
    Link(LinkKind, Vec<Jira>, String),
    Monospaced(Vec<Jira>),
    Space,
    Special(char),
    Str(String),
    Styled(char, Vec<Jira>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LinkKind {
    Attachment,
    Email,
    External,
    SmartCard,
    SmartLink,
    User,
}

#[derive(Debug, Clone, PartialEq)]
enum JiraBlock {
    Code(String, String),
    Quote(Vec<JiraBlock>),
    Header(i64, Vec<Jira>),
    Rule,
    List(char, Vec<Vec<JiraBlock>>),
    NoFormat(String),
    Panel(Vec<(String, String)>, Vec<JiraBlock>),
    Para(Vec<Jira>),
    /// Rows of cells; `true` marks a header row.
    Table(Vec<(bool, Vec<Vec<JiraBlock>>)>),
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    notes: Vec<Vec<JiraBlock>>,
    /// Panels cannot be nested.
    in_panel: bool,
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Vec<JiraBlock> {
        let mut out = Vec::new();
        for b in bs {
            self.block(b, env, &mut out);
        }
        out
    }

    fn block(&mut self, b: &Block, env: &mut Env, out: &mut Vec<JiraBlock>) {
        match b {
            Block::Plain(i) | Block::Para(i) => out.push(JiraBlock::Para(self.inlines(i, env))),
            Block::LineBlock(lines) => out.push(JiraBlock::Para(self.inlines(&joined_lines(lines), env))),
            Block::CodeBlock(Attr(id, classes, _), code) => {
                if !id.is_empty() {
                    out.push(JiraBlock::Para(vec![Jira::Anchor(id.clone())]));
                }
                out.push(match classes.first() {
                    Some(lang) => JiraBlock::Code(lang.clone(), code.clone()),
                    None => JiraBlock::NoFormat(code.clone()),
                });
            }
            Block::RawBlock(f, s) => {
                if f == "jira" {
                    out.push(JiraBlock::Para(vec![Jira::Str(s.clone())]));
                }
            }
            Block::BlockQuote(bs) => out.push(JiraBlock::Quote(self.blocks(bs, env))),
            Block::OrderedList(_, items) => {
                let items = items.iter().map(|i| self.blocks(i, env)).collect();
                out.push(JiraBlock::List('#', items));
            }
            Block::BulletList(items) => {
                let items = items.iter().map(|i| self.blocks(i, env)).collect();
                out.push(JiraBlock::List('*', items));
            }
            Block::DefinitionList(items) => {
                let mut list = Vec::with_capacity(items.len());
                for (term, defs) in items {
                    let mut item = vec![JiraBlock::Para(vec![Jira::Styled('*', self.inlines(term, env))])];
                    for d in defs {
                        item.extend(self.blocks(d, env));
                    }
                    list.push(item);
                }
                out.push(JiraBlock::List('*', list));
            }
            Block::Header(level, Attr(id, ..), i) => {
                let mut inlines = vec![Jira::Anchor(id.clone())];
                inlines.extend(self.inlines(i, env));
                out.push(JiraBlock::Header(*level, inlines));
            }
            Block::HorizontalRule => out.push(JiraBlock::Rule),
            Block::Div(attr, bs) | Block::Figure(attr, _, bs) => self.div(attr, bs, env, out),
            Block::Table(..) => {
                let t = SimpleTable::new(&b.as_table().unwrap());
                let mut rows = Vec::with_capacity(t.rows.len() + 1);
                if t.has_header() {
                    rows.push((true, t.header.iter().map(|c| self.blocks(c, env)).collect()));
                }
                for r in &t.rows {
                    rows.push((false, r.iter().map(|c| self.blocks(c, env)).collect()));
                }
                out.push(JiraBlock::Table(rows));
            }
        }
    }

    fn div(&mut self, Attr(id, classes, kvs): &Attr, bs: &[Block], env: &mut Env, out: &mut Vec<JiraBlock>) {
        let panel = !self.in_panel && (!kvs.is_empty() || classes.iter().any(|c| c == "panel"));
        let outer = self.in_panel;
        self.in_panel |= panel;
        let mut inner = self.blocks(bs, env);
        self.in_panel = outer;
        if !id.is_empty() {
            let anchor = Jira::Anchor(id.clone());
            match inner.first_mut() {
                Some(JiraBlock::Para(i)) => i.insert(0, anchor),
                _ => inner.insert(0, JiraBlock::Para(vec![anchor])),
            }
        }
        if !panel {
            out.extend(inner);
        } else {
            out.push(JiraBlock::Panel(kvs.clone(), inner));
        }
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Vec<Jira> {
        let mut out = Vec::with_capacity(inl.len());
        for i in inl {
            self.inline(i, env, &mut out);
        }
        out
    }

    fn inline(&mut self, i: &Inline, env: &mut Env, out: &mut Vec<Jira>) {
        let mut styled = |c: char, x: &[Inline], env: &mut Env| {
            let x = self.inlines(x, env);
            out.push(Jira::Styled(c, x));
        };
        match i {
            Inline::Str(s) => plain_text(s, out),
            Inline::Emph(x) => styled('_', x, env),
            Inline::Strong(x) | Inline::SmallCaps(x) => styled('*', x, env),
            Inline::Underline(x) => styled('+', x, env),
            Inline::Strikeout(x) => styled('-', x, env),
            Inline::Superscript(x) => styled('^', x, env),
            Inline::Subscript(x) => styled('~', x, env),
            Inline::Quoted(kind, x) => {
                let q = Jira::Str(if *kind == QuoteType::SingleQuote { "'" } else { "\"" }.into());
                out.push(q.clone());
                out.extend(self.inlines(x, env));
                out.push(q);
            }
            Inline::Cite(_, x) => out.extend(self.inlines(x, env)),
            Inline::Code(_, s) => {
                let mut text = Vec::new();
                plain_text(s, &mut text);
                out.push(Jira::Monospaced(text));
            }
            Inline::Space => out.push(Jira::Space),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => out.push(Jira::LineBreak),
            Inline::SoftBreak => out.push(Jira::Space),
            Inline::LineBreak => out.push(Jira::LineBreak),
            Inline::Math(kind, tex) => {
                let math = self.inlines(&math_inlines(*kind, tex, env), env);
                let display = *kind == MathType::DisplayMath;
                out.extend(display.then_some(Jira::LineBreak));
                out.extend(math);
                out.extend(display.then_some(Jira::LineBreak));
            }
            Inline::RawInline(f, s) => {
                if f == "jira" {
                    out.push(Jira::Str(s.clone()));
                }
            }
            Inline::Span(Attr(id, _, kvs), x) => {
                let mut inner = Vec::new();
                if !id.is_empty() {
                    inner.push(Jira::Anchor(id.clone()));
                }
                inner.extend(self.inlines(x, env));
                match kvs.iter().find(|(k, _)| k == "color") {
                    Some((_, color)) => out.push(Jira::Color(color.clone(), inner)),
                    None => out.extend(inner),
                }
            }
            Inline::Link(Attr(_, classes, _), label, Target(src, _)) => {
                let has = |c: &str| classes.iter().any(|x| x == c);
                let (kind, url) = if has("user-account") {
                    (LinkKind::User, src.strip_prefix('~').unwrap_or(src))
                } else if has("attachment") {
                    (LinkKind::Attachment, &src[..])
                } else if has("smart-card") {
                    (LinkKind::SmartCard, &src[..])
                } else if has("smart-link") {
                    (LinkKind::SmartLink, &src[..])
                } else if let Some(mail) = src.strip_prefix("mailto:") {
                    (LinkKind::Email, mail)
                } else {
                    (LinkKind::External, &src[..])
                };
                let alias = match &label[..] {
                    [Inline::Str(s)] if s == url => Vec::new(),
                    _ if panoxide_core::util::stringify(label) == *src => Vec::new(),
                    _ => self.inlines(label, env),
                };
                out.push(Jira::Link(kind, alias, url.to_string()));
            }
            Inline::Image(Attr(_, classes, kvs), alt, Target(src, title)) => {
                let mut params = Vec::new();
                if classes.iter().any(|c| c == "thumbnail") {
                    params.push(("thumbnail".to_string(), String::new()));
                } else {
                    let alt = panoxide_core::util::stringify(alt);
                    if !title.is_empty() {
                        params.push(("title".into(), title.clone()));
                    }
                    if !alt.is_empty() {
                        params.push(("alt".into(), alt));
                    }
                    params.extend(kvs.iter().cloned());
                }
                out.push(Jira::Image(params, src.clone()));
            }
            Inline::Note(bs) => {
                let mut inner = Writer { opts: self.opts, notes: Vec::new(), in_panel: false };
                self.notes.push(inner.blocks(bs, env));
                out.push(Jira::Str(format!("[{}]", self.notes.len())));
            }
        }
    }
}

const SPECIAL: &str = "_+-*^~|[]{}(?!&\\:;";

const ICONS: &[&str] = &[
    ";)",
    ":D",
    ":)",
    ":(",
    ":P",
    "(y)",
    "(n)",
    "(i)",
    "(/)",
    "(x)",
    "(!)",
    "(+)",
    "(-)",
    "(?)",
    "(on)",
    "(off)",
    "(*)",
    "(*r)",
    "(*g)",
    "(*b)",
    "(*y)",
    "(flag)",
    "(flagoff)",
];

/// Splits text into markup elements that render as that text.
fn plain_text(s: &str, out: &mut Vec<Jira>) {
    let first = out.len();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let len = if c == ' ' {
            let n = rest.len() - rest.trim_start_matches(' ').len();
            // A final space is dropped.
            if n < rest.len() {
                out.push(Jira::Space);
            }
            n
        } else if let Some(icon) = icon(rest) {
            push_str(out, first, &format!("\\{icon}"));
            icon.len()
        } else if SPECIAL.contains(c) {
            out.push(Jira::Special(c));
            c.len_utf8()
        } else {
            let n = rest.find(|c: char| c == ' ' || SPECIAL.contains(c)).unwrap_or(rest.len());
            push_str(out, first, &rest[..n]);
            n
        };
        rest = &rest[len..];
    }
}

fn icon(s: &str) -> Option<&'static str> {
    let icon = ICONS.iter().find(|i| s.starts_with(**i))?;
    let next = s[icon.len()..].chars().next();
    (!next.is_some_and(char::is_alphanumeric)).then_some(icon)
}

fn push_str(out: &mut Vec<Jira>, first: usize, s: &str) {
    if out.len() > first {
        if let Some(Jira::Str(t)) = out.last_mut() {
            t.push_str(s);
            return;
        }
    }
    out.push(Jira::Str(s.to_string()));
}

/// Where a block is rendered.
#[derive(Default)]
struct Place {
    table: bool,
    /// Markers of the enclosing lists.
    list: String,
}

impl Place {
    fn newline(&self) -> &'static str {
        if self.table || !self.list.is_empty() {
            ""
        } else {
            "\n"
        }
    }
}

fn render_blocks(bs: &[JiraBlock], place: &mut Place) -> String {
    let mut out = String::new();
    for (i, b) in bs.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        render_block(b, place, &mut out);
    }
    out
}

fn render_block(b: &JiraBlock, place: &mut Place, out: &mut String) {
    match b {
        JiraBlock::Code(lang, code) => out.push_str(&format!("{{code:{lang}}}\n{code}\n{{code}}")),
        JiraBlock::NoFormat(code) => out.push_str(&format!("{{noformat}}\n{code}{{noformat}}")),
        JiraBlock::Quote(bs) => match &bs[..] {
            [JiraBlock::Para(i)] if !i.contains(&Jira::LineBreak) => {
                out.push_str("bq. ");
                out.push_str(&render_inlines(i));
            }
            _ => out.push_str(&format!("{{quote}}\n{}{{quote}}", render_blocks(bs, place))),
        },
        JiraBlock::Panel(params, bs) => {
            out.push_str("{panel");
            for (i, (k, v)) in params.iter().enumerate() {
                out.push_str(&format!("{}{k}={v}", if i == 0 { ':' } else { '|' }));
            }
            out.push_str(&format!("}}\n{}{{panel}}", render_blocks(bs, place)));
        }
        JiraBlock::Header(level, i) => out.push_str(&format!("h{level}. {}", render_inlines(i))),
        JiraBlock::Rule => out.push_str("----"),
        JiraBlock::Para(i) => {
            out.push_str(&render_inlines(i));
            out.push_str(place.newline());
        }
        JiraBlock::List(marker, items) => {
            place.list.push(*marker);
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                if !matches!(item.first(), Some(JiraBlock::List(..))) {
                    out.push_str(&place.list);
                    out.push(' ');
                }
                out.push_str(&render_blocks(item, place));
            }
            place.list.pop();
            out.push_str(place.newline());
        }
        JiraBlock::Table(rows) => {
            let outer = std::mem::replace(&mut place.table, true);
            for (header, cells) in rows {
                let sep = if *header { "||" } else { "|" };
                for c in cells {
                    out.push_str(&format!("{sep} {} ", render_blocks(c, place)));
                }
                if cells.is_empty() {
                    out.push(' ');
                }
                out.push_str(sep);
                out.push('\n');
            }
            place.table = outer;
        }
    }
}

fn render_inlines(inl: &[Jira]) -> String {
    let mut out = String::new();
    let mut rest = inl;
    while let Some((x, tail)) = rest.split_first() {
        rest = tail;
        match (x, tail) {
            (Jira::Str(_), [Jira::Styled(c, i), after @ ..]) => {
                render_inline(x, &mut out);
                render_safely(*c, i, &mut out);
                rest = after;
            }
            (Jira::Styled(c, i), [Jira::Str(t), after @ ..]) if t.starts_with(char::is_alphanumeric) => {
                render_safely(*c, i, &mut out);
                out.push_str(t);
                rest = after;
            }
            // Inside a word or between spaces, only braces need escaping.
            (Jira::Str(_), [Jira::Special(c), Jira::Str(_), ..])
            | (Jira::Space | Jira::LineBreak, [Jira::Special(c), Jira::Space, ..])
                if !matches!(c, '{' | '}') =>
            {
                render_inline(x, &mut out);
                out.push(*c);
                rest = &tail[1..];
            }
            // Colons and semicolons matter only at the start of a smiley.
            (Jira::Special(c @ (':' | ';')), after) if !matches!(after.first(), Some(Jira::Str(s)) if matches!(&s[..], "D" | ")" | "(" | "P")) => {
                out.push(*c)
            }
            (Jira::Special('?'), after) if after.first() != Some(&Jira::Special('?')) => out.push('?'),
            _ => render_inline(x, &mut out),
        }
    }
    out
}

fn render_safely(c: char, i: &[Jira], out: &mut String) {
    out.push_str(&format!("{{{c}}}{}{{{c}}}", render_inlines(i)));
}

fn render_inline(x: &Jira, out: &mut String) {
    match x {
        Jira::Anchor(name) => out.push_str(&format!("{{anchor:{name}}}")),
        Jira::Color(color, i) => out.push_str(&format!("{{color:{color}}}{}{{color}}", render_inlines(i))),
        Jira::Image(params, url) => {
            out.push('!');
            out.push_str(url);
            for (i, (k, v)) in params.iter().enumerate() {
                out.push_str(if i == 0 { "|" } else { ", " });
                out.push_str(k);
                if k != "thumbnail" {
                    out.push('=');
                    out.push_str(v);
                }
            }
            out.push('!');
        }
        Jira::LineBreak => out.push('\n'),
        Jira::Space => out.push(' '),
        // A backslash cannot be escaped.
        Jira::Special('\\') => out.push_str("&bsol;"),
        Jira::Special(c) => out.extend(['\\', *c]),
        Jira::Str(s) => out.push_str(s),
        Jira::Monospaced(i) => out.push_str(&format!("{{{{{}}}}}", render_inlines(i))),
        Jira::Styled(c, i) => out.push_str(&format!("{c}{}{c}", render_inlines(i))),
        Jira::Link(kind, alias, url) => {
            let alias = render_inlines(alias);
            let (url, suffix) = match kind {
                LinkKind::Attachment => {
                    out.push_str(&format!("[{alias}^{url}]"));
                    return;
                }
                LinkKind::Email => (format!("mailto:{url}"), ""),
                LinkKind::External => (url.clone(), ""),
                LinkKind::User => (format!("~{url}"), ""),
                LinkKind::SmartCard => (url.clone(), "|smart-card"),
                LinkKind::SmartLink => (url.clone(), "|smart-link"),
            };
            if alias.is_empty() && suffix.is_empty() {
                out.push_str(&format!("[{url}]"));
            } else {
                out.push_str(&format!("[{alias}|{url}{suffix}]"));
            }
        }
    }
}
