//! Expression tree to Typst math.

use crate::ast::{Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::symbols;

pub fn write(display: bool, exps: &[Exp]) -> String {
    Writer { display }.list(exps)
}

#[derive(Clone, Copy)]
struct Writer {
    display: bool,
}

/// `\(`, `\,` and the like need no space around them.
fn is_escape(s: &str) -> bool {
    s.len() == 2 && s.starts_with('\\')
}

fn starts_with_escape(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('\'')
        || b.len() >= 2 && b[0] == b'\\' && (b[1].is_ascii_punctuation() || b[1] == b'\n')
}

fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn symbol(s: &str) -> String {
    if let Some(p) = crate::prime_marks(s) {
        return p;
    }
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return match c {
            '(' | ')' | '[' | ']' | ',' | ';' | '/' | '|' | '#' | '$' | '_' | '^' | '"' | '\\' => {
                format!("\\{c}")
            }
            '−' => "-".into(),
            '\u{205f}' => "space.med".into(),
            _ => symbols::typst_name(c).map_or_else(|| c.to_string(), str::to_string),
        };
    }
    s.to_string()
}

fn text(style: Style, s: &str) -> String {
    wrap(style, string(s))
}

fn wrap(style: Style, s: String) -> String {
    let names: &[&str] = match style {
        Style::Normal => &["upright"],
        Style::Bold => &["bold"],
        Style::BoldRoman => &["upright", "bold"],
        Style::Italic => &["italic"],
        Style::BoldItalic => &["bold", "italic"],
        Style::Mono => &["mono"],
        Style::Sans => &["sans"],
        Style::SansBold => &["bold", "sans"],
        Style::SansItalic => &["italic", "sans"],
        Style::SansBoldItalic => &["bold", "italic", "sans"],
        Style::DoubleStruck => &["bb"],
        Style::Script => &["cal"],
        Style::BoldScript => &["bold", "cal"],
        Style::Fraktur => &["frak"],
        Style::BoldFraktur => &["bold", "frak"],
    };
    names.iter().rev().fold(s, |s, n| format!("{n}({s})"))
}

fn function(s: &str) -> String {
    match s {
        "arccos" | "arcsin" | "arctan" | "arg" | "cos" | "cosh" | "cot" | "coth" | "csc"
        | "deg" | "det" | "dim" | "exp" | "gcd" | "hom" | "inf" | "ker" | "lg" | "lim"
        | "liminf" | "limsup" | "ln" | "log" | "max" | "min" | "mod" | "Pr" | "sec" | "sin"
        | "sinh" | "sup" | "tan" | "tanh" | "and" => s.to_string(),
        _ => string(s),
    }
}

fn accent(c: &str) -> Option<&'static str> {
    Some(match c {
        "\u{300}" => "grave",
        "\u{301}" => "acute",
        "\u{302}" => "hat",
        "\u{303}" => "tilde",
        "\u{304}" | "¯" | "‾" => "macron",
        "\u{305}" => "overline",
        "\u{306}" => "breve",
        "\u{307}" => "dot",
        "\u{308}" => "dot.double",
        "\u{309}" | "\u{20d1}" => "harpoon",
        "\u{30a}" => "circle",
        "\u{30c}" => "caron",
        "\u{20d0}" => "harpoon.lt",
        "\u{20d6}" => "arrow.l",
        "\u{20d7}" => "arrow",
        "\u{20e1}" => "arrow.l.r",
        _ => return None,
    })
}

fn is_prime(e: &Exp) -> bool {
    matches!(e, Exp::Sym(_, s) if crate::prime_marks(s).is_some())
}

/// Delimiters that Typst grows with their contents inside `lr`.
fn scales(s: &str) -> bool {
    matches!(s, "(" | ")" | "[" | "]" | "{" | "}" | "|" | "‖")
}

/// Unpaired delimiter.
fn delimiter(s: &str) -> String {
    match s {
        "(" | ")" | "[" | "]" | "|" => format!("\\{s}"),
        _ => s.to_string(),
    }
}

fn middle_name(c: char) -> Option<&'static str> {
    Some(match c {
        '|' => "bar.v",
        '(' => "paren.l",
        ')' => "paren.r",
        '[' => "bracket.l",
        ']' => "bracket.r",
        '{' => "brace.l",
        '}' => "brace.r",
        _ => return symbols::typst_name(c),
    })
}

impl Writer {
    fn list(&self, l: &[Exp]) -> String {
        let mut out = String::new();
        let mut prev = String::new();
        for (i, e) in l.iter().enumerate() {
            let s = self.exp(e);
            let tight = (is_escape(&prev) || prev.ends_with("\\|")) && !s.is_empty()
                || starts_with_escape(&s) && !prev.is_empty();
            if i > 0 && !tight {
                out.push(' ');
            }
            out.push_str(&s);
            prev = s;
        }
        out
    }

    /// Argument of `^` or `_`.
    fn script(&self, mark: char, e: &Exp, out: &mut String) {
        let s = self.exp(e);
        out.push(mark);
        if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '.') {
            out.push_str(&s);
        } else {
            out.push('(');
            out.push_str(&s);
            out.push(')');
        }
    }

    fn base(&self, e: &Exp) -> String {
        match e {
            Exp::Group(l) if l.is_empty() => "zws".into(),
            Exp::Ident(s) if s.is_empty() => "\"\"".into(),
            _ => self.exp(e),
        }
    }

    fn scripts(&self, b: &Exp, sub: Option<&Exp>, sup: Option<&Exp>) -> String {
        let mut out = self.base(b);
        let mut sup = sup;
        if let Some(p) = sup.filter(|e| is_prime(e)) {
            out.push_str(&self.exp(p));
            sup = None;
        }
        if let Some(e) = sub {
            self.script('_', e, &mut out);
        }
        if let Some(e) = sup {
            self.script('^', e, &mut out);
        }
        out
    }

    fn limits(&self, b: &Exp, under: Option<&Exp>, over: Option<&Exp>) -> String {
        // Braces take their label as second argument.
        if let (
            Exp::Limits {
                base: inner,
                under: u,
                over: o,
                ..
            },
            true,
        ) = (b, under.is_some() != over.is_some())
        {
            let mark = |e: &Option<Box<Exp>>| match e.as_deref() {
                Some(Exp::Sym(_, s)) => s.clone(),
                _ => String::new(),
            };
            let name = match (under, mark(u).as_str(), mark(o).as_str()) {
                (Some(_), "⏟", _) => Some("underbrace"),
                (None, _, "⏞") => Some("overbrace"),
                (None, _, "⎴") => Some("overbracket"),
                _ => None,
            };
            if let (Some(n), Some(label)) = (name, under.or(over)) {
                return format!("{n}({}, {})", self.exp(inner), self.exp(label));
            }
        }
        let single = !matches!(b, Exp::Group(_));
        match (under, over) {
            (None, Some(Exp::Sym(class, s))) => match (class, s.as_str()) {
                (Class::Over, "¯") => return format!("overline({})", self.exp(b)),
                (_, "⏞") => return format!("overbrace({})", self.exp(b)),
                (_, "⎴") => return format!("overbracket({})", self.exp(b)),
                (Class::Accent, _) => {
                    return match accent(s).filter(|_| single) {
                        Some(n) => format!("{n}({})", self.exp(b)),
                        None => format!("accent({}, {s})", self.exp(b)),
                    }
                }
                _ => {}
            },
            (Some(Exp::Sym(class, s)), None) => match (class, s.as_str()) {
                (Class::Under, "_" | "\u{331}") => return format!("underline({})", self.exp(b)),
                (_, "⏟") => return format!("underbrace({})", self.exp(b)),
                _ => {}
            },
            _ => {}
        }
        let mut out = self.base(b);
        if let Some(e) = under {
            self.script('_', e, &mut out);
        }
        if let Some(e) = over {
            self.script('^', e, &mut out);
        }
        out
    }

    fn rows(&self, rows: &[Vec<Vec<Exp>>], cell: &str, row: &str, none: &str) -> String {
        let mut out = String::new();
        for (i, r) in rows.iter().enumerate() {
            if i > 0 {
                out.push_str(row);
            }
            if let ([c, rest @ ..], false) = (r.as_slice(), none.is_empty()) {
                // Typst has no empty first cell; `vec` is a single row.
                let first = i == 0 || !cell.is_empty();
                if c.is_empty() && first {
                    out.push_str(none);
                    for c in rest {
                        out.push_str(cell);
                        out.push_str(&self.list(c));
                    }
                    continue;
                }
            }
            for (j, c) in r.iter().enumerate() {
                if j > 0 {
                    out.push_str(cell);
                }
                out.push_str(&self.list(c));
            }
        }
        out
    }

    fn fenced_array(
        &self,
        open: &str,
        close: &str,
        aligns: &[Align],
        r: &[Vec<Vec<Exp>>],
    ) -> Option<String> {
        if close.is_empty() && !open.is_empty() && aligns == [Align::Left, Align::Left] {
            let delim = string(open);
            return Some(format!(
                "cases(delim: {delim}, {})",
                self.rows(r, " & ", ", ", "")
            ));
        }
        let delim = match (open, close) {
            ("(", ")") => "(",
            ("[", "]") => "[",
            ("{", "}") => "{",
            ("|", "|") => "|",
            ("∣", "∣") | ("∥", "∥") => "||",
            _ => return None,
        };
        if delim == "(" && r.iter().all(|r| r.len() == 1) {
            return Some(format!("vec({})", self.rows(r, "", ", ", "#none")));
        }
        Some(format!(
            "mat(delim: \"{delim}\", {})",
            self.rows(r, ", ", "; ", "#none")
        ))
    }

    fn fenced(&self, open: &str, close: &str, body: &[Fence]) -> String {
        match body {
            [Fence::Exp(Exp::Array(aligns, r))] => {
                if let Some(s) = self.fenced_array(open, close, aligns, r) {
                    return s;
                }
            }
            [Fence::Exp(Exp::Frac(FracKind::NoBar, a, b))] if open == "(" && close == ")" => {
                return format!("binom({}, {})", self.exp(a), self.exp(b));
            }
            _ => {}
        }
        let mut inner = String::new();
        for (i, f) in body.iter().enumerate() {
            if i > 0 {
                inner.push(' ');
            }
            match f {
                Fence::Exp(e) => inner.push_str(&self.exp(e)),
                Fence::Middle(s) => {
                    let s = match s.as_str() {
                        "" => String::new(),
                        _ => s
                            .chars()
                            .next()
                            .and_then(middle_name)
                            .map_or_else(|| symbol(s), str::to_string),
                    };
                    inner.push_str(&format!("mid({s})"));
                }
            }
        }
        if !scales(open) || !scales(close) {
            return format!("{}{inner}{}", delimiter(open), delimiter(close));
        }
        let pair = matches!((open, close), ("(", ")") | ("[", "]") | ("{", "}"));
        let nested = body
            .iter()
            .any(|f| matches!(f, Fence::Middle(s) if s == open || s == close));
        if pair && !nested {
            return format!("{open}{inner}{close}");
        }
        let name = |s| if s == "‖" { "bar.v.double" } else { s };
        let gap = |s| if s == "‖" { " " } else { "" };
        format!(
            "lr({}{}{inner}{}{})",
            name(open),
            gap(open),
            gap(close),
            name(close)
        )
    }

    fn exp(&self, e: &Exp) -> String {
        match e {
            Exp::Num(s) => s.clone(),
            Exp::Ident(s) if s.chars().nth(1).is_some() => string(s),
            Exp::Ident(s) => symbol(s),
            Exp::Func(s) => function(s),
            Exp::Sym(_, s) => symbol(s),
            Exp::Space(w) => crate::space::typst(*w),
            Exp::Text(style, s) => text(*style, s),
            Exp::Styled(style, l) => wrap(*style, self.list(l)),
            Exp::Group(l) => self.list(l),
            Exp::Fenced { open, close, body } => self.fenced(open, close, body),
            Exp::Frac(_, a, b) => {
                let group = |e: &Exp| matches!(e, Exp::Group(_));
                if group(a) || group(b) {
                    format!("frac({}, {})", self.exp(a), self.exp(b))
                } else {
                    format!("{} / {}", self.exp(a), self.exp(b))
                }
            }
            Exp::Sqrt(a) => format!("sqrt({})", self.exp(a)),
            Exp::Root(i, a) => format!("root({}, {})", self.exp(i), self.exp(a)),
            Exp::Scripts { base, sub, sup } => self.scripts(base, sub.as_deref(), sup.as_deref()),
            Exp::Limits {
                movable: true,
                base,
                under,
                over,
            } if !self.display => self.scripts(base, under.as_deref(), over.as_deref()),
            Exp::Limits {
                base, under, over, ..
            } => self.limits(base, under.as_deref(), over.as_deref()),
            Exp::Phantom(a) => format!("#hide[{}]", self.exp(a)),
            Exp::Boxed(a) => format!("#box(stroke: black, inset: 3pt, [$ {} $])", self.exp(a)),
            Exp::Cancel(k, a) => {
                let option = match k {
                    Strike::Forward => "",
                    Strike::Back => ", inverted: #true",
                    Strike::Cross => ", cross: #true",
                };
                format!("cancel({}{option})", self.exp(a))
            }
            Exp::Scaled(size, a) => {
                let p = (size * 100.0).round();
                format!("#scale(x: {p}%, y: {p}%)[{}]", self.exp(a))
            }
            Exp::Array(_, r) => self.rows(r, " & ", "\\\n", ""),
        }
    }
}
