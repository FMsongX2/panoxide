//! Parser for Haskell `Show` syntax as used by pandoc's `native` format.

use crate::value::Value;

struct P<'a> {
    s: &'a [u8],
    src: &'a str,
    i: usize,
}

pub fn parse(src: &str) -> Result<Value, String> {
    let mut p = P { s: src.as_bytes(), src, i: 0 };
    p.ws();
    let v = p.expr()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("unexpected input at offset {}", p.i));
    }
    Ok(v)
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(format!("expected '{}' at offset {}", c as char, self.i))
        }
    }

    fn ident(&mut self) -> Option<String> {
        self.ws();
        let start = self.i;
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'\'' || c == b'.' {
                self.i += 1;
            } else {
                break;
            }
        }
        if self.i > start && self.s[start].is_ascii_alphabetic() {
            Some(self.src[start..self.i].to_string())
        } else {
            self.i = start;
            None
        }
    }

    /// Constructor application or a single atom.
    fn expr(&mut self) -> Result<Value, String> {
        self.ws();
        if self.peek().is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_lowercase()) {
            let name = self.ident().ok_or("expected constructor")?;
            if self.eat(b'{') {
                return self.record(name);
            }
            let mut args = Vec::new();
            while let Some(a) = self.try_atom()? {
                args.push(a);
            }
            return Ok(Value::Con(name, args));
        }
        if self.peek() == Some(b'-') {
            self.i += 1;
            return match self.try_atom()? {
                Some(Value::Num(n)) => Ok(Value::Num(format!("-{n}"))),
                _ => Err("bad negative number".into()),
            };
        }
        self.try_atom()?.ok_or_else(|| format!("expected value at offset {}", self.i))
    }

    fn record(&mut self, name: String) -> Result<Value, String> {
        let mut fields = Vec::new();
        if !self.eat(b'}') {
            loop {
                let f = self.ident().ok_or("expected field name")?;
                self.expect(b'=')?;
                let v = self.expr()?;
                fields.push((f, v));
                if self.eat(b'}') {
                    break;
                }
                self.expect(b',')?;
            }
        }
        Ok(Value::Rec(name, fields))
    }

    fn try_atom(&mut self) -> Result<Option<Value>, String> {
        self.ws();
        let Some(c) = self.peek() else { return Ok(None) };
        match c {
            b'"' => Ok(Some(Value::Str(self.string()?))),
            b'[' => {
                self.i += 1;
                Ok(Some(Value::List(self.seq(b']')?)))
            }
            b'(' => {
                self.i += 1;
                let items = self.seq(b')')?;
                Ok(Some(match items.len() {
                    1 => items.into_iter().next().unwrap(),
                    _ => Value::Tuple(items),
                }))
            }
            b'0'..=b'9' => Ok(Some(self.number())),
            c if c.is_ascii_alphabetic() => {
                let save = self.i;
                let name = self.ident().unwrap();
                if self.eat(b'{') {
                    return self.record(name).map(Some);
                }
                // A lowercase identifier other than a known value is not an atom.
                if name.starts_with(|c: char| c.is_ascii_lowercase()) && name != "fromList" {
                    self.i = save;
                    return Err(format!("unknown identifier {name}"));
                }
                Ok(Some(Value::Con(name, Vec::new())))
            }
            _ => Ok(None),
        }
    }

    fn seq(&mut self, close: u8) -> Result<Vec<Value>, String> {
        let mut items = Vec::new();
        if self.eat(close) {
            return Ok(items);
        }
        loop {
            items.push(self.expr()?);
            if self.eat(close) {
                return Ok(items);
            }
            self.expect(b',')?;
        }
    }

    fn number(&mut self) -> Value {
        let start = self.i;
        while self.i < self.s.len() {
            let c = self.s[self.i];
            let prev = self.s[self.i - 1];
            if c.is_ascii_digit()
                || c == b'.'
                || c == b'e'
                || c == b'E'
                || ((c == b'-' || c == b'+') && (prev == b'e' || prev == b'E'))
            {
                self.i += 1;
            } else {
                break;
            }
        }
        Value::Num(self.src[start..self.i].to_string())
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let rest = &self.src[self.i..];
            let mut chars = rest.chars();
            let c = chars.next().ok_or("unterminated string")?;
            self.i += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => self.escape(&mut out)?,
                c => out.push(c),
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), String> {
        const NAMES: [(&str, u32); 34] = [
            ("NUL", 0),
            ("SOH", 1),
            ("STX", 2),
            ("ETX", 3),
            ("EOT", 4),
            ("ENQ", 5),
            ("ACK", 6),
            ("BEL", 7),
            ("BS", 8),
            ("HT", 9),
            ("LF", 10),
            ("VT", 11),
            ("FF", 12),
            ("CR", 13),
            ("SO", 14),
            ("SI", 15),
            ("DLE", 16),
            ("DC1", 17),
            ("DC2", 18),
            ("DC3", 19),
            ("DC4", 20),
            ("NAK", 21),
            ("SYN", 22),
            ("ETB", 23),
            ("CAN", 24),
            ("EM", 25),
            ("SUB", 26),
            ("ESC", 27),
            ("FS", 28),
            ("GS", 29),
            ("RS", 30),
            ("US", 31),
            ("SP", 32),
            ("DEL", 127),
        ];
        let c = self.peek().ok_or("bad escape")? as char;
        let simple = match c {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            'a' => Some('\u{7}'),
            'b' => Some('\u{8}'),
            'f' => Some('\u{c}'),
            'v' => Some('\u{b}'),
            '\\' => Some('\\'),
            '"' => Some('"'),
            '\'' => Some('\''),
            _ => None,
        };
        if let Some(ch) = simple {
            self.i += 1;
            out.push(ch);
            return Ok(());
        }
        if c == '&' {
            self.i += 1;
            return Ok(());
        }
        if c.is_ascii_whitespace() {
            // String gap.
            while self.peek().is_some_and(|b| (b as char).is_ascii_whitespace()) {
                self.i += 1;
            }
            return if self.peek() == Some(b'\\') {
                self.i += 1;
                Ok(())
            } else {
                Err("bad string gap".into())
            };
        }
        let radix_digits = |p: &mut Self, radix: u32| -> Result<u32, String> {
            let start = p.i;
            while p.peek().is_some_and(|b| (b as char).is_digit(radix)) {
                p.i += 1;
            }
            u32::from_str_radix(&p.src[start..p.i], radix).map_err(|e| e.to_string())
        };
        let code = if c.is_ascii_digit() {
            radix_digits(self, 10)?
        } else if c == 'x' {
            self.i += 1;
            radix_digits(self, 16)?
        } else if c == 'o' {
            self.i += 1;
            radix_digits(self, 8)?
        } else if c == '^' {
            self.i += 1;
            let ch = self.peek().ok_or("bad control escape")?;
            self.i += 1;
            (ch as u32) - 64
        } else {
            // Longest matching ASCII name (SOH before SO).
            let rest = &self.src[self.i..];
            let (name, code) = NAMES
                .iter()
                .filter(|(n, _)| rest.starts_with(n))
                .max_by_key(|(n, _)| n.len())
                .ok_or_else(|| format!("bad escape \\{c}"))?;
            self.i += name.len();
            *code
        };
        out.push(char::from_u32(code).ok_or("bad character code")?);
        Ok(())
    }
}
