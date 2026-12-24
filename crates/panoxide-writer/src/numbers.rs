//! The number formats in which pandoc prints sizes and widths.

use panoxide_core::image::Dimension;

/// A size with its unit, e.g. `30.0%`, `2.5cm` or `120px`.
pub fn show_dimension(d: &Dimension) -> String {
    let (x, unit) = match *d {
        Dimension::Pixel(n) => return format!("{n}px"),
        Dimension::Percent(x) => return format!("{}%", show_double(x)),
        Dimension::Centimeter(x) => (x, "cm"),
        Dimension::Millimeter(x) => (x, "mm"),
        Dimension::Inch(x) => (x, "in"),
        Dimension::Em(x) => (x, "em"),
        Dimension::Point(x) => (x, "pt"),
        Dimension::Pica(x) => (x, "pc"),
    };
    show_short(x) + unit
}

/// At most five decimals, without trailing zeros.
pub fn show_short(x: f64) -> String {
    let s = show_fixed(x, 5);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Shortest digits that identify `x > 0`, and the exponent `e` of `0.DIGITS * 10^e`.
fn float_digits(x: f64) -> (Vec<u8>, i32) {
    let sci = format!("{x:e}");
    let (mantissa, exp) = sci.split_once('e').expect("scientific notation");
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    (digits, exp.parse::<i32>().expect("exponent") + 1)
}

/// `x` with exactly `decimals` decimals. Rounds the shortest decimal
/// representation half to even, like Haskell's `showFFloat`; `printf` rounds
/// the binary value and may differ.
pub fn show_fixed(x: f64, decimals: usize) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
    let (digits, exp) = if x == 0.0 { (vec![0], 0) } else { float_digits(x.abs()) };
    // Digits of the integer part (at least one, with room for a carry) and the wanted decimals.
    let int_len = exp.max(0) as usize + 1;
    let keep = int_len + decimals;
    let lead = int_len as i32 - exp;
    let digit = |i: usize| (i as i32 - lead).try_into().ok().and_then(|j: usize| digits.get(j)).copied().unwrap_or(0);
    let mut out: Vec<u8> = (0..keep).map(digit).collect();
    let rest_zero = (keep as i32 + 1 - lead).max(0) as usize >= digits.len();
    let next = digit(keep);
    if next > 5 || (next == 5 && (!rest_zero || out[keep - 1] % 2 == 1)) {
        for d in out.iter_mut().rev() {
            *d = (*d + 1) % 10;
            if *d != 0 {
                break;
            }
        }
    }
    let start = usize::from(int_len > 1 && out[0] == 0);
    let text = |ds: &[u8]| ds.iter().map(|d| (d + b'0') as char).collect::<String>();
    let int = text(&out[start..int_len]);
    if decimals == 0 {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{}", text(&out[int_len..]))
    }
}

/// Haskell's `show` for a floating point number: `30.0`, `1.0e-2`, `1.5e7`.
pub fn show_double(x: f64) -> String {
    let a = x.abs();
    let sign = if x < 0.0 { "-" } else { "" };
    if a == 0.0 {
        return "0.0".into();
    }
    if !a.is_finite() {
        return if a.is_nan() { "NaN".into() } else { format!("{sign}Infinity") };
    }
    if (0.1..1e7).contains(&a) {
        return format!("{sign}{a:?}");
    }
    let sci = format!("{a:e}");
    match sci.split_once('e') {
        Some((m, e)) if !m.contains('.') => format!("{sign}{m}.0e{e}"),
        _ => sign.to_string() + &sci,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions() {
        let show = |s: &str| Dimension::parse(s).map(|d| show_dimension(&d));
        for (s, want) in [
            ("30%", "30.0%"),
            ("0.001%", "1.0e-3%"),
            ("100000000%", "1.0e8%"),
            ("12.7", "12px"),
            ("2 inch", "2in"),
            ("05cm", "5cm"),
            ("1.123456789in", "1.12346in"),
            ("1.000015in", "1.00002in"),
            ("0.000005in", "0in"),
            ("99.999999pt", "100pt"),
            ("100pt", "100pt"),
        ] {
            assert_eq!(show(s).as_deref(), Some(want), "{s}");
        }
    }

    #[test]
    fn fixed() {
        assert_eq!(show_fixed(0.0, 2), "0.00");
        assert_eq!(show_fixed(9.995, 2), "10.00");
        assert_eq!(show_fixed(0.125, 2), "0.12");
        assert_eq!(show_fixed(1234.5, 1), "1234.5");
        assert_eq!(show_fixed(-0.05, 1), "-0.0");
    }
}
