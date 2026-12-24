//! HTML character references, ported from commonmark 0.3.1,
//! `Commonmark.Entity`. Copyright John MacFarlane (c) 2018. BSD-3-Clause, see
//! `licenses/commonmark-hs.txt`.

use crate::tokens::{Tok, Ty};
use panoxide_core::uri::named_entity;
use std::borrow::Cow;

/// A token whose text may differ from the source, e.g. a resolved entity.
#[derive(Debug, Clone)]
pub struct Piece<'a> {
    pub ty: Ty,
    pub text: Cow<'a, str>,
}

impl<'a> From<Tok<'a>> for Piece<'a> {
    fn from(t: Tok<'a>) -> Self {
        Piece { ty: t.ty, text: Cow::Borrowed(t.text) }
    }
}

pub trait TokLike {
    fn ty(&self) -> Ty;
    fn text(&self) -> &str;
}

impl TokLike for Tok<'_> {
    fn ty(&self) -> Ty {
        self.ty
    }
    fn text(&self) -> &str {
        self.text
    }
}

impl TokLike for Piece<'_> {
    fn ty(&self) -> Ty {
        self.ty
    }
    fn text(&self) -> &str {
        &self.text
    }
}

fn numeric(body: &str) -> Option<Cow<'static, str>> {
    let (digits, radix, max) = match body.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16, 6),
        None => (body, 10, 7),
    };
    if digits.is_empty() || digits.len() > max || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let code = u32::from_str_radix(digits, radix).ok()?;
    let c = char::from_u32(code).filter(|c| *c != '\0').unwrap_or('\u{fffd}');
    Some(Cow::Owned(c.to_string()))
}

/// Parses a character reference at the start of `toks`; returns its text and
/// the number of tokens it takes.
pub fn entity<T: TokLike>(toks: &[T]) -> Option<(Cow<'static, str>, usize)> {
    let word = |i: usize| toks.get(i).filter(|t| t.ty() == Ty::Word).map(T::text);
    let semi = |i: usize| toks.get(i).is_some_and(|t| t.ty() == Ty::Sym(';'));
    if toks.first()?.ty() != Ty::Sym('&') {
        return None;
    }
    if toks.get(1)?.ty() == Ty::Sym('#') {
        let text = numeric(word(2)?)?;
        semi(3).then_some((text, 4))
    } else {
        let name = word(1)?;
        semi(2).then_some(())?;
        Some((Cow::Borrowed(named_entity(name)?), 3))
    }
}

/// Concatenates tokens, resolving character references.
pub fn un_entity<T: TokLike>(toks: &[T]) -> String {
    let mut out = String::with_capacity(toks.iter().map(|t| t.text().len()).sum());
    let mut i = 0;
    while i < toks.len() {
        if let Some((text, n)) = entity(&toks[i..]) {
            out.push_str(&text);
            i += n;
        } else {
            out.push_str(toks[i].text());
            i += 1;
        }
    }
    out
}
