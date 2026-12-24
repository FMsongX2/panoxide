//! Mathematical alphanumeric symbols (Unicode block U+1D400..U+1D7FF and the
//! letterlike characters that fill its gaps).

use crate::ast::Style;

struct Alphabet {
    upper: u32,
    lower: u32,
    /// 0 when the alphabet has no digits.
    digits: u32,
    /// 0 when the alphabet has no Greek letters.
    greek: u32,
}

fn alphabet(style: Style) -> Option<Alphabet> {
    let (upper, digits, greek) = match style {
        Style::Normal => return None,
        Style::Bold | Style::BoldRoman => (0x1D400, 0x1D7CE, 0x1D6A8),
        Style::Italic => (0x1D434, 0, 0x1D6E2),
        Style::BoldItalic => (0x1D468, 0, 0x1D71C),
        Style::Script => (0x1D49C, 0, 0),
        Style::BoldScript => (0x1D4D0, 0, 0),
        Style::Fraktur => (0x1D504, 0, 0),
        Style::DoubleStruck => (0x1D538, 0x1D7D8, 0),
        Style::BoldFraktur => (0x1D56C, 0, 0),
        Style::Sans => (0x1D5A0, 0x1D7E2, 0),
        Style::SansBold => (0x1D5D4, 0x1D7EC, 0x1D756),
        Style::SansItalic => (0x1D608, 0, 0),
        Style::SansBoldItalic => (0x1D63C, 0, 0x1D790),
        Style::Mono => (0x1D670, 0x1D7F6, 0),
    };
    Some(Alphabet {
        upper,
        lower: upper + 26,
        digits,
        greek,
    })
}

/// Reserved code points of the block and the characters used instead.
const HOLES: [(u32, char); 24] = [
    (0x1D455, 'ℎ'),
    (0x1D49D, 'ℬ'),
    (0x1D4A0, 'ℰ'),
    (0x1D4A1, 'ℱ'),
    (0x1D4A3, 'ℋ'),
    (0x1D4A4, 'ℐ'),
    (0x1D4A7, 'ℒ'),
    (0x1D4A8, 'ℳ'),
    (0x1D4AD, 'ℛ'),
    (0x1D4BA, 'ℯ'),
    (0x1D4BC, 'ℊ'),
    (0x1D4C4, 'ℴ'),
    (0x1D506, 'ℭ'),
    (0x1D50B, 'ℌ'),
    (0x1D50C, 'ℑ'),
    (0x1D515, 'ℜ'),
    (0x1D51D, 'ℨ'),
    (0x1D53A, 'ℂ'),
    (0x1D53F, 'ℍ'),
    (0x1D545, 'ℕ'),
    (0x1D547, 'ℙ'),
    (0x1D548, 'ℚ'),
    (0x1D549, 'ℝ'),
    (0x1D551, 'ℤ'),
];

fn fill(cp: u32) -> char {
    match HOLES.binary_search_by(|h| h.0.cmp(&cp)) {
        Ok(i) => HOLES[i].1,
        Err(_) => char::from_u32(cp).unwrap_or('\u{fffd}'),
    }
}

/// Position of a Greek letter or variant inside a 58-character Greek alphabet.
fn greek_offset(c: char) -> Option<u32> {
    Some(match c {
        'Α'..='Ρ' | 'Σ'..='Ω' => c as u32 - 0x391,
        'ϴ' => 17,
        '∇' => 25,
        'α'..='ω' => c as u32 - 0x3B1 + 26,
        '∂' => 51,
        'ϵ' => 52,
        'ϑ' => 53,
        'ϰ' => 54,
        'ϕ' => 55,
        'ϱ' => 56,
        'ϖ' => 57,
        _ => return None,
    })
}

const GREEK: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡϴΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";

/// The character `c` in the given alphabet, or `c` itself.
pub fn styled(style: Style, c: char) -> char {
    let Some(a) = alphabet(style) else { return c };
    match c {
        'A'..='Z' => return fill(a.upper + (c as u32 - 'A' as u32)),
        'a'..='z' => return fill(a.lower + (c as u32 - 'a' as u32)),
        '0'..='9' if a.digits != 0 => return fill(a.digits + (c as u32 - '0' as u32)),
        _ => {}
    }
    if style == Style::DoubleStruck {
        return match c {
            'Γ' => 'ℾ',
            'Π' => 'ℿ',
            'π' => 'ℼ',
            'γ' => 'ℽ',
            '∑' => '⅀',
            _ => c,
        };
    }
    match greek_offset(c) {
        Some(o) if a.greek != 0 => fill(a.greek + o),
        _ => c,
    }
}

pub fn styled_str(style: Style, s: &str) -> String {
    s.chars().map(|c| styled(style, c)).collect()
}

const STYLES: [Style; 13] = [
    Style::Bold,
    Style::Italic,
    Style::BoldItalic,
    Style::Script,
    Style::BoldScript,
    Style::Fraktur,
    Style::DoubleStruck,
    Style::BoldFraktur,
    Style::Sans,
    Style::SansBold,
    Style::SansItalic,
    Style::SansBoldItalic,
    Style::Mono,
];

/// Inverse of [`styled`]: alphabet and plain character.
pub fn unstyled(c: char) -> Option<(Style, char)> {
    let cp = c as u32;
    let cp = match HOLES.iter().find(|h| h.1 == c) {
        Some(h) => h.0,
        None if (0x1D400..0x1D800).contains(&cp) => cp,
        None => {
            return match c {
                'ℾ' => Some((Style::DoubleStruck, 'Γ')),
                'ℿ' => Some((Style::DoubleStruck, 'Π')),
                'ℼ' => Some((Style::DoubleStruck, 'π')),
                'ℽ' => Some((Style::DoubleStruck, 'γ')),
                _ => None,
            }
        }
    };
    for style in STYLES {
        let a = alphabet(style)?;
        let at = |start: u32, base: char| char::from_u32(cp - start + base as u32);
        if (a.upper..a.upper + 26).contains(&cp) {
            return Some((style, at(a.upper, 'A')?));
        }
        if (a.lower..a.lower + 26).contains(&cp) {
            return Some((style, at(a.lower, 'a')?));
        }
        if a.digits != 0 && (a.digits..a.digits + 10).contains(&cp) {
            return Some((style, at(a.digits, '0')?));
        }
        if a.greek != 0 && (a.greek..a.greek + 58).contains(&cp) {
            return Some((style, GREEK.chars().nth((cp - a.greek) as usize)?));
        }
    }
    None
}
