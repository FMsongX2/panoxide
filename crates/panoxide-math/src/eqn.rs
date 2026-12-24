//! Expression tree to eqn.

use std::fmt::Write;

use crate::ast::{Align, Class, Exp, Fence, FracKind, Style};
use crate::symbols;

pub fn write(display: bool, exps: &[Exp]) -> String {
    Writer { display }.list(exps)
}

#[derive(Clone, Copy)]
struct Writer {
    display: bool,
}

fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\[rs]"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn symbol(s: &str) -> String {
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => match c {
            '{' => "\\[lC]".into(),
            '}' => "\\[rC]".into(),
            '−' => "-".into(),
            _ if c.is_ascii() => c.to_string(),
            _ => match symbols::eqn_name(c) {
                Some(n) => n.to_string(),
                None => format!("\\[u{:04X}]", c as u32),
            },
        },
        _ if s.is_ascii() => s.to_string(),
        _ => {
            let codes: Vec<String> = s.chars().map(|c| format!("u{:04X}", c as u32)).collect();
            format!("\\[{}]", codes.join(" "))
        }
    }
}

/// Symbols of several characters are words to eqn and need explicit space.
fn operator(class: Class, s: &str) -> String {
    let text = symbol(s);
    if s.chars().nth(1).is_none() {
        return text;
    }
    match class {
        Class::Bin | Class::Rel => format!("roman{{\" {text} \"}}"),
        Class::Op => format!("roman{{\"{text} \"}}"),
        _ => text,
    }
}

fn style_prefix(style: Style) -> &'static str {
    match style {
        Style::Normal => "roman ",
        Style::Bold => "bold ",
        Style::BoldRoman => "roman {bold ",
        Style::Italic => "italic ",
        Style::BoldItalic => "bold italic ",
        _ => "",
    }
}

fn primes(e: &Exp) -> Option<String> {
    match e {
        Exp::Sym(_, s) => crate::prime_marks(s),
        _ => None,
    }
}

fn delimiter(s: &str) -> &str {
    if s.is_empty() {
        "\"\""
    } else {
        s
    }
}

impl Writer {
    fn list(&self, l: &[Exp]) -> String {
        if matches!(l, [Exp::Group(g)] if g.is_empty()) {
            return String::new();
        }
        let mut out = String::new();
        for (i, e) in l.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            let empty = matches!(e, Exp::Group(g) if g.is_empty());
            match e {
                Exp::Group(_) if l.len() > 1 || empty => out.push_str(&self.braced(e)),
                _ => out.push_str(&self.exp(e)),
            }
        }
        out
    }

    /// An operand: anything with blanks inside needs braces.
    fn braced(&self, e: &Exp) -> String {
        if let Exp::Group(l) = e {
            return self.braced_list(l);
        }
        let s = self.exp(e);
        if s.contains(' ') {
            format!("{{{s}}}")
        } else {
            s
        }
    }

    fn braced_list(&self, l: &[Exp]) -> String {
        match l {
            [] => "{\"\"}".into(),
            [e @ Exp::Group(_)] => format!("{{{}}}", self.braced(e)),
            _ => format!("{{{}}}", self.list(l)),
        }
    }

    fn attached(
        &self,
        base: &Exp,
        low: (&str, Option<&Exp>),
        high: (&str, Option<&Exp>),
    ) -> String {
        let mut out = self.braced(base);
        if let Some(e) = low.1 {
            let _ = write!(out, " {} {}", low.0, self.braced(e));
        }
        if let Some(e) = high.1 {
            match primes(e) {
                Some(p) if high.0 == "sup" => out.push_str(&p),
                _ => {
                    let _ = write!(out, " {} {}", high.0, self.braced(e));
                }
            }
        }
        out
    }

    fn matrix(&self, aligns: &[Align], rows: &[Vec<Vec<Exp>>]) -> String {
        let mut out = String::from("matrix{\n");
        let columns = rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .min(aligns.len());
        for i in 0..columns {
            out.push_str(match aligns.get(i) {
                Some(Align::Left) => "lcol{ ",
                Some(Align::Right) => "rcol{ ",
                _ => "ccol{ ",
            });
            for (j, cell) in rows.iter().filter_map(|r| r.get(i)).enumerate() {
                if j > 0 {
                    out.push_str(" above ");
                }
                match cell.as_slice() {
                    [e] => out.push_str(&self.braced(e)),
                    l => out.push_str(&self.braced_list(l)),
                }
            }
            out.push_str(" }\n");
        }
        out.push('}');
        out
    }

    fn exp(&self, e: &Exp) -> String {
        match e {
            Exp::Num(s) => s.clone(),
            Exp::Ident(s) => symbol(s),
            Exp::Sym(c, s) => operator(*c, s),
            Exp::Func(s) => match s.as_str() {
                "cos" | "cosh" | "exp" | "lim" | "ln" | "log" | "max" | "min" | "sin" | "sinh"
                | "tan" | "tanh" => s.clone(),
                _ => string(s),
            },
            Exp::Space(w) => crate::space::eqn(*w),
            Exp::Text(style, s) => {
                let prefix = match style {
                    Style::Normal | Style::Bold => style_prefix(*style),
                    _ => "",
                };
                prefix.to_string() + &string(s)
            }
            Exp::Styled(style, l) => {
                let close = if *style == Style::BoldRoman { "}" } else { "" };
                format!("{}{}{close}", style_prefix(*style), self.braced_list(l))
            }
            Exp::Group(l) => self.list(l),
            Exp::Fenced { open, close, body } => {
                let inner: Vec<String> = body
                    .iter()
                    .map(|f| match f {
                        Fence::Exp(e @ Exp::Group(_)) => self.braced(e),
                        Fence::Exp(e) => self.exp(e),
                        Fence::Middle(s) => format!("\"{s}\""),
                    })
                    .collect();
                format!(
                    "left {} {} right {}",
                    delimiter(open),
                    inner.join(" "),
                    delimiter(close)
                )
            }
            Exp::Frac(kind, a, b) => {
                let op = if *kind == FracKind::NoBar {
                    "/"
                } else {
                    "over"
                };
                format!("{} {op} {}", self.braced(a), self.braced(b))
            }
            Exp::Sqrt(a) => format!("sqrt {}", self.braced(a)),
            Exp::Root(i, a) => format!("\"\" sup {} sqrt {}", self.braced(i), self.braced(a)),
            Exp::Scripts { base, sub, sup } => {
                self.attached(base, ("sub", sub.as_deref()), ("sup", sup.as_deref()))
            }
            Exp::Limits {
                movable,
                base,
                under,
                over,
            } => {
                let (low, high) = if *movable && !self.display {
                    ("sub", "sup")
                } else {
                    ("from", "to")
                };
                self.attached(base, (low, under.as_deref()), (high, over.as_deref()))
            }
            Exp::Phantom(a) => format!("hphantom {}", self.braced(a)),
            Exp::Boxed(a) | Exp::Cancel(_, a) => match &**a {
                Exp::Group(l) => self.braced_list(l),
                a => self.exp(a),
            },
            Exp::Scaled(_, a) => self.exp(a),
            Exp::Array(aligns, rows) => self.matrix(aligns, rows),
        }
    }
}
