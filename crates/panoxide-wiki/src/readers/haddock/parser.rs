// Ported from haddock-library 1.11.0, module Documentation.Haddock.Parser
// (https://hackage.haskell.org/package/haddock-library).
// (c) Mateusz Kowalczyk 2013-2014, Simon Hengel 2013. BSD-2-Clause license; the text is in licenses/haddock-library.txt.

//! Parser for Haddock markup.

use super::identifier::parse_identifier;
use crate::readers::common::parser::{guard, Fail, P as Cursor, R};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Str(String),
    Paragraph(Doc),
    /// Namespace prefix and opening quote, name, closing quote.
    Identifier(String, String, char),
    /// Module name and optional label.
    Module(String, Option<Doc>),
    Emphasis(Doc),
    Monospaced(Doc),
    Bold(Doc),
    UnorderedList(Vec<Doc>),
    OrderedList(Vec<(i64, Doc)>),
    DefList(Vec<(Doc, Doc)>),
    CodeBlock(Doc),
    Hyperlink(String, Option<Doc>),
    Picture(String, Option<String>),
    MathInline(String),
    MathDisplay(String),
    Anchor(String),
    Property(String),
    Examples(Vec<Example>),
    Header(i64, Doc),
    Table {
        head: Vec<Vec<Doc>>,
        body: Vec<Vec<Doc>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    pub expression: String,
    pub result: Vec<String>,
}

pub type Doc = Vec<Item>;

type P<'a> = Cursor<'a, State>;

#[derive(Clone, Default)]
struct State {
    /// Set when a table has a border that leads nowhere.
    bad_table: Rc<Cell<bool>>,
}

fn append(left: &mut Doc, right: Doc) {
    let single = left.len() == 1;
    let one_right = right.len() == 1;
    let mut it = right.into_iter();
    let Some(first) = it.next() else { return };
    match (left.last_mut(), first) {
        (Some(Item::DefList(a)), Item::DefList(b)) if single => a.extend(b),
        (Some(Item::OrderedList(a)), Item::OrderedList(b)) if single => a.extend(b),
        (Some(Item::UnorderedList(a)), Item::UnorderedList(b)) if single => a.extend(b),
        (Some(Item::Str(a)), Item::Str(b)) if single || one_right => a.push_str(&b),
        (_, x) => left.push(x),
    }
    left.extend(it);
}

/// Joins items in order; neighbours are merged as if appended from the right.
fn concat(items: impl IntoIterator<Item = Item>) -> Doc {
    let mut out: Doc = Vec::new();
    for x in items {
        match (out.last_mut(), x) {
            (Some(Item::Str(a)), Item::Str(b)) => a.push_str(&b),
            (_, x) => out.push(x),
        }
    }
    out
}

/// A paragraph consisting of a single monospaced element is a code block.
fn doc_paragraph(mut d: Doc) -> Item {
    let blank = |i: &Item| matches!(i, Item::Str(s) if s.chars().all(char::is_whitespace));
    let at = match d.as_slice() {
        [Item::Monospaced(_)] => Some(0),
        [Item::Monospaced(_), s] if blank(s) => Some(0),
        [s, Item::Monospaced(_)] if blank(s) => Some(1),
        [s, Item::Monospaced(_), t] if blank(s) && blank(t) => Some(1),
        _ => None,
    };
    if let Some(i) = at {
        if let Item::Monospaced(mut p) = d.swap_remove(i) {
            if let Some(Item::Str(s)) = p.last_mut() {
                s.truncate(s.trim_end_matches([' ', '\t']).len());
            }
            return Item::CodeBlock(p);
        }
    }
    Item::Paragraph(d)
}

/// Parses a whole comment. Fails for malformed tables like upstream does.
pub fn parse_comment(input: &str) -> Option<Doc> {
    let st = State::default();
    let doc = parse_paragraphs(input, st.clone());
    (!st.bad_table.get()).then_some(doc)
}

fn parse_paragraphs(input: &str, st: State) -> Doc {
    let text = format!("{input}\n");
    let mut p = P::new(&text, st);
    let mut parts = Vec::new();
    empty_lines(&mut p);
    while let Ok(d) = p.attempt(paragraph) {
        parts.push(d);
        empty_lines(&mut p);
        if p.at_end() {
            break;
        }
    }
    let mut out = Doc::new();
    for mut d in parts.into_iter().rev() {
        append(&mut d, out);
        out = d;
    }
    out
}

fn hspace(c: char) -> bool {
    c.is_whitespace() && c != '\n'
}

fn skip_hspace(p: &mut P) {
    p.take_while(hspace);
}

fn empty_lines(p: &mut P) {
    while empty_line(p) {}
}

fn empty_line(p: &mut P) -> bool {
    let start = p.pos;
    skip_hspace(p);
    let ok = p.eat("\n");
    if !ok {
        p.pos = start;
    }
    ok
}

fn eat(p: &mut P, lit: &str) -> R<()> {
    guard(p.eat(lit))
}

/// Tries each alternative with full backtracking.
#[allow(clippy::type_complexity)]
fn first_of<'a, T>(p: &mut P<'a>, alts: &[&dyn Fn(&mut P<'a>) -> R<T>]) -> R<T> {
    alts.iter().find_map(|f| p.attempt(f).ok()).ok_or(Fail)
}

fn parse_text(s: &str) -> Doc {
    parse_inline(s.trim_start())
}

/// Parses inline markup.
pub fn parse_inline(s: &str) -> Doc {
    let mut p = P::new(s, State::default());
    let mut items = Vec::new();
    while !p.at_end() {
        match p.attempt(inline_markup) {
            Ok(d) => items.extend(d),
            Err(Fail) => match plain_text(&mut p) {
                Some(s) => items.push(Item::Str(s)),
                None => match p.next() {
                    Some(c) => items.push(Item::Str(c.into())),
                    None => break,
                },
            },
        }
    }
    concat(items)
}

fn inline_markup(p: &mut P) -> R<Doc> {
    let one = |r: R<Item>| r.map(|x| vec![x]);
    match p.peek().ok_or(Fail)? {
        '@' => one(monospace(p)),
        '#' => one(anchor(p)),
        '\'' | '`' => one(identifier(p)),
        'v' | 't' if matches!(p.rest().as_bytes().get(1), Some(b'\'' | b'`')) => one(identifier(p)),
        '"' => {
            eat(p, "\"")?;
            let m = module_name(p)?;
            eat(p, "\"")?;
            Ok(vec![Item::Module(m, None)])
        }
        '<' => one(p.attempt(picture).or_else(|_| p.attempt(angle_link))),
        '\\' if p.eat("\\[") => one(take_until(p, "\\]").map(|s| Item::MathDisplay(s.into()))),
        '\\' if p.eat("\\(") => one(take_until(p, "\\)").and_then(one_line).map(|s| Item::MathInline(s.into()))),
        '!' => one(markdown_image(p)),
        '[' => one(markdown_link(p)),
        'h' | 'f' => auto_url(p),
        '_' => {
            eat(p, "__")?;
            let s = take_until(p, "__").and_then(one_line)?;
            Ok(vec![Item::Bold(parse_inline(s))])
        }
        '/' => {
            eat(p, "/")?;
            let s = delimited(p, |c| c != '/').and_then(one_line)?;
            eat(p, "/")?;
            Ok(vec![Item::Emphasis(parse_inline(s))])
        }
        '&' => one(encoded_char(p)),
        _ => Err(Fail),
    }
}

fn one_line(s: &str) -> R<&str> {
    if s.contains('\n') {
        Err(Fail)
    } else {
        Ok(s)
    }
}

fn plain_text(p: &mut P) -> Option<String> {
    let s = delimited(p, |c| !"_/<@\"&'`#[ ".contains(c)).ok()?;
    Some(unescape(s))
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        out.push(if c == '\\' { it.next().unwrap_or('\\') } else { c });
    }
    out
}

/// Non-empty text accepted by `f`; escaped characters are always accepted.
fn delimited<'a>(p: &mut P<'a>, f: impl Fn(char) -> bool) -> R<&'a str> {
    let rest = p.rest();
    let mut escaped = false;
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
        } else if !f(c) {
            end = i;
            break;
        } else {
            escaped = c == '\\';
        }
    }
    guard(end > 0)?;
    p.pos += end;
    Ok(&rest[..end])
}

/// Non-empty text up to `end`, which is skipped.
fn take_until<'a>(p: &mut P<'a>, end: &str) -> R<&'a str> {
    let rest = p.rest();
    let pattern: Vec<char> = end.chars().collect();
    let (mut escaped, mut matched) = (false, 0);
    for (i, c) in rest.char_indices() {
        if escaped {
            (escaped, matched) = (false, 0);
        } else if pattern[matched] == c {
            matched += 1;
            if matched == pattern.len() {
                let stop = i + c.len_utf8();
                p.pos += stop;
                guard(stop > end.len())?;
                return Ok(&rest[..stop - end.len()]);
            }
        } else {
            (escaped, matched) = (c == '\\', 0);
        }
    }
    Err(Fail)
}

fn monospace(p: &mut P) -> R<Item> {
    eat(p, "@")?;
    let s = delimited(p, |c| c != '@')?;
    eat(p, "@")?;
    Ok(Item::Monospaced(parse_inline(s)))
}

fn anchor(p: &mut P) -> R<Item> {
    eat(p, "#")?;
    let s = delimited(p, |c| c != '#' && !c.is_whitespace())?;
    eat(p, "#")?;
    Ok(Item::Anchor(s.to_string()))
}

fn identifier(p: &mut P) -> R<Item> {
    let (open, name, close, len) = parse_identifier(p.rest()).ok_or(Fail)?;
    p.pos += len;
    Ok(Item::Identifier(open, name, close))
}

fn encoded_char(p: &mut P) -> R<Item> {
    eat(p, "&#")?;
    let hex = p.eat("x") || p.eat("X");
    let digits = p.take_while(|c| if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() });
    eat(p, ";")?;
    let n = u32::from_str_radix(digits, if hex { 16 } else { 10 }).map_err(|_| Fail)?;
    guard(n <= 0x10FFFF)?;
    Ok(Item::Str(char::from_u32(n).unwrap_or('\u{FFFD}').into()))
}

/// A module name, optionally followed by an anchor.
fn module_name(p: &mut P) -> R<String> {
    let start = p.pos;
    loop {
        guard(p.eat_if(|c| c.is_alphabetic() && c.is_uppercase()).is_some())?;
        p.take_while(|c| c.is_alphanumeric() || c == '_');
        if !p.eat(".") {
            break;
        }
    }
    if p.eat("#") || p.eat("\\#") {
        p.take_while(|c| c != '"' && !c.is_whitespace());
    }
    Ok(p.s[start..p.pos].to_string())
}

fn link_text(p: &mut P) -> R<Doc> {
    eat(p, "[")?;
    Ok(parse_inline(take_until(p, "]")?.trim()))
}

fn link_target(p: &mut P) -> R<String> {
    skip_hspace(p);
    if p.eat("\n") {
        skip_hspace(p);
    }
    eat(p, "(")?;
    let url = remove_escapes(take_until(p, ")")?);
    guard(!url.contains(char::is_whitespace))?;
    Ok(url)
}

fn markdown_link(p: &mut P) -> R<Item> {
    let label = link_text(p)?;
    let module = p.attempt(|p| {
        eat(p, "(")?;
        skip_hspace(p);
        eat(p, "\"")?;
        let m = module_name(p)?;
        eat(p, "\"")?;
        skip_hspace(p);
        eat(p, ")")?;
        Ok(m)
    });
    match module {
        Ok(m) => Ok(Item::Module(m, Some(label))),
        Err(Fail) => Ok(Item::Hyperlink(link_target(p)?, Some(label))),
    }
}

fn markdown_image(p: &mut P) -> R<Item> {
    eat(p, "!")?;
    let text = plain(&link_text(p)?);
    Ok(Item::Picture(link_target(p)?, Some(text)))
}

/// The text of a document without its formatting.
fn plain(d: &Doc) -> String {
    let mut out = String::new();
    for x in d {
        match x {
            Item::Str(s) | Item::MathInline(s) | Item::MathDisplay(s) | Item::Anchor(s) | Item::Property(s) => {
                out.push_str(s)
            }
            Item::Paragraph(d)
            | Item::Emphasis(d)
            | Item::Monospaced(d)
            | Item::Bold(d)
            | Item::CodeBlock(d)
            | Item::Header(_, d) => out.push_str(&plain(d)),
            Item::Identifier(open, name, close) => {
                out.push_str(open);
                out.push_str(name);
                out.push(*close);
            }
            Item::Module(s, label) | Item::Hyperlink(s, label) => match label {
                Some(d) => out.push_str(&plain(d)),
                None => out.push_str(s),
            },
            Item::Picture(s, title) => out.push_str(title.as_ref().unwrap_or(s)),
            Item::UnorderedList(_)
            | Item::OrderedList(_)
            | Item::DefList(_)
            | Item::Examples(_)
            | Item::Table { .. } => {}
        }
    }
    out
}

fn remove_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some(c) => out.push(c),
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

/// Splits `uri label`.
fn labeled(s: &str) -> (String, Option<String>) {
    let s = remove_escapes(s.trim());
    match s.find(char::is_whitespace) {
        None => (s, None),
        Some(i) => (s[..i].to_string(), Some(s[i..].trim_start().to_string())),
    }
}

fn picture(p: &mut P) -> R<Item> {
    eat(p, "<<")?;
    let (uri, title) = labeled(take_until(p, ">>").and_then(one_line)?);
    Ok(Item::Picture(uri, title))
}

fn angle_link(p: &mut P) -> R<Item> {
    eat(p, "<")?;
    let (uri, label) = labeled(take_until(p, ">").and_then(one_line)?);
    Ok(Item::Hyperlink(uri, label.map(|l| vec![Item::Str(l)])))
}

fn auto_url(p: &mut P) -> R<Doc> {
    let start = p.pos;
    guard(["http://", "https://", "ftp://"].iter().any(|s| p.eat(s)))?;
    guard(!p.take_while(|c| !c.is_whitespace()).is_empty())?;
    let url = &p.s[start..p.pos];
    Ok(match url.strip_suffix([',', '.', '!', '?']) {
        Some(u) => vec![Item::Hyperlink(u.to_string(), None), Item::Str(url[u.len()..].to_string())],
        None => vec![Item::Hyperlink(url.to_string(), None)],
    })
}

fn paragraph(p: &mut P) -> R<Doc> {
    if let Ok(d) = first_of(p, &[&examples, &table]) {
        return Ok(vec![d]);
    }
    while empty_line(p) {}
    let indent = p.take_while(hspace);
    let one = |r: R<Item>| r.map(|x| vec![x]);
    first_of(
        p,
        &[
            &since,
            &|p| one(unordered_items(p, indent).map(Item::UnorderedList)),
            &|p| one(ordered_items(p, indent).map(Item::OrderedList)),
            &|p| one(birdtracks(p)),
            &|p| one(codeblock(p)),
            &|p| one(property(p)),
            &header,
            &|p| one(link_paragraph(p)),
            &|p| one(definitions(p, indent).map(Item::DefList)),
            &|p| one(text_paragraph(p).map(doc_paragraph)),
        ],
    )
}

fn take_line<'a>(p: &mut P<'a>) -> &'a str {
    p.line()
}

fn non_empty_line<'a>(p: &mut P<'a>) -> R<&'a str> {
    let start = p.pos;
    let l = take_line(p);
    if l.trim().is_empty() {
        p.pos = start;
        return Err(Fail);
    }
    Ok(l)
}

fn text_paragraph(p: &mut P) -> R<Doc> {
    let start = p.pos;
    non_empty_line(p)?;
    let mut end = p.pos;
    while non_empty_line(p).is_ok() {
        end = p.pos;
    }
    let s = &p.s[start..end];
    Ok(parse_text(s.strip_suffix('\n').unwrap_or(s)))
}

fn link_paragraph(p: &mut P) -> R<Item> {
    let mut d = vec![markdown_link(p)?];
    let rest = p.attempt(|p| {
        let start = p.pos;
        skip_hspace(p);
        p.eat("\n");
        let mut ws = if p.pos > start { vec![Item::Str(" ".into())] } else { vec![Item::Str(String::new())] };
        let text = text_paragraph(p)?;
        append(&mut ws, text);
        Ok(ws)
    });
    if let Ok(rest) = rest {
        append(&mut d, rest);
    }
    Ok(doc_paragraph(d))
}

fn since(p: &mut P) -> R<Doc> {
    eat(p, "@since ")?;
    loop {
        guard(!p.take_while(|c| c.is_ascii_digit()).is_empty())?;
        if !p.eat(".") {
            break;
        }
    }
    skip_hspace(p);
    guard(p.eat("\n") || p.at_end())?;
    Ok(Vec::new())
}

fn header(p: &mut P) -> R<Doc> {
    let level = p.rest().bytes().take(6).take_while(|b| *b == b'=').count();
    guard(level > 0)?;
    p.pos += level;
    skip_hspace(p);
    let mut d = vec![Item::Header(level as i64, parse_text(non_empty_line(p)?))];
    if let Ok(rest) = p.attempt(paragraph) {
        append(&mut d, rest);
    }
    Ok(d)
}

enum More<T> {
    Paragraphs(Doc),
    Items(T),
}

/// The lines that continue a list item, and what follows them: nested
/// paragraphs or further items of the same list.
fn more<'a, T: Default>(p: &mut P<'a>, indent: &str, item: &dyn Fn(&mut P<'a>) -> R<T>) -> (Vec<&'a str>, More<T>) {
    let mut lines = Vec::new();
    loop {
        let nested = p.attempt(|p| {
            eat(p, "\n")?;
            indented_paragraphs(p, indent)
        });
        if let Ok(d) = nested {
            return (lines, More::Paragraphs(d));
        }
        let items = p.attempt(|p| {
            eat(p, indent)?;
            p.take_while(char::is_whitespace);
            item(p)
        });
        if let Ok(i) = items {
            return (lines, More::Items(i));
        }
        match non_empty_line(p) {
            Ok(l) => lines.push(l),
            Err(Fail) => return (lines, More::Items(T::default())),
        }
    }
}

fn item_text(first: &str, rest: &[&str]) -> Doc {
    let mut s = first.to_string();
    for l in rest {
        s.push('\n');
        s.push_str(l);
    }
    parse_text(s.trim_end_matches('\n'))
}

fn unordered_items(p: &mut P, indent: &str) -> R<Vec<Doc>> {
    guard(p.eat("*") || p.eat("-"))?;
    let first = take_line(p);
    let (lines, rest) = more(p, indent, &|p| unordered_items(p, indent));
    let mut content = vec![doc_paragraph(item_text(first, &lines))];
    Ok(match rest {
        More::Paragraphs(d) => {
            append(&mut content, d);
            vec![content]
        }
        More::Items(mut i) => {
            i.insert(0, content);
            i
        }
    })
}

fn ordered_items(p: &mut P, indent: &str) -> R<Vec<(i64, Doc)>> {
    let paren = p.eat("(");
    let digits = p.take_while(|c| c.is_ascii_digit());
    guard(!digits.is_empty())?;
    eat(p, if paren { ")" } else { "." })?;
    let index = digits.bytes().fold(0i64, |n, d| n.wrapping_mul(10).wrapping_add(i64::from(d - b'0')));
    let first = take_line(p);
    let (lines, rest) = more(p, indent, &|p| ordered_items(p, indent));
    let mut content = vec![doc_paragraph(item_text(first, &lines))];
    Ok(match rest {
        More::Paragraphs(d) => {
            append(&mut content, d);
            vec![(index, content)]
        }
        More::Items(mut i) => {
            i.insert(0, (index, content));
            i
        }
    })
}

fn definitions(p: &mut P, indent: &str) -> R<Vec<(Doc, Doc)>> {
    eat(p, "[")?;
    let label = parse_inline(delimited(p, |c| c != ']' && c != '\n')?);
    eat(p, "]")?;
    p.eat(":");
    let first = take_line(p);
    let (lines, rest) = more(p, indent, &|p| definitions(p, indent));
    let mut content = item_text(first, &lines);
    Ok(match rest {
        More::Paragraphs(d) => {
            append(&mut content, d);
            vec![(label, content)]
        }
        More::Items(mut i) => {
            i.insert(0, (label, content));
            i
        }
    })
}

/// Paragraphs indented by four more spaces than `indent`.
fn indented_paragraphs(p: &mut P, indent: &str) -> R<Doc> {
    let prefix = format!("{indent}    ");
    let mut text = String::new();
    let mut first = true;
    loop {
        let start = p.pos;
        let mut found = false;
        while p.looking_at(&prefix) {
            let mark = p.pos;
            p.pos += prefix.len();
            let l = p.take_while(|c| c != '\n');
            if l.trim().is_empty() || !p.eat("\n") {
                p.pos = mark;
                break;
            }
            text.push_str(l);
            text.push('\n');
            found = true;
        }
        if !found {
            p.pos = start;
            guard(!first)?;
            break;
        }
        first = false;
        if empty_line(p) {
            text.push('\n');
        } else {
            guard(p.at_end())?;
            break;
        }
    }
    Ok(parse_paragraphs(&text, p.st.clone()))
}

fn birdtracks(p: &mut P) -> R<Item> {
    let mut lines = Vec::new();
    loop {
        let start = p.pos;
        skip_hspace(p);
        if !p.eat(">") {
            p.pos = start;
            break;
        }
        lines.push(take_line(p));
        if p.at_end() {
            break;
        }
    }
    guard(!lines.is_empty())?;
    if lines.iter().all(|l| l.is_empty() || l.starts_with(' ')) {
        lines.iter_mut().for_each(|l| *l = l.strip_prefix(' ').unwrap_or(l));
    }
    Ok(Item::CodeBlock(vec![Item::Str(lines.join("\n"))]))
}

fn examples(p: &mut P) -> R<Item> {
    empty_lines(p);
    let mut out = Vec::new();
    while let Ok((prefix, expr)) = p.attempt(|p| {
        let prefix = p.take_while(hspace);
        eat(p, ">>>")?;
        Ok((prefix, take_line(p)))
    }) {
        let mut result = Vec::new();
        while !p.rest().trim_start_matches(hspace).starts_with(">>>") {
            let Ok(l) = non_empty_line(p) else { break };
            let l = l.strip_prefix(prefix).unwrap_or(l);
            result.push(if l == "<BLANKLINE>" { String::new() } else { l.to_string() });
        }
        out.push(Example { expression: expr.trim().to_string(), result });
    }
    guard(!out.is_empty())?;
    Ok(Item::Examples(out))
}

fn property(p: &mut P) -> R<Item> {
    eat(p, "prop>")?;
    let s = p.take_while(|c| c != '\n');
    guard(!s.is_empty())?;
    Ok(Item::Property(s.trim().to_string()))
}

fn codeblock(p: &mut P) -> R<Item> {
    eat(p, "@")?;
    skip_hspace(p);
    eat(p, "\n")?;
    let rest = p.rest();
    let mut line_start = false;
    let end = rest
        .char_indices()
        .find(|&(_, c)| {
            if line_start && c == '@' {
                return true;
            }
            line_start = c == '\n' || (line_start && c.is_whitespace());
            false
        })
        .ok_or(Fail)?
        .0;
    p.pos += end + 1;
    let text = &rest[..end];
    let lines: Vec<&str> = text.split('\n').collect();
    let indented =
        lines.last().is_some_and(|l| l.starts_with(' ')) && lines.iter().all(|l| l.is_empty() || l.starts_with(' '));
    Ok(Item::CodeBlock(if indented {
        let stripped: Vec<&str> = lines.iter().map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
        parse_inline(&stripped.join("\n"))
    } else {
        parse_inline(text)
    }))
}

/// Grid tables. The first line fixes the width of all others.
fn table(p: &mut P) -> R<Item> {
    skip_hspace(p);
    let first = p.take_while(|c| c == '-' || c == '+');
    guard(first.len() >= 2 && first.starts_with('+') && first.ends_with('+'))?;
    skip_hspace(p);
    eat(p, "\n")?;
    let width = first.len();
    let mut rows: Vec<Vec<char>> = vec![first.chars().collect()];
    while let Ok(r) = p.attempt(|p| {
        skip_hspace(p);
        let row: Vec<char> = p.rest().chars().take(width).take_while(|c| *c != '\n').collect();
        p.pos += row.iter().map(|c| c.len_utf8()).sum::<usize>();
        let edge = |c: Option<&char>| matches!(c, Some('|' | '+'));
        guard(row.len() >= 2 && edge(row.first()) && edge(row.last()))?;
        skip_hspace(p);
        eat(p, "\n")?;
        Ok(row)
    }) {
        rows.push(r);
    }
    let header = rows.iter().position(|r| r.iter().all(|c| *c == '+' || *c == '='));
    if let Some(h) = header {
        rows[h].iter_mut().filter(|c| **c == '=').for_each(|c| *c = '-');
    }
    let Some(cells) = table_cells(&rows, width) else {
        p.st.bad_table.set(true);
        return Err(Fail);
    };
    let mut stops: Vec<usize> = cells.iter().flat_map(|c| [c.0, c.2]).collect();
    stops.sort_unstable();
    stops.dedup();
    let head_rows = header.and_then(|h| stops.iter().position(|y| *y == h)).unwrap_or(0);
    stops.pop();
    let mut body: Vec<Vec<Doc>> = stops
        .iter()
        .map(|y| {
            cells
                .iter()
                .filter(|c| c.0 == *y)
                .map(|&(y, x, y2, x2)| {
                    let lines: Vec<String> = rows[y + 1..y2]
                        .iter()
                        .map(|r| r.iter().take(x2).skip(x + 1).collect::<String>().trim().to_string())
                        .collect();
                    parse_inline(&lines.join("\n"))
                })
                .collect()
        })
        .collect();
    let rest = body.split_off(head_rows.min(body.len()));
    Ok(Item::Table { head: body, body: rest })
}

/// Finds cells as (top, left, bottom, right), scanning from corner to corner.
/// `None` if a border leads past the end of a shorter row.
fn table_cells(rows: &[Vec<char>], width: usize) -> Option<Vec<(usize, usize, usize, usize)>> {
    let past_end = Cell::new(false);
    let at = |y: usize, x: usize| {
        rows[y].get(x).copied().unwrap_or_else(|| {
            past_end.set(true);
            ' '
        })
    };
    let find = |y: usize, x: usize| -> Option<(usize, usize)> {
        for x2 in x + 1..width {
            match at(y, x2) {
                '-' => continue,
                '+' => {}
                _ => return None,
            }
            for y2 in y + 1..rows.len() {
                match at(y2, x2) {
                    '|' => continue,
                    '+' => {}
                    _ => break,
                }
                let bottom = (x..=x2).all(|i| matches!(at(y2, i), '+' | '-'));
                if bottom && (y..=y2).all(|i| matches!(at(i, x), '+' | '|')) {
                    return Some((y2, x2));
                }
            }
        }
        None
    };
    let mut queue = std::collections::BTreeSet::from([(0, 0)]);
    let mut cells = Vec::new();
    while let Some((y, x)) = queue.pop_first() {
        if y + 1 >= rows.len() || x + 1 >= width {
            continue;
        }
        if let Some((y2, x2)) = find(y, x) {
            cells.push((y, x, y2, x2));
            queue.extend([(y, x2), (y2, x), (y2, x2)]);
        }
    }
    if past_end.get() {
        None
    } else {
        Some(cells)
    }
}
