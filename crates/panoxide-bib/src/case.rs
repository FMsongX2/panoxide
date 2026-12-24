// Ported from citeproc 0.14.1 (Haskell), module Citeproc.CaseTransform.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Text-case transformations of single words, given their position in the text.

use crate::lang::Lang;
use crate::unicode::*;

/// Position of a word relative to what precedes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseState {
    Start,
    StartSentence,
    AfterWordEnd,
    AfterWordChar,
    AfterSentenceEndingPunctuation,
    BeforeLastWord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCase {
    Lowercase,
    Uppercase,
    CapitalizeFirst,
    CapitalizeAll,
    SentenceCase,
    TitleCase,
    PreserveCase,
}

/// Runs a case transformation over a sequence of text chunks.
pub struct CaseTransform<'a> {
    pub lang: Option<&'a Lang>,
    pub case: TextCase,
    pub state: CaseState,
}

impl<'a> CaseTransform<'a> {
    pub fn new(lang: Option<&'a Lang>, case: TextCase) -> Self {
        CaseTransform { lang, case, state: CaseState::Start }
    }

    /// Updates the state for a chunk of one character class; returns the state before it.
    pub fn advance(&mut self, chunk: &str) -> CaseState {
        let st = self.state;
        if let Some(c) = chunk.chars().next_back() {
            self.state = match c {
                '.' | '?' | '!' | ':' => CaseState::AfterSentenceEndingPunctuation,
                c if is_alphanum(c) => CaseState::AfterWordChar,
                c if is_space(c) && st == CaseState::AfterSentenceEndingPunctuation => CaseState::StartSentence,
                c if is_word_break(c) => CaseState::AfterWordEnd,
                _ => st,
            };
        }
        st
    }

    /// Transforms a text, advancing the state chunk by chunk.
    pub fn text(&mut self, t: &str) -> String {
        let mut out = String::with_capacity(t.len());
        let mut rest = t;
        while let Some(first) = rest.chars().next() {
            let class = char_class(first);
            let end = if class == CharClass::Other {
                first.len_utf8()
            } else {
                rest.find(|c| char_class(c) != class).unwrap_or(rest.len())
            };
            let (chunk, tail) = rest.split_at(end);
            let st = self.advance(chunk);
            if class == CharClass::Word {
                out.push_str(&self.word(st, chunk));
            } else {
                out.push_str(chunk);
            }
            rest = tail;
        }
        out
    }

    fn word(&self, st: CaseState, w: &str) -> String {
        use CaseState::*;
        let at_start = st == Start || st == StartSentence;
        let all_lower = |w: &str| w.chars().all(is_lower);
        match self.case {
            TextCase::Uppercase => to_upper(self.lang, w),
            TextCase::Lowercase => to_lower(self.lang, w),
            TextCase::PreserveCase => w.to_string(),
            TextCase::CapitalizeAll => {
                if (at_start || st == AfterWordEnd || st == BeforeLastWord) && all_lower(w) {
                    self.capitalize(w)
                } else {
                    w.to_string()
                }
            }
            TextCase::CapitalizeFirst => {
                if st == Start && all_lower(w) {
                    self.capitalize(w)
                } else {
                    w.to_string()
                }
            }
            TextCase::SentenceCase => {
                let capitalized = is_capitalized(w);
                if capitalized && !at_start {
                    to_lower(self.lang, w)
                } else if at_start && (capitalized || all_lower(w)) {
                    self.capitalize(&to_lower(self.lang, w))
                } else {
                    w.to_string()
                }
            }
            TextCase::TitleCase => {
                let long = w.chars().nth(1).is_some();
                if is_mixed_case(w) || w.chars().all(|c| is_upper(c) || !is_letter(c)) {
                    w.to_string()
                } else if at_start || (long && (st == BeforeLastWord || (st == AfterWordEnd && !is_stop_word(w)))) {
                    self.capitalize(&to_lower(self.lang, w))
                } else {
                    w.to_string()
                }
            }
        }
    }

    fn capitalize(&self, w: &str) -> String {
        match w.chars().next() {
            Some(c) => to_upper(self.lang, &w[..c.len_utf8()]) + &w[c.len_utf8()..],
            None => String::new(),
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum CharClass {
    Word,
    Space,
    Punctuation,
    Other,
}

fn char_class(c: char) -> CharClass {
    if is_alphanum(c) {
        CharClass::Word
    } else if is_space(c) {
        CharClass::Space
    } else if is_punctuation(c) {
        CharClass::Punctuation
    } else {
        CharClass::Other
    }
}

pub fn is_word_break(c: char) -> bool {
    matches!(c, '-' | '/' | '\u{2013}' | '\u{2014}') || is_space(c)
}

fn is_capitalized(w: &str) -> bool {
    let mut cs = w.chars();
    cs.next().is_some_and(is_upper) && cs.all(is_lower)
}

fn is_mixed_case(w: &str) -> bool {
    w.chars().any(is_upper) && w.chars().any(is_lower)
}

fn is_stop_word(w: &str) -> bool {
    matches!(
        w,
        "a" | "an"
            | "and"
            | "as"
            | "at"
            | "but"
            | "by"
            | "down"
            | "for"
            | "from"
            | "in"
            | "into"
            | "nor"
            | "of"
            | "on"
            | "onto"
            | "or"
            | "over"
            | "so"
            | "the"
            | "till"
            | "to"
            | "up"
            | "via"
            | "with"
            | "yet"
            | "about"
            | "van"
            | "von"
            | "de"
            | "d"
            | "l"
    )
}
