// Ported from unicode-collation 0.1.3.7 (Haskell), modules Text.Collate.Collation and
// Text.Collate.Collator. Copyright (c) 2021, John MacFarlane. BSD-2-Clause; see
// licenses/unicode-collation.txt. The data comes from Unicode; see data/collation/LICENSE.

//! Unicode collation (UTS #10) with punctuation considered last ("shifted").

use crate::tailor::tailoring_for;
use panoxide_bib::lang::Lang;
use std::collections::HashMap;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::UnicodeNormalization;

/// Primary weights are scaled so that tailorings fit between those of the root table, by more
/// than the 256 of the others because tailorings can build on tailorings.
pub const PRIMARY_SHIFT: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Element {
    pub primary: u32,
    pub secondary: u32,
    pub tertiary: u32,
    pub variable: bool,
}

/// Compared level by level; 0 separates the levels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SortKey(Vec<u32>);

/// Root table (DUCET 13.0): sorted keys and packed elements. See data/collation/generate.py.
static DUCET: &[u8] = include_bytes!("../data/collation/ducet.bin");

const HEADER: usize = 12;
/// Code point (3 bytes), element offset (2 bytes), element count (1 byte).
const SINGLE: usize = 6;
/// Three code points (3 bytes each, padded with 0), offset and count.
const CONTRACTION: usize = 12;
/// Primary and secondary (2 bytes each), tertiary with the variable flag in the high bit.
const ELEMENT: usize = 5;

struct Root {
    singles: &'static [u8],
    contractions: &'static [u8],
    elements: &'static [u8],
}

fn number(b: &[u8]) -> u32 {
    b.iter().fold(0, |n, b| n << 8 | u32::from(*b))
}

fn search(table: &'static [u8], size: usize, key: &[u8]) -> Option<&'static [u8]> {
    let (mut lo, mut hi) = (0, table.len() / size);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let row = &table[mid * size..(mid + 1) * size];
        match row[..key.len()].cmp(key) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(row),
        }
    }
    None
}

impl Root {
    fn get() -> Root {
        let n = number(&DUCET[0..4]) as usize * SINGLE;
        let m = number(&DUCET[4..8]) as usize * CONTRACTION;
        let body = &DUCET[HEADER..];
        Root { singles: &body[..n], contractions: &body[n..n + m], elements: &body[n + m..] }
    }

    fn unpack(&self, row: &[u8]) -> Vec<Element> {
        let (off, n) = row.split_at(row.len() - 1);
        let off = number(&off[off.len() - 2..]) as usize * ELEMENT;
        self.elements[off..off + n[0] as usize * ELEMENT]
            .chunks(ELEMENT)
            .map(|e| Element {
                primary: number(&e[0..2]) << PRIMARY_SHIFT,
                secondary: number(&e[2..4]) << 8,
                tertiary: u32::from(e[4] & 0x7F) << 8,
                variable: e[4] & 0x80 != 0,
            })
            .collect()
    }

    fn lookup(&self, cps: &[u32]) -> Option<Vec<Element>> {
        let key: Vec<u8> = cps.iter().flat_map(|c| c.to_be_bytes().into_iter().skip(1)).collect();
        match cps.len() {
            1 => search(self.singles, SINGLE, &key).map(|r| self.unpack(r)),
            2 | 3 => {
                let mut key = key;
                key.resize(9, 0);
                search(self.contractions, CONTRACTION, &key).map(|r| self.unpack(r))
            }
            _ => None,
        }
    }

    fn starts_contraction(&self, c: u32) -> bool {
        search(self.contractions, CONTRACTION, &c.to_be_bytes()[1..]).is_some()
    }
}

/// Changes a language makes to the root table.
#[derive(Default)]
pub struct Tailoring {
    entries: HashMap<Vec<u32>, Vec<Element>>,
    /// Longest contraction, by first code point.
    contractions: HashMap<u32, usize>,
    /// First code points of root contractions that do not apply.
    suppressed: Vec<u32>,
}

impl Tailoring {
    pub fn insert(&mut self, cps: Vec<u32>, elements: Vec<Element>) {
        if cps.len() > 1 {
            let n = self.contractions.entry(cps[0]).or_default();
            *n = cps.len().max(*n);
        }
        self.entries.insert(cps, elements);
    }

    pub fn suppress_contractions(&mut self, first: u32) {
        self.suppressed.push(first);
    }

    pub fn lookup(&self, cps: &[u32]) -> Option<Vec<Element>> {
        if let Some(e) = self.entries.get(cps) {
            return Some(e.clone());
        }
        if cps.len() > 1 && self.suppressed.contains(&cps[0]) {
            return None;
        }
        Root::get().lookup(cps)
    }

    /// Collation elements of normalized text.
    pub fn elements(&self, cps: &[u32]) -> Vec<Element> {
        let root = Root::get();
        let mut out = Vec::with_capacity(cps.len());
        let mut rest = cps.to_vec();
        let mut pos = 0;
        while pos < rest.len() {
            let c = rest[pos];
            let mut longest = self.contractions.get(&c).copied().unwrap_or(1);
            if root.starts_contraction(c) {
                longest = longest.max(3);
            }
            let longest = longest.min(rest.len() - pos);
            let found = (1..=longest).rev().find_map(|n| Some((n, self.lookup(&rest[pos..pos + n])?)));
            let Some((n, mut elements)) = found else {
                out.extend(implicit_weights(c));
                pos += 1;
                continue;
            };
            let mut matched = rest[pos..pos + n].to_vec();
            pos += n;
            // Unblocked combining marks further on can extend the match.
            let mut ccc = 0;
            let marks = rest[pos..]
                .iter()
                .take_while(|c| {
                    let k = combining_class(**c);
                    std::mem::replace(&mut ccc, k) < k
                })
                .count();
            let mut end = pos + marks;
            let mut i = pos;
            while i < end {
                matched.push(rest[i]);
                match self.lookup(&matched) {
                    Some(e) => {
                        elements = e;
                        rest.remove(i);
                        end -= 1;
                        i = pos;
                    }
                    None => {
                        matched.pop();
                        i += 1;
                    }
                }
            }
            out.extend(elements);
        }
        out
    }
}

fn combining_class(c: u32) -> u8 {
    char::from_u32(c).map_or(0, canonical_combining_class)
}

/// Weights of characters without an entry (mostly CJK ideographs).
fn implicit_weights(c: u32) -> [Element; 2] {
    let core_han = matches!(c, 0x4E00..=0x9FFC
        | 0xFA0E..=0xFA0F | 0xFA11 | 0xFA13..=0xFA14 | 0xFA1F | 0xFA21 | 0xFA23..=0xFA24 | 0xFA27..=0xFA29);
    let other_han = matches!(c, 0x3400..=0x4DBF
        | 0x20000..=0x2A6DD | 0x2A700..=0x2B734 | 0x2B740..=0x2B81D | 0x2B820..=0x2CEA1 | 0x2CEB0..=0x2EBE0
        | 0x30000..=0x3134A);
    let (a, b) = match c {
        0x17000..=0x18AFF | 0x18D00..=0x18D8F => (0xFB00, c - 0x17000),
        0x1B170..=0x1B2FF => (0xFB01, c - 0x1B170),
        0x18B00..=0x18CFF => (0xFB02, c - 0x18B00),
        _ if core_han => (0xFB40 + (c >> 15), c & 0x7FFF),
        _ if other_han => (0xFB80 + (c >> 15), c & 0x7FFF),
        _ => (0xFBC0 + (c >> 15), c & 0x7FFF),
    };
    let element = |primary, secondary, tertiary| Element { primary, secondary, tertiary, variable: false };
    [element(a << PRIMARY_SHIFT, 0x20 << 8, 2 << 8), element((b | 0x8000) << PRIMARY_SHIFT, 0, 0)]
}

/// Compares text according to the rules of a language.
pub struct Collator {
    tailoring: Tailoring,
    /// Compare accents from the end of the word.
    french_accents: bool,
    upper_first: bool,
    ignore_punctuation: bool,
}

impl Collator {
    pub fn for_lang(lang: Option<&Lang>) -> Collator {
        let default = Lang::default();
        let lang = lang.unwrap_or(&default);
        let kw = |k| lang.unicode_keyword(k);
        let l = lang.language.as_str();
        Collator {
            tailoring: tailoring_for(lang),
            french_accents: match kw("kb") {
                Some(v) => v.is_empty() || v == "true",
                None => l == "cu" || (l == "fr" && lang.region.as_deref() == Some("CA")),
            },
            upper_first: match kw("kf") {
                Some(v) => v.is_empty() || v == "upper",
                None => matches!(l, "mt" | "da" | "cu"),
            },
            ignore_punctuation: matches!(kw("ka"), None | Some("shifted")),
        }
    }

    pub fn sort_key(&self, s: &str) -> SortKey {
        let cps: Vec<u32> = s.nfd().map(u32::from).collect();
        let elements = self.tailoring.elements(&cps);
        let mut key: Vec<u32> = Vec::with_capacity(elements.len() * 4 + 3);
        let mut levels: [Vec<u32>; 3] = Default::default();
        // Variable elements only count at the fourth level, and so do the marks after them.
        let mut after_variable = false;
        for e in elements {
            let mut fourth = u32::MAX;
            if self.ignore_punctuation {
                if e.variable {
                    after_variable = true;
                    levels[2].push(e.primary);
                    continue;
                }
                if e.primary == 0 && after_variable {
                    continue;
                }
                after_variable = false;
            } else {
                fourth = 0;
            }
            if e.primary != 0 {
                key.push(e.primary);
            }
            if e.secondary != 0 {
                levels[0].push(e.secondary);
            }
            if e.tertiary != 0 {
                levels[1].push(match e.tertiary >> 8 {
                    2 if self.upper_first => 8 << 8 | (e.tertiary & 0xFF),
                    8 if self.upper_first => 2 << 8 | (e.tertiary & 0xFF),
                    _ => e.tertiary,
                });
            }
            if fourth != 0 && (e.primary, e.secondary, e.tertiary) != (0, 0, 0) {
                levels[2].push(fourth);
            }
        }
        if self.french_accents {
            levels[0].reverse();
        }
        for (i, l) in levels.iter().enumerate() {
            if i < 2 || !l.is_empty() {
                key.push(0);
                key.extend(l.iter().filter(|w| **w != 0));
            }
        }
        SortKey(key)
    }
}
