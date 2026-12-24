//! Compiles the collation rules of CLDR (`&C<ch<<<Ch`) to changes of the root table.
//! See <https://unicode.org/reports/tr35/tr35-collation.html#Rules>.

use crate::collate::{Element, Tailoring, PRIMARY_SHIFT};
use panoxide_bib::lang::Lang;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

/// Language tag, tab, rules. See data/collation/tailorings.py.
static RULES: &str = include_str!("../data/collation/tailorings.txt");

const COMMON_SECONDARY: u32 = 0x20 << 8;
const LOWERCASE: u32 = 2 << 8;
const UPPERCASE: u32 = 8 << 8;
/// Between two secondary weights of the root table.
const HALFWAY: u32 = 1 << 7;
/// Distances of primary weights, see `PRIMARY_SHIFT`: from those of the root table, and from other tailored ones.
const PRIMARY_STEPS: [(u32, u32); 2] = [(1 << 15, 1 << 8), (1 << 7, 1)];

pub fn tailoring_for(lang: &Lang) -> Tailoring {
    static TABLE: OnceLock<Vec<(Lang, &str)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let lines = RULES.lines().filter_map(|l| l.split_once('\t'));
        lines.filter_map(|(tag, rules)| Some((Lang::parse(tag)?, rules))).collect()
    });
    let mut t = lang.lookup(table).map(|(_, rules)| compile(rules)).unwrap_or_default();
    if lang.language == "ja" {
        drop_kana(&mut t);
    }
    t
}

/// unicode-collation loses the weights of kana, also with a prolonged sound mark, because its
/// data for them has four levels.
fn drop_kana(t: &mut Tailoring) {
    let kana = [0x3041..=0x3096, 0x309D..=0x309E, 0x30A1..=0x30FA, 0x30FD..=0x30FE, 0xFF66..=0xFF6F, 0xFF71..=0xFF9D];
    for c in kana.into_iter().flatten() {
        let decomposed: Vec<u32> = char::from_u32(c).into_iter().nfd().map(u32::from).collect();
        let marks: &[u32] = match c {
            0x3093 | 0x309D | 0x309E | 0x30F3 | 0x30FD | 0x30FE | 0xFF9D => &[],
            0xFF66.. => &[0x30FC, 0xFF70],
            _ => &[0x30FC],
        };
        for mark in marks {
            let voiced = t.elements(&decomposed[1..]);
            t.insert(decomposed.iter().chain([mark]).copied().collect(), voiced);
        }
        t.insert(vec![c], Vec::new());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Primary,
    Secondary,
    Tertiary,
    Identical,
}

fn normalize(s: &str) -> Vec<u32> {
    s.nfd().map(u32::from).collect()
}

fn compile(rules: &str) -> Tailoring {
    let mut t = Tailoring::default();
    let mut s = Scanner { rest: rules };
    let mut current: Vec<Element> = Vec::new();
    let mut primary_step = PRIMARY_STEPS[0].1;
    loop {
        s.rest = s.rest.trim_start();
        if s.eat("&") {
            s.rest = s.rest.trim_start();
            let mut before = None;
            while let Some(option) = s.option() {
                before = match option {
                    "before 1" => Some(Level::Primary),
                    "before 2" => Some(Level::Secondary),
                    "before 3" => Some(Level::Tertiary),
                    _ => None,
                };
                s.rest = s.rest.trim_start();
            }
            current = t.elements(&normalize(&s.string()));
            primary_step = PRIMARY_STEPS[0].1;
            match before {
                Some(Level::Primary) => {
                    if let Some(e) = current.iter_mut().rfind(|e| e.primary != 0) {
                        let (half, step) = PRIMARY_STEPS[usize::from(e.primary.trailing_zeros() < PRIMARY_SHIFT)];
                        e.primary -= half;
                        primary_step = step;
                    }
                }
                Some(Level::Secondary) => {
                    if let Some(e) = current.iter_mut().rfind(|e| e.secondary != 0) {
                        e.secondary -= HALFWAY;
                    }
                }
                // Before all variants, also when capitals are sorted first.
                Some(_) => current.iter_mut().for_each(|e| e.tertiary = 1 << 8),
                None => {}
            }
        } else if let Some(option) = s.option() {
            if let Some(chars) = option.strip_prefix("suppressContractions ") {
                chars.trim_matches(['[', ']']).chars().for_each(|c| t.suppress_contractions(c.into()));
            }
        } else if let Some(level) = s.relation() {
            let each = s.eat("*");
            s.rest = s.rest.trim_start();
            let string = s.string();
            let expansion = if s.eat("/") { t.elements(&normalize(&s.string())) } else { Vec::new() };
            let mut add = |string: &str| {
                let cps = normalize(string);
                let uppercase = t.elements(&cps).first().is_some_and(|e| e.tertiary >= UPPERCASE);
                step(&mut current, level, primary_step, uppercase);
                t.insert(cps, current.iter().chain(&expansion).copied().collect());
            };
            if each {
                let mut buf = [0; 4];
                string.chars().for_each(|c| add(c.encode_utf8(&mut buf)));
            } else if !string.is_empty() {
                add(&string);
            }
        } else {
            return t;
        }
    }
}

/// The next weights that differ from the current ones at a level.
fn step(elements: &mut Vec<Element>, level: Level, primary_step: u32, uppercase: bool) {
    let last = match level {
        Level::Primary => elements.iter().rposition(|e| e.primary != 0),
        Level::Secondary => elements.iter().rposition(|e| e.secondary != 0),
        Level::Tertiary => elements.iter().rposition(|e| e.tertiary != 0),
        Level::Identical => return,
    };
    let Some(last) = last else {
        elements.push(Element { primary: 0, secondary: COMMON_SECONDARY, tertiary: LOWERCASE, variable: false });
        return;
    };
    elements.truncate(last + 1);
    let e = &mut elements[last];
    match level {
        Level::Primary => {
            *e = Element { primary: e.primary + primary_step, secondary: COMMON_SECONDARY, tertiary: LOWERCASE, ..*e };
        }
        Level::Secondary => {
            e.secondary += 1;
            e.tertiary = LOWERCASE;
        }
        // Capitals keep their weight, on which the option to sort them first depends.
        _ if e.tertiary < LOWERCASE => e.tertiary += 1,
        _ => e.tertiary = (if uppercase { UPPERCASE } else { LOWERCASE }) + (e.tertiary & 0xFF) + 1,
    }
}

struct Scanner<'a> {
    rest: &'a str,
}

impl<'a> Scanner<'a> {
    fn eat(&mut self, s: &str) -> bool {
        let found = self.rest.strip_prefix(s);
        self.rest = found.unwrap_or(self.rest);
        found.is_some()
    }

    fn relation(&mut self) -> Option<Level> {
        if self.eat("=") {
            return Some(Level::Identical);
        }
        let n = self.rest.bytes().take_while(|b| *b == b'<').count();
        self.rest = &self.rest[n..];
        match n {
            0 => None,
            1 => Some(Level::Primary),
            2 => Some(Level::Secondary),
            _ => Some(Level::Tertiary),
        }
    }

    /// `[...]`, which may contain a set.
    fn option(&mut self) -> Option<&'a str> {
        let inner = self.rest.strip_prefix('[')?;
        let mut depth = 1;
        let end = inner.find(|c| {
            depth += i32::from(c == '[') - i32::from(c == ']');
            depth == 0
        })?;
        self.rest = &inner[end + 1..];
        Some(&inner[..end])
    }

    fn string(&mut self) -> String {
        let mut out = String::new();
        let mut quoted = false;
        let mut chars = self.rest.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '\'' if self.rest[i + 1..].starts_with('\'') => {
                    out.push(c);
                    chars.next();
                }
                '\'' => quoted = !quoted,
                '\\' => {
                    let hex = self.rest[i + 1..].strip_prefix('u').and_then(|h| h.get(..4));
                    if let Some(c) = hex.and_then(|h| char::from_u32(u32::from_str_radix(h, 16).ok()?)) {
                        out.push(c);
                        chars.nth(4);
                    } else {
                        out.extend(chars.next().map(|(_, c)| c));
                    }
                }
                '&' | '<' | '=' | '/' | '[' if !quoted => {
                    self.rest = &self.rest[i..];
                    return out;
                }
                c if c.is_whitespace() && !quoted => {
                    self.rest = &self.rest[i..];
                    return out;
                }
                c => out.push(c),
            }
        }
        self.rest = "";
        out
    }
}
