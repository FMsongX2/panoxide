// Ported from aeson 2.2.3.0, modules Data.Aeson.Decoding.ByteString,
// Data.Aeson.Decoding.Conversion and Data.Aeson.Types.FromJSON.
// Copyright (c) 2011, MailRank, Inc. 2014-2021 Aeson project contributors.
// License: BSD-3-Clause, see licenses/aeson.txt.
//! JSON values that keep numbers exact, and typed access with aeson's errors.

use std::collections::BTreeMap;
use std::fmt::Write;

/// Deeper nesting than this is refused.
const MAX_DEPTH: usize = 1000;
/// Integers with more digits than this are refused.
const MAX_EXPONENT: i64 = 100_000;

pub type Object = BTreeMap<String, Json>;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Json>),
    Object(Object),
}

/// `coefficient * 10^exponent`; the coefficient has no leading zeros.
#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    negative: bool,
    coefficient: String,
    exponent: i64,
}

impl Number {
    fn new(negative: bool, digits: &str, exponent: i64) -> Self {
        let digits = digits.trim_start_matches('0');
        Number { negative: negative && !digits.is_empty(), coefficient: digits.into(), exponent }
    }

    /// Digits and exponent without trailing zeros in the digits.
    fn normalized(&self) -> (&str, i64) {
        let digits = self.coefficient.trim_end_matches('0');
        (digits, self.exponent + (self.coefficient.len() - digits.len()) as i64)
    }

    /// Integers in full, other numbers in Haskell's notation.
    pub fn show(&self) -> String {
        let (digits, exponent) = self.normalized();
        if digits.is_empty() || exponent >= 0 {
            self.show_integer(digits, exponent)
        } else {
            self.show_scientific()
        }
    }

    /// As in encoded JSON, where `1.0` is not written as an integer.
    fn encode(&self) -> String {
        if (0..=1024).contains(&self.exponent) {
            self.show_integer(&self.coefficient, self.exponent)
        } else {
            self.show_scientific()
        }
    }

    fn show_integer(&self, digits: &str, exponent: i64) -> String {
        if digits.is_empty() {
            return "0".into();
        }
        let sign = if self.negative { "-" } else { "" };
        format!("{sign}{digits}{}", "0".repeat(exponent as usize))
    }

    /// Like Haskell's `show` for `Scientific`.
    fn show_scientific(&self) -> String {
        let (digits, exponent) = self.normalized();
        if digits.is_empty() {
            return "0.0".into();
        }
        let sign = if self.negative { "-" } else { "" };
        // Number of digits before the decimal point.
        let point = digits.len() as i64 + exponent;
        if point == 0 {
            format!("{sign}0.{digits}")
        } else if (1..=7).contains(&point) {
            let point = point as usize;
            if digits.len() <= point {
                format!("{sign}{digits}{}.0", "0".repeat(point - digits.len()))
            } else {
                format!("{sign}{}.{}", &digits[..point], &digits[point..])
            }
        } else {
            let (first, rest) = digits.split_at(1);
            format!("{sign}{first}.{}e{}", if rest.is_empty() { "0" } else { rest }, point - 1)
        }
    }

    fn to_int(&self) -> Option<i64> {
        let (digits, exponent) = self.normalized();
        if digits.is_empty() {
            return Some(0);
        }
        if !(0..=18).contains(&exponent) {
            return None;
        }
        self.show_integer(digits, exponent).parse().ok()
    }
}

impl Json {
    pub fn kind(&self) -> &'static str {
        match self {
            Json::Null => "Null",
            Json::Bool(_) => "Boolean",
            Json::Number(_) => "Number",
            Json::String(_) => "String",
            Json::Array(_) => "Array",
            Json::Object(_) => "Object",
        }
    }

    /// Compact JSON with sorted keys.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        self.encode_into(&mut out);
        out
    }

    fn encode_into(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Number(n) => out.push_str(&n.encode()),
            Json::String(s) => encode_string(s, out),
            Json::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.encode_into(out);
                }
                out.push(']');
            }
            Json::Object(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    encode_string(k, out);
                    out.push(':');
                    v.encode_into(out);
                }
                out.push('}');
            }
        }
    }
}

fn encode_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parses the value at the start of `src`; also returns whether only blanks follow it.
pub fn parse(src: &str) -> Result<(Json, bool), String> {
    let mut p = Parser { src, pos: 0, depth: 0 };
    let value = p.value()?;
    p.skip_space();
    Ok((value, p.pos == src.len()))
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn expected<T>(&self, what: &str) -> Result<T, String> {
        let rest = &self.src.as_bytes()[self.pos..];
        if rest.is_empty() {
            return Err(format!("Unexpected end-of-input, expecting {what}"));
        }
        Err(format!("Unexpected {}, expecting {what}", show_bytes(&rest[..rest.len().min(30)])))
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_space();
        let rest = &self.src[self.pos..];
        for (word, value) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] {
            if rest.starts_with(word) {
                self.pos += word.len();
                return Ok(value);
            }
        }
        match self.peek() {
            Some(b'"') => {
                self.pos += 1;
                self.string().map(Json::String)
            }
            Some(b'-') => {
                self.pos += 1;
                self.number(true)
            }
            Some(b'0'..=b'9') => self.number(false),
            Some(open @ (b'[' | b'{')) => {
                if self.depth >= MAX_DEPTH {
                    return Err("JSON values nested too deeply".into());
                }
                self.depth += 1;
                self.pos += 1;
                let v = if open == b'[' { self.array() } else { self.object() };
                self.depth -= 1;
                v
            }
            _ => self.expected("JSON value"),
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        let mut items = Vec::new();
        self.skip_space();
        match self.peek() {
            None => return self.expected("JSON value or ]"),
            Some(b']') => {
                self.pos += 1;
                return Ok(Json::Array(items));
            }
            _ => {}
        }
        loop {
            items.push(self.value()?);
            self.skip_space();
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                Some(b',') => self.pos += 1,
                _ => return self.expected(", or ]"),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        let mut fields = Object::new();
        self.skip_space();
        match self.peek() {
            Some(b'}') => {
                self.pos += 1;
                return Ok(Json::Object(fields));
            }
            Some(b'"') => {}
            _ => return self.expected("record key literal or }"),
        }
        loop {
            self.pos += 1;
            let key = self.string()?;
            self.skip_space();
            if self.peek() != Some(b':') {
                return self.expected(":");
            }
            self.pos += 1;
            let value = self.value()?;
            // The first of several equal keys counts.
            fields.entry(key).or_insert(value);
            self.skip_space();
            match self.peek() {
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(fields));
                }
                Some(b',') => {}
                _ => return self.expected(", or }"),
            }
            let comma = self.pos;
            self.pos += 1;
            self.skip_space();
            if self.peek() != Some(b'"') {
                if self.peek().is_some() {
                    self.pos = comma;
                }
                return self.expected("key literal");
            }
        }
    }

    /// The rest of a string literal after its opening quote.
    fn string(&mut self) -> Result<String, String> {
        const INVALID: &str =
            "Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream";
        let bytes = self.src.as_bytes();
        let start = self.pos;
        let mut simple = true;
        loop {
            match bytes.get(self.pos) {
                None => return Err("Unexpected end-of-input while parsing string literal".into()),
                Some(b'"') => break,
                Some(b'\\') => {
                    simple = false;
                    // The escaped character is ASCII or fails to decode below.
                    self.pos += 2;
                }
                Some(b) if *b < 0x20 => {
                    return Err("Unespected control character while parsing string literal".into());
                }
                Some(_) => self.pos += 1,
            }
        }
        let raw = &bytes[start..self.pos];
        self.pos += 1;
        let raw = std::str::from_utf8(raw).map_err(|_| INVALID)?;
        if simple {
            return Ok(raw.into());
        }
        unescape(raw).ok_or_else(|| INVALID.into())
    }

    fn number(&mut self, negative: bool) -> Result<Json, String> {
        let bytes = self.src.as_bytes();
        let end_of_input = || Err("Unexpected end-of-input while parsing number literal".to_string());
        let digits = |mut i: usize| {
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            i
        };
        let start = self.pos;
        let mut i = digits(start);
        if i == start {
            return match bytes.get(i) {
                None => end_of_input(),
                Some(b) => Err(format!("Unexpected {b} while parsing number literal")),
            };
        }
        if bytes[start] == b'0' && i > start + 1 {
            return Err("Number literal with leading zero".into());
        }
        let mut coefficient = self.src[start..i].to_string();
        let mut exponent = 0i64;
        if bytes.get(i) == Some(&b'.') {
            let end = digits(i + 1);
            if end == i + 1 {
                return match bytes.get(end) {
                    None => end_of_input(),
                    Some(b) => Err(format!("Unexpected {b} while parsing number literal")),
                };
            }
            coefficient.push_str(&self.src[i + 1..end]);
            exponent = -((end - i - 1) as i64);
            i = end;
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            let sign = bytes.get(i + 1).copied().filter(|b| matches!(b, b'+' | b'-'));
            let from = i + 1 + sign.is_some() as usize;
            let end = digits(from);
            if end == from {
                return match bytes.get(end) {
                    None => end_of_input(),
                    Some(b) => {
                        Err(format!("Unexpected {} while parsing number literal", crate::csv::haskell_char(*b as char)))
                    }
                };
            }
            let n: i64 = self.src[from..end].parse().unwrap_or(i64::MAX / 4);
            exponent = exponent.saturating_add(if sign == Some(b'-') { -n } else { n });
            i = end;
        }
        self.pos = i;
        if exponent > MAX_EXPONENT {
            return Err("JSON number too large".into());
        }
        Ok(Json::Number(Number::new(negative, &coefficient, exponent)))
    }
}

fn unescape(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    let hex4 = |chars: &mut std::str::Chars| {
        let mut n = 0;
        for _ in 0..4 {
            n = n * 16 + chars.next()?.to_digit(16)?;
        }
        Some(n)
    };
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            c @ ('"' | '\\' | '/') => c,
            'u' => match hex4(&mut chars)? {
                high @ 0xD800..=0xDBFF => {
                    if chars.next()? != '\\' || chars.next()? != 'u' {
                        return None;
                    }
                    let low = hex4(&mut chars).filter(|l| (0xDC00..=0xDFFF).contains(l))?;
                    char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00))?
                }
                n => char::from_u32(n)?,
            },
            _ => return None,
        });
    }
    Some(out)
}

/// Haskell's `show` for a byte string.
fn show_bytes(bytes: &[u8]) -> String {
    const NAMES: [&str; 32] = [
        "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "a", "b", "t", "n", "v", "f", "r", "SO", "SI", "DLE", "DC1",
        "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS", "RS", "US",
    ];
    let mut out = String::from("\"");
    for (i, &b) in bytes.iter().enumerate() {
        let next = bytes.get(i + 1);
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b' '..=b'~' => out.push(b as char),
            0..=31 => {
                let _ = write!(out, "\\{}", NAMES[b as usize]);
                if b == 14 && next == Some(&b'H') {
                    out.push_str("\\&");
                }
            }
            127 => out.push_str("\\DEL"),
            _ => {
                let _ = write!(out, "\\{b}");
                if next.is_some_and(u8::is_ascii_digit) {
                    out.push_str("\\&");
                }
            }
        }
    }
    out.push('"');
    out
}

/// A failed conversion: path inside the value and message.
#[derive(Debug)]
pub struct Failure {
    path: Vec<String>,
    message: String,
}

pub type Decoded<T> = Result<T, Failure>;

impl Failure {
    pub fn new<T>(message: impl Into<String>) -> Decoded<T> {
        Err(Failure { path: Vec::new(), message: message.into() })
    }

    pub fn mismatch<T>(prefix: &str, expected: &str, found: &Json) -> Decoded<T> {
        Self::new(format!("{prefix}expected {expected}, but encountered {}", found.kind()))
    }

    fn at_key(mut self, key: &str) -> Self {
        let plain = key.starts_with(|c: char| c.is_alphabetic()) && key.chars().all(char::is_alphanumeric);
        self.path.push(if plain { format!(".{key}") } else { format!("['{key}']") });
        self
    }

    fn at_index(mut self, i: usize) -> Self {
        self.path.push(format!("[{i}]"));
        self
    }

    pub fn describe(&self) -> String {
        let path: String = self.path.iter().rev().map(String::as_str).collect();
        format!("Error in ${path}: {}", self.message)
    }
}

impl Json {
    pub fn to_int(&self) -> Decoded<i64> {
        match self {
            Json::Number(n) => n.to_int().map_or_else(
                || {
                    let shown = n.show_scientific();
                    Failure::new(format!(
                        "parsing Int failed, value is either floating or will cause over or underflow {shown}"
                    ))
                },
                Ok,
            ),
            v => Failure::mismatch("parsing Int failed, ", "Number", v),
        }
    }

    pub fn to_text(&self) -> Decoded<String> {
        match self {
            Json::String(s) => Ok(s.clone()),
            v => Failure::mismatch("parsing Text failed, ", "String", v),
        }
    }

    /// An enumeration value, for which the message lacks the type.
    pub fn to_tag(&self) -> Decoded<&str> {
        match self {
            Json::String(s) => Ok(s),
            v => Failure::mismatch("", "String", v),
        }
    }

    pub fn to_object(&self, what: &str) -> Decoded<&Object> {
        match self {
            Json::Object(o) => Ok(o),
            v => Failure::mismatch(&format!("parsing {what} failed, "), "Object", v),
        }
    }

    pub fn to_list<T>(&self, mut f: impl FnMut(&Json) -> Decoded<T>) -> Decoded<Vec<T>> {
        match self {
            Json::Array(a) => a.iter().enumerate().map(|(i, v)| f(v).map_err(|e| e.at_index(i))).collect(),
            v => Failure::mismatch("parsing [] failed, ", "Array", v),
        }
    }
}

/// A required field.
pub fn field<'a, T>(o: &'a Object, key: &str, f: impl FnOnce(&'a Json) -> Decoded<T>) -> Decoded<T> {
    match o.get(key) {
        Some(v) => f(v).map_err(|e| e.at_key(key)),
        None => Failure::new(format!("key \"{key}\" not found")),
    }
}

/// An optional field; `null` counts as missing.
pub fn optional<'a, T>(o: &'a Object, key: &str, f: impl FnOnce(&'a Json) -> Decoded<T>) -> Decoded<Option<T>> {
    match o.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(v) => f(v).map(Some).map_err(|e| e.at_key(key)),
    }
}
