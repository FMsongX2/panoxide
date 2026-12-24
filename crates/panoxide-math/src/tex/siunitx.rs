//! The number and unit commands of the siunitx package.

use super::parse::{Parser, Res};
use crate::ast::{Class, Exp, Style};
use crate::symbols;

fn text(s: &str) -> Exp {
    Exp::Text(Style::Normal, s.to_string())
}

fn times() -> Exp {
    Exp::Sym(Class::Rel, "\u{a0}×\u{a0}".into())
}

fn sup(base: Exp, sup: Exp) -> Exp {
    Exp::Scripts {
        base: Box::new(base),
        sub: None,
        sup: Some(Box::new(sup)),
    }
}

const GAP: f64 = 4.0 / 18.0;

impl<'a> Parser<'a> {
    pub(super) fn siunitx(&mut self, name: &str) -> Res<Exp> {
        self.skip_ignored();
        if !matches!(name, "si" | "unit") {
            self.bracketed_raw();
            self.skip_ignored();
        }
        match name {
            "num" => self.number_arg(),
            "si" | "unit" => self.unit_arg(),
            "ang" => self.angle(),
            "SI" | "qty" => {
                let n = self.number_arg()?;
                self.skip_ignored();
                let pre = if self.eat("[") {
                    let l = self.list_until(true, false)?;
                    self.expect("]")?;
                    self.skip_ignored();
                    Some(Exp::from_vec(l))
                } else {
                    None
                };
                let u = self.unit_arg()?;
                let mut out = Vec::with_capacity(5);
                if let Some(p) = pre {
                    out.push(p);
                    out.push(Exp::Space(GAP));
                }
                out.extend([n, Exp::Space(GAP), u]);
                Ok(Exp::Group(out))
            }
            "numrange" => {
                let a = self.number_arg()?;
                let b = self.number_arg()?;
                Ok(Exp::Group(vec![a, text("–"), b]))
            }
            "SIrange" | "qtyrange" => {
                let a = self.number_arg()?;
                let b = self.number_arg()?;
                let u = self.unit_arg()?;
                Ok(Exp::Group(vec![
                    a,
                    Exp::Space(GAP),
                    u.clone(),
                    text("–"),
                    b,
                    Exp::Space(GAP),
                    u,
                ]))
            }
            _ => self.number_list(),
        }
    }

    fn raw_arg(&mut self) -> Res<&'a str> {
        self.skip_ignored();
        match self.braced_raw() {
            Some(s) => {
                self.skip_ignored();
                Ok(s)
            }
            None => self.fail(),
        }
    }

    fn number_arg(&mut self) -> Res<Exp> {
        let s = self.raw_arg()?;
        match number(s) {
            Some(e) => Ok(e),
            None => self.fail(),
        }
    }

    fn unit_arg(&mut self) -> Res<Exp> {
        self.skip_ignored();
        if self.peek() != Some('{') {
            return self.arg();
        }
        self.expect("{")?;
        let l = self.list_until(false, true)?;
        self.expect("}")?;
        self.skip_ignored();
        Ok(Exp::from_vec(l))
    }

    fn angle(&mut self) -> Res<Exp> {
        let s = self.raw_arg()?;
        let mut out = Vec::new();
        for (part, mark) in s.split(';').zip(["°", "′", "″"]) {
            match number(part) {
                Some(Exp::Group(l)) if l.is_empty() => {}
                Some(n) => {
                    out.push(n);
                    out.push(text(mark));
                }
                None => return self.fail(),
            }
        }
        Ok(Exp::from_vec(out))
    }

    fn number_list(&mut self) -> Res<Exp> {
        let s = self.raw_arg()?;
        let parts: Vec<&str> = s.split(';').collect();
        let mut out = Vec::with_capacity(parts.len() * 2);
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                out.push(text(if i + 1 == parts.len() { ", & " } else { ", " }));
            }
            match number(part) {
                Some(n) => out.push(n),
                None => return self.fail(),
            }
        }
        Ok(Exp::from_vec(out))
    }

    /// A unit, prefix or power command inside `\si{...}`.
    pub(super) fn unit(&mut self) -> Res<Option<Exp>> {
        let start = self.pos;
        let name = self.raw_command().unwrap_or("");
        let power = match name {
            "square" => Some(Exp::Num("2".into())),
            "cubic" => Some(Exp::Num("3".into())),
            "raisetothe" => Some(self.arg()?),
            _ => None,
        };
        if let Some(p) = power {
            self.skip_ignored();
            if self.peek() == Some('\\') {
                let name = self.raw_command().unwrap_or("");
                if let Some(u) = unit(name) {
                    self.skip_ignored();
                    return Ok(Some(sup(u, p)));
                }
            }
            self.pos = start;
            return Ok(None);
        }
        let Some(u) = unit(name) else {
            self.pos = start;
            return Ok(None);
        };
        self.skip_ignored();
        let after = self.pos;
        let p = match self.raw_command() {
            Some("squared") => Exp::Num("2".into()),
            Some("cubed") => Exp::Num("3".into()),
            Some("tothe") => self.arg()?,
            _ => {
                self.pos = after;
                return Ok(Some(u));
            }
        };
        self.skip_ignored();
        Ok(Some(sup(u, p)))
    }
}

fn unit(name: &str) -> Option<Exp> {
    let it = |s: &str| Exp::Text(Style::Italic, s.to_string());
    Some(match name {
        "bohr" => sup(it("a"), Exp::Num("0".into())),
        "clight" => sup(it("c"), Exp::Num("0".into())),
        "electronmass" => sup(it("m"), it("e")),
        "hartree" => sup(it("E"), it("h")),
        _ => {
            let (s, italic) = symbols::unit(name)?;
            if italic {
                it(s)
            } else {
                text(s)
            }
        }
    })
}

/// `[+-]digits[.digits][(uncertainty)][e[+-]digits]`, products with `x`.
fn number(s: &str) -> Option<Exp> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('x') {
            out.push(times());
            rest = r.trim_start();
            continue;
        }
        if let Some(r) = rest.strip_prefix(',') {
            out.push(Exp::Num(".".into()));
            rest = r.trim_start();
            continue;
        }
        if let Some(r) = rest.strip_prefix('e') {
            let (neg, r) = match r.strip_prefix('-') {
                Some(r) => (true, r),
                None => (false, r.strip_prefix('+').unwrap_or(r)),
            };
            let n = r.bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 {
                return None;
            }
            let exp = format!("{}{}", if neg { "−" } else { "" }, &r[..n]);
            out.push(times());
            out.push(sup(Exp::Num("10".into()), Exp::Num(exp)));
            rest = r[n..].trim_start();
            continue;
        }
        let (neg, r) = match rest.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, rest.strip_prefix('+').unwrap_or(rest)),
        };
        let n = r
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        if n == 0 {
            return None;
        }
        let mut num = format!("{}{}", if neg { "−" } else { "" }, &r[..n]);
        rest = &r[n..];
        if let Some(r) = rest.strip_prefix('(') {
            let k = r.bytes().take_while(u8::is_ascii_digit).count();
            if k == 0 || r.as_bytes().get(k) != Some(&b')') {
                return None;
            }
            let decimals = num.split('.').nth(1).map_or(0, str::len);
            num.push_str("\u{a0}±\u{a0}");
            num.push_str(&uncertainty(&r[..k], decimals));
            rest = &r[k + 1..];
        }
        out.push(Exp::Num(num));
        rest = rest.trim_start();
    }
    Some(Exp::from_vec(out))
}

/// The digits in parentheses count in units of the last decimal place.
fn uncertainty(digits: &str, decimals: usize) -> String {
    if decimals == 0 {
        digits.to_string()
    } else if digits.len() <= decimals {
        format!(".{}{digits}", "0".repeat(decimals - digits.len()))
    } else {
        let (a, b) = digits.split_at(digits.len() - decimals);
        format!("{a}.{b}")
    }
}
