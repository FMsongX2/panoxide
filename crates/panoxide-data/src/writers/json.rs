//! JSON with exact numbers and the layout of pandoc's notebooks: one space of
//! indentation, and numbers in scientific notation when they get long.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// Digits of the coefficient without leading zeros, sign, and exponent.
    Number(bool, String, i64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl From<&str> for Json {
    fn from(s: &str) -> Json {
        Json::String(s.to_string())
    }
}

impl From<i64> for Json {
    fn from(n: i64) -> Json {
        Json::Number(n < 0, n.unsigned_abs().to_string(), 0)
    }
}

impl Json {
    /// An object with its keys in the usual order: those of notebooks first,
    /// then the others by name. The first value of a key counts.
    pub fn object(fields: impl IntoIterator<Item = (String, Json)>) -> Json {
        const FIRST: [&str; 12] = [
            "cells",
            "nbformat",
            "nbformat_minor",
            "cell_type",
            "output_type",
            "execution_count",
            "metadata",
            "outputs",
            "source",
            "data",
            "name",
            "text",
        ];
        let rank = |key: &str| FIRST.iter().position(|k| *k == key).unwrap_or(FIRST.len());
        let mut fields: Vec<_> = fields.into_iter().collect();
        fields.sort_by(|(a, _), (b, _)| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
        fields.dedup_by(|b, a| a.0 == b.0);
        Json::Object(fields)
    }

    pub fn parse(s: &str) -> Option<Json> {
        let mut p = Parser { s, at: 0 };
        let v = p.value(0)?;
        p.space();
        (p.at == s.len()).then_some(v)
    }

    pub fn print(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let line = |out: &mut String, depth: usize| {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', depth));
        };
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => _ = write!(out, "{b}"),
            Json::Number(negative, digits, exponent) => {
                if *negative && digits != "0" {
                    out.push('-');
                }
                write_number(out, digits, *exponent);
            }
            Json::String(s) => write_string(out, s),
            Json::Array(v) if v.is_empty() => out.push_str("[]"),
            Json::Array(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    line(out, depth + 1);
                    x.write(out, depth + 1);
                }
                line(out, depth);
                out.push(']');
            }
            Json::Object(v) if v.is_empty() => out.push_str("{}"),
            Json::Object(v) => {
                out.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    line(out, depth + 1);
                    write_string(out, k);
                    out.push_str(": ");
                    x.write(out, depth + 1);
                }
                line(out, depth);
                out.push('}');
            }
        }
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => _ = write!(out, "\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_number(out: &mut String, digits: &str, exponent: i64) {
    let value = digits.trim_end_matches('0');
    // The number is 0.VALUE times ten to the power of `point`.
    let point = digits.len() as i64 + exponent;
    if exponent >= 0 {
        if value.is_empty() {
            out.push('0');
            return;
        }
        if point <= 19 || (value == "1" && point == 20) {
            out.push_str(value);
            out.extend(std::iter::repeat_n('0', point as usize - value.len()));
            return;
        }
    }
    if value.is_empty() {
        out.push_str("0.0");
    } else if (0..=7).contains(&point) {
        let whole = value.len().min(point as usize);
        out.push_str(if whole == 0 { "0" } else { &value[..whole] });
        out.extend(std::iter::repeat_n('0', point as usize - whole));
        out.push('.');
        out.push_str(if whole == value.len() { "0" } else { &value[whole..] });
    } else {
        let fraction = if value.len() == 1 { "0" } else { &value[1..] };
        let _ = write!(out, "{}.{fraction}e{}", &value[..1], point - 1);
    }
}

struct Parser<'a> {
    s: &'a str,
    at: usize,
}

/// Deeper nesting is refused rather than overflowing the stack.
const MAX_DEPTH: usize = 512;

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        let found = self.peek() == Some(b);
        self.at += usize::from(found);
        found
    }

    /// Skips space, then expects `b`.
    fn token(&mut self, b: u8) -> bool {
        self.space();
        self.eat(b)
    }

    fn word(&mut self, w: &str, v: Json) -> Option<Json> {
        self.s[self.at..].starts_with(w).then(|| {
            self.at += w.len();
            v
        })
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match self.peek()? {
            b'n' => self.word("null", Json::Null),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'"' => self.string().map(Json::String),
            b'[' => {
                self.at += 1;
                let mut v = Vec::new();
                if self.token(b']') {
                    return Some(Json::Array(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    if self.token(b']') {
                        return Some(Json::Array(v));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'{' => {
                self.at += 1;
                let mut v = Vec::new();
                if self.token(b'}') {
                    return Some(Json::Object(v));
                }
                loop {
                    self.space();
                    let key = self.string()?;
                    if !self.token(b':') {
                        return None;
                    }
                    v.push((key, self.value(depth + 1)?));
                    if self.token(b'}') {
                        return Some(Json::object(v));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            _ => self.number(),
        }
    }

    fn digits(&mut self) -> &str {
        let from = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        &self.s[from..self.at]
    }

    fn number(&mut self) -> Option<Json> {
        let negative = self.eat(b'-');
        let mut digits = self.digits().to_string();
        if digits.is_empty() || (digits.len() > 1 && digits.starts_with('0')) {
            return None;
        }
        let mut exponent = 0;
        if self.eat(b'.') {
            let fraction = self.digits();
            if fraction.is_empty() {
                return None;
            }
            exponent = -(fraction.len() as i64);
            digits.push_str(fraction);
        }
        if self.eat(b'e') || self.eat(b'E') {
            let minus = self.eat(b'-');
            if !minus {
                self.eat(b'+');
            }
            let n: i64 = self.digits().parse().ok()?;
            exponent = exponent.checked_add(if minus { -n } else { n })?;
        }
        let digits = digits.trim_start_matches('0');
        Some(Json::Number(negative, if digits.is_empty() { "0" } else { digits }.to_string(), exponent))
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        loop {
            let c = self.s[self.at..].chars().next()?;
            self.at += c.len_utf8();
            match c {
                '"' => return Some(out),
                '\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    out.push(match e {
                        b'"' | b'\\' | b'/' => e as char,
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.escape()?,
                        _ => return None,
                    });
                }
                c if c < ' ' => return None,
                c => out.push(c),
            }
        }
    }

    fn hex(&mut self) -> Option<u32> {
        let h = self.s.get(self.at..self.at + 4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        self.at += 4;
        u32::from_str_radix(h, 16).ok()
    }

    fn escape(&mut self) -> Option<char> {
        let first = self.hex()?;
        if !(0xd800..0xdc00).contains(&first) {
            return char::from_u32(first);
        }
        if !self.word("\\u", Json::Null).is_some() {
            return None;
        }
        let second = self.hex().filter(|n| (0xdc00..0xe000).contains(n))?;
        char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00))
    }
}

#[cfg(test)]
mod tests {
    use super::Json;

    #[test]
    fn numbers() {
        for (s, printed) in [
            ("1.50", "1.5"),
            ("1e3", "1000"),
            ("100.0", "100.0"),
            ("0.05", "5.0e-2"),
            ("0.1", "0.1"),
            ("1234567.5", "1234567.5"),
            ("12345678.5", "1.23456785e7"),
            ("10000000.0", "1.0e7"),
            ("1e19", "10000000000000000000"),
            ("-11e18", "-1.1e19"),
            ("9223372036854775809", "9223372036854775809"),
            ("-0.0", "0.0"),
            ("0e5", "0"),
        ] {
            assert_eq!(Json::parse(s).unwrap().print(), printed, "{s}");
        }
        for bad in ["", "00", ".5", "5.", "+5", "[1,]", "\"a", "nul", "\"\t\"", "1 2", "\"\\ud800\""] {
            assert_eq!(Json::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn layout() {
        let v = Json::parse(r#"{"b":[1,{}],"a":[], "a":2,"text":"\ud83d\ude00\u0007\/"}"#).unwrap();
        assert_eq!(v.print(), "{\n \"text\": \"😀\\u0007/\",\n \"a\": [],\n \"b\": [\n  1,\n  {}\n ]\n}");
    }
}
