//! The encoding of the Symbol font, for characters inserted as `<w:sym>`.

const LOW: &str =
    " !∀#∃%&∋()∗+,−./0123456789:;<=>?≅ΑΒΧ∆ΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥς\u{2126}ΞΨΖ[∴]⊥_\u{f8e5}αβχδεφγηιϕκλμνοπθρστυϖωξψζ{|}∼";
const HIGH: &str = "€ϒ′≤∕∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…\u{f8e6}\u{f8e7}↵ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇\u{f6da}\u{f6d9}\u{f6db}∏√⋅¬∧∨⇔⇐⇑⇒⇓◊〈\u{f8e8}\u{f8e9}\u{f8ea}∑\u{f8eb}\u{f8ec}\u{f8ed}\u{f8ee}\u{f8ef}\u{f8f0}\u{f8f1}\u{f8f2}\u{f8f3}\u{f8f4}";
const LAST: &str = "〉∫⌠\u{f8f5}⌡\u{f8f6}\u{f8f7}\u{f8f8}\u{f8f9}\u{f8fa}\u{f8fb}\u{f8fc}\u{f8fd}\u{f8fe}";

/// Character for a code point given in hexadecimal, usually in the private
/// use area from F000.
pub fn character(code: &str) -> Option<char> {
    let code = u32::from_str_radix(code, 16).ok()?;
    let code = code.checked_sub(0xf000).unwrap_or(code);
    let (table, first) = match code {
        0x20..=0x7e => (LOW, 0x20),
        0xa0..=0xef => (HIGH, 0xa0),
        0xf1..=0xfe => (LAST, 0xf1),
        _ => return None,
    };
    table.chars().nth((code - first) as usize)
}
