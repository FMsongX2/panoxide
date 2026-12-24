//! Haskell-style `show` of AST values, as printed by Lua's `tostring`.

use panoxide_core::ast::*;
use std::fmt::Write;

/// Values printed like Haskell's derived `Show` instances.
pub trait Show {
    /// `atomic` asks for parentheses around constructor applications and negative numbers.
    fn show(&self, out: &mut String, atomic: bool);
    fn show_string(&self) -> String {
        let mut s = String::new();
        self.show(&mut s, false);
        s
    }
}

impl Show for str {
    fn show(&self, out: &mut String, _: bool) {
        const NAMES: [&str; 32] = [
            "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "a", "b", "t", "n", "v", "f", "r", "SO", "SI", "DLE",
            "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS", "RS", "US",
        ];
        out.push('"');
        // Set when the next character would be read as part of the previous escape.
        let (mut numeric, mut so) = (false, false);
        for c in self.chars() {
            if (numeric && c.is_ascii_digit()) || (so && c == 'H') {
                out.push_str("\\&");
            }
            (numeric, so) = (false, false);
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\u{7f}' => out.push_str("\\DEL"),
                c if (c as u32) < 32 => {
                    out.push('\\');
                    out.push_str(NAMES[c as usize]);
                    so = c as u32 == 14;
                }
                c if c.is_ascii() => out.push(c),
                c => {
                    let _ = write!(out, "\\{}", c as u32);
                    numeric = true;
                }
            }
        }
        out.push('"');
    }
}

impl Show for String {
    fn show(&self, out: &mut String, atomic: bool) {
        self.as_str().show(out, atomic)
    }
}

impl Show for i64 {
    fn show(&self, out: &mut String, atomic: bool) {
        let _ = if atomic && *self < 0 { write!(out, "({self})") } else { write!(out, "{self}") };
    }
}

impl Show for bool {
    fn show(&self, out: &mut String, _: bool) {
        out.push_str(if *self { "True" } else { "False" })
    }
}

/// The shortest scientific notation (`1.5e3`) of a positive number that
/// identifies it for certain, also for a reader that rounds ties differently.
pub fn shortest(x: f64) -> String {
    let s = format!("{x:e}");
    if !is_midpoint(&s, x) {
        return s;
    }
    let longer = (0..17).map(|n| format!("{x:.n$e}")).find(|s| s.parse() == Ok(x) && !is_midpoint(s, x));
    longer.unwrap_or(s)
}

/// Whether a decimal number lies exactly between `x` and one of its neighbours.
fn is_midpoint(s: &str, x: f64) -> bool {
    let Some((mantissa, exponent)) = s.split_once('e') else { return false };
    let fraction = mantissa.len().saturating_sub(2) as i32;
    let Ok(exponent) = exponent.parse::<i32>().map(|e| e - fraction) else { return false };
    // The odd part of a midpoint has at most 54 bits.
    if !(0..=23).contains(&exponent) {
        return false;
    }
    let Ok(digits) = mantissa.replace('.', "").parse::<u128>() else { return false };
    let odd = digits * 5u128.pow(exponent as u32);
    let odd = if odd == 0 { return false } else { odd >> odd.trailing_zeros() };
    let bits = u128::from(x.to_bits() & ((1 << 52) - 1) | 1 << 52);
    odd == 2 * bits + 1 || odd == 2 * bits - 1
}

/// Haskell's `show` for `Double`.
pub fn show_double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let a = x.abs();
    let body = if (0.1..1e7).contains(&a) {
        let s = format!("{a}");
        if s.contains('.') {
            s
        } else {
            s + ".0"
        }
    } else {
        let s = shortest(a);
        match s.split_once('e') {
            Some((m, e)) if !m.contains('.') => format!("{m}.0e{e}"),
            _ => s,
        }
    };
    if x < 0.0 {
        format!("-{body}")
    } else {
        body
    }
}

impl Show for f64 {
    fn show(&self, out: &mut String, atomic: bool) {
        let s = show_double(*self);
        if atomic && s.starts_with('-') {
            let _ = write!(out, "({s})");
        } else {
            out.push_str(&s);
        }
    }
}

impl<T: Show> Show for [T] {
    fn show(&self, out: &mut String, _: bool) {
        out.push('[');
        for (i, x) in self.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            x.show(out, false);
        }
        out.push(']');
    }
}

impl<T: Show> Show for Vec<T> {
    fn show(&self, out: &mut String, atomic: bool) {
        self.as_slice().show(out, atomic)
    }
}

impl<A: Show, B: Show> Show for (A, B) {
    fn show(&self, out: &mut String, _: bool) {
        out.push('(');
        self.0.show(out, false);
        out.push(',');
        self.1.show(out, false);
        out.push(')');
    }
}

fn app(out: &mut String, atomic: bool, name: &str, args: &[&dyn Show]) {
    let paren = atomic && !args.is_empty();
    if paren {
        out.push('(');
    }
    out.push_str(name);
    for a in args {
        out.push(' ');
        a.show(out, true);
    }
    if paren {
        out.push(')');
    }
}

/// A one-argument constructor around another value.
struct Wrap<'a, T: ?Sized>(&'a str, &'a T);
impl<T: Show> Show for Wrap<'_, T> {
    fn show(&self, out: &mut String, atomic: bool) {
        app(out, atomic, self.0, &[self.1])
    }
}

macro_rules! show_enum {
    ($($t:ty),*) => {$(
        impl Show for $t {
            fn show(&self, out: &mut String, _: bool) {
                let _ = write!(out, "{self:?}");
            }
        }
    )*};
}
show_enum!(Alignment, MathType, QuoteType, CitationMode, ListNumberStyle, ListNumberDelim);

impl Show for ColWidth {
    fn show(&self, out: &mut String, atomic: bool) {
        match self {
            ColWidth::ColWidth(w) => app(out, atomic, "ColWidth", &[w]),
            ColWidth::ColWidthDefault => out.push_str("ColWidthDefault"),
        }
    }
}

impl Show for ColSpec {
    fn show(&self, out: &mut String, _: bool) {
        out.push('(');
        self.0.show(out, false);
        out.push(',');
        self.1.show(out, false);
        out.push(')');
    }
}

impl Show for Attr {
    fn show(&self, out: &mut String, _: bool) {
        out.push('(');
        self.0.show(out, false);
        out.push(',');
        self.1.show(out, false);
        out.push(',');
        self.2.show(out, false);
        out.push(')');
    }
}

impl Show for Target {
    fn show(&self, out: &mut String, _: bool) {
        out.push('(');
        self.0.show(out, false);
        out.push(',');
        self.1.show(out, false);
        out.push(')');
    }
}

impl Show for ListAttributes {
    fn show(&self, out: &mut String, _: bool) {
        out.push('(');
        self.0.show(out, false);
        out.push(',');
        self.1.show(out, false);
        out.push(',');
        self.2.show(out, false);
        out.push(')');
    }
}

impl<T: Show> Show for Option<T> {
    fn show(&self, out: &mut String, atomic: bool) {
        match self {
            None => out.push_str("Nothing"),
            Some(x) => app(out, atomic, "Just", &[x]),
        }
    }
}

impl Show for Caption {
    fn show(&self, out: &mut String, atomic: bool) {
        app(out, atomic, "Caption", &[&self.0, &self.1])
    }
}

impl Show for Cell {
    fn show(&self, out: &mut String, atomic: bool) {
        app(
            out,
            atomic,
            "Cell",
            &[&self.0, &self.1, &Wrap("RowSpan", &self.2), &Wrap("ColSpan", &self.3), &self.4],
        )
    }
}

impl Show for Row {
    fn show(&self, out: &mut String, atomic: bool) {
        app(out, atomic, "Row", &[&self.0, &self.1])
    }
}

impl Show for TableHead {
    fn show(&self, out: &mut String, atomic: bool) {
        app(out, atomic, "TableHead", &[&self.0, &self.1])
    }
}

impl Show for TableFoot {
    fn show(&self, out: &mut String, atomic: bool) {
        app(out, atomic, "TableFoot", &[&self.0, &self.1])
    }
}

impl Show for TableBody {
    fn show(&self, out: &mut String, atomic: bool) {
        app(out, atomic, "TableBody", &[&self.0, &Wrap("RowHeadColumns", &self.1), &self.2, &self.3])
    }
}

/// Record syntax: `Con {a = 1, b = 2}`.
pub fn record(out: &mut String, atomic: bool, name: &str, fields: &[(&str, &dyn Show)]) {
    if atomic {
        out.push('(');
    }
    let _ = write!(out, "{name} {{");
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{k} = ");
        v.show(out, false);
    }
    out.push('}');
    if atomic {
        out.push(')');
    }
}

impl Show for Citation {
    fn show(&self, out: &mut String, atomic: bool) {
        record(
            out,
            atomic,
            "Citation",
            &[
                ("citationId", &self.id),
                ("citationPrefix", &self.prefix),
                ("citationSuffix", &self.suffix),
                ("citationMode", &self.mode),
                ("citationNoteNum", &self.note_num),
                ("citationHash", &self.hash),
            ],
        )
    }
}

impl Show for Inline {
    fn show(&self, out: &mut String, p: bool) {
        use Inline::*;
        match self {
            Str(s) => app(out, p, "Str", &[s]),
            Emph(x) => app(out, p, "Emph", &[x]),
            Underline(x) => app(out, p, "Underline", &[x]),
            Strong(x) => app(out, p, "Strong", &[x]),
            Strikeout(x) => app(out, p, "Strikeout", &[x]),
            Superscript(x) => app(out, p, "Superscript", &[x]),
            Subscript(x) => app(out, p, "Subscript", &[x]),
            SmallCaps(x) => app(out, p, "SmallCaps", &[x]),
            Quoted(q, x) => app(out, p, "Quoted", &[q, x]),
            Cite(c, x) => app(out, p, "Cite", &[c, x]),
            Code(a, s) => app(out, p, "Code", &[a, s]),
            Space => out.push_str("Space"),
            SoftBreak => out.push_str("SoftBreak"),
            LineBreak => out.push_str("LineBreak"),
            Math(t, s) => app(out, p, "Math", &[t, s]),
            RawInline(f, s) => app(out, p, "RawInline", &[&Wrap("Format", f), s]),
            Link(a, x, t) => app(out, p, "Link", &[a, x, t]),
            Image(a, x, t) => app(out, p, "Image", &[a, x, t]),
            Note(b) => app(out, p, "Note", &[b]),
            Span(a, x) => app(out, p, "Span", &[a, x]),
        }
    }
}

impl Show for Block {
    fn show(&self, out: &mut String, p: bool) {
        use Block::*;
        match self {
            Plain(x) => app(out, p, "Plain", &[x]),
            Para(x) => app(out, p, "Para", &[x]),
            LineBlock(x) => app(out, p, "LineBlock", &[x]),
            CodeBlock(a, s) => app(out, p, "CodeBlock", &[a, s]),
            RawBlock(f, s) => app(out, p, "RawBlock", &[&Wrap("Format", f), s]),
            BlockQuote(b) => app(out, p, "BlockQuote", &[b]),
            OrderedList(a, x) => app(out, p, "OrderedList", &[a, x]),
            BulletList(x) => app(out, p, "BulletList", &[x]),
            DefinitionList(x) => app(out, p, "DefinitionList", &[x]),
            Header(n, a, x) => app(out, p, "Header", &[n, a, x]),
            HorizontalRule => out.push_str("HorizontalRule"),
            Table(a, c, s, h, b, f) => app(out, p, "Table", &[a, c, s, h, b, f]),
            Figure(a, c, b) => app(out, p, "Figure", &[a, c, b]),
            Div(a, b) => app(out, p, "Div", &[a, b]),
        }
    }
}

/// `fromList [(k,v),...]`
struct FromList<'a>(&'a Meta);
impl Show for FromList<'_> {
    fn show(&self, out: &mut String, atomic: bool) {
        struct Pairs<'a>(&'a Meta);
        impl Show for Pairs<'_> {
            fn show(&self, out: &mut String, _: bool) {
                out.push('[');
                for (i, (k, v)) in self.0.iter().enumerate() {
                    out.push_str(if i > 0 { ",(" } else { "(" });
                    k.show(out, false);
                    out.push(',');
                    v.show(out, false);
                    out.push(')');
                }
                out.push(']');
            }
        }
        app(out, atomic, "fromList", &[&Pairs(self.0)])
    }
}

impl Show for MetaValue {
    fn show(&self, out: &mut String, p: bool) {
        match self {
            MetaValue::MetaMap(m) => app(out, p, "MetaMap", &[&FromList(m)]),
            MetaValue::MetaList(x) => app(out, p, "MetaList", &[x]),
            MetaValue::MetaBool(b) => app(out, p, "MetaBool", &[b]),
            MetaValue::MetaString(s) => app(out, p, "MetaString", &[s]),
            MetaValue::MetaInlines(x) => app(out, p, "MetaInlines", &[x]),
            MetaValue::MetaBlocks(x) => app(out, p, "MetaBlocks", &[x]),
        }
    }
}

impl Show for Pandoc {
    fn show(&self, out: &mut String, p: bool) {
        struct M<'a>(&'a Meta);
        impl Show for M<'_> {
            fn show(&self, out: &mut String, atomic: bool) {
                record(out, atomic, "Meta", &[("unMeta", &FromList(self.0))])
            }
        }
        app(out, p, "Pandoc", &[&M(&self.meta), &self.blocks])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_and_numbers_match_haskell() {
        assert_eq!("a\"\u{e9}1\u{e}H".show_string(), "\"a\\\"\\233\\&1\\SO\\&H\"");
        assert_eq!(show_double(0.01), "1.0e-2");
        assert_eq!(show_double(1e7), "1.0e7");
        assert_eq!(show_double(123.5), "123.5");
        assert_eq!(Block::Header(-1, Attr::empty(), vec![]).show_string(), "Header (-1) (\"\",[],[]) []");
    }
}
