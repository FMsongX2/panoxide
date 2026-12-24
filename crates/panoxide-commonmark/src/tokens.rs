//! Tokens and source positions, ported from commonmark 0.3.1,
//! `Commonmark.Tokens`. Copyright John MacFarlane (c) 2018. BSD-3-Clause, see
//! `licenses/commonmark-hs.txt`.

use panoxide_core::chars::{is_space, is_word_char};

/// A source position. `src` orders sources by name, so that the derived order
/// is that of `SourcePos` upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub src: u32,
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Spaces,
    UnicodeSpace,
    LineEnd,
    Word,
    Sym(char),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tok<'a> {
    pub ty: Ty,
    pub pos: Pos,
    pub text: &'a str,
}

impl Tok<'_> {
    pub fn is_sym(&self, c: char) -> bool {
        self.ty == Ty::Sym(c)
    }

    /// Whether this is a space or a line ending.
    pub fn is_white(&self) -> bool {
        matches!(self.ty, Ty::Spaces | Ty::LineEnd)
    }

    /// Position after this token when nothing follows it.
    pub fn end(&self) -> Pos {
        self.text.chars().fold(self.pos, |p, c| match c {
            '\n' => Pos { line: p.line + 1, col: 1, ..p },
            '\t' => Pos { col: p.col + 8 - (p.col - 1) % 8, ..p },
            _ => Pos { col: p.col + 1, ..p },
        })
    }
}

/// Appends the tokens of `text`, which starts at the beginning of `line`.
/// The text must already be in Unicode normalization form C.
pub fn tokenize<'a>(src: u32, line: u32, text: &'a str, out: &mut Vec<Tok<'a>>) {
    let bytes = text.as_bytes();
    let mut pos = Pos { src, line, col: 1 };
    let mut i = 0;
    let mut push = |ty, pos, text| out.push(Tok { ty, pos, text });
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        match b {
            b' ' => {
                while bytes.get(i) == Some(&b' ') {
                    i += 1;
                }
                push(Ty::Spaces, pos, &text[start..i]);
                pos.col += (i - start) as u32;
            }
            b'\t' => {
                i += 1;
                push(Ty::Spaces, pos, &text[start..i]);
                pos.col += 4 - (pos.col - 1) % 4;
            }
            b'\n' | b'\r' => {
                i += if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
                push(Ty::LineEnd, pos, &text[start..i]);
                pos.line += 1;
                pos.col = 1;
            }
            0 => {
                i += 1;
                push(Ty::Sym('\u{fffd}'), pos, "\u{fffd}");
                pos.col += 1;
            }
            _ => {
                let c = text[i..].chars().next().unwrap_or('\0');
                if is_word_char(c) {
                    let mut cols = 0;
                    while i < bytes.len() {
                        if bytes[i].is_ascii() {
                            if !bytes[i].is_ascii_alphanumeric() {
                                break;
                            }
                            i += 1;
                        } else {
                            let c = text[i..].chars().next().unwrap_or('\0');
                            if !is_word_char(c) {
                                break;
                            }
                            i += c.len_utf8();
                        }
                        cols += 1;
                    }
                    push(Ty::Word, pos, &text[start..i]);
                    pos.col += cols;
                } else {
                    i += c.len_utf8();
                    let ty = if is_space(c) { Ty::UnicodeSpace } else { Ty::Sym(c) };
                    push(ty, pos, &text[start..i]);
                    pos.col += 1;
                }
            }
        }
    }
}

/// Concatenates the text of `toks`.
pub fn untokenize(toks: &[Tok]) -> String {
    let mut s = String::with_capacity(toks.iter().map(|t| t.text.len()).sum());
    toks.iter().for_each(|t| s.push_str(t.text));
    s
}
