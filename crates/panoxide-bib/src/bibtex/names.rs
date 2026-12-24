//! Names in `.bib` files: `First von Last`, `von Last, Jr, First` and `family=..., given=...`.

use super::latex::{without_comments, Latex};
use crate::model::Name;
use panoxide_core::util::stringify;
use panoxide_core::Result;

/// How the options of an entry influence its names.
#[derive(Clone, Copy, Default)]
pub struct NameOptions {
    pub use_prefix: bool,
    pub junior_comma: bool,
}

/// Without white space and empty groups at the start and the end.
fn trim_empty(mut s: &str) -> &str {
    loop {
        let t = s.trim_ascii();
        let t = t.strip_prefix("{}").unwrap_or(t);
        let t = t.strip_suffix("{}").filter(|r| !r.ends_with('\\')).unwrap_or(t);
        if t.len() == s.len() {
            return s;
        }
        s = t;
    }
}

pub fn parse_names(latex: &mut Latex, opts: NameOptions, s: &str) -> Result<Vec<Name>> {
    let s = without_comments(s);
    // `and` is a name where there is nothing before or after it.
    split_and(trim_empty(&s))
        .into_iter()
        .map(|n| parse_name(latex, opts, n))
        .filter(|n| !matches!(n, Ok(n) if *n == Name::default()))
        .collect()
}

/// Characters outside of braces for which a predicate holds, or that close a group.
fn find_outside<'a>(s: &'a str, f: impl Fn(char) -> bool + 'a) -> impl Iterator<Item = (usize, char)> + 'a {
    let mut depth = 0;
    let mut escaped = false;
    s.char_indices().filter(move |&(_, c)| {
        if std::mem::take(&mut escaped) {
            return false;
        }
        match c {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        depth == 0 && f(c)
    })
}

/// Items of a list separated by the word `and`.
pub fn split_and(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in find_outside(s, |c| c.is_ascii_whitespace()) {
        let after = &s[i + c.len_utf8()..];
        if i >= start && after.strip_prefix("and").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_whitespace())) {
            out.push(s[start..i].trim_ascii());
            // The white space after the word does not start another separator.
            start = s.len() - after[3..].trim_start().len();
        }
    }
    out.push(s[start..].trim_ascii());
    out
}

fn split_at_commas(s: &str) -> Vec<&str> {
    let mut start = 0;
    let mut out: Vec<&str> =
        find_outside(s, |c| c == ',').map(|(i, _)| s[std::mem::replace(&mut start, i + 1)..i].trim_ascii()).collect();
    out.push(s[start..].trim_ascii());
    out
}

/// Words separated by white space or ties. `J.R.` counts as two, and so does
/// `J.R` before white space or at the end of the whole name (`last`).
fn words(s: &str, last: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in find_outside(s, |c| c.is_ascii_whitespace() || matches!(c, '~' | '\u{a0}' | '.')) {
        if c != '.' {
            out.push(&s[start..i]);
            start = i + c.len_utf8();
            continue;
        }
        let mut before = s[start..i].chars();
        let mut after = s[i + 1..].chars();
        let initial = |c: Option<char>| c.is_some_and(char::is_uppercase);
        if initial(before.next())
            && before.next().is_none()
            && initial(after.next())
            && after.next().map_or(last, |c| c == '.' || c.is_whitespace())
        {
            out.push(&s[start..=i]);
            start = i + 1;
        }
    }
    out.push(&s[start..]);
    out.retain(|w| !w.is_empty());
    out
}

/// A group in braces that makes up all of a word.
fn group(w: &str) -> Option<&str> {
    let inner = w.strip_prefix('{')?.strip_suffix('}')?;
    (find_outside(w, |c| c == '}').next()?.0 == w.len() - 1).then_some(inner)
}

fn is_particle(w: &str) -> bool {
    if group(w).is_some() {
        return false;
    }
    match w.strip_prefix('\\') {
        // A command, or an accent on the letter that follows.
        Some(r) if r.starts_with(|c: char| c.is_ascii_alphabetic()) => false,
        Some(r) => {
            !r[r.chars().next().map_or(0, char::len_utf8)..].trim_start_matches('{').starts_with(char::is_uppercase)
        }
        None => w.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(|c: char| !c.is_uppercase()),
    }
}

fn parse_name(latex: &mut Latex, opts: NameOptions, s: &str) -> Result<Name> {
    let mut to_text = |words: &[&str]| Ok(stringify(&latex.inlines(&words.join(" "))?));
    let parts = split_at_commas(s);
    if let Some(n) = parse_keys(&mut to_text, opts, &parts)? {
        return Ok(n);
    }
    let n = parts.len();
    let parts: Vec<_> = parts.into_iter().enumerate().map(|(i, p)| words(p, i + 1 == n)).collect();
    if let [part] = &parts[..] {
        if let [w] = part[..] {
            if group(w).is_some() || w == "others" {
                return Ok(Name { literal: (w != "{}").then_some(to_text(&[w])?), ..Name::default() });
            }
        }
    }
    from_words(&mut to_text, opts, &parts)
}

/// A name in text without markup.
pub fn parse_plain_name(s: &str) -> Name {
    let mut to_text = |words: &[&str]| Ok(words.join(" "));
    let parts: Vec<&str> = s.split(',').collect();
    if let Ok(Some(n)) = parse_keys(&mut to_text, NameOptions::default(), &parts) {
        return n;
    }
    let separates = |c: char| c.is_ascii_whitespace() || c == '\u{a0}';
    let parts: Vec<Vec<&str>> =
        parts.into_iter().map(|p| p.split(separates).filter(|w| !w.is_empty()).collect()).collect();
    from_words(&mut to_text, NameOptions::default(), &parts).unwrap_or_default()
}

type ToText<'a> = dyn FnMut(&[&str]) -> Result<String> + 'a;

fn unless_empty(to_text: &mut ToText, words: &[&str]) -> Result<Option<String>> {
    if words.is_empty() {
        Ok(None)
    } else {
        to_text(words).map(Some)
    }
}

/// A name from the words between commas.
fn from_words(to_text: &mut ToText, opts: NameOptions, parts: &[Vec<&str>]) -> Result<Name> {
    let first = &parts[0][..];
    let last = first.len().saturating_sub(1);
    // The family name begins after the particles; the last word always belongs to it.
    let start = if parts.len() == 1 { first[..last].iter().position(|w| is_particle(w)).unwrap_or(last) } else { 0 };
    let end = start + first[start..last].iter().take_while(|w| is_particle(w)).count();
    let given = match parts {
        [_] => &first[..start],
        [_, given] | [_, _, given, ..] => given,
        [] => &[],
    };
    let suffix = if parts.len() > 2 { &parts[1][..] } else { &[] };
    let particle = unless_empty(to_text, &first[start..end])?;
    let (non_dropping_particle, dropping_particle) = if opts.use_prefix { (particle, None) } else { (None, particle) };
    Ok(Name {
        family: unless_empty(to_text, &first[end..])?,
        given: unless_empty(to_text, given)?,
        suffix: unless_empty(to_text, suffix)?,
        dropping_particle,
        non_dropping_particle,
        comma_suffix: opts.junior_comma,
        ..Name::default()
    })
}

/// The extended name format of biblatex.
fn parse_keys(to_text: &mut ToText, opts: NameOptions, parts: &[&str]) -> Result<Option<Name>> {
    let mut n = Name::default();
    for p in parts {
        let Some((k, v)) = p.split_once('=').filter(|(k, _)| !k.contains(['{', '\\'])) else { return Ok(None) };
        let v: Vec<&str> = v.split_ascii_whitespace().collect();
        match k.trim_ascii() {
            "family" => n.family = unless_empty(to_text, &v)?,
            "given" => n.given = unless_empty(to_text, &v)?,
            "suffix" => n.suffix = unless_empty(to_text, &v)?,
            "prefix" => n.dropping_particle = unless_empty(to_text, &v)?,
            // Only has an effect on a prefix before it.
            "useprefix" if v == ["true"] => n.non_dropping_particle = n.dropping_particle.take(),
            _ => {}
        }
    }
    n.comma_suffix = opts.junior_comma;
    Ok(Some(n))
}
