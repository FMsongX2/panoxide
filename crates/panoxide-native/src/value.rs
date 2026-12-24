//! Generic Haskell `Show`-style values, as printed and parsed in `native`.

use crate::pretty::{self, block, hang, parens, text, Doc};

/// A value in Haskell `Show` syntax.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Constructor application; no arguments for nullary constructors.
    Con(String, Vec<Value>),
    /// Record syntax `C { f = v , ... }`.
    Rec(String, Vec<(String, Value)>),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Str(String),
    /// Integer or floating literal, as written.
    Num(String),
}

impl Value {
    pub fn con(name: &str, args: Vec<Value>) -> Value {
        Value::Con(name.to_string(), args)
    }
    pub fn atom(name: &str) -> Value {
        Value::Con(name.to_string(), Vec::new())
    }
    pub fn str(s: &str) -> Value {
        Value::Str(s.to_string())
    }
    pub fn int(n: i64) -> Value {
        Value::Num(n.to_string())
    }

    fn is_atomic(&self) -> bool {
        match self {
            Value::Con(_, args) => args.is_empty(),
            Value::Num(n) => !n.starts_with('-'),
            _ => true,
        }
    }

    pub fn to_doc(&self) -> Doc {
        match self {
            Value::Con(c, args) if args.is_empty() => text(c.clone()),
            Value::Con(c, args) => hang(text(c.clone()), 2, pretty::sep(args.iter().map(Value::atom_doc).collect())),
            Value::Rec(c, fields) => hang(
                text(c.clone()),
                2,
                block(
                    '{',
                    '}',
                    fields
                        .iter()
                        .map(|(f, v)| hang(text(format!("{f} =")), 2, v.to_doc()))
                        .collect(),
                ),
            ),
            Value::List(vs) => block('[', ']', vs.iter().map(Value::to_doc).collect()),
            Value::Tuple(vs) => block('(', ')', vs.iter().map(Value::to_doc).collect()),
            Value::Str(s) => text(show_string(s)),
            Value::Num(n) => text(n.clone()),
        }
    }

    fn atom_doc(&self) -> Doc {
        if self.is_atomic() {
            self.to_doc()
        } else {
            parens(self.to_doc())
        }
    }

    pub fn render(&self, columns: usize, trailing: usize) -> String {
        pretty::render(&self.to_doc(), columns, trailing)
    }
}

const ASCII_NAMES: [&str; 32] = [
    "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "a", "b", "t", "n", "v", "f", "r", "SO", "SI", "DLE",
    "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS", "RS", "US",
];

/// Haskell's `show` for strings.
pub fn show_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{7f}' => out.push_str("\\DEL"),
            c if (c as u32) > 0x7f => {
                out.push('\\');
                out.push_str(&(c as u32).to_string());
                if next.is_some_and(|n| n.is_ascii_digit()) {
                    out.push_str("\\&");
                }
            }
            c if (c as u32) < 0x20 => {
                out.push('\\');
                out.push_str(ASCII_NAMES[c as usize]);
                if c == '\u{e}' && next == Some('H') {
                    out.push_str("\\&");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub use panoxide_core::ast::show_double;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings() {
        assert_eq!(show_string("p.\u{a0}3"), "\"p.\\160\\&3\"");
        assert_eq!(show_string("a\u{1}b\u{7f}"), "\"a\\SOHb\\DEL\"");
        assert_eq!(show_string("\u{e}H"), "\"\\SO\\&H\"");
        assert_eq!(show_string("c\\d\"e\t"), "\"c\\\\d\\\"e\\t\"");
    }

    #[test]
    fn doubles() {
        assert_eq!(show_double(0.125), "0.125");
        assert_eq!(show_double(0.2638888888888889), "0.2638888888888889");
        assert_eq!(show_double(1.0), "1.0");
        assert_eq!(show_double(0.01), "1.0e-2");
        assert_eq!(show_double(12345678.0), "1.2345678e7");
        assert_eq!(show_double(100.0), "100.0");
        assert_eq!(show_double(0.1), "0.1");
    }
}
