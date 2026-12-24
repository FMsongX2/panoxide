// Ported from asciidoc 0.1.1.1, module AsciiDoc.Parse (https://hackage.haskell.org/package/asciidoc).
// Copyright (c) 2025, John MacFarlane. BSD-3-Clause license; the text is in
// licenses/asciidoc.txt.

//! Block parser.

use super::ast::*;
use super::inline::{attributes, image_target, macro_target, parse_inlines};
use super::state::*;
use super::table::table;
use crate::readers::common::parser::{guard, Fail, R};
use std::rc::Rc;

/// Parses a file. The error holds the byte offset of the text that could not
/// be parsed.
pub fn parse_document(path: &str, text: &str) -> Result<Document, usize> {
    let mut p = P::new(text, State::new(path));
    document(&mut p)
}

pub fn document(p: &mut P) -> Result<Document, usize> {
    let mut meta = header(p);
    let top = if p.st.attributes.get("doctype").is_some_and(|d| d == "book") { -1 } else { 0 };
    let hard_breaks = p.st.attributes.get("hardbreaks-option").is_some_and(String::is_empty);
    let content = with_hard_breaks(p, hard_breaks, |p| with_context(p, Context::Section(top), |p| Ok(blocks(p))));
    p.take_while(char::is_whitespace);
    if !p.at_end() {
        return Err(p.pos);
    }
    meta.attributes = (*p.st.attributes).clone();
    Ok(Document { meta, blocks: content.unwrap_or_default() })
}

fn header(p: &mut P) -> Meta {
    skip_blank_lines(p);
    skip_attributes(p);
    skip_blank_lines(p);
    let mut meta = Meta::default();
    if let Ok(title) = p.attempt(|p| {
        titles_and_attributes(p);
        guard(p.eat("=") || p.eat("#"))?;
        guard(!p.take_while(|c| c == ' ').is_empty())?;
        let l = p.line();
        Ok(parse_inlines(p, l))
    }) {
        meta.title = title;
    }
    if !meta.title.is_empty() {
        if p.peek().is_none_or(|c| !(c.is_whitespace() || c == ':')) {
            meta.authors = p.line().split(';').map(author).collect();
        }
        meta.revision = p.attempt(revision).ok();
    }
    skip_attributes(p);
    meta
}

fn author(s: &str) -> (String, Option<String>) {
    match s.trim().split_once('<') {
        None => (s.trim().to_string(), None),
        Some((name, rest)) => {
            (name.trim().to_string(), Some(rest.split('>').next().unwrap_or_default().to_string()))
        }
    }
}

fn revision(p: &mut P) -> R<Revision> {
    let v = p.eat("v");
    let version = p.take_while(|c| c != '\n' && c != ',').to_string();
    guard(!version.is_empty())?;
    let date = p.attempt(|p| {
        eat(p, ",")?;
        p.eat_if(char::is_whitespace).ok_or(Fail)?;
        let s = p.take_while(|c| c != '\n' && c != ':');
        guard(!s.is_empty())?;
        Ok(s.trim().to_string())
    });
    let remark = p.attempt(|p| {
        eat(p, ":")?;
        p.eat_if(char::is_whitespace).ok_or(Fail)?;
        Ok(p.take_while(|c| c != '\n').trim().to_string())
    });
    eat(p, "\n")?;
    guard(v || date.is_ok() || remark.is_ok())?;
    Ok(Revision { version, date: date.ok(), remark: remark.ok() })
}

fn skip_attributes(p: &mut P) {
    while p.attempt(document_attribute).is_ok() {}
}

fn document_attribute(p: &mut P) -> R<()> {
    eat(p, ":")?;
    let unset = p.eat("!");
    let name = attribute_name(p)?.to_string();
    eat(p, ":")?;
    let value = continued_line(p)?;
    let attributes = Rc::make_mut(&mut p.st.attributes);
    if unset {
        attributes.remove(&name);
    } else {
        attributes.insert(name, value);
    }
    Ok(())
}

/// A line that a final backslash continues on the next one.
fn continued_line(p: &mut P) -> R<String> {
    let mut out = String::new();
    loop {
        p.take_while(|c| c == ' ');
        let l = p.take_while(|c| c != '\n');
        eat(p, "\n")?;
        let Some(l) = l.strip_suffix('\\') else {
            out.push_str(l);
            return Ok(out);
        };
        match l.strip_suffix(" +") {
            Some(l) => {
                out.push_str(l);
                out.push('\n');
            }
            None => out.push_str(l),
        }
    }
}

fn blocks(p: &mut P) -> Vec<Block> {
    let mut out = Vec::new();
    while let Ok(b) = p.attempt(block) {
        out.extend(b);
    }
    skip_blank_lines(p);
    skip_attributes(p);
    skip_blank_lines(p);
    out
}

/// Runs a block parser on text cut out of the document.
fn nested<T>(p: &mut P, text: &str, f: impl FnOnce(&mut P) -> R<T>) -> R<T> {
    let text = format!("{}\n", text.trim());
    let mut sub = P::new(&text, p.st.nested());
    let out = f(&mut sub)?;
    p.st.adopt(sub.st);
    Ok(out)
}

pub fn parse_blocks(p: &mut P, text: &str) -> R<Vec<Block>> {
    nested(p, text, |p| Ok(blocks(p)))
}

pub fn parse_nested_document(p: &mut P, text: &str) -> R<Vec<Block>> {
    nested(p, text, |p| document(p).map(|d| d.blocks).map_err(|_| Fail))
}

/// Parses text that may contain only paragraphs.
pub fn parse_paragraphs(p: &mut P, text: &str) -> R<Vec<Block>> {
    nested(p, text, |p| {
        let mut out = Vec::new();
        while let Ok(b) = p.attempt(|p| {
            skip_blank_lines(p);
            let (title, attr) = titles_and_attributes(p);
            let hard_breaks = attr.get("options") == Some("hardbreaks");
            while p.attempt(|p| comment_block(p, &attr)).is_ok() {}
            let x = with_hard_breaks(p, hard_breaks, para)?;
            Ok(Block { attr, title, x })
        }) {
            out.push(b);
        }
        Ok(out)
    })
}

fn titles_and_attributes(p: &mut P) -> (Option<Vec<Inline>>, Attr) {
    let mut title = None;
    let mut attr = Attr::default();
    loop {
        if let Ok(t) = p.attempt(block_title) {
            title.get_or_insert(t);
        } else if let Ok(a) = p.attempt(|p| {
            let a = p.attempt(block_anchor).or_else(|_| attributes(p))?;
            eat(p, "\n")?;
            Ok(a)
        }) {
            attr = attr.combine(a);
        } else {
            return (title, attr);
        }
        while blank_line(p).is_ok() {}
    }
}

fn block_anchor(p: &mut P) -> R<Attr> {
    eat(p, "[[")?;
    let id = p.take_while(|c| c != ']' && !c.is_whitespace());
    guard(!id.is_empty())?;
    eat(p, "]]")?;
    Ok(Attr::named("id", id))
}

fn block_title(p: &mut P) -> R<Vec<Inline>> {
    eat(p, ".")?;
    guard(!matches!(p.peek(), Some(' ' | '.')))?;
    let l = continued_line(p)?;
    Ok(parse_inlines(p, &l))
}

/// Parses a block; comments give `None`.
fn block(p: &mut P) -> R<Option<Block>> {
    skip_blank_lines(p);
    skip_attributes(p);
    skip_blank_lines(p);
    let (title, attr) = titles_and_attributes(p);
    if p.st.in_list() {
        p.take_while(|c| c == ' ');
    }
    if p.attempt(|p| comment_block(p, &attr)).is_ok() {
        return Ok(None);
    }
    let hard_breaks = attr.get("options").is_some_and(|o| o.contains("hardbreaks"));
    with_hard_breaks(p, hard_breaks, |p| {
        const WITH_ATTRIBUTES: [fn(&mut P, &mut Attr) -> R<BlockType>; 12] = [
            block_macro,
            discrete_heading,
            example,
            sidebar,
            literal,
            listing,
            fenced,
            verse,
            quote,
            pass,
            open,
            table,
        ];
        for f in WITH_ATTRIBUTES {
            let mut own = attr.clone();
            if let Ok(x) = p.attempt(|p| f(p, &mut own)) {
                return Ok(Some(Block { attr: own, title, x }));
            }
        }
        const PLAIN: [fn(&mut P) -> R<BlockType>; 7] =
            [section, thematic_break, page_break, list, definition_list, indented_literal, para];
        for f in PLAIN {
            if let Ok(x) = p.attempt(f) {
                return Ok(Some(Block { attr, title, x }));
            }
        }
        Err(Fail)
    })
}

fn comment_block(p: &mut P, attr: &Attr) -> R<()> {
    if p.attempt(|p| fenced_lines(p, '/', 4)).is_ok() {
        return Ok(());
    }
    guard(attr.positional == ["comment"])?;
    if p.attempt(|p| fenced_lines(p, '-', 2)).is_err() {
        with_context(p, Context::Section(-1), para)?;
    }
    Ok(())
}

fn indented_literal(p: &mut P) -> R<BlockType> {
    let mut lines = Vec::new();
    while p.peek() == Some(' ') {
        let indent = p.take_while(|c| c == ' ').len();
        lines.push((indent, p.line()));
    }
    let min = lines.iter().map(|l| l.0).min().ok_or(Fail)?;
    let mut out = String::new();
    for (indent, l) in lines {
        out.extend(std::iter::repeat_n(' ', indent - min));
        out.push_str(l);
        out.push('\n');
    }
    Ok(BlockType::Literal(out))
}

fn page_break(p: &mut P) -> R<BlockType> {
    eat(p, "<<<")?;
    blank_line(p)?;
    Ok(BlockType::PageBreak)
}

fn thematic_break(p: &mut P) -> R<BlockType> {
    if !p.eat("'''") {
        let c = p.peek().filter(|c| *c == '-' || *c == '*').ok_or(Fail)?;
        for _ in 0..3 {
            guard(p.next() == Some(c))?;
            p.take_while(|c| c == ' ');
        }
    }
    blank_line(p)?;
    Ok(BlockType::ThematicBreak)
}

fn macro_start(p: &mut P) -> R<(&'static str, String)> {
    let name = ["audio", "image", "include", "toc", "video"].into_iter().find(|n| p.looking_at(n)).ok_or(Fail)?;
    p.pos += name.len();
    eat(p, "::")?;
    Ok((name, macro_target(p, false)))
}

fn block_macro(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    let (name, target) = macro_start(p)?;
    let mut own = attributes(p)?;
    let x = match name {
        "image" => {
            let image = image_target(target, &own.positional);
            own.positional.clear();
            BlockType::Image(image)
        }
        "toc" => BlockType::Toc,
        "include" => BlockType::Include(resolve_path(&p.st.path, &target), None),
        _ => BlockType::Media(target),
    };
    *attr = own.combine(std::mem::take(attr));
    Ok(x)
}

/// Interprets a relative path as relative to the directory of `parent`.
fn resolve_path(parent: &str, path: &str) -> String {
    if path.starts_with('/') {
        return path.to_string();
    }
    let dir = parent.rfind('/').map_or("", |i| &parent[..=i]);
    let full = format!("{dir}{path}");
    let parts: Vec<&str> = full.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let out = parts.join("/");
    if full.starts_with('/') {
        format!("/{out}")
    } else if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

/// The marker of a heading: its level, starting at zero.
fn heading_level(p: &mut P) -> R<i64> {
    let c = p.peek().filter(|c| *c == '=' || *c == '#').ok_or(Fail)?;
    let level = p.take_while(|d| d == c).len() as i64 - 1;
    guard(level <= 5)?;
    eat(p, " ")?;
    Ok(level)
}

fn section(p: &mut P) -> R<BlockType> {
    let Some(Context::Section(outer)) = p.st.context() else { return Err(Fail) };
    let level = heading_level(p)?;
    guard(level > outer)?;
    let l = p.line();
    let title = parse_inlines(p, l);
    let content = with_context(p, Context::Section(level), |p| Ok(blocks(p)))?;
    Ok(BlockType::Section(outer + 1, title, content))
}

fn discrete_heading(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    guard(attr.positional.first().is_some_and(|s| s == "discrete"))?;
    attr.positional.remove(0);
    let level = heading_level(p)?;
    let l = p.line();
    Ok(BlockType::DiscreteHeading(level, parse_inlines(p, l)))
}

fn definition_list(p: &mut P) -> R<BlockType> {
    let mut items = Vec::new();
    while let Ok(i) = p.attempt(definition) {
        items.push(i);
    }
    guard(!items.is_empty())?;
    Ok(BlockType::DefinitionList(items))
}

fn definition(p: &mut P) -> R<(Vec<Inline>, Vec<Block>)> {
    let level = match p.st.context() {
        Some(Context::List(':', n)) => n,
        _ => 0,
    };
    p.take_while(|c| c == ' ');
    let start = p.pos;
    loop {
        p.take_while(|c| c != ':' && c != '\n');
        let colons = p.take_while(|c| c == ':').len();
        guard(colons > 0)?;
        if colons == level + 2 && p.peek().is_none_or(|c| c == ' ' || c == '\n') {
            break;
        }
    }
    let term = &p.s[start..p.pos - level - 2];
    let term = parse_inlines(p, term);
    p.take_while(|c| c == ' ');
    p.eat("\n");
    p.take_while(|c| c == ' ');
    let content = with_context(p, Context::List(':', level + 1), |p| Ok(blocks(p)))?;
    while blank_line(p).is_ok() {}
    Ok((term, content))
}

/// Marker character, level and, for explicitly numbered items, the number.
fn list_marker(p: &mut P) -> R<(char, usize, Option<i64>)> {
    if let Ok(x) = p.attempt(|p| {
        p.take_while(|c| c == ' ');
        let c = p.eat_if(|c| matches!(c, '*' | '.' | '-' | '<')).ok_or(Fail)?;
        let mut level = 1;
        if c == '<' {
            guard(p.eat(".") || !p.take_while(|c| c.is_ascii_digit()).is_empty())?;
            eat(p, ">")?;
        } else {
            level += p.take_while(|d| d == c).len();
        }
        eat(p, " ")?;
        Ok((c, level, None))
    }) {
        return Ok(x);
    }
    let n = decimal(p)?;
    eat(p, ". ")?;
    Ok(('1', 1, Some(n)))
}

fn checkbox(p: &mut P) -> R<bool> {
    p.take_while(|c| c == ' ');
    eat(p, "[")?;
    let c = p.eat_if(|c| matches!(c, ' ' | 'x' | '*')).ok_or(Fail)?;
    eat(p, "] ")?;
    Ok(c != ' ')
}

fn list(p: &mut P) -> R<BlockType> {
    let (c, level, start) = list_marker(p)?;
    let mut check = None;
    if matches!(c, '-' | '*') {
        check = p.attempt(checkbox).ok();
    }
    for ctx in p.st.contexts.iter() {
        if let Context::List(c2, level2) = ctx {
            guard(c != *c2 || level > *level2)?;
        }
    }
    let ctx = Context::List(c, level);
    let (_, content) = with_context(p, ctx, list_item)?;
    let mut items = vec![(check, content)];
    while let Ok(i) = p.attempt(|p| {
        let (c2, level2, _) = list_marker(p)?;
        guard(c == c2 && level == level2)?;
        with_context(p, ctx, list_item)
    }) {
        items.push(i);
    }
    let kind = match c {
        '.' | '1' => ListType::Ordered(start),
        '<' => ListType::Callout,
        _ => ListType::Bullet,
    };
    Ok(BlockType::List(kind, items))
}

fn list_item(p: &mut P) -> R<(Option<bool>, Vec<Block>)> {
    let check = p.attempt(checkbox).ok();
    p.take_while(|c| c == ' ');
    Ok((check, blocks(p)))
}

/// Skips exactly `n` fence characters and the rest of the blank line.
fn fence(p: &mut P, c: char, n: usize) -> R<()> {
    for _ in 0..n {
        guard(p.next() == Some(c))?;
    }
    blank_line(p)
}

/// The length of an opening fence of at least `min` characters.
fn opening_fence(p: &mut P, c: char, min: usize) -> R<usize> {
    let n = p.take_while(|d| d == c).len();
    guard(n >= min)?;
    blank_line(p)?;
    Ok(n)
}

/// Lines between fences. The end of the input closes the block, too.
fn fenced_lines<'a>(p: &mut P<'a>, c: char, min: usize) -> R<Vec<&'a str>> {
    let n = opening_fence(p, c, min)?;
    let mut lines = Vec::new();
    while !p.at_end() {
        let closed = p.attempt(|p| {
            for _ in 0..n {
                guard(p.next() == Some(c))?;
            }
            guard(p.at_end() || blank_line(p).is_ok())
        });
        if closed.is_ok() {
            break;
        }
        lines.push(p.line());
    }
    Ok(lines)
}

/// Lines up to a blank one.
fn paragraph_lines<'a>(p: &mut P<'a>) -> Vec<&'a str> {
    let mut lines = Vec::new();
    while !p.at_end() && blank_line(p).is_err() {
        lines.push(p.line());
    }
    lines
}

fn unlines(lines: Vec<&str>) -> String {
    let mut s = lines.join("\n");
    if !lines.is_empty() {
        s.push('\n');
    }
    s
}

/// Blocks between fences of the character `c`, exactly two or at least `min`.
fn delimited(p: &mut P, c: char, min: usize, exact: bool) -> R<Vec<Block>> {
    let start = p.pos;
    let n = opening_fence(p, c, min)?;
    guard(!exact || n == min)?;
    let key = (start, c, (*p.st.contexts).clone());
    guard(!p.st.unclosed.borrow().contains(&key))?;
    let r = with_context(p, Context::Delimited(c, n), |p| {
        let mut out = Vec::new();
        while p.attempt(|p| fence(p, c, n)).is_err() {
            out.extend(p.attempt(block)?);
        }
        Ok(out)
    });
    if r.is_err() {
        p.st.unclosed.borrow_mut().insert(key);
    }
    r
}

fn pass(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    let text = unlines(fenced_lines(p, '+', 4)?);
    if matches!(attr.positional.first().map(String::as_str), Some("stem" | "asciimath" | "latexmath")) {
        attr.positional.remove(0);
        return Ok(BlockType::Math(text));
    }
    Ok(BlockType::Passthrough(text))
}

fn literal(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    if let Ok(l) = p.attempt(|p| fenced_lines(p, '.', 4)) {
        return Ok(BlockType::Literal(unlines(l)));
    }
    guard(attr.positional.first().is_some_and(|s| s == "literal"))?;
    attr.positional.remove(0);
    Ok(BlockType::Literal(unlines(paragraph_lines(p))))
}

fn fenced(p: &mut P, _attr: &mut Attr) -> R<BlockType> {
    let ticks = p.take_while(|c| c == '`');
    guard(ticks.len() >= 3)?;
    let lang = p.line().trim();
    let mut lines = Vec::new();
    while !p.at_end() {
        if p.eat(ticks) {
            p.take_while(|c| c == '`');
            break;
        }
        lines.push(p.line());
    }
    Ok(BlockType::Listing((!lang.is_empty()).then(|| lang.to_string()), source_lines(lines)))
}

fn listing(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    if let Ok(lines) = p.attempt(|p| fenced_lines(p, '-', 4)) {
        let mut lang = None;
        if attr.positional.len() >= 2 {
            lang = attr.positional.drain(..2).nth(1);
        } else if attr.positional == ["source"] {
            attr.positional.clear();
        }
        let lines = source_lines(lines);
        if let [(l, callouts)] = lines.as_slice() {
            if callouts.is_empty() && l.starts_with("include::") {
                let mut sub = P::new(l, p.st.nested());
                if let Ok((_, target)) = macro_start(&mut sub) {
                    return Ok(BlockType::IncludeListing(lang, resolve_path(&p.st.path, &target)));
                }
            }
        }
        return Ok(BlockType::Listing(lang, lines));
    }
    let lang = match attr.positional.first().map(String::as_str) {
        Some("listing") => {
            attr.positional.remove(0);
            None
        }
        Some("source") => {
            attr.positional.remove(0);
            (!attr.positional.is_empty()).then(|| attr.positional.remove(0))
        }
        _ => return Err(Fail),
    };
    Ok(BlockType::Listing(lang, source_lines(paragraph_lines(p))))
}

fn example(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    let bs = delimited(p, '=', 4, false)?;
    Ok(match attr.positional.first().and_then(|s| admonition(s)) {
        Some(a) => {
            attr.positional.remove(0);
            BlockType::Admonition(a, bs)
        }
        None => BlockType::Example(bs),
    })
}

fn sidebar(p: &mut P, _attr: &mut Attr) -> R<BlockType> {
    Ok(BlockType::Sidebar(delimited(p, '*', 4, false)?))
}

/// Blocks marked as `name`, with or without fences, and their attribution.
fn attributed(p: &mut P, attr: &mut Attr, name: &str, fences: [(char, usize); 2]) -> R<BlockType> {
    guard(attr.positional.first().is_some_and(|s| s == name))?;
    let source = attr.positional[1..].join(", ");
    attr.positional.clear();
    let bs = p
        .attempt(|p| delimited(p, fences[0].0, fences[0].1, false))
        .or_else(|_| p.attempt(|p| delimited(p, fences[1].0, fences[1].1, false)))
        .or_else(|_| para(p).map(|x| vec![Block::plain(x)]))?;
    Ok(BlockType::Quote((!source.is_empty()).then_some(source), bs))
}

fn verse(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    with_hard_breaks(p, true, |p| attributed(p, attr, "verse", [('-', 2), ('_', 4)]))
}

fn quote(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    attributed(p, attr, "quote", [('_', 4), ('-', 2)])
}

fn open(p: &mut P, _attr: &mut Attr) -> R<BlockType> {
    if let Ok(bs) = p.attempt(|p| delimited(p, '-', 2, true)) {
        return Ok(BlockType::Open(bs));
    }
    Ok(BlockType::Quote(None, delimited(p, '_', 4, false)?))
}

fn admonition(s: &str) -> Option<Admonition> {
    Some(match s {
        "NOTE" => Admonition::Note,
        "TIP" => Admonition::Tip,
        "IMPORTANT" => Admonition::Important,
        "CAUTION" => Admonition::Caution,
        "WARNING" => Admonition::Warning,
        _ => return None,
    })
}

fn para(p: &mut P) -> R<BlockType> {
    let first = p.attempt(normal_line)?;
    if let (Some(Context::Section(_)), Some(c @ ('=' | '#'))) = (p.st.context(), first.chars().next()) {
        // Headings that do not fit here are errors, not paragraphs.
        let rest = first.trim_start_matches(c);
        guard(first.len() - rest.len() > 6 || !rest.starts_with(' '))?;
    }
    let (kind, line) = match first.split_once(':') {
        Some((a, b)) if b.starts_with(' ') => match admonition(a) {
            Some(k) => (Some(k), &b[1..]),
            None => (None, first),
        },
        _ => (None, first),
    };
    let mut text = format!("{line}\n");
    while let Ok(l) = p.attempt(normal_line) {
        text.push_str(l);
        text.push('\n');
    }
    let mut ils = parse_inlines(p, &text);
    if p.st.hard_breaks {
        ils = with_line_breaks(ils);
    }
    let x = BlockType::Paragraph(ils);
    Ok(match kind {
        Some(k) => BlockType::Admonition(k, vec![Block::plain(x)]),
        None => x,
    })
}

fn with_line_breaks(ils: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(ils.len());
    for i in ils {
        match &i.x {
            InlineType::Str(s) if s.contains('\n') => {
                for (n, l) in s.lines().enumerate() {
                    if n > 0 {
                        out.push(Inline { attr: i.attr.clone(), x: InlineType::HardBreak });
                    }
                    out.push(Inline { attr: i.attr.clone(), x: InlineType::Str(l.to_string()) });
                }
            }
            _ => out.push(i),
        }
    }
    out
}

/// A line that can be part of a paragraph.
fn normal_line<'a>(p: &mut P<'a>) -> R<&'a str> {
    guard(!p.check(|p| fence(p, '/', 4)))?;
    let l = p.line();
    guard(!l.trim_matches([' ', '\t']).is_empty())?;
    if l.starts_with('[') {
        let mut sub = P::new(l, p.st.nested());
        guard(attributes(&mut sub).is_err() || !sub.rest().trim().is_empty())?;
    }
    let t = l.trim_end();
    for c in p.st.contexts.iter() {
        if let Context::Delimited(c, n) = c {
            guard(t.len() != *n || t.contains(|d| d != *c))?;
        }
    }
    if p.st.in_list() {
        guard(t != "+")?;
        guard(!has_definition_marker(t))?;
        let mut sub = P::new(l.trim(), p.st.nested());
        guard(!sub.check(list_marker))?;
    }
    Ok(l)
}

/// Whether two to four colons are followed by a space or the end.
fn has_definition_marker(l: &str) -> bool {
    let mut rest = l;
    while let Some(i) = rest.find("::") {
        let run = &rest[i..];
        let after = run.trim_start_matches(':');
        let n = run.len() - after.len();
        if n <= 4 && (after.is_empty() || after.starts_with(' ')) {
            return true;
        }
        // Later pairs within a longer run count as markers of their own.
        rest = if n > 4 { &run[2..] } else { after };
    }
    false
}
