//! Numbers, units and angles of the siunitx package.

use crate::inline::{str, Inlines};
use crate::parser::{P, R};
use crate::token::{untokenize, Kind, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};

const NBSP: &str = "\u{a0}";

/// Unit and prefix macros, sorted by name.
#[rustfmt::skip]
const UNITS: &[(&str, &str)] = &[
    ("A", "A"), ("F", "F"), ("G", "̏"), ("GHz", "GHz"), ("GPa", "GPa"), ("GW", "GW"), ("GeV", "GeV"),
    ("H", "̋"), ("Hz", "Hz"), ("J", "J"), ("K", "K"), ("L", "L"), ("MHz", "MHz"), ("MN", "MN"),
    ("MPa", "MPa"), ("MW", "MW"), ("MeV", "MeV"), ("Mohm", "MΩ"), ("N", "N"), ("Pa", "Pa"), ("THz", "THz"),
    ("TeV", "TeV"), ("V", "V"), ("W", "W"), ("ampere", "A"), ("amu", "u"), ("angstrom", "Å"),
    ("arcminute", "′"), ("arcsecond", "″"), ("as", "as"), ("astronomicalunit", "au"),
    ("atomicmassunit", "u"), ("bar", "bar"), ("barn", "b"), ("becquerel", "Bq"), ("bel", "B"),
    ("candela", "cd"), ("celsius", "°C"), ("cm", "cm"), ("coulomb", "C"), ("dB", "dB"), ("dalton", "Da"),
    ("day", "d"), ("decibel", "db"), ("degree", "°"), ("degreeCelsius", "°C"), ("dm", "dm"), ("eV", "eV"),
    ("electronvolt", "eV"), ("euro", "€"), ("fF", "fF"), ("farad", "F"), ("fg", "fg"), ("fmol", "fmol"),
    ("fs", "fs"), ("g", "g"), ("gram", "g"), ("gray", "Gy"), ("hL", "hL"), ("hectare", "ha"),
    ("henry", "H"), ("hertz", "Hz"), ("hl", "hl"), ("hour", "h"), ("joule", "J"), ("kA", "kA"),
    ("kHz", "kHz"), ("kJ", "kJ"), ("kN", "kN"), ("kPa", "kPa"), ("kV", "kV"), ("kW", "kW"), ("kWh", "kWh"),
    ("katal", "kat"), ("keV", "keV"), ("kelvin", "K"), ("kg", "kg"), ("kilogram", "kg"), ("km", "km"),
    ("kmol", "kmol"), ("knot", "kn"), ("kohm", "kΩ"), ("l", "l"), ("liter", "L"), ("litre", "l"),
    ("lumen", "lm"), ("lux", "lx"), ("m", "m"), ("mA", "mA"), ("mHz", "mHz"), ("mJ", "mJ"), ("mL", "mL"),
    ("mN", "mN"), ("mV", "mV"), ("mW", "mW"), ("meV", "meV"), ("meter", "m"), ("metre", "m"), ("mg", "mg"),
    ("minute", "min"), ("ml", "ml"), ("mm", "mm"), ("mmHg", "mmHg"), ("mmol", "mmol"), ("mohm", "mΩ"),
    ("mol", "mol"), ("mole", "mol"), ("ms", "ms"), ("nA", "nA"), ("nV", "nV"), ("nauticalmile", "M"),
    ("neper", "Np"), ("newton", "N"), ("ng", "ng"), ("nm", "nm"), ("nmol", "nmol"), ("ns", "ns"),
    ("ohm", "Ω"), ("pA", "pA"), ("pF", "pF"), ("pV", "pV"), ("pascal", "Pa"), ("percent", "%"),
    ("pg", "pg"), ("pm", "pm"), ("pmol", "pmol"), ("ps", "ps"), ("radian", "rad"), ("s", "s"),
    ("second", "s"), ("siemens", "S"), ("sievert", "Sv"), ("steradian", "sr"), ("tesla", "T"),
    ("tonne", "t"), ("uA", "μA"), ("uJ", "μJ"), ("uL", "μL"), ("uV", "μV"), ("uW", "μW"), ("ug", "μg"),
    ("ul", "μl"), ("um", "μm"), ("umol", "μmol"), ("us", "μs"), ("volt", "V"), ("watt", "W"),
    ("weber", "Wb"),
];

#[rustfmt::skip]
const PREFIXES: &[(&str, &str)] = &[
    ("atto", "a"), ("centi", "c"), ("deca", "d"), ("deci", "d"), ("deka", "d"), ("exa", "E"),
    ("femto", "f"), ("giga", "G"), ("hecto", "h"), ("kilo", "k"), ("mega", "M"), ("micro", "μ"),
    ("milli", "m"), ("nano", "n"), ("peta", "P"), ("pico", "p"), ("tera", "T"), ("yocto", "y"),
    ("yotta", "Y"), ("zepto", "z"), ("zetta", "Z"),
];

fn lookup(table: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    table.binary_search_by_key(&name, |u| u.0).ok().map(|i| table[i].1)
}

impl P<'_> {
    pub fn siunitx(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        let opts = self.bracketed()?.map(|t| untokenize(&t)).unwrap_or_default();
        let symbol = matches!(name, "si" | "unit" | "qtylist" | "SIlist")
            && opts.split(',').any(|o| o.split('=').map(str::trim).eq(["per-mode", "symbol"]));
        match name {
            "num" => {
                let v = number(&self.braced_text()?);
                append_inlines(out, v);
            }
            "ang" => {
                let t = self.braced_text()?;
                let a = angle(&t);
                if !a.is_empty() {
                    push_inline(out, str(a));
                }
            }
            "si" | "unit" => {
                self.skip_ws()?;
                let toks = self.tok_arg()?;
                let v = self.units(&toks, symbol)?;
                append_inlines(out, v);
            }
            "SI" | "qty" => {
                let num = self.braced_text()?;
                let pre = self.inline_opt()?;
                let unit = self.unit_arg(symbol)?;
                if let Some(p) = pre {
                    append_inlines(out, p);
                    push_inline(out, str(NBSP));
                }
                append_inlines(out, quantity(&num, &unit));
            }
            "SIrange" | "qtyrange" => {
                let (a, b) = (self.braced_text()?, self.braced_text()?);
                let unit = self.unit_arg(symbol)?;
                append_inlines(out, quantity(&a, &unit));
                push_inline(out, str("\u{2013}"));
                append_inlines(out, quantity(&b, &unit));
            }
            "numrange" => {
                let (a, b) = (self.braced_text()?, self.braced_text()?);
                append_inlines(out, number(&a));
                push_inline(out, str("\u{2013}"));
                append_inlines(out, number(&b));
            }
            "numlist" => {
                let items = self.braced_text()?;
                append_inlines(out, enumeration(&items, number));
            }
            _ => {
                let items = self.braced_text()?;
                let unit = self.unit_arg(symbol)?;
                let item = |s: &str| {
                    let mut v = number(s);
                    push_inline(&mut v, str(NBSP));
                    append_inlines(&mut v, unit.clone());
                    v
                };
                append_inlines(out, enumeration(&items, item));
            }
        }
        Ok(())
    }

    fn unit_arg(&mut self, symbol: bool) -> R<Inlines> {
        self.skip_ws()?;
        let toks = self.tok_arg()?;
        self.units(&toks, symbol)
    }

    fn units(&mut self, toks: &[Tok], symbol: bool) -> R<Inlines> {
        let toks = split_powers(toks);
        let mut u = Units { toks: &toks, i: 0, symbol };
        let mut parts: Vec<Inlines> = Vec::new();
        let mut join = false;
        while u.peek().is_some() {
            if u.separator() {
                continue;
            }
            if u.peek().is_some_and(|t| t.is_sym('/')) && !parts.is_empty() {
                u.i += 1;
                push_inline(parts.last_mut().unwrap(), str("/"));
                join = true;
                continue;
            }
            let part = match u.item() {
                Some(p) => p,
                None if u.peek().is_some_and(|t| t.is_sym('\'') || t.is_sym('`')) => {
                    u.i += 1;
                    vec![str(u.toks[u.i - 1].text())]
                }
                None => {
                    // Not a unit: an ordinary inline.
                    let rest = u.generic();
                    u.per(self.inlines_of(rest)?)
                }
            };
            if join {
                append_inlines(parts.last_mut().unwrap(), part);
                join = false;
            } else {
                parts.push(part);
            }
        }
        let mut out = Vec::new();
        for (i, p) in parts.into_iter().enumerate() {
            if i > 0 {
                push_inline(&mut out, str(NBSP));
            }
            append_inlines(&mut out, p);
        }
        Ok(out)
    }

    /// Parses a token list as inlines.
    pub fn inlines_of(&mut self, toks: Vec<Tok>) -> R<Inlines> {
        let mut all = vec![crate::macros::sym('{')];
        all.extend(toks);
        all.push(crate::macros::sym('}'));
        self.push_all(all.into_iter());
        self.inline_arg()
    }
}

struct Units<'a> {
    toks: &'a [Tok],
    i: usize,
    symbol: bool,
}

impl<'a> Units<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.i)
    }

    /// Skips blanks, `.` and `~`.
    fn separator(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(|t| t.is_blank() || t.is_sym('.') || t.is_sym('~')) {
            self.i += 1;
        }
        self.i > start
    }

    fn skip_blanks(&mut self) {
        while self.peek().is_some_and(Tok::is_blank) {
            self.i += 1;
        }
    }

    /// A power argument: `{...}` or one character.
    fn arg(&mut self) -> String {
        self.skip_blanks();
        let Some(t) = self.peek() else { return String::new() };
        if !t.is_sym('{') {
            self.i += 1;
            return match t.kind {
                Kind::Word => t.first_char().to_string(),
                Kind::Ctrl => String::new(),
                _ => t.text().to_string(),
            };
        }
        self.group().iter().filter(|t| t.kind != Kind::Ctrl).map(|t| t.text()).collect()
    }

    fn group(&mut self) -> &'a [Tok] {
        let start = self.i + 1;
        let mut depth = 0;
        while let Some(t) = self.peek() {
            self.i += 1;
            if t.is_sym('{') {
                depth += 1;
            } else if t.is_sym('}') {
                depth -= 1;
                if depth == 0 {
                    return &self.toks[start..self.i - 1];
                }
            }
        }
        &self.toks[start.min(self.i)..self.i]
    }

    /// A unit with prefix and powers and the `\per` units that follow it.
    fn item(&mut self) -> Option<Inlines> {
        let v = self.powered()?;
        Some(self.per(v))
    }

    /// `v` with the `\per` units that follow it.
    fn per(&mut self, mut v: Inlines) -> Inlines {
        loop {
            let mark = self.i;
            self.separator();
            if !self.peek().is_some_and(|t| t.is_ctrl("per")) {
                self.i = mark;
                return v;
            }
            self.i += 1;
            self.skip_blanks();
            let mut d = match self.item() {
                Some(d) => d,
                // Nothing is left of an unknown command.
                None if self.peek().is_some_and(|t| t.kind == Kind::Ctrl) => {
                    self.generic();
                    Vec::new()
                }
                None => {
                    self.i = mark;
                    return v;
                }
            };
            if self.symbol {
                push_inline(&mut v, str("/"));
            } else {
                push_inline(&mut v, str(NBSP));
                match d.last_mut() {
                    Some(Inline::Superscript(p)) => match p.first_mut() {
                        Some(Inline::Str(s)) => s.insert(0, '\u{2212}'),
                        _ => p.insert(0, str("\u{2212}")),
                    },
                    _ => d.push(sup("\u{2212}1".into())),
                }
            }
            append_inlines(&mut v, d);
        }
    }

    fn powered(&mut self) -> Option<Inlines> {
        let start = self.i;
        let t = self.peek()?;
        let pre = match t.kind {
            Kind::Ctrl => match t.name() {
                "square" => Some("2".to_string()),
                "cubic" => Some("3".to_string()),
                "raisetothe" => {
                    self.i += 1;
                    let p = minus(&self.arg());
                    self.i -= 1;
                    Some(p)
                }
                _ => None,
            },
            _ => None,
        };
        if pre.is_some() {
            self.i += 1;
            self.skip_blanks();
        }
        let Some(base) = self.base() else {
            self.i = start;
            return None;
        };
        let mut v = base;
        if let Some(p) = pre {
            v.push(sup(p));
            return Some(v);
        }
        loop {
            let mark = self.i;
            self.skip_blanks();
            let Some(t) = self.peek() else { break };
            if t.is_sym('^') || t.is_sym('_') {
                self.i += 1;
                let a = self.arg();
                v.push(if t.is_sym('^') {
                    let a = minus(&a);
                    if a.is_empty() {
                        Inline::Superscript(vec![])
                    } else {
                        sup(a)
                    }
                } else {
                    Inline::Subscript(if a.is_empty() { vec![] } else { vec![str(a)] })
                });
                continue;
            }
            let p = match t.kind {
                Kind::Ctrl => match t.name() {
                    "squared" => Some("2".to_string()),
                    "cubed" => Some("3".to_string()),
                    "tothe" => {
                        self.i += 1;
                        let a = minus(&self.arg());
                        self.i -= 1;
                        Some(a)
                    }
                    _ => None,
                },
                _ => None,
            };
            match p {
                Some(p) => {
                    self.i += 1;
                    v.push(sup(p));
                }
                None => self.i = mark,
            }
            break;
        }
        Some(v)
    }

    fn base(&mut self) -> Option<Inlines> {
        let t = self.peek()?;
        match t.kind {
            Kind::Word => {
                self.i += 1;
                Some(vec![str(t.text())])
            }
            Kind::Ctrl => {
                if let Some(p) = lookup(PREFIXES, t.name()) {
                    let mark = self.i;
                    self.i += 1;
                    self.skip_blanks();
                    if let Some(mut b) = self.base() {
                        if let Some(Inline::Str(s)) = b.first_mut() {
                            s.insert_str(0, p);
                        }
                        return Some(b);
                    }
                    self.i = mark;
                    return None;
                }
                let u = lookup(UNITS, t.name())?;
                self.i += 1;
                Some(vec![str(u)])
            }
            _ => None,
        }
    }

    /// The next inline as tokens: a command with its arguments, a group or a
    /// single token.
    fn generic(&mut self) -> Vec<Tok> {
        let t = self.peek().unwrap();
        if t.is_sym('{') {
            return self.group().to_vec();
        }
        let start = self.i;
        self.i += 1;
        if t.is_sym('$') {
            while let Some(n) = self.peek() {
                self.i += 1;
                if n.is_sym('$') {
                    break;
                }
            }
        } else if t.kind == Kind::Ctrl {
            while self.peek().is_some_and(|t| t.is_sym('{')) {
                self.group();
            }
        }
        self.toks[start..self.i].to_vec()
    }
}

/// `m^12` raises only the first digit.
fn split_powers(toks: &[Tok]) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::with_capacity(toks.len());
    for t in toks {
        let raised = out.iter().rev().find(|t| !t.is_blank()).is_some_and(|t| t.is_sym('^') || t.is_sym('_'));
        let first = t.text().chars().next().map_or(0, char::len_utf8);
        if raised && t.kind == Kind::Word && first < t.text().len() {
            let (a, b) = t.split_at(first);
            out.push(a);
            out.push(b);
        } else {
            out.push(t.clone());
        }
    }
    out
}

fn sup(s: String) -> Inline {
    Inline::Superscript(vec![str(s)])
}

fn minus(s: &str) -> String {
    s.replace('-', "\u{2212}")
}

fn quantity(num: &str, unit: &Inlines) -> Inlines {
    let mut v = number(num);
    if !unit.is_empty() {
        push_inline(&mut v, str(NBSP));
    }
    append_inlines(&mut v, unit.clone());
    v
}

fn enumeration(items: &str, f: impl Fn(&str) -> Inlines) -> Inlines {
    let parts: Vec<Inlines> = items.split(';').map(str::trim).filter(|s| !s.is_empty()).map(f).collect();
    let mut out = Vec::new();
    let n = parts.len();
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            push_inline(&mut out, str(","));
            push_inline(&mut out, Inline::Space);
            if i + 1 == n {
                push_inline(&mut out, str("&"));
                push_inline(&mut out, Inline::Space);
            }
        }
        append_inlines(&mut out, p);
    }
    out
}

/// Typesets a number; input that is not understood is kept as text.
fn number(s: &str) -> Inlines {
    match parse_number(s) {
        Some(v) => v,
        None => {
            let mut v = Vec::new();
            for i in panoxide_core::builder::text(s) {
                push_inline(&mut v, i);
            }
            v
        }
    }
}

fn parse_number(s: &str) -> Option<Inlines> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    let mut last_decimals = 0;
    while !rest.is_empty() {
        let c = rest.chars().next()?;
        if c.is_ascii_digit() || matches!(c, '.' | ',') {
            let n = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ','))).unwrap_or(rest.len());
            let text = &rest[..n];
            last_decimals = text.split_once('.').map_or(0, |(_, d)| d.len());
            let text = text.replace(',', ".");
            push_inline(&mut out, str(if text.starts_with('.') { format!("0{text}") } else { text }));
            rest = &rest[n..];
        } else if c == '(' {
            let end = rest.find(')')?;
            if out.is_empty() {
                return None;
            }
            push_inline(&mut out, str(format!("{NBSP}\u{b1}{NBSP}{}", uncertainty(&rest[1..end], last_decimals))));
            rest = &rest[end + 1..];
            if rest.starts_with('(') {
                return None;
            }
        } else if let Some(r) = rest.strip_prefix("+-").or_else(|| rest.strip_prefix("\\pm")) {
            push_inline(&mut out, str(format!("{NBSP}\u{b1}{NBSP}")));
            rest = r.trim_start();
        } else if c == '-' {
            if !rest[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.') {
                return None;
            }
            push_inline(&mut out, str("\u{2212}"));
            rest = &rest[1..];
        } else if c == '+' {
            if !rest[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.') {
                return None;
            }
            rest = &rest[1..];
        } else if c == 'e' {
            let r = &rest[1..];
            let (sign, r) = match r.strip_prefix('-') {
                Some(r) => ("\u{2212}", r),
                None => ("", r.strip_prefix('+').unwrap_or(r)),
            };
            let n = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
            if n == 0 {
                return None;
            }
            push_inline(&mut out, str(format!("{NBSP}\u{d7}{NBSP}10")));
            push_inline(&mut out, sup(format!("{sign}{}", &r[..n])));
            rest = &r[n..];
        } else if c == 'x' {
            push_inline(&mut out, str(format!("{NBSP}\u{d7}{NBSP}")));
            rest = rest[1..].trim_start();
        } else if c == 'i' {
            push_inline(&mut out, str("i"));
            rest = &rest[1..];
        } else if c.is_whitespace() {
            rest = rest.trim_start();
            if !(rest.starts_with("+-")
                || rest.starts_with("\\pm")
                || rest.starts_with('x')
                || rest.starts_with(|c: char| c.is_ascii_digit())
                || rest.starts_with('e'))
            {
                return None;
            }
        } else {
            return None;
        }
    }
    Some(out)
}

/// `(4)` after two decimals means 0.04.
fn uncertainty(u: &str, decimals: usize) -> String {
    let n = u.chars().count();
    let text = if n < decimals {
        format!("0.{}{u}", "0".repeat(decimals - n))
    } else {
        let at = u.char_indices().nth(n - decimals).map_or(u.len(), |(i, _)| i);
        format!("{}.{}", &u[..at], &u[at..])
    };
    let t = text.trim_end_matches('0');
    t.strip_suffix('.').unwrap_or(t).to_string()
}

fn angle(s: &str) -> String {
    let mut out = String::new();
    for (part, unit) in s.split(';').zip(["\u{b0}", "\u{2032}", "\u{2033}"]) {
        let part = part.strip_prefix('+').unwrap_or(part);
        if !part.is_empty() {
            out.push_str(part);
            out.push_str(unit);
        }
    }
    out
}
