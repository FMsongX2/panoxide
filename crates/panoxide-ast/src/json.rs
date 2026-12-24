//! Number and escape conventions of pandoc's JSON output.

use serde_json::ser::{CharEscape, Formatter};
use std::io;

/// Compact JSON with Haskell-style floats and no `\\b` and `\\f` escapes.
pub struct PandocFormatter;

impl Formatter for PandocFormatter {
    fn write_f64<W: ?Sized + io::Write>(&mut self, w: &mut W, x: f64) -> io::Result<()> {
        w.write_all(show_double(x).as_bytes())
    }

    fn write_char_escape<W: ?Sized + io::Write>(&mut self, w: &mut W, c: CharEscape) -> io::Result<()> {
        match c {
            CharEscape::Quote => w.write_all(b"\\\""),
            CharEscape::ReverseSolidus => w.write_all(b"\\\\"),
            CharEscape::Solidus => w.write_all(b"\\/"),
            CharEscape::LineFeed => w.write_all(b"\\n"),
            CharEscape::CarriageReturn => w.write_all(b"\\r"),
            CharEscape::Tab => w.write_all(b"\\t"),
            CharEscape::Backspace => w.write_all(b"\\u0008"),
            CharEscape::FormFeed => w.write_all(b"\\u000c"),
            CharEscape::AsciiControl(b) => write!(w, "\\u{b:04x}"),
        }
    }
}

/// Haskell's `show` for `Double`.
pub fn show_double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let neg = x < 0.0;
    let a = x.abs();
    // Shortest round-trip digits and decimal exponent, as `floatToDigits`.
    let sci = format!("{a:e}");
    let (mant, exp) = sci.split_once('e').unwrap();
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let e: i32 = exp.parse().unwrap();
    // floatToDigits exponent: value = 0.d1d2... * 10^(e+1)
    let e1 = e + 1;
    let body = if (0.1..1e7).contains(&a) {
        if e1 <= 0 {
            format!("0.{}{}", "0".repeat((-e1) as usize), digits)
        } else {
            let e1 = e1 as usize;
            if digits.len() <= e1 {
                format!("{}{}.0", digits, "0".repeat(e1 - digits.len()))
            } else {
                format!("{}.{}", &digits[..e1], &digits[e1..])
            }
        }
    } else {
        let (d0, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        format!("{d0}.{rest}e{}", e1 - 1)
    };
    if neg {
        format!("-{body}")
    } else {
        body
    }
}
