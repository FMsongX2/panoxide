//! Display width of text in a monospace font.
//!
//! Ported from doclayout 0.6.1 (`Text.DocLayout`, narrow context).
//! Copyright (C) 2010-2019 John MacFarlane. License: BSD-3-Clause.

use crate::tables::{EMOJI, WIDTHS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Width {
    Narrow,
    Wide,
    Combining,
    Control,
}

/// Running width of a string. An emoji sequence keeps a tentative width that
/// modifiers and joiners can still change.
pub(crate) struct Measure {
    first: bool,
    total: isize,
    last: char,
    tentative: isize,
}

fn emoji(c: char) -> Option<(bool, bool)> {
    EMOJI.binary_search_by_key(&(c as u32), |e| e.0).ok().map(|i| (EMOJI[i].1, EMOJI[i].2))
}

fn is_skin_tone(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

impl Measure {
    pub fn new() -> Self {
        Measure { first: true, total: 0, last: ' ', tentative: 0 }
    }

    pub fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            self.push(c);
        }
    }

    pub fn push(&mut self, c: char) {
        let width = match c {
            ' '..='~' => 1,
            '\u{200D}' => {
                if emoji(self.last).is_some() || self.last == '\u{FE0F}' || is_skin_tone(self.last) {
                    // The next emoji replaces this one; the total may go negative until it is read.
                    self.total -= 2;
                    self.last = c;
                    self.tentative = 2;
                    self.first = false;
                    return;
                }
                0
            }
            '\u{FE0F}' => match emoji(self.last) {
                Some((true, _)) => return self.modify(c),
                _ => 0,
            },
            '\u{1F3FB}'..='\u{1F3FF}' => match emoji(self.last) {
                Some((_, true)) => return self.modify(c),
                _ => 2,
            },
            _ => match WIDTHS[WIDTHS.partition_point(|w| w.0 <= c as u32) - 1].1 {
                Width::Narrow => 1,
                Width::Wide => 2,
                Width::Combining => isize::from(self.first),
                Width::Control => 0,
            },
        };
        self.total += self.tentative;
        self.tentative = width;
        self.last = c;
        self.first = false;
    }

    fn modify(&mut self, c: char) {
        self.last = c;
        self.tentative = 2;
        self.first = false;
    }

    pub fn finish(&self) -> usize {
        (self.total + self.tentative).max(0) as usize
    }
}

/// Width of a string: combining characters count 0, East Asian wide characters 2.
pub fn real_length(s: &str) -> usize {
    if s.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return s.len();
    }
    let mut m = Measure::new();
    m.push_str(s);
    m.finish()
}

/// Width of a single character: 0, 1 or 2.
pub fn char_width(c: char) -> usize {
    let mut m = Measure { first: false, ..Measure::new() };
    m.push(c);
    m.finish()
}
