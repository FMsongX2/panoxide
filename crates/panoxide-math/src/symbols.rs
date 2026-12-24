//! Lookups in the generated symbol tables.

use crate::ast::{Class, Exp};
use crate::tables::{self, Kind};

pub fn command(name: &str) -> Option<(&'static str, Kind)> {
    tables::COMMANDS
        .binary_search_by(|e| e.0.cmp(name))
        .ok()
        .map(|i| (tables::COMMANDS[i].1, tables::COMMANDS[i].2))
}

fn in_ranges(ranges: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    let i = ranges.partition_point(|r| r.1 < c);
    i < ranges.len() && ranges[i].0 <= c
}

/// Unicode letter (general category L).
pub fn is_letter(c: char) -> bool {
    c.is_alphabetic() && !in_ranges(tables::NON_LETTERS, c)
}

pub fn char_kind(c: char) -> Kind {
    match c {
        '+' | '*' | '-' => return Kind::Bin,
        '<' | '>' | '=' | ':' => return Kind::Rel,
        '(' | '[' | '{' | '|' => return Kind::Open,
        ')' | ']' | '}' => return Kind::Close,
        ',' | ';' => return Kind::Punct,
        _ => {}
    }
    let n = c as u32;
    let t = tables::CHAR_KINDS;
    let i = t.partition_point(|r| r.1 < n);
    if i < t.len() && t[i].0 <= n {
        t[i].2
    } else if is_letter(c) {
        Kind::Ident
    } else {
        Kind::Ord
    }
}

pub fn sym(kind: Kind, s: &str) -> Exp {
    let class = match kind {
        Kind::Ident => return Exp::Ident(s.to_string()),
        Kind::Func => return Exp::Func(s.to_string()),
        Kind::Text => return Exp::Text(crate::Style::Normal, s.to_string()),
        Kind::Ord => Class::Ord,
        Kind::Op => Class::Op,
        Kind::Bin => Class::Bin,
        Kind::Rel => Class::Rel,
        Kind::Open => Class::Open,
        Kind::Close => Class::Close,
        Kind::Punct => Class::Punct,
        Kind::Accent => Class::Accent,
    };
    Exp::Sym(class, s.to_string())
}

/// Accent command: mark and whether it goes below the base.
pub fn accent(name: &str) -> Option<(&'static str, bool)> {
    tables::ACCENTS
        .binary_search_by(|e| e.0.cmp(name))
        .ok()
        .map(|i| (tables::ACCENTS[i].1, tables::ACCENTS[i].2))
}

pub fn is_accent_char(c: char) -> bool {
    in_ranges(tables::ACCENT_CHARS, c)
}

pub fn unit(name: &str) -> Option<(&'static str, bool)> {
    tables::UNITS
        .binary_search_by(|e| e.0.cmp(name))
        .ok()
        .map(|i| (tables::UNITS[i].1, tables::UNITS[i].2))
}

pub fn negated(c: char) -> Option<char> {
    tables::NEGATED
        .binary_search_by(|e| e.0.cmp(&c))
        .ok()
        .map(|i| tables::NEGATED[i].1)
}

pub fn text_accent(accent: char, letter: char) -> Option<char> {
    tables::TEXT_ACCENTS
        .binary_search_by(|e| (e.0, e.1).cmp(&(accent, letter)))
        .ok()
        .map(|i| tables::TEXT_ACCENTS[i].2)
}

pub fn typst_name(c: char) -> Option<&'static str> {
    lookup(tables::TYPST_NAMES, c)
}

pub fn eqn_name(c: char) -> Option<&'static str> {
    lookup(tables::EQN_NAMES, c)
}

fn lookup(table: &[(char, &'static str)], c: char) -> Option<&'static str> {
    table
        .binary_search_by(|e| e.0.cmp(&c))
        .ok()
        .map(|i| table[i].1)
}

/// Operators whose limits go above and below in display math.
pub fn has_movable_limits(e: &Exp) -> bool {
    match e {
        Exp::Sym(Class::Op, s) => matches!(
            s.as_str(),
            "∏" | "∐" | "∑" | "⋀" | "⋁" | "⋂" | "⋃" | "⨅" | "⨆"
        ),
        Exp::Func(s) => matches!(
            s.as_str(),
            "Pr" | "det" | "gcd" | "inf" | "lim" | "liminf" | "limsup" | "max" | "min" | "sup"
        ),
        _ => false,
    }
}

/// Function names that are written as a TeX command of their own.
pub fn is_function(s: &str) -> bool {
    const NAMES: &[&str] = &[
        "Pr", "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg",
        "det", "dim", "exp", "gcd", "hom", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln",
        "log", "max", "min", "sec", "sin", "sinh", "sup", "tan", "tanh",
    ];
    NAMES.binary_search(&s).is_ok()
}

/// Class that gives an `<mo>` the spacing it has when it does not stretch.
pub fn operator_class(c: char) -> Class {
    use crate::tex_tables::UNSTRETCHED_SPACED;
    if in_ranges(UNSTRETCHED_SPACED, c) {
        Class::Rel
    } else {
        match char_kind(c) {
            Kind::Op if !matches!(c, '√' | '∛' | '∜') => Class::Op,
            Kind::Open => Class::Open,
            Kind::Close => Class::Close,
            _ => Class::Ord,
        }
    }
}

/// Class of a character in an OMML run.
pub fn run_class(c: char) -> Class {
    match operator_class(c) {
        _ if in_ranges(crate::tex_tables::RUN_SPACED, c) => Class::Rel,
        c => c,
    }
}

/// Whether fences around nothing but this `<mo>` stretch.
pub fn is_fenced_alone(c: char) -> bool {
    in_ranges(crate::tex_tables::ALONE_FENCED, c)
}

pub fn unstretched_form(c: char) -> crate::tex_tables::Form {
    use crate::tex_tables::Form;
    match operator_class(c) {
        Class::Rel => Form::Spaced,
        _ => Form::Tight,
    }
}
