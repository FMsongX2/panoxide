//! Arithmetic for `\inteval` and `\fpeval`. Expressions outside the supported
//! subset yield `None`, and the caller keeps the original text.

/// Integer expression; division rounds to nearest, halves away from zero.
pub(crate) fn int_eval(s: &str) -> Option<String> {
    let mut p = Scanner { s: s.as_bytes(), i: 0, depth: 0 };
    let v = p.int_sum()?;
    p.at_end().then(|| v.to_string())
}

/// Floating point expression, printed with 16 significant digits.
pub(crate) fn fp_eval(s: &str) -> Option<String> {
    let mut p = Scanner { s: s.as_bytes(), i: 0, depth: 0 };
    let v = p.fp_sum()?;
    p.at_end().then(|| format_fp(v))
}

struct Scanner<'a> {
    s: &'a [u8],
    i: usize,
    depth: u32,
}

impl<'a> Scanner<'a> {
    fn peek(&mut self) -> u8 {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
        self.s.get(self.i).copied().unwrap_or(0)
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == c;
        self.i += hit as usize;
        hit
    }

    fn at_end(&mut self) -> bool {
        self.peek() == 0 && self.i >= self.s.len()
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth < 200).then_some(())
    }

    fn int_sum(&mut self) -> Option<i128> {
        let mut v = self.int_product()?;
        loop {
            if self.eat(b'+') {
                v = v.checked_add(self.int_product()?)?;
            } else if self.eat(b'-') {
                v = v.checked_sub(self.int_product()?)?;
            } else {
                return Some(v);
            }
        }
    }

    fn int_product(&mut self) -> Option<i128> {
        let mut v = self.int_unary()?;
        loop {
            if self.eat(b'*') {
                v = v.checked_mul(self.int_unary()?)?;
            } else if self.eat(b'/') {
                let d = self.int_unary()?;
                if d == 0 {
                    return None;
                }
                let (q, r) = (v / d, v % d);
                let away = r.unsigned_abs() * 2 >= d.unsigned_abs();
                v = if away { q + if (v < 0) == (d < 0) { 1 } else { -1 } } else { q };
            } else {
                return Some(v);
            }
        }
    }

    fn int_unary(&mut self) -> Option<i128> {
        self.enter()?;
        let v = match self.peek() {
            b'-' => {
                self.i += 1;
                -self.int_unary()?
            }
            b'+' => {
                self.i += 1;
                self.int_unary()?
            }
            b'(' => {
                self.i += 1;
                let v = self.int_sum()?;
                if !self.eat(b')') {
                    return None;
                }
                v
            }
            c if c.is_ascii_digit() => self.take(|c| c.is_ascii_digit()).parse().ok()?,
            _ => return None,
        };
        self.depth -= 1;
        Some(v)
    }

    fn take(&mut self, f: impl Fn(u8) -> bool) -> &'a str {
        let start = self.i;
        while self.s.get(self.i).is_some_and(|c| f(*c)) {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i]).unwrap_or("")
    }

    fn fp_sum(&mut self) -> Option<f64> {
        let mut v = self.fp_product()?;
        loop {
            if self.eat(b'+') {
                v += self.fp_product()?;
            } else if self.eat(b'-') {
                v -= self.fp_product()?;
            } else {
                return finite(v);
            }
        }
    }

    fn fp_product(&mut self) -> Option<f64> {
        let mut v = self.fp_power()?;
        loop {
            if self.peek() == b'*' && self.s.get(self.i + 1) != Some(&b'*') {
                self.i += 1;
                v *= self.fp_power()?;
            } else if self.eat(b'/') {
                v /= self.fp_power()?;
            } else {
                return finite(v);
            }
        }
    }

    fn fp_power(&mut self) -> Option<f64> {
        self.enter()?;
        let base = self.fp_unary()?;
        let power = self.eat(b'^') || {
            let stars = self.peek() == b'*' && self.s.get(self.i + 1) == Some(&b'*');
            self.i += 2 * stars as usize;
            stars
        };
        let v = if power { base.powf(self.fp_power()?) } else { base };
        self.depth -= 1;
        finite(v)
    }

    fn fp_unary(&mut self) -> Option<f64> {
        self.enter()?;
        let v = match self.peek() {
            b'-' => {
                self.i += 1;
                -self.fp_unary()?
            }
            b'+' => {
                self.i += 1;
                self.fp_unary()?
            }
            b'(' => {
                self.i += 1;
                let v = self.fp_sum()?;
                if !self.eat(b')') {
                    return None;
                }
                v
            }
            c if c.is_ascii_digit() || c == b'.' => self.number()?,
            c if c.is_ascii_alphabetic() => {
                let name = self.take(|c| c.is_ascii_alphabetic());
                match name {
                    "pi" => std::f64::consts::PI,
                    "deg" => std::f64::consts::PI / 180.0,
                    _ => self.function(name)?,
                }
            }
            _ => return None,
        };
        self.depth -= 1;
        Some(v)
    }

    fn number(&mut self) -> Option<f64> {
        let start = self.i;
        self.take(|c| c.is_ascii_digit());
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            self.take(|c| c.is_ascii_digit());
        }
        if self.i == start + 1 && self.s[start] == b'.' {
            return None;
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.take(|c| c.is_ascii_digit()).is_empty() {
                self.i = mark;
            }
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }

    fn function(&mut self, name: &str) -> Option<f64> {
        let args = if self.eat(b'(') {
            let mut args = Vec::new();
            if !self.eat(b')') {
                loop {
                    args.push(self.fp_sum()?);
                    if self.eat(b')') {
                        break;
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            args
        } else {
            vec![self.fp_unary()?]
        };
        let deg = std::f64::consts::PI / 180.0;
        let v = match (name, args.as_slice()) {
            ("min", [first, rest @ ..]) => rest.iter().fold(*first, |a, b| a.min(*b)),
            ("max", [first, rest @ ..]) => rest.iter().fold(*first, |a, b| a.max(*b)),
            ("round", [x]) => x.round_ties_even(),
            ("round", [x, n]) => scaled(*x, *n, f64::round_ties_even)?,
            ("floor", [x]) => x.floor(),
            ("floor", [x, n]) => scaled(*x, *n, f64::floor)?,
            ("ceil", [x]) => x.ceil(),
            ("ceil", [x, n]) => scaled(*x, *n, f64::ceil)?,
            ("trunc", [x]) => x.trunc(),
            ("trunc", [x, n]) => scaled(*x, *n, f64::trunc)?,
            ("atan", [y, x]) => atan2(*y, *x),
            ("acot", [x, y]) => atan2(*y, *x),
            ("atand", [y, x]) => atan2(*y, *x) / deg,
            ("acotd", [x, y]) => atan2(*y, *x) / deg,
            (_, [x]) => {
                let x = *x;
                match name {
                    "sin" => x.sin(),
                    "cos" => x.cos(),
                    "tan" => x.tan(),
                    "cot" => 1.0 / x.tan(),
                    "sec" => 1.0 / x.cos(),
                    "csc" => 1.0 / x.sin(),
                    "sind" => (x * deg).sin(),
                    "cosd" => (x * deg).cos(),
                    "tand" => (x * deg).tan(),
                    "cotd" => 1.0 / (x * deg).tan(),
                    "secd" => 1.0 / (x * deg).cos(),
                    "cscd" => 1.0 / (x * deg).sin(),
                    "asin" => x.asin(),
                    "acos" => x.acos(),
                    "atan" => x.atan(),
                    "acot" => (1.0 / x).atan(),
                    "asec" => (1.0 / x).acos(),
                    "acsc" => (1.0 / x).asin(),
                    "asind" => x.asin() / deg,
                    "acosd" => x.acos() / deg,
                    "atand" => x.atan() / deg,
                    "acotd" => (1.0 / x).atan() / deg,
                    "ln" => x.ln(),
                    "exp" => x.exp(),
                    "sqrt" => x.sqrt(),
                    "abs" => x.abs(),
                    "sign" if x == 0.0 => 0.0,
                    "sign" => x.signum(),
                    "fact" if (0.0..=170.0).contains(&x) && x.fract() == 0.0 => (1..=x as u32).map(f64::from).product(),
                    _ => return None,
                }
            }
            _ => return None,
        };
        finite(v)
    }
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// By way of the quotient, whose rounding pandoc's results show.
fn atan2(y: f64, x: f64) -> f64 {
    if x == 0.0 || y == 0.0 {
        return y.atan2(x);
    }
    let a = (y / x).atan();
    match (x > 0.0, y > 0.0) {
        (true, _) => a,
        (false, true) => a + std::f64::consts::PI,
        (false, false) => a - std::f64::consts::PI,
    }
}

fn scaled(x: f64, digits: f64, f: fn(f64) -> f64) -> Option<f64> {
    if digits.fract() != 0.0 || digits.abs() > 300.0 {
        return None;
    }
    // Moving the point in the decimal form keeps ties exact.
    let shift = |v: f64, by: i32| {
        let s = format!("{v:e}");
        let (mantissa, exp) = s.split_once('e')?;
        format!("{mantissa}e{}", exp.parse::<i32>().ok()? + by).parse::<f64>().ok()
    };
    finite(shift(f(shift(x, digits as i32)?), -(digits as i32))?)
}

/// The shortest decimal digits of a positive number, cut to 16 with ties to
/// even, and the decimal exponent of the first one.
fn significant(v: f64) -> (String, i32) {
    let s = format!("{v:e}");
    let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let mut exp: i32 = exp.parse().unwrap_or(0);
    let mut digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    if digits.len() > 16 {
        let half = digits[16..].iter().skip(1).all(|d| *d == b'0') && digits[16] == b'5';
        let up = if half { (digits[15] - b'0') % 2 == 1 } else { digits[16] >= b'5' };
        digits.truncate(16);
        if up {
            match digits.iter().rposition(|d| *d != b'9') {
                Some(i) => {
                    digits[i] += 1;
                    digits.truncate(i + 1);
                }
                None => {
                    digits = vec![b'1'];
                    exp += 1;
                }
            }
        }
    }
    (digits.into_iter().map(char::from).collect(), exp)
}

fn format_fp(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let (digits, exp) = significant(v.abs());
    let digits = digits.trim_end_matches('0');
    let mut out = String::new();
    if v < 0.0 {
        out.push('-');
    }
    let point = exp + 1;
    if point <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', -point as usize));
        out.push_str(digits);
    } else if digits.len() <= point as usize {
        out.push_str(digits);
        out.extend(std::iter::repeat_n('0', point as usize - digits.len()));
    } else {
        out.push_str(&digits[..point as usize]);
        out.push('.');
        out.push_str(&digits[point as usize..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_round_to_nearest() {
        assert_eq!(int_eval("-7/2").as_deref(), Some("-4"));
        assert_eq!(int_eval("10/3*3").as_deref(), Some("9"));
        assert_eq!(int_eval("1/0"), None);
        assert_eq!(int_eval("2(3)"), None);
    }

    #[test]
    fn floats_print_sixteen_digits() {
        assert_eq!(fp_eval("1/7").as_deref(), Some("0.1428571428571428"));
        assert_eq!(fp_eval("-2^2").as_deref(), Some("4"));
        assert_eq!(fp_eval("round(2.345,2)").as_deref(), Some("2.34"));
        assert_eq!(fp_eval("1e21").as_deref(), Some("1000000000000000000000"));
        assert_eq!(fp_eval("foo(1)"), None);
    }
}
