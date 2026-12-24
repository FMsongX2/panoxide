// Ported from jira-wiki-markup 1.5.1, modules Text.Jira.Markup, Core, Shared and Inline
// (https://hackage.haskell.org/package/jira-wiki-markup).
// Copyright (c) 2019-2023 Albert Krewinkel. MIT license; the text is in
// licenses/jira-wiki-markup.txt.

//! Syntax tree and inline parser.

use crate::readers::common::chars::{is_alnum, is_alpha, is_punctuation};
use crate::readers::common::parser::{guard, Fail, P as Cursor, R};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Anchor(String),
    AutoLink(String),
    Citation(Vec<Inline>),
    Color(String, Vec<Inline>),
    Emoji(&'static str),
    Entity(String),
    Image(Vec<Parameter>, String),
    Linebreak,
    Link(LinkType, Vec<Inline>, String),
    Monospaced(Vec<Inline>),
    Space,
    Special(char),
    Str(String),
    Styled(char, Vec<Inline>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinkType {
    Attachment,
    Email,
    External,
    SmartCard,
    SmartLink,
    User,
}

pub type Parameter = (String, String);

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Code(String, Vec<Parameter>, String),
    Color(String, Vec<Block>),
    BlockQuote(Vec<Block>),
    Header(i64, Vec<Inline>),
    HorizontalRule,
    /// Bullet character and items.
    List(char, Vec<Vec<Block>>),
    NoFormat(Vec<Parameter>, String),
    Panel(Vec<Parameter>, Vec<Block>),
    Para(Vec<Inline>),
    /// Rows of cells, each with a flag for header cells.
    Table(Vec<Vec<(bool, Vec<Block>)>>),
}

/// Constructs that are remembered as not matching at a position, so that
/// nested unclosed markup does not lead to exponential backtracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Construct {
    Styled,
    Monospaced,
    Citation,
    ColorInline,
    Link,
    Panel,
    Color,
    Quote,
    List(usize),
}

type Context = (bool, bool, bool, bool, bool, bool);

#[derive(Clone, Default)]
pub struct State {
    pub in_link: bool,
    pub in_list: bool,
    pub in_markup: bool,
    pub in_table: bool,
    last_space: Option<usize>,
    last_str: Option<usize>,
    failed: Rc<RefCell<HashSet<(Construct, usize, Context)>>>,
}

pub type P<'a> = Cursor<'a, State>;

/// Runs `f` with a state flag set. As upstream does, the flag is cleared
/// afterwards even if it was set before.
pub fn with_flag<T>(p: &mut P, flag: fn(&mut State) -> &mut bool, f: impl FnOnce(&mut P) -> R<T>) -> R<T> {
    p.attempt(|p| {
        *flag(&mut p.st) = true;
        let r = f(p)?;
        *flag(&mut p.st) = false;
        Ok(r)
    })
}

/// Like `attempt`, but does not retry a construct that already failed here.
pub fn once<T>(p: &mut P, what: Construct, f: impl FnOnce(&mut P) -> R<T>) -> R<T> {
    let st = &p.st;
    let context =
        (st.in_link, st.in_list, st.in_markup, st.in_table, st.last_space == Some(p.pos), st.last_str == Some(p.pos));
    let key = (what, p.pos, context);
    let failed = st.failed.clone();
    guard(!failed.borrow().contains(&key))?;
    let r = p.attempt(f);
    if r.is_err() {
        failed.borrow_mut().insert(key);
    }
    r
}

fn eat(p: &mut P, lit: &str) -> R<()> {
    guard(p.eat(lit))
}

fn many1<'a>(p: &mut P<'a>, f: impl Fn(char) -> bool) -> R<&'a str> {
    let s = p.take_while(f);
    guard(!s.is_empty())?;
    Ok(s)
}

pub fn skip_spaces(p: &mut P) {
    p.take_while(|c| c == ' ');
}

/// Parses a line of spaces. The end of input is not a line.
pub fn blankline(p: &mut P) -> R<()> {
    p.attempt(|p| {
        skip_spaces(p);
        eat(p, "\n")
    })
}

pub fn horizontal_rule(p: &mut P) -> R<()> {
    p.attempt(|p| {
        eat(p, "----")?;
        blankline(p)
    })
}

pub fn parameters(p: &mut P) -> R<(Option<String>, Vec<Parameter>)> {
    let key = |p: &mut P| many1(p, |c| !"\"'\t\n\r |{}=".contains(c)).map(str::to_string);
    if !p.eat(":") {
        return Ok((None, Vec::new()));
    }
    let lang = p.attempt(|p| {
        let k = key(p)?;
        guard(p.eat("|") || p.peek() == Some('}'))?;
        Ok(k)
    });
    let param = |p: &mut P| {
        p.attempt(|p| {
            let k = key(p)?;
            eat(p, "=")?;
            Ok((k, many1(p, |c| !"\"'\n\r|{}=".contains(c))?.to_string()))
        })
    };
    let mut params = Vec::new();
    if let Ok(x) = param(p) {
        params.push(x);
        while p.eat("|") {
            params.push(param(p)?);
        }
    }
    Ok((lang.ok(), params))
}

pub fn end_of_para(p: &P) -> bool {
    let rest = p.rest();
    let unindented = rest.trim_start_matches(' ');
    if rest.is_empty() || unindented.starts_with('\n') || rest.starts_with("bq.") {
        return true;
    }
    if let Some(r) = rest.strip_prefix('h') {
        return r.starts_with(|c| ('1'..='6').contains(&c)) && r[1..].starts_with('.');
    }
    if let Some(r) = rest.strip_prefix("----") {
        return r.trim_start_matches(' ').starts_with('\n');
    }
    let after_bullets = unindented.trim_start_matches(['#', '*', '-']);
    if after_bullets.len() < unindented.len() {
        return after_bullets.starts_with(' ');
    }
    if unindented.len() < rest.len() {
        return false;
    }
    rest.starts_with('|')
        || rest
            .strip_prefix('{')
            .is_some_and(|r| ["code", "color", "noformat", "panel", "quote"].iter().any(|b| r.starts_with(b)))
}

const ICONS: &[(&str, &str)] = &[
    (";)", "\u{1F609}"),
    (":D", "\u{1F603}"),
    (":)", "\u{1F642}"),
    (":(", "\u{1F641}"),
    (":P", "\u{1F61B}"),
    ("(y)", "\u{1F44D}"),
    ("(n)", "\u{1F44E}"),
    ("(i)", "\u{2139}"),
    ("(/)", "\u{2714}"),
    ("(x)", "\u{274C}"),
    ("(!)", "\u{2757}"),
    ("(+)", "\u{2795}"),
    ("(-)", "\u{2796}"),
    ("(?)", "\u{2753}"),
    ("(on)", "\u{1F4A1}"),
    ("(off)", "\u{1F319}"),
    ("(*)", "\u{2B50}"),
    ("(*r)", "\u{2B50}"),
    ("(*g)", "\u{2B50}"),
    ("(*b)", "\u{2B50}"),
    ("(*y)", "\u{2B50}"),
    ("(flag)", "\u{2691}"),
    ("(flagoff)", "\u{2690}"),
];

fn icon(p: &mut P) -> R<&'static str> {
    let (lit, emoji) = ICONS.iter().find(|(lit, _)| p.looking_at(lit)).ok_or(Fail)?;
    p.pos += lit.len();
    Ok(emoji)
}

pub fn color_name(p: &mut P) -> R<String> {
    let letters = p.take_while(is_alpha);
    if !letters.is_empty() {
        return Ok(letters.to_string());
    }
    p.eat("#");
    let hex = p.rest().get(..6).filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(Fail)?;
    p.pos += 6;
    Ok(format!("#{hex}"))
}

fn is_special(c: char) -> bool {
    "_+-*^~|[]{}(?!&\\:;".contains(c)
}

/// Parses one inline element. Consumes nothing when it fails.
pub fn inline(p: &mut P) -> R<Inline> {
    let c = p.peek().ok_or(Fail)?;
    if c == '{' && ["{code}", "{noformat}", "{panel}", "{quote}"].iter().any(|b| p.looking_at(b)) {
        return Err(Fail);
    }
    if c == ' ' {
        skip_spaces(p);
        p.st.last_space = Some(p.pos);
        return Ok(Inline::Space);
    }
    if matches!(c, ':' | ';' | '(') {
        let emoji = p.attempt(|p| {
            let e = icon(p)?;
            guard(!p.peek().is_some_and(is_alnum))?;
            Ok(e)
        });
        if let Ok(e) = emoji {
            return Ok(Inline::Emoji(e));
        }
    }
    if c == '-' && p.st.last_str != Some(p.pos) && p.looking_at("--") {
        let rest = &p.rest()[2..];
        let (dash, n, rest) = match rest.strip_prefix('-') {
            Some(r) => ("\u{2014}", 3, r),
            None => ("\u{2013}", 2, rest),
        };
        if rest.is_empty() || rest.starts_with(' ') {
            p.pos += n;
            return Ok(Inline::Str(dash.into()));
        }
    }
    if !p.st.in_link {
        if let Ok(u) = p.attempt(email).map(|e| format!("mailto:{e}")).or_else(|_| p.attempt(|p| url(p, true))) {
            return Ok(Inline::AutoLink(u));
        }
    }
    if c != '\n' && !is_special(c) {
        return Ok(string(p));
    }
    let found = match c {
        '\n' => p.attempt(linebreak),
        '\\' => p.attempt(linebreak).or_else(|_| special_char(p)),
        '[' => once(p, Construct::Link, link),
        '!' => p.attempt(image),
        '-' | '_' | '+' | '*' | '~' | '^' => once(p, Construct::Styled, simple_styled),
        '{' => braced(p),
        '?' => once(p, Construct::Citation, |p| enclosed(p, "??", "??")).map(Inline::Citation),
        '&' => p.attempt(entity),
        _ => Err(Fail),
    };
    found.or_else(|_| special_char(p))
}

fn braced(p: &mut P) -> R<Inline> {
    if let Ok(x) = once(p, Construct::Styled, forced_styled) {
        return Ok(x);
    }
    if let Ok(x) = once(p, Construct::ColorInline, color_inline) {
        return Ok(x);
    }
    if p.looking_at("{{") {
        if let Ok(x) = once(p, Construct::Monospaced, |p| enclosed(p, "{{", "}}")) {
            return Ok(Inline::Monospaced(x));
        }
    }
    p.attempt(|p| {
        eat(p, "{anchor:")?;
        let s = p.take_while(|c| c != '}' && c != '\n');
        eat(p, "}")?;
        Ok(Inline::Anchor(s.replace(' ', "")))
    })
}

fn string(p: &mut P) -> Inline {
    let start = p.pos;
    loop {
        let word = p.take_while(is_alnum).len();
        if word > 0 {
            p.st.last_str = Some(p.pos);
        }
        let other = p.take_while(|c| !(is_alnum(c) || is_special(c) || c == ' ' || c == '\n')).len();
        if word == 0 && other == 0 {
            break;
        }
    }
    Inline::Str(p.s[start..p.pos].to_string())
}

fn linebreak(p: &mut P) -> R<Inline> {
    guard(!p.st.in_markup)?;
    if p.eat("\n") {
        guard(!end_of_para(p))?;
    } else {
        eat(p, "\\\\")?;
        guard(p.peek() != Some('\\'))?;
    }
    p.st.last_space = Some(p.pos);
    Ok(Inline::Linebreak)
}

fn entity(p: &mut P) -> R<Inline> {
    eat(p, "&")?;
    let start = p.pos;
    if p.eat("#") {
        many1(p, |c| c.is_numeric() && c.is_ascii_digit())?;
    } else {
        many1(p, is_alpha)?;
    }
    let name = p.s[start..p.pos].to_string();
    eat(p, ";")?;
    Ok(Inline::Entity(name))
}

fn special_char(p: &mut P) -> R<Inline> {
    let c = p.peek().filter(|c| is_special(*c)).ok_or(Fail)?;
    if c == '\\' {
        let before_icon = p.check(|p| {
            p.pos += 1;
            icon(p)?;
            guard(p.peek().is_some_and(is_alnum))
        });
        p.pos += 1;
        if !before_icon {
            if let Some(c) = p.eat_if(is_punctuation) {
                return Ok(Inline::Special(c));
            }
        }
        return Ok(Inline::Special('\\'));
    }
    guard(!(p.st.in_table && c == '|'))?;
    guard(!(p.st.in_link && matches!(c, ']' | '^' | '|')))?;
    p.pos += 1;
    Ok(Inline::Special(c))
}

fn image(p: &mut P) -> R<Inline> {
    eat(p, "!")?;
    guard(!p.peek().is_none_or(char::is_whitespace))?;
    let src = many1(p, |c| !"\r\t\n|]!".contains(c))?.to_string();
    let mut params = Vec::new();
    if p.eat("|") {
        if p.eat("thumbnail") {
            params.push(("thumbnail".to_string(), String::new()));
        } else if let Ok(x) = p.attempt(image_param) {
            params.push(x);
            while p.eat(",") {
                skip_spaces(p);
                params.push(p.attempt(image_param)?);
            }
        }
    }
    eat(p, "!")?;
    Ok(Inline::Image(params, src))
}

fn image_param(p: &mut P) -> R<Parameter> {
    let key = many1(p, |c| !",\"'\t\n\r |{}=!".contains(c))?.to_string();
    eat(p, "=")?;
    let quoted = p.attempt(|p| {
        eat(p, "\"")?;
        let s = p.take_while(|c| c != '"' && c != '\n' && c != '\r');
        eat(p, "\"")?;
        Ok(s)
    });
    let value = match quoted {
        Ok(s) => s,
        Err(Fail) => many1(p, |c| !",\"'\n\r|{}=!".contains(c))?,
    };
    Ok((key, value.to_string()))
}

fn link(p: &mut P) -> R<Inline> {
    guard(!p.st.in_link)?;
    with_flag(
        p,
        |s| &mut s.in_link,
        |p| {
            eat(p, "[")?;
            let alias = p.attempt(|p| {
                let alias = inlines(p);
                let sep = p.eat_if(|c| c == '^' || c == '|').ok_or(Fail)?;
                Ok((alias, sep))
            });
            let (alias, sep) = alias.unwrap_or((Vec::new(), '|'));
            let (kind, url) = if sep == '^' {
                (LinkType::Attachment, many1(p, |c| !"\t\r\x0c\n]|:;/\\".contains(c))?.to_string())
            } else if let Ok(e) = p.attempt(email) {
                (LinkType::Email, e)
            } else if p.looking_at("#") {
                p.pos += 1;
                (LinkType::External, format!("#{}", many1(p, is_url_char)?))
            } else if p.eat("~") {
                (LinkType::User, p.take_while(|c| !"|]\n\r".contains(c)).to_string())
            } else {
                let u = p.attempt(|p| url(p, false))?;
                let kind = if !p.eat("|") {
                    LinkType::External
                } else if p.eat("smart-link") {
                    LinkType::SmartLink
                } else {
                    eat(p, "smart-card")?;
                    LinkType::SmartCard
                };
                (kind, u)
            };
            eat(p, "]")?;
            Ok(Inline::Link(kind, alias, url))
        },
    )
}

pub fn inlines(p: &mut P) -> Vec<Inline> {
    let mut out = Vec::new();
    while let Ok(x) = inline(p) {
        out.push(x);
    }
    out
}

fn url(p: &mut P, auto: bool) -> R<String> {
    let start = p.pos;
    let schemes = ["file://", "ftp://", "https://", "http://", "irc://", "nntp://", "news://"];
    guard(schemes[usize::from(auto)..].iter().any(|s| p.eat(s)))?;
    if auto {
        p.take_while(|c| c.is_ascii_alphanumeric() || "!#$%&'()*+,-./:;=?@\\_~".contains(c));
    } else {
        p.take_while(|c| is_url_char(c) || c == ' ');
    }
    Ok(p.s[start..p.pos].to_string())
}

/// Parses `mailto:` and an address, which is returned.
fn email(p: &mut P) -> R<String> {
    eat(p, "mailto:")?;
    Ok(many1(p, is_url_char)?.to_string())
}

fn is_url_char(c: char) -> bool {
    c.is_ascii_graphic() && c != ']' && c != '|'
}

fn color_inline(p: &mut P) -> R<Inline> {
    eat(p, "{color:")?;
    let name = color_name(p)?;
    eat(p, "}")?;
    let mut content = Vec::new();
    while !p.eat("{color}") {
        content.push(inline(p)?);
    }
    Ok(Inline::Color(name, content))
}

fn simple_styled(p: &mut P) -> R<Inline> {
    let c = p.peek().ok_or(Fail)?;
    let delim = &p.rest()[..1];
    let content = with_flag(p, |s| &mut s.in_markup, |p| enclosed(p, delim, delim))?;
    Ok(Inline::Styled(c, content))
}

fn forced_styled(p: &mut P) -> R<Inline> {
    eat(p, "{")?;
    let c = p.eat_if(|c| "-_+*~^".contains(c)).ok_or(Fail)?;
    eat(p, "}")?;
    let closing = &p.s[p.pos - 3..p.pos];
    let content = with_flag(
        p,
        |s| &mut s.in_markup,
        |p| {
            let mut content = Vec::new();
            while !p.eat(closing) {
                content.push(inline(p)?);
            }
            Ok(content)
        },
    )?;
    Ok(Inline::Styled(c, content))
}

fn enclosed(p: &mut P, opening: &str, closing: &str) -> R<Vec<Inline>> {
    guard(p.st.last_str != Some(p.pos))?;
    eat(p, opening)?;
    guard(!p.peek().is_some_and(char::is_whitespace))?;
    let closes = |p: &mut P| {
        if p.st.last_space == Some(p.pos) || !p.looking_at(closing) {
            return false;
        }
        let ok = !p.rest()[closing.len()..].starts_with(is_alnum);
        if ok {
            p.pos += closing.len();
        }
        ok
    };
    let mut content = Vec::new();
    while !closes(p) {
        content.push(inline(p)?);
    }
    guard(!content.is_empty())?;
    Ok(content)
}

/// Merges spaces and line breaks and drops a final one.
pub fn normalize(ils: Vec<Inline>) -> Vec<Inline> {
    use Inline::{Linebreak, Space};
    let mut out = Vec::with_capacity(ils.len());
    let mut it = ils.into_iter().peekable();
    while let Some(x) = it.next() {
        match (&x, it.peek()) {
            (Space | Linebreak, None) => {}
            (Space, Some(Space)) => {
                it.next();
                out.push(Space);
            }
            (Space, Some(Linebreak)) | (Linebreak, Some(Space)) => {
                it.next();
                out.push(Linebreak);
            }
            _ => out.push(x),
        }
    }
    out
}
