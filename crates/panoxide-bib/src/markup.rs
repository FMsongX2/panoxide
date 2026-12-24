// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Types (parseCslJson).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Parser for the markup allowed in CSL JSON strings.

use crate::case::TextCase;
use crate::lang::Lang;
use crate::output::*;
use crate::unicode::is_alphanum;
use std::collections::HashMap;

/// Parses CSL JSON markup and quotation marks into any output type.
pub fn parse_csl_json<O: CiteprocOutput>(quotes: &Quotes, lang: Option<&Lang>, t: &str) -> O {
    let mut p = Parser {
        s: t,
        quotes,
        lang,
        quote_chars: [&quotes.outer.0, &quotes.outer.1, &quotes.inner.0, &quotes.inner.1]
            .into_iter()
            .flat_map(|s| s.chars())
            .collect(),
        failed: HashMap::new(),
    };
    let mut out = O::default();
    let mut pos = 0;
    while pos < t.len() {
        let (x, next) = p.item(pos, 0);
        out.append(x);
        pos = next;
    }
    out
}

/// Nesting beyond this depth is treated as literal text.
const MAX_DEPTH: usize = 100;

struct Parser<'a> {
    s: &'a str,
    quotes: &'a Quotes,
    lang: Option<&'a Lang>,
    quote_chars: Vec<char>,
    /// Openers (position, closing string) known to have no closing string.
    failed: HashMap<(usize, &'a str), ()>,
}

type Parsed<O> = Option<(O, usize)>;

const TAGS: &[(&[&str], &str, Tag)] = &[
    (&["<i>"], "</i>", Tag::Italic),
    (&["<b>"], "</b>", Tag::Bold),
    (&["<u>"], "</u>", Tag::Underline),
    (&["<span", " ", "class=\"nodecor\"", " ", ">"], "</span>", Tag::NoDecoration),
    (&["<span", " ", "style=\"font-variant:", " ", "small-caps;", " ", "\"", " ", ">"], "</span>", Tag::SmallCaps),
    (&["<sc>"], "</sc>", Tag::SmallCaps),
    (&["<sup>"], "</sup>", Tag::Sup),
    (&["<sub>"], "</sub>", Tag::Sub),
    (&["<span", " ", "class=\"baseline\">"], "</span>", Tag::Baseline),
    (&["<span", " ", "class=\"nocase\"", " ", ">"], "</span>", Tag::NoCase),
];

#[derive(Clone, Copy)]
enum Tag {
    Italic,
    Bold,
    Underline,
    NoDecoration,
    SmallCaps,
    Sup,
    Sub,
    Baseline,
    NoCase,
}

impl<'a> Parser<'a> {
    fn is_special(&self, c: char) -> bool {
        matches!(c, '<' | '>' | '\'' | '"' | '’')
            || (!c.is_ascii() && (self.quote_chars.contains(&c) || superscript_char(c).is_some()))
    }

    fn item<O: CiteprocOutput>(&mut self, pos: usize, depth: usize) -> (O, usize) {
        let rest = &self.s[pos..];
        let c = rest.chars().next().expect("item is called before the end");
        if !self.is_special(c) {
            let word = is_alphanum(c);
            let len = rest.find(|c| is_alphanum(c) != word || self.is_special(c)).unwrap_or(rest.len());
            let mut end = pos + len;
            let mut chunk = rest[..len].to_string();
            if word {
                let mut after = rest[len..].chars();
                if let Some(a @ ('\'' | '’')) = after.next() {
                    let tail = after.as_str();
                    let n = tail.find(|c| !is_alphanum(c)).unwrap_or(tail.len());
                    if n > 0 {
                        chunk.push('’');
                        chunk.push_str(&tail[..n]);
                        end += a.len_utf8() + n;
                    }
                }
            }
            return (O::from_text(&narrow_spaces(chunk)), end);
        }
        if depth < MAX_DEPTH {
            if let Some(r) = self.quoted(pos, depth) {
                return r;
            }
            if c == '<' {
                if let Some(r) = self.tag(pos, depth) {
                    return r;
                }
            }
        }
        let t = if matches!(c, '\'' | '’') { O::from_text("’") } else { O::from_text(&rest[..c.len_utf8()]) };
        (t, pos + c.len_utf8())
    }

    fn quoted<O: CiteprocOutput>(&mut self, pos: usize, depth: usize) -> Parsed<O> {
        let quotes = self.quotes;
        let rest = &self.s[pos..];
        let candidates: [(&str, &'a str); 4] = [
            ("\"", "\""),
            ("'", "'"),
            (&quotes.outer.0, &quotes.outer.1),
            (&quotes.inner.0, &quotes.inner.1),
        ];
        let (open, close) = candidates.into_iter().find(|(o, c)| !c.is_empty() && !o.is_empty() && rest.starts_with(o))?;
        let next = rest[open.len()..].chars().next()?;
        if matches!(next, ' ' | '\t' | '\n' | '\r') || close.strip_prefix(next) == Some("") {
            return None;
        }
        let (x, end) = self.until(pos + open.len(), close, depth)?;
        Some((O::quoted(x), end))
    }

    fn tag<O: CiteprocOutput>(&mut self, pos: usize, depth: usize) -> Parsed<O> {
        for &(open, close, tag) in TAGS {
            let mut p = pos;
            let matched = open.iter().all(|part| {
                let rest = &self.s[p..];
                if *part == " " {
                    p += rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len();
                    true
                } else if rest.starts_with(part) {
                    p += part.len();
                    true
                } else {
                    false
                }
            });
            if !matched {
                continue;
            }
            if let Some((x, end)) = self.until::<O>(p, close, depth) {
                let x = match tag {
                    Tag::Italic => x.font_style(FontStyle::Italic),
                    Tag::Bold => x.font_weight(FontWeight::Bold),
                    Tag::Underline => x.text_decoration(TextDecoration::Underline),
                    Tag::NoDecoration => x.text_decoration(TextDecoration::None),
                    Tag::SmallCaps => x.font_variant(FontVariant::SmallCaps),
                    Tag::Sup => x.vertical_align(VerticalAlign::Sup),
                    Tag::Sub => x.vertical_align(VerticalAlign::Sub),
                    Tag::Baseline => x.vertical_align(VerticalAlign::Baseline),
                    Tag::NoCase => x.text_case(self.lang, TextCase::PreserveCase),
                };
                return Some((x, end));
            }
        }
        None
    }

    /// Items up to the closing string.
    fn until<O: CiteprocOutput>(&mut self, start: usize, close: &'a str, depth: usize) -> Parsed<O> {
        if self.failed.contains_key(&(start, close)) || !self.s[start..].contains(close) {
            return None;
        }
        let mut out = O::default();
        let mut pos = start;
        while pos < self.s.len() {
            if self.s[pos..].starts_with(close) {
                return Some((out, pos + close.len()));
            }
            let (x, next) = self.item(pos, depth + 1);
            out.append(x);
            pos = next;
        }
        self.failed.insert((start, close), ());
        None
    }
}

fn narrow_spaces(t: String) -> String {
    if !t.contains(' ') || !t.contains([';', '?', '!', '»', '«']) {
        return t;
    }
    t.replace(" ;", "\u{202F};")
        .replace(" ?", "\u{202F}?")
        .replace(" !", "\u{202F}!")
        .replace(" »", "\u{202F}»")
        .replace("« ", "«\u{202F}")
}

/// Plain text equivalent of a superscript character.
pub fn superscript_char(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{AA}' => "a",
        '\u{B2}' => "2",
        '\u{B3}' => "3",
        '\u{B9}' => "1",
        '\u{BA}' => "o",
        '\u{2B0}' => "h",
        '\u{2B1}' => "\u{266}",
        '\u{2B2}' => "j",
        '\u{2B3}' => "r",
        '\u{2B4}' => "\u{279}",
        '\u{2B5}' => "\u{27B}",
        '\u{2B6}' => "\u{281}",
        '\u{2B7}' => "w",
        '\u{2B8}' => "y",
        '\u{2C0}' => "\u{294}",
        '\u{2C1}' => "\u{295}",
        '\u{2E0}' => "\u{263}",
        '\u{2E1}' => "l",
        '\u{2E2}' => "s",
        '\u{2E3}' => "x",
        '\u{2E4}' => "\u{295}",
        '\u{6E5}' => "\u{648}",
        '\u{6E6}' => "\u{64A}",
        '\u{1D2C}' => "A",
        '\u{1D2D}' => "Æ",
        '\u{1D2E}' => "B",
        '\u{1D30}' => "D",
        '\u{1D31}' => "E",
        '\u{1D32}' => "Ǝ",
        '\u{1D33}' => "G",
        '\u{1D34}' => "H",
        '\u{1D35}' => "I",
        '\u{1D36}' => "J",
        '\u{1D37}' => "K",
        '\u{1D38}' => "L",
        '\u{1D39}' => "M",
        '\u{1D3A}' => "N",
        '\u{1D3C}' => "O",
        '\u{1D3D}' => "Ȣ",
        '\u{1D3E}' => "P",
        '\u{1D3F}' => "R",
        '\u{1D40}' => "T",
        '\u{1D41}' => "U",
        '\u{1D42}' => "W",
        '\u{1D43}' => "a",
        '\u{1D44}' => "\u{250}",
        '\u{1D45}' => "\u{251}",
        '\u{1D46}' => "\u{1D02}",
        '\u{1D47}' => "b",
        '\u{1D48}' => "d",
        '\u{1D49}' => "e",
        '\u{1D4A}' => "\u{259}",
        '\u{1D4B}' => "\u{25B}",
        '\u{1D4C}' => "\u{25C}",
        '\u{1D4D}' => "g",
        '\u{1D4F}' => "k",
        '\u{1D50}' => "m",
        '\u{1D51}' => "ŋ",
        '\u{1D52}' => "o",
        '\u{1D53}' => "\u{254}",
        '\u{1D54}' => "\u{1D16}",
        '\u{1D55}' => "\u{1D17}",
        '\u{1D56}' => "p",
        '\u{1D57}' => "t",
        '\u{1D58}' => "u",
        '\u{1D59}' => "\u{1D1D}",
        '\u{1D5A}' => "\u{26F}",
        '\u{1D5B}' => "v",
        '\u{1D5C}' => "\u{1D25}",
        '\u{1D5D}' => "\u{3B2}",
        '\u{1D5E}' => "\u{3B3}",
        '\u{1D5F}' => "\u{3B4}",
        '\u{1D60}' => "\u{3C6}",
        '\u{1D61}' => "\u{3C7}",
        '\u{2070}' => "0",
        '\u{2071}' => "i",
        '\u{2074}' => "4",
        '\u{2075}' => "5",
        '\u{2076}' => "6",
        '\u{2077}' => "7",
        '\u{2078}' => "8",
        '\u{2079}' => "9",
        '\u{207A}' => "+",
        '\u{207B}' => "\u{2212}",
        '\u{207C}' => "=",
        '\u{207D}' => "(",
        '\u{207E}' => ")",
        '\u{207F}' => "n",
        '\u{2120}' => "SM",
        '\u{2122}' => "TM",
        '\u{3192}' => "\u{4E00}",
        '\u{3193}' => "\u{4E8C}",
        '\u{3194}' => "\u{4E09}",
        '\u{3195}' => "\u{56DB}",
        '\u{3196}' => "\u{4E0A}",
        '\u{3197}' => "\u{4E2D}",
        '\u{3198}' => "\u{4E0B}",
        '\u{3199}' => "\u{7532}",
        '\u{319A}' => "\u{4E59}",
        '\u{319B}' => "\u{4E19}",
        '\u{319C}' => "\u{4E01}",
        '\u{319D}' => "\u{5929}",
        '\u{319E}' => "\u{5730}",
        '\u{319F}' => "\u{4EBA}",
        _ => return None,
    })
}
