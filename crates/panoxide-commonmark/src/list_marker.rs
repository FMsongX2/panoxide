//! List markers, ported from commonmark 0.3.1, `Commonmark.Blocks`, and
//! commonmark-extensions 0.2.7.3, `Commonmark.Extensions.FancyList`.
//! Copyright John MacFarlane (c) 2018. BSD-3-Clause, see
//! `licenses/commonmark-hs.txt`.

use crate::cursor::Cur;
use crate::node::Marker;
use crate::tokens::Ty;
use panoxide_core::ast::ListNumberDelim::{self, *};
use panoxide_core::ast::ListNumberStyle::{self, *};

/// Consumes the space after a marker and returns its width. More than four
/// columns count as one, followed by indented code.
pub fn marker_spaces(c: &mut Cur) -> Option<u32> {
    match c.peek_ty()? {
        Ty::LineEnd => return Some(1),
        Ty::Spaces => {}
        _ => return None,
    }
    c.attempt(|c| {
        let n = c.gobble_up_to(4);
        (!c.peek().is_some_and(|t| t.is_white())).then_some(n)
    })
    .or_else(|| c.gobble(1).map(|_| 1))
}

pub fn bullet(c: &mut Cur) -> Option<Marker> {
    match c.peek_ty()? {
        Ty::Sym(ch @ ('-' | '*' | '+')) => {
            c.advance();
            Some(Marker::Bullet(ch))
        }
        _ => None,
    }
}

fn decimal(c: &mut Cur) -> Option<(i64, ListNumberStyle)> {
    let digits = c.word(|w| w.len() < 10 && w.bytes().all(|b| b.is_ascii_digit()))?;
    Some((digits.parse().ok()?, Decimal))
}

fn closing(c: &mut Cur) -> Option<ListNumberDelim> {
    match c.peek_ty()? {
        Ty::Sym('.') => {
            c.advance();
            Some(Period)
        }
        Ty::Sym(')') => {
            c.advance();
            Some(OneParen)
        }
        _ => None,
    }
}

pub fn ordered(c: &mut Cur) -> Option<Marker> {
    let (n, style) = decimal(c)?;
    Some(Marker::Ordered(n, style, closing(c)?))
}

/// Ordered markers of fancy lists. `parent` is the marker of the enclosing
/// list, whose style is preferred.
pub fn fancy_ordered(c: &mut Cur, parent: Option<Marker>) -> Option<Marker> {
    if let Some(Marker::Ordered(_, style, delim)) = parent {
        if let Some(m) = c.attempt(|c| like(c, style, delim)) {
            return Some(m);
        }
    }
    let paren = c.sym('(').is_some();
    let word = c.word(|_| true)?;
    let (n, style) = match parse_decimal(word) {
        Some(n) => (n, Decimal),
        None if parent.is_none() && word == "i" => (1, LowerRoman),
        None if parent.is_none() && word == "I" => (1, UpperRoman),
        None => [LowerAlpha, UpperAlpha, LowerRoman, UpperRoman]
            .into_iter()
            .find_map(|style| number(word, style).map(|n| (n, style)))?,
    };
    let delim = if paren {
        c.sym(')')?;
        TwoParens
    } else {
        closing(c)?
    };
    initial_check(c, style, delim)?;
    Some(Marker::Ordered(n, style, delim))
}

fn parse_decimal(word: &str) -> Option<i64> {
    (word.len() < 10 && word.bytes().all(|b| b.is_ascii_digit())).then(|| word.parse().ok())?
}

fn like(c: &mut Cur, style: ListNumberStyle, delim: ListNumberDelim) -> Option<Marker> {
    if delim == TwoParens {
        c.sym('(')?;
    }
    let word = c.word(|_| true)?;
    let n = if style == Decimal { parse_decimal(word)? } else { number(word, style)? };
    c.sym(if delim == Period { '.' } else { ')' })?;
    initial_check(c, style, delim)?;
    Some(Marker::Ordered(n, style, delim))
}

/// A capital letter with a period needs two spaces after it, as it could be an initial.
fn initial_check(c: &Cur, style: ListNumberStyle, delim: ListNumberDelim) -> Option<()> {
    if delim != Period || !matches!(style, UpperRoman | UpperAlpha) {
        return Some(());
    }
    let t = c.peek()?;
    (t.ty == Ty::LineEnd || t.ty == Ty::Spaces && t.text.len() > 1).then_some(())
}

fn number(word: &str, style: ListNumberStyle) -> Option<i64> {
    let single = |first: char, case: fn(char) -> bool| {
        let mut cs = word.chars();
        let ch = cs.next().filter(|ch| cs.next().is_none() && ch.is_alphabetic() && case(*ch))?;
        Some(1 + ch as i64 - first as i64)
    };
    match style {
        LowerAlpha => single('a', char::is_lowercase),
        UpperAlpha => single('A', char::is_uppercase),
        LowerRoman if word.bytes().all(|b| b.is_ascii_lowercase()) => roman(word),
        UpperRoman if word.bytes().all(|b| b.is_ascii_uppercase()) => roman(word),
        _ => None,
    }
}

fn roman(word: &str) -> Option<i64> {
    if word.len() >= 10 {
        return None;
    }
    let mut rest = word;
    let mut total = 0;
    // Each numeral with its value and how often it may occur in this place.
    for (numeral, value, max) in [
        ("m", 1000, usize::MAX),
        ("cm", 900, 1),
        ("d", 500, 1),
        ("cd", 400, 1),
        ("c", 100, usize::MAX),
        ("xc", 90, 1),
        ("l", 50, 1),
        ("xl", 40, 1),
        ("x", 10, usize::MAX),
        ("ix", 9, 1),
        ("v", 5, 1),
        ("iv", 4, 1),
        ("i", 1, usize::MAX),
    ] {
        let mut n = 0;
        while n < max && rest.len() >= numeral.len() && rest[..numeral.len()].eq_ignore_ascii_case(numeral) {
            rest = &rest[numeral.len()..];
            total += value;
            n += 1;
        }
    }
    (rest.is_empty() && total > 0).then_some(total)
}
