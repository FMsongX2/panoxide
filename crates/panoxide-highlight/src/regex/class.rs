//! Character classes.

use unicode_properties::{GeneralCategory as G, UnicodeGeneralCategory};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Digit,
    Word,
    Space,
    Blank,
    Horizontal,
    Alpha,
    Alnum,
    Upper,
    Punct,
    Graph,
    Print,
    Ascii,
    HexDigit,
    /// A Unicode general category or group, e.g. `Lu`, `L`.
    Category(&'static str),
    /// An unknown property: matches nothing.
    Nothing,
}

const CATEGORIES: [&str; 37] = [
    "L", "M", "N", "P", "S", "Z", "C", "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No", "Pc", "Pd",
    "Ps", "Pe", "Pi", "Pf", "Po", "Sm", "Sc", "Sk", "So", "Zs", "Zl", "Zp", "Cc", "Cf", "Cs", "Co", "Cn",
];

fn category(c: char) -> &'static str {
    match c.general_category() {
        G::UppercaseLetter => "Lu",
        G::LowercaseLetter => "Ll",
        G::TitlecaseLetter => "Lt",
        G::ModifierLetter => "Lm",
        G::OtherLetter => "Lo",
        G::NonspacingMark => "Mn",
        G::SpacingMark => "Mc",
        G::EnclosingMark => "Me",
        G::DecimalNumber => "Nd",
        G::LetterNumber => "Nl",
        G::OtherNumber => "No",
        G::ConnectorPunctuation => "Pc",
        G::DashPunctuation => "Pd",
        G::OpenPunctuation => "Ps",
        G::ClosePunctuation => "Pe",
        G::InitialPunctuation => "Pi",
        G::FinalPunctuation => "Pf",
        G::OtherPunctuation => "Po",
        G::MathSymbol => "Sm",
        G::CurrencySymbol => "Sc",
        G::ModifierSymbol => "Sk",
        G::OtherSymbol => "So",
        G::SpaceSeparator => "Zs",
        G::LineSeparator => "Zl",
        G::ParagraphSeparator => "Zp",
        G::Control => "Cc",
        G::Format => "Cf",
        G::Surrogate => "Cs",
        G::PrivateUse => "Co",
        G::Unassigned => "Cn",
    }
}

/// Letters and numbers of any script.
pub fn is_alnum(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    matches!(category(c).as_bytes()[0], b'L' | b'N')
}

pub fn is_word(c: char) -> bool {
    is_alnum(c) || if c.is_ascii() { c == '_' } else { category(c) == "Pc" }
}

pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r') || !c.is_ascii() && category(c) == "Zs"
}

/// Lowercase by single-character mappings, which is how case is ignored.
pub fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Class {
    pub fn property(name: &str) -> Class {
        CATEGORIES.iter().find(|c| **c == name).map_or(Class::Nothing, |c| Class::Category(c))
    }

    pub fn posix(name: &str) -> Option<Class> {
        Some(match name {
            "alpha" => Class::Alpha,
            "digit" => Class::Digit,
            "alnum" => Class::Alnum,
            "upper" => Class::Upper,
            "lower" => Class::Category("Ll"),
            "space" => Class::Space,
            "blank" => Class::Blank,
            "punct" => Class::Punct,
            "graph" => Class::Graph,
            "print" => Class::Print,
            "word" => Class::Word,
            "ascii" => Class::Ascii,
            "xdigit" => Class::HexDigit,
            "cntrl" => Class::Category("Cc"),
            _ => return None,
        })
    }

    pub fn contains(self, c: char) -> bool {
        match self {
            Class::Digit => c.is_ascii_digit(),
            Class::HexDigit => c.is_ascii_hexdigit(),
            Class::Word => is_word(c),
            Class::Space => is_space(c),
            Class::Blank => c == '\t' || c == ' ' || !c.is_ascii() && category(c) == "Zs",
            Class::Horizontal => c == '\u{180e}' || Class::Blank.contains(c),
            Class::Alpha => category(c).starts_with('L'),
            Class::Alnum => is_alnum(c),
            Class::Upper => matches!(category(c), "Lu" | "Lt"),
            Class::Punct => category(c).starts_with('P'),
            Class::Graph => matches!(category(c).as_bytes()[0], b'L' | b'M' | b'N' | b'P' | b'S'),
            Class::Print => Class::Graph.contains(c) || category(c) == "Zs",
            Class::Ascii => c.is_ascii(),
            Class::Category(name) => category(c).starts_with(name),
            Class::Nothing => false,
        }
    }
}

/// A bracket expression or class escape.
#[derive(Debug, Clone, Default)]
pub struct Set {
    pub negated: bool,
    pub ignore_case: bool,
    pub ranges: Vec<(char, char)>,
    /// Classes with their own negation (`\W`, `[:^alpha:]`).
    pub classes: Vec<(Class, bool)>,
    /// Membership of ASCII characters, computed once by [`Set::seal`].
    pub ascii: u128,
}

impl Set {
    pub fn class(class: Class, negated: bool) -> Set {
        let mut s = Set { classes: vec![(class, negated)], ..Set::default() };
        s.seal();
        s
    }

    pub fn seal(&mut self) {
        self.ascii = (0..128u8).filter(|b| self.lookup(*b as char)).fold(0, |m, b| m | 1 << b);
    }

    pub fn ascii(&self) -> u128 {
        self.ascii
    }

    pub fn contains(&self, c: char) -> bool {
        if c.is_ascii() {
            self.ascii >> (c as u32) & 1 == 1
        } else {
            self.lookup(c)
        }
    }

    fn lookup(&self, c: char) -> bool {
        let listed = |c: char| {
            self.ranges.iter().any(|&(a, b)| a <= c && c <= b) || self.classes.iter().any(|&(k, n)| k.contains(c) != n)
        };
        let found = listed(c)
            || self.ignore_case && {
                let mut up = c.to_uppercase();
                listed(fold(c)) || up.len() == 1 && up.next().is_some_and(listed)
            };
        found != self.negated
    }
}
