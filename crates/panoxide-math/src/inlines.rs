//! Approximation of formulas with emphasis, sub/superscripts and Unicode.

use panoxide_core::ast::Inline;

use crate::alphabets::styled_str;
use crate::ast::{Class, Exp, Fence, Style};

/// `None` when the formula needs real math support.
pub fn write(exps: &[Exp]) -> Option<Vec<Inline>> {
    let mut out = Vec::new();
    list(exps, None, &mut out)?;
    Some(out)
}

fn styled(style: Style, s: &str) -> Vec<Inline> {
    if s.is_empty() {
        return Vec::new();
    }
    let strong = |l| vec![Inline::Strong(l)];
    let emph = |l| vec![Inline::Emph(l)];
    let plain = || vec![Inline::Str(s.into())];
    let mapped = || vec![Inline::Str(styled_str(style, s))];
    match style {
        Style::Normal | Style::Sans => plain(),
        Style::Bold | Style::BoldRoman | Style::SansBold => strong(plain()),
        Style::Italic | Style::SansItalic => emph(plain()),
        Style::BoldItalic | Style::SansBoldItalic => strong(emph(plain())),
        Style::Mono => vec![Inline::Code(Default::default(), s.into())],
        Style::DoubleStruck | Style::Script | Style::Fraktur => mapped(),
        Style::BoldScript | Style::BoldFraktur => strong(mapped()),
    }
}

fn text(s: &str, style: Option<Style>, out: &mut Vec<Inline>) {
    out.extend(styled(style.unwrap_or(Style::Normal), s));
}

fn space(width: f64, out: &mut Vec<Inline>) {
    out.push(Inline::Str(crate::space::characters(width)));
}

const THIN: f64 = 3.0 / 18.0;
const MEDIUM: f64 = 5.0 / 18.0;
const THICK: f64 = 6.0 / 18.0;

/// What surrounds an expression, for the spacing rules.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    None,
    Class(Class),
    Space,
    Other,
}

fn side(e: Option<&Exp>) -> Side {
    match e {
        None => Side::None,
        Some(Exp::Sym(c, _)) => Side::Class(*c),
        Some(Exp::Space(_)) => Side::Space,
        Some(_) => Side::Other,
    }
}

fn list(l: &[Exp], style: Option<Style>, out: &mut Vec<Inline>) -> Option<()> {
    for (i, e) in l.iter().enumerate() {
        let prev = side(i.checked_sub(1).map(|j| &l[j]));
        item(e, prev, side(l.get(i + 1)), style, out)?;
    }
    Some(())
}

/// An expression with the space TeX puts around it.
fn item(
    e: &Exp,
    prev: Side,
    next: Side,
    style: Option<Style>,
    out: &mut Vec<Inline>,
) -> Option<()> {
    use Class::{Bin, Op, Open, Punct, Rel};
    let last = matches!(next, Side::None | Side::Space);
    let before_punct = next == Side::Class(Punct);
    let (before, after) = match e {
        Exp::Func(_) => (0.0, THIN),
        Exp::Sym(Bin, _) if !last => (MEDIUM, MEDIUM),
        Exp::Sym(Rel, _) if !last && !before_punct => (THICK, THICK),
        Exp::Sym(Punct, _)
            if !last && !before_punct && !matches!(prev, Side::Class(Op | Rel | Open | Punct)) =>
        {
            (0.0, THIN)
        }
        _ => (0.0, 0.0),
    };
    if before > 0.0 {
        space(before, out);
    }
    exp(e, style, out)?;
    if after > 0.0 {
        space(after, out);
    }
    Some(())
}

/// Marks that combine with a single letter.
fn combining(s: &str) -> Option<char> {
    let mut c = s.chars();
    match (c.next()?, c.next()) {
        ('‾', None) => Some('\u{304}'),
        (
            c @ ('\u{300}'..='\u{304}'
            | '\u{306}'
            | '\u{307}'
            | '\u{30a}'
            | '\u{30c}'
            | '\u{20d6}'
            | '\u{20d7}'),
            None,
        ) => Some(c),
        _ => None,
    }
}

fn script(
    e: &Exp,
    style: Option<Style>,
    make: fn(Vec<Inline>) -> Inline,
    out: &mut Vec<Inline>,
) -> Option<()> {
    let mut l = Vec::new();
    exp(e, style, &mut l)?;
    out.push(make(l));
    Some(())
}

fn exp(e: &Exp, style: Option<Style>, out: &mut Vec<Inline>) -> Option<()> {
    match e {
        Exp::Num(s) | Exp::Func(s) | Exp::Sym(_, s) => text(s, style, out),
        Exp::Ident(s) => out.extend(styled(style.unwrap_or(Style::Italic), s)),
        Exp::Text(st, s) => out.extend(styled(*st, s)),
        Exp::Space(w) => space(*w, out),
        Exp::Styled(st, l) => list(l, Some(*st), out)?,
        Exp::Group(l) => list(l, style, out)?,
        Exp::Fenced { open, close, body } => {
            text(open, style, out);
            for (i, f) in body.iter().enumerate() {
                match f {
                    Fence::Exp(e) => {
                        let at = |i: Option<usize>| match i.and_then(|i| body.get(i)) {
                            Some(Fence::Exp(e)) => side(Some(e)),
                            Some(Fence::Middle(_)) => Side::Other,
                            None => Side::None,
                        };
                        item(e, at(i.checked_sub(1)), at(Some(i + 1)), style, out)?;
                    }
                    Fence::Middle(s) => text(s, style, out),
                }
            }
            text(close, style, out);
        }
        Exp::Scripts { base, sub, sup } => {
            exp(base, style, out)?;
            if let Some(e) = sub {
                script(e, style, Inline::Subscript, out)?;
            }
            if let Some(e) = sup {
                script(e, style, Inline::Superscript, out)?;
            }
        }
        Exp::Limits {
            movable: true,
            base,
            under,
            over,
        } if under.is_some() != over.is_some() => {
            exp(base, style, out)?;
            if let Some(e) = under {
                script(e, style, Inline::Subscript, out)?;
            }
            if let Some(e) = over {
                script(e, style, Inline::Superscript, out)?;
            }
        }
        Exp::Limits {
            base,
            under: None,
            over: Some(mark),
            ..
        } => {
            let Exp::Sym(Class::Accent, mark) = &**mark else {
                return None;
            };
            let (Exp::Ident(s), Some(c)) = (&**base, combining(mark)) else {
                return None;
            };
            exp(&Exp::Ident(format!("{s}{c}")), style, out)?;
        }
        Exp::Scaled(_, a) => exp(a, style, out)?,
        _ => return None,
    }
    Some(())
}
