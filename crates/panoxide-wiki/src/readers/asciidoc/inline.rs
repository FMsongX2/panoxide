// Ported from asciidoc 0.1.1.1, module AsciiDoc.Parse (https://hackage.haskell.org/package/asciidoc).
// Copyright (c) 2025, John MacFarlane. BSD-3-Clause license; the text is in
// licenses/asciidoc.txt.

//! Inline parser.

use super::ast::*;
use super::state::*;
use crate::readers::common::chars::{is_alnum, is_alpha, is_punctuation};
use crate::readers::common::parser::{guard, Fail, R};
use panoxide_core::uri::decode_entity;
use std::rc::Rc;

/// Parses text that was cut out of the document, keeping counters.
pub fn parse_inlines(p: &mut P, text: &str) -> Vec<Inline> {
    let mut sub = P::new(text.trim(), p.st.nested());
    let out = inlines(&mut sub);
    p.st.adopt(sub.st);
    out
}

/// Characters that may begin an inline element or end the name of a macro.
fn is_plain(c: char) -> bool {
    !matches!(
        c,
        '*' | '_'
            | '`'
            | '#'
            | '~'
            | '^'
            | '+'
            | '"'
            | '\''
            | '('
            | '{'
            | '\\'
            | '<'
            | '&'
            | '['
            | '/'
            | ':'
            | '@'
    )
}

fn inlines(p: &mut P) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut plain: Vec<&str> = Vec::new();
    loop {
        let run = p.take_while(is_plain);
        if !run.is_empty() {
            plain.push(run);
        }
        let Some(c) = p.peek() else { break };
        let found = match c {
            ':' => macro_or_autolink(p, &mut plain),
            '@' => email_at(p, &mut plain),
            '/' => {
                if p.attempt(line_comment).is_ok() {
                    continue;
                }
                None
            }
            _ => {
                let email = if matches!(c, '+' | '_') { email_at(p, &mut plain) } else { None };
                email.or_else(|| {
                    let prev = plain.last().and_then(|s| s.chars().next_back());
                    let mut il = p.attempt(|p| inline(p, prev)).ok()?;
                    if let InlineType::Span(v) = &mut il.x {
                        if il.attr.get("role").is_none() {
                            il.x = InlineType::Highlight(std::mem::take(v));
                        }
                    }
                    Some(il)
                })
            }
        };
        match found {
            Some(il) => {
                flush(&mut plain, &mut out);
                out.push(il);
            }
            None => {
                let start = p.pos;
                p.next();
                plain.push(&p.s[start..p.pos]);
            }
        }
    }
    flush(&mut plain, &mut out);
    out
}

fn flush(plain: &mut Vec<&str>, out: &mut Vec<Inline>) {
    if !plain.is_empty() {
        out.push(Inline::plain(InlineType::Str(replace_chars(&plain.concat()))));
        plain.clear();
    }
}

/// Shortens the last piece of plain text by `n` bytes.
fn cut(plain: &mut Vec<&str>, n: usize) {
    if let Some(last) = plain.last_mut() {
        *last = &last[..last.len() - n];
        if last.is_empty() {
            plain.pop();
        }
    }
}

const MACROS: [&str; 19] = [
    "footnoteref", "indexterm2", "asciimath", "indexterm", "latexmath", "footnote", "anchor", "mailto", "image",
    "icon", "link", "menu", "pass", "stem", "xref", "btn", "kbd", "https", "http",
];

/// At a colon: a macro or URL scheme whose name ends the plain text so far.
fn macro_or_autolink(p: &mut P, plain: &mut Vec<&str>) -> Option<Inline> {
    let piece = *plain.last()?;
    let schemes = ["mailto", "irc", "ftp"];
    // Longer names win, and macros win over schemes of the same length.
    for len in (3..=11).rev() {
        let Some(name) = piece.len().checked_sub(len).and_then(|i| piece.get(i..)) else { continue };
        let is_scheme = name == "https" || name == "http";
        if MACROS.contains(&name) && !is_scheme {
            if let Ok(il) = p.attempt(|p| {
                p.pos += 1;
                inline_macro(p, name)
            }) {
                cut(plain, len);
                return Some(il);
            }
        }
        if is_scheme || schemes.contains(&name) {
            if let Ok(il) = p.attempt(|p| {
                p.pos += 1;
                autolink(p, name)
            }) {
                cut(plain, len);
                return Some(il);
            }
        }
    }
    None
}

fn is_email_local(c: char) -> bool {
    is_alnum(c) || matches!(c, '_' | '.' | '+')
}

/// Tries e-mail addresses whose local part starts within the plain text.
fn email_at(p: &mut P, plain: &mut Vec<&str>) -> Option<Inline> {
    let piece = *plain.last()?;
    let start = piece.rfind(|c| !is_email_local(c)).map_or(0, |i| i + piece[i..].chars().next().map_or(1, char::len_utf8));
    let mut local = &piece[start..];
    loop {
        local = local.trim_start_matches(|c| !is_alpha(c));
        if local.is_empty() {
            return None;
        }
        let name = local;
        if let Ok(il) = p.attempt(|p| {
            let more = p.take_while(is_email_local);
            email_rest(p, format!("{name}{more}"))
        }) {
            cut(plain, name.len());
            return Some(il);
        }
        local = local.trim_start_matches(is_alpha);
    }
}

fn email_rest(p: &mut P, mut email: String) -> R<Inline> {
    let start = p.pos;
    eat(p, "@")?;
    guard(!p.take_while(is_alpha).is_empty())?;
    eat(p, ".")?;
    let tld = p.take_while(is_alpha).chars().count();
    guard((2..=5).contains(&tld))?;
    email.push_str(&p.s[start..p.pos]);
    Ok(described_link(p, email))
}

/// A link followed by an optional bracketed description.
fn described_link(p: &mut P, url: String) -> Inline {
    let (text, attr) = p.attempt(link_description).unwrap_or_default();
    let label = if text.is_empty() { vec![str(&url)] } else { parse_inlines(p, &text) };
    Inline { attr, x: InlineType::Link(url, label) }
}

fn str(s: &str) -> Inline {
    Inline::plain(InlineType::Str(s.to_string()))
}

fn autolink(p: &mut P, scheme: &str) -> R<Inline> {
    let special = |c: char| matches!(c, ',' | '.' | '?' | '!' | ':' | ';' | ')');
    let mut url = format!("{scheme}:");
    let len = url.len();
    while let Some(c) = p.peek() {
        if special(c) {
            // Punctuation belongs to the URL only if more of it follows.
            let next = p.rest()[1..].chars().next();
            if next.is_none_or(|d| d.is_whitespace() || special(d)) {
                break;
            }
        } else if c.is_whitespace() || c == '[' || c == '>' {
            break;
        }
        url.push(c);
        p.next();
    }
    if url.len() == len {
        while let Ok(s) = p.attempt(|p| matched(p, false, '+')) {
            url.push_str(&s);
        }
    }
    guard(url.len() > len)?;
    Ok(described_link(p, url))
}

fn link_description(p: &mut P) -> R<(String, Attr)> {
    eat(p, "[")?;
    let text = match p.attempt(quoted_value) {
        Ok(s) => s,
        Err(Fail) => {
            let start = p.pos;
            loop {
                p.take_while(|c| !matches!(c, ']' | ',' | '='));
                let comma = p.peek() == Some(',')
                    && !p.check(|p| {
                        p.pos += 1;
                        key_value(p)
                    });
                if !comma {
                    break;
                }
                p.pos += 1;
            }
            p.s[start..p.pos].to_string()
        }
    };
    let named = p.attempt(|p| {
        if !text.is_empty() {
            comma(p)?;
        }
        let kvs = sep_by(p, key_value, comma);
        let _ = comma(p);
        Ok(kvs)
    });
    eat(p, "]")?;
    let named = named.unwrap_or_default().into_iter().collect();
    Ok((text, Attr { positional: Vec::new(), named }))
}

fn sep_by<'a, T>(p: &mut P<'a>, item: impl Fn(&mut P<'a>) -> R<T>, sep: impl Fn(&mut P<'a>) -> R<()>) -> Vec<T> {
    let mut out = Vec::new();
    while let Ok(x) = p.attempt(|p| {
        if !out.is_empty() {
            sep(p)?;
        }
        item(p)
    }) {
        out.push(x);
    }
    out
}

fn comma(p: &mut P) -> R<()> {
    eat(p, ",")?;
    p.take_while(char::is_whitespace);
    Ok(())
}

fn quoted_value(p: &mut P) -> R<String> {
    eat(p, "\"")?;
    let s = p.take_while(|c| c != '"');
    eat(p, "\"")?;
    Ok(s.to_string())
}

fn attribute_value(p: &mut P) -> String {
    match p.attempt(quoted_value) {
        Ok(s) => s,
        Err(Fail) => p.take_while(|c| c != ',' && c != ']').trim().to_string(),
    }
}

fn key_value(p: &mut P) -> R<(String, String)> {
    let k = p.take_while(|c| !matches!(c, ',' | ']' | '='));
    guard(!k.is_empty())?;
    eat(p, "=")?;
    Ok((k.to_string(), attribute_value(p)))
}

/// `.role`, `#id` and `%option` in any number.
fn shorthand_attributes(p: &mut P) -> Attr {
    let mut attr = Attr::default();
    while let Ok(a) = p.attempt(|p| {
        p.take_while(char::is_whitespace);
        let key = match p.next() {
            Some('.') => "role",
            Some('#') => "id",
            Some('%') => "options",
            _ => return Err(Fail),
        };
        let v = p.take_while(|c| !matches!(c, '.' | '#' | '%' | ']' | ','));
        Ok(Attr::named(key, v.trim()))
    }) {
        attr = attr.combine(a);
    }
    p.take_while(char::is_whitespace);
    attr
}

/// Attributes in front of formatted text; a bare word is a role.
fn formatting_attributes(p: &mut P) -> R<Attr> {
    eat(p, "[")?;
    let attr = shorthand_attributes(p);
    let values = p.attempt(|p| {
        if !attr.is_empty() {
            comma(p)?;
        }
        let v = sep_by(p, |p| Ok(attribute_value(p)), comma);
        let _ = comma(p);
        Ok(v)
    });
    eat(p, "]")?;
    if attr.is_empty() {
        return Ok(values.unwrap_or_default().first().map(|v| Attr::named("role", v)).unwrap_or_default());
    }
    Ok(attr)
}

pub fn attributes(p: &mut P) -> R<Attr> {
    eat(p, "[")?;
    let first = p.attempt(|p| {
        let x = p.take_while(|c| is_alnum(c) || c == '-' || c == '_');
        let attr = shorthand_attributes(p);
        guard(!attr.is_empty())?;
        Ok((x, attr))
    });
    let (x, attr) = first.unwrap_or_default();
    let rest = p.attempt(|p| {
        if !attr.is_empty() {
            comma(p)?;
        }
        let v = sep_by(
            p,
            |p| {
                if let Ok(kv) = p.attempt(key_value) {
                    return Ok(Ok(kv));
                }
                let v = attribute_value(p);
                guard(p.peek() == Some(',') || !v.is_empty())?;
                Ok(Err(v))
            },
            comma,
        );
        let _ = comma(p);
        Ok(v)
    });
    eat(p, "]")?;
    let mut more = Attr::default();
    if !x.is_empty() {
        more.positional.push(x.to_string());
    }
    for a in rest.unwrap_or_default() {
        match a {
            Ok((k, v)) => {
                more.named.insert(k, v);
            }
            Err(v) => more.positional.push(v),
        }
    }
    Ok(attr.combine(more))
}

/// An element other than macros and links, `prev` being the plain character
/// before it.
fn inline(p: &mut P, prev: Option<char>) -> R<Inline> {
    let unconstrained = prev.is_none_or(|c| c.is_whitespace() || is_punctuation(c) || c == '+');
    if let Ok(x) = p.attempt(|p| formatted(p, unconstrained)) {
        return Ok(x);
    }
    match p.peek() {
        Some('+') => {
            p.pos += 1;
            guard(!p.take_while(|c| c == '\n').is_empty())?;
            Ok(Inline::plain(InlineType::HardBreak))
        }
        Some('{') => p.attempt(counter).or_else(|_| attribute_reference(p)),
        Some('\\') => {
            p.pos += 1;
            let start = p.pos;
            p.eat_if(|c| is_punctuation(c) || is_alpha(c)).ok_or(Fail)?;
            Ok(str(&p.s[start..p.pos]))
        }
        Some('<') => p.attempt(braced_autolink).or_else(|_| cross_reference(p)),
        Some('&') => {
            let (s, n) = character_reference(p.rest()).ok_or(Fail)?;
            p.pos += n;
            Ok(str(&s))
        }
        Some('[') => anchor(p),
        _ => Err(Fail),
    }
}

fn formatted(p: &mut P, unconstrained: bool) -> R<Inline> {
    let attr = p.attempt(formatting_attributes).unwrap_or_default();
    let c = p.peek().ok_or(Fail)?;
    let build = match c {
        '*' => InlineType::Bold,
        '_' => InlineType::Italic,
        '`' => InlineType::Monospace,
        '#' => InlineType::Span,
        '~' | '^' => {
            p.pos += 1;
            let s = p.take_while(|d| d != c && !d.is_whitespace());
            guard(!s.is_empty() && p.next() == Some(c))?;
            let ils = parse_inlines(p, s);
            let x = if c == '~' { InlineType::Subscript(ils) } else { InlineType::Superscript(ils) };
            return Ok(Inline { attr, x });
        }
        '+' => {
            if let Ok(s) = p.attempt(|p| {
                eat(p, "+++")?;
                p.until("+++").ok_or(Fail)
            }) {
                return Ok(Inline::plain(InlineType::Passthrough(s.to_string())));
            }
            let s = matched(p, unconstrained, '+')?;
            return Ok(Inline { attr, x: InlineType::Str(s) });
        }
        '"' | '\'' => {
            p.pos += 1;
            let s = matched(p, true, '`')?;
            guard(p.next() == Some(c))?;
            let ils = parse_inlines(p, &s);
            let x = if c == '"' { InlineType::DoubleQuoted(ils) } else { InlineType::SingleQuoted(ils) };
            return Ok(Inline { attr, x });
        }
        '(' => {
            eat(p, "((")?;
            let concealed = p.eat("(");
            let terms = p.take_while(|c| c != ')');
            guard(!terms.is_empty())?;
            eat(p, if concealed { ")))" } else { "))" })?;
            return Ok(Inline { attr, x: index_entry(!concealed, terms) });
        }
        _ => return Err(Fail),
    };
    let s = matched(p, unconstrained, c)?;
    let ils = parse_inlines(p, &s);
    Ok(Inline { attr, x: build(ils) })
}

fn index_entry(shown: bool, terms: &str) -> InlineType {
    InlineType::IndexEntry(
        shown,
        if shown { vec![terms.to_string()] } else { terms.split(',').map(|t| t.trim().to_string()).collect() },
    )
}

/// Text between single or doubled delimiters. Single ones have to stand at
/// the edge of a word.
fn matched(p: &mut P, unconstrained: bool, delim: char) -> R<String> {
    guard(p.next() == Some(delim))?;
    let doubled = p.eat_if(|c| c == delim).is_some();
    let before_space = p.peek().is_none_or(char::is_whitespace);
    guard(doubled || (unconstrained && !before_space))?;
    let mut out = String::new();
    loop {
        out.push_str(p.take_while(|c| c != delim && c != '\\'));
        if p.next().ok_or(Fail)? == '\\' {
            out.push(p.eat_if(|c| c == delim).unwrap_or('\\'));
        } else if !doubled || p.eat_if(|c| c == delim).is_some() {
            break;
        } else {
            out.push(delim);
        }
    }
    guard(!out.is_empty())?;
    if !doubled && unconstrained {
        guard(p.peek().is_none_or(|c| c.is_whitespace() || is_punctuation(c) || c == '+'))?;
    }
    Ok(out)
}

fn braced_autolink(p: &mut P) -> R<Inline> {
    eat(p, "<")?;
    let scheme = ["https", "http", "irc", "ftp", "mailto"]
        .into_iter()
        .find(|s| p.rest().strip_prefix(s).is_some_and(|r| r.starts_with(':')))
        .ok_or(Fail)?;
    p.pos += scheme.len() + 1;
    let il = autolink(p, scheme)?;
    eat(p, ">")?;
    Ok(il)
}

fn cross_reference(p: &mut P) -> R<Inline> {
    eat(p, "<<")?;
    let s = p.until(">>").ok_or(Fail)?;
    guard(!s.contains('\n'))?;
    let x = match s.split_once(',') {
        None => InlineType::CrossReference(s.to_string(), None),
        Some((id, label)) => InlineType::CrossReference(id.to_string(), Some(parse_inlines(p, label))),
    };
    Ok(Inline::plain(x))
}

/// Inline and bibliography anchors.
fn anchor(p: &mut P) -> R<Inline> {
    let bibliography = p.attempt(|p| {
        eat(p, "[[[")?;
        let s = p.until("]]]").ok_or(Fail)?;
        p.take_while(|c| c == ' ');
        Ok(s)
    });
    let s = match bibliography {
        Ok(s) => s,
        Err(Fail) => {
            eat(p, "[[")?;
            p.until("]]").ok_or(Fail)?
        }
    };
    Ok(Inline::plain(labeled_anchor(p, s)))
}

fn labeled_anchor(p: &mut P, s: &str) -> InlineType {
    let mut parts = s.split(',');
    let id = parts.next().unwrap_or_default().to_string();
    let label: String = parts.collect();
    InlineType::Anchor(id, parse_inlines(p, &label))
}

/// The character for a reference at the start of `s` and its length.
fn character_reference(s: &str) -> Option<(String, usize)> {
    let end = s.find(';')?;
    if let Some(n) = s[..end].strip_prefix("&#") {
        let n = match n.strip_prefix(['x', 'X']) {
            Some(h) if h.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(h, 16).ok()?,
            None if n.bytes().all(|b| b.is_ascii_digit()) => n.parse().ok()?,
            _ => return None,
        };
        let c = if n > 0x10FFFF { return None } else { char::from_u32(n).unwrap_or('\u{FFFD}') };
        return Some((c.to_string(), end + 1));
    }
    if !s[1..end].chars().all(is_alnum) {
        return None;
    }
    decode_entity(&s[..=end]).map(|(c, _)| (c.into_owned(), end + 1))
}

/// The target of a macro, up to its opening bracket.
pub fn macro_target(p: &mut P, inline: bool) -> String {
    let mut out = String::new();
    loop {
        if inline {
            if let Ok(s) = p.attempt(|p| {
                eat(p, "pass:[")?;
                let s = p.take_while(|c| c != ']');
                guard(!s.is_empty())?;
                eat(p, "]")?;
                Ok(s)
            }) {
                out.push_str(s);
                continue;
            }
        }
        let s = p.take_while(|c| !c.is_whitespace() && c != '[' && c != '+');
        if !s.is_empty() {
            out.push_str(s);
            continue;
        }
        if let Ok(s) = p.attempt(|p| matched(p, false, '+')) {
            out.push_str(&s);
            continue;
        }
        return out;
    }
}

/// Leading digits of an attribute value.
fn decimal_prefix(s: &str) -> Option<i64> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    s[..n].parse().ok()
}

pub fn image_target(url: String, positional: &[String]) -> Target {
    Target {
        url,
        alt: positional.first().cloned(),
        width: positional.get(1).and_then(|s| decimal_prefix(s)),
        height: positional.get(2).and_then(|s| decimal_prefix(s)),
    }
}

fn inline_macro(p: &mut P, name: &str) -> R<Inline> {
    let target = macro_target(p, true);
    // The first positional attribute is the text of the macro.
    let described = |p: &mut P| -> R<(String, Attr)> {
        let mut attr = attributes(p)?;
        let text = if attr.positional.is_empty() { String::new() } else { attr.positional.remove(0) };
        Ok((text, attr))
    };
    let split = |s: &str, sep: char| -> Vec<String> { s.split(sep).map(|x| x.trim().to_string()).collect() };
    Ok(match name {
        "kbd" => {
            let (text, attr) = described(p)?;
            Inline { attr, x: InlineType::Kbd(split(&text, '+')) }
        }
        "menu" => {
            let (text, attr) = described(p)?;
            let mut items = vec![target];
            items.extend(split(&text, '>').into_iter().filter(|s| !s.is_empty()));
            Inline { attr, x: InlineType::Menu(items) }
        }
        "btn" => {
            let (text, attr) = described(p)?;
            Inline { attr, x: InlineType::Button(text) }
        }
        "icon" => Inline { attr: attributes(p)?, x: InlineType::Icon(target) },
        "anchor" => {
            let attr = attributes(p)?;
            Inline { attr, x: labeled_anchor(p, &target) }
        }
        "pass" => {
            let (text, attr) = described(p)?;
            Inline { attr, x: InlineType::Passthrough(text) }
        }
        "link" | "mailto" => {
            let (text, attr) = described(p)?;
            let label = if text.is_empty() { vec![str(&target)] } else { parse_inlines(p, &text) };
            Inline { attr, x: InlineType::Link(target, label) }
        }
        "footnote" => {
            let text = bracketed(p)?;
            let ils = parse_inlines(p, &text);
            Inline::plain(InlineType::Footnote((!target.is_empty()).then_some(target), ils))
        }
        "footnoteref" => {
            let mut attr = attributes(p)?;
            let mut it = std::mem::take(&mut attr.positional).into_iter();
            let id = it.next().ok_or(Fail)?;
            let ils = parse_inlines(p, &it.next().unwrap_or_default());
            Inline { attr, x: InlineType::Footnote((!id.is_empty()).then_some(id), ils) }
        }
        "xref" => {
            let text = bracketed(p)?;
            let ils = parse_inlines(p, &text);
            Inline::plain(InlineType::CrossReference(target, (!ils.is_empty()).then_some(ils)))
        }
        "image" => {
            let mut attr = attributes(p)?;
            let x = InlineType::Image(image_target(target, &attr.positional));
            attr.positional.clear();
            Inline { attr, x }
        }
        "latexmath" | "asciimath" | "stem" => Inline::plain(InlineType::Math(bracketed(p)?)),
        "indexterm" => Inline::plain(index_entry(false, &bracketed(p)?)),
        "indexterm2" => Inline::plain(index_entry(true, &bracketed(p)?)),
        _ => return Err(Fail),
    })
}

/// Text in brackets, which may contain balanced ones.
fn bracketed(p: &mut P) -> R<String> {
    eat(p, "[")?;
    let mut out = String::new();
    loop {
        match p.peek().ok_or(Fail)? {
            ']' => {
                p.pos += 1;
                return Ok(out);
            }
            '\\' if p.eat("\\]") => out.push(']'),
            '+' if p.eat("++]++") => out.push(']'),
            '[' => {
                out.push('[');
                out.push_str(&bracketed(p)?);
                out.push(']');
            }
            '\n' => return Err(Fail),
            c => {
                out.push(c);
                p.next();
            }
        }
    }
}

fn counter(p: &mut P) -> R<Inline> {
    eat(p, "{counter:")?;
    let name = attribute_name(p)?.to_string();
    let initial = p.attempt(|p| {
        eat(p, ":")?;
        if let Some(c) = p.eat_if(|c| c.is_ascii_alphabetic()) {
            let base = if c.is_ascii_uppercase() { 'A' } else { 'a' };
            return Ok((Some(base), i64::from(c as u32 - base as u32) + 1));
        }
        Ok((None, decimal(p)?))
    });
    eat(p, "}")?;
    let counters = Rc::make_mut(&mut p.st.counters);
    let entry = counters.entry(name.clone()).and_modify(|e| e.1 += 1).or_insert(initial.unwrap_or((None, 1)));
    let value = match entry.0 {
        Some(base) => char::from_u32(base as u32 + entry.1 as u32 - 1).unwrap_or('\u{FFFD}').to_string(),
        None => entry.1.to_string(),
    };
    Ok(Inline::plain(InlineType::Counter(name, value)))
}

fn attribute_reference(p: &mut P) -> R<Inline> {
    eat(p, "{")?;
    let name = attribute_name(p)?;
    eat(p, "}")?;
    if let Some((_, r)) = REPLACEMENTS.iter().find(|(k, _)| *k == name) {
        return Ok(str(r));
    }
    Ok(match p.st.attributes.get(name) {
        Some(v) => str(v),
        // Attributes defined later are resolved at the end.
        None => Inline::plain(InlineType::AttributeReference(name.to_string())),
    })
}

const REPLACEMENTS: [(&str, &str); 30] = [
    ("blank", ""),
    ("empty", ""),
    ("sp", " "),
    ("nbsp", "\u{a0}"),
    ("zwsp", "\u{200b}"),
    ("wj", "\u{2060}"),
    ("apos", "'"),
    ("lsquo", "\u{2018}"),
    ("rsquo", "\u{2019}"),
    ("ldquo", "\u{201c}"),
    ("rdquo", "\u{201d}"),
    ("deg", "\u{b0}"),
    ("plus", "+"),
    ("brvbar", "\u{a6}"),
    ("vbar", "|"),
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("startsb", "["),
    ("endsb", "]"),
    ("caret", "^"),
    ("asterisk", "*"),
    ("tilde", "~"),
    ("backslash", "\\"),
    ("backtick", "`"),
    ("two-colons", "::"),
    ("two-semicolons", ";;"),
    ("cpp", "C++"),
    ("cxx", "C++"),
    ("pp", "++"),
];

/// Typographic replacements.
fn replace_chars(t: &str) -> String {
    if !t.contains(['-', '=', '(', '<', '\'']) && !t.contains("..") {
        return t.to_string();
    }
    let b = t.as_bytes();
    let at = |i: usize| b.get(i).copied();
    let mut out = String::with_capacity(t.len());
    let mut start = 0; // of the unchanged text not yet copied
    let mut i = 0;
    let mut prev = '\0'; // character before `i`, meaningful when i > start
    while let Some(c) = t[i..].chars().next() {
        let rest = &t[i..];
        // Either a replacement for `end..next` or a number of bytes to keep.
        let step: Result<(usize, &str, usize), usize> = match c {
            '-' if at(i + 1) == Some(b'-') => match t[i + 2..].chars().next() {
                Some(' ') if i > start && prev == ' ' => Ok((i - 1, "\u{2009}\u{2014}\u{2009}", i + 3)),
                Some(y) if i > start && is_alnum(prev) && is_alnum(y) => Ok((i, "\u{2014}\u{200b}", i + 2)),
                Some(_) if i > start => Err(2),
                Some('-') if i + 3 < b.len() => Err(3),
                _ => Err(1),
            },
            '-' if at(i + 1) == Some(b'>') => Ok((i, "\u{2192}", i + 2)),
            '(' if rest.starts_with("(C)") => Ok((i, "\u{a9}", i + 3)),
            '(' if rest.starts_with("(R)") => Ok((i, "\u{ae}", i + 3)),
            '(' if rest.starts_with("(TM)") => Ok((i, "\u{2122}", i + 4)),
            '.' if rest.starts_with("...") => Ok((i, "\u{2026}", i + 3)),
            '=' if at(i + 1) == Some(b'>') => Ok((i, "\u{21d2}", i + 2)),
            '<' if rest.starts_with("<--") && i + 3 < b.len() => Err(3),
            '<' if at(i + 1) == Some(b'-') => Ok((i, "\u{2190}", i + 2)),
            '<' if at(i + 1) == Some(b'=') => Ok((i, "\u{21d0}", i + 2)),
            '\'' if rest.starts_with("'--") && i + 3 < b.len() => Err(3),
            '\'' => Ok((i, "\u{2019}", i + 1)),
            _ => Err(c.len_utf8()),
        };
        match step {
            Ok((end, piece, next)) => {
                out.push_str(&t[start..end]);
                out.push_str(piece);
                (start, i, prev) = (next, next, '\0');
            }
            Err(n) => {
                prev = if n > c.len_utf8() { '-' } else { c };
                i += n;
            }
        }
    }
    out.push_str(&t[start..]);
    out
}
