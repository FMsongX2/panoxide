//! Text mode inside formulas (`\text{...}`).

use super::parse::{Parser, Res};
use crate::ast::{Exp, Style};
use crate::symbols;

/// Escapes and symbol commands allowed in text mode.
fn text_command(name: &str) -> Option<&'static str> {
    Some(match name {
        "$" => "$",
        "%" => "%",
        "&" => "&",
        "#" => "#",
        "_" => "_",
        "{" => "{",
        "}" => "}",
        " " => " ",
        "ldots" => "…",
        "quad" => "\u{2000}",
        "qquad" => "\u{2000}\u{2000}",
        "textbackslash" => "\\",
        "textasciitilde" => "~",
        "textasciicircum" => "^",
        "aa" => "å",
        "AA" => "Å",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "o" => "ø",
        "O" => "Ø",
        "l" => "ł",
        "L" => "Ł",
        "ss" => "ß",
        _ => return None,
    })
}

impl Parser<'_> {
    /// The argument of a text command, as one expression.
    pub(super) fn text_arg(&mut self, style: Style) -> Res<Exp> {
        self.skip_ignored();
        if !self.eat("{") {
            return match self.peek() {
                Some(c) if !matches!(c, '\\' | '}' | '$' | '%' | '&' | '#') => {
                    self.advance(c);
                    self.skip_ignored();
                    Ok(Exp::Text(style, c.to_string()))
                }
                _ => self.fail(),
            };
        }
        let e = self.text_group(style)?;
        self.skip_ignored();
        Ok(e)
    }

    /// Math inside text; blanks right after the opening are an error.
    fn text_math(&mut self) -> Res<Vec<Exp>> {
        if self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            return self.fail();
        }
        self.list()
    }

    /// Text up to and including the closing brace.
    fn text_group(&mut self, style: Style) -> Res<Exp> {
        self.enter()?;
        let mut out: Vec<Exp> = Vec::new();
        let mut buf = String::new();
        macro_rules! flush {
            () => {
                if !buf.is_empty() {
                    out.push(Exp::Text(style, std::mem::take(&mut buf)));
                }
            };
        }
        loop {
            let Some(c) = self.peek() else {
                return self.fail();
            };
            match c {
                '}' => {
                    self.advance(c);
                    break;
                }
                '{' => {
                    self.advance(c);
                    flush!();
                    out.push(match self.text_group(style)? {
                        Exp::Text(_, s) if s.is_empty() => Exp::Group(vec![]),
                        e => e,
                    });
                }
                '$' => {
                    self.advance(c);
                    flush!();
                    let l = self.text_math()?;
                    self.expect("$")?;
                    out.push(Exp::from_vec(l));
                }
                '\\' => {
                    let start = self.pos;
                    let name = self.raw_command().unwrap_or("");
                    match name {
                        "(" | "[" => {
                            flush!();
                            let l = self.text_math()?;
                            self.expect(if name == "(" { "\\)" } else { "\\]" })?;
                            out.push(Exp::from_vec(l));
                        }
                        "," | ":" | ";" | "!" | ">" => {
                            flush!();
                            out.push(Exp::Space(super::parse::short_space(name)));
                        }
                        "'" | "`" | "\"" | "~" | "=" | "." | "^" | "c" | "v" | "u" => {
                            let s = self.accented(name)?;
                            buf.push_str(&s);
                        }
                        _ => match text_command(name) {
                            Some(s) => {
                                buf.push_str(s);
                                if name == " " {
                                    self.skip_space();
                                } else if name.as_bytes()[0].is_ascii_alphabetic() {
                                    self.skip_ignored();
                                    if self.eat("{}") {}
                                }
                            }
                            None => {
                                self.pos = start;
                                return self.fail();
                            }
                        },
                    }
                }
                '~' => {
                    self.advance(c);
                    buf.push('\u{a0}');
                }
                '`' => {
                    self.advance(c);
                    buf.push(if self.eat("`") { '“' } else { '‘' });
                }
                '\'' => {
                    self.advance(c);
                    buf.push(if self.eat("'") { '”' } else { '’' });
                }
                '-' => {
                    self.advance(c);
                    if self.eat("--") {
                        buf.push('—');
                    } else if self.eat("-") {
                        buf.push('–');
                    } else {
                        buf.push('-');
                    }
                }
                c if c.is_ascii_whitespace() => {
                    // A run of blanks is one space; line breaks are kept.
                    self.advance(c);
                    if c == '\n' {
                        buf.push('\n');
                    } else {
                        while let Some(c @ (' ' | '\t' | '\n')) = self.peek() {
                            self.advance(c);
                        }
                        buf.push(' ');
                    }
                }
                c => {
                    self.advance(c);
                    buf.push(c);
                }
            }
        }
        flush!();
        self.leave();
        Ok(match out.len() {
            0 => Exp::Text(style, String::new()),
            1 => out.pop().unwrap(),
            _ => Exp::Group(out),
        })
    }

    /// Argument of an accent command: a character, or one in braces.
    pub(super) fn accented(&mut self, accent: &str) -> Res<String> {
        self.skip_space();
        let c = if self.eat("{") {
            match self.peek() {
                Some('}') | None => return self.fail(),
                Some(c) => {
                    self.advance(c);
                    self.expect("}")?;
                    c
                }
            }
        } else {
            match self.peek() {
                Some('}') | None => return self.fail(),
                Some(c) => {
                    self.advance(c);
                    c
                }
            }
        };
        let a = accent.chars().next().unwrap_or(' ');
        Ok(match (a, c) {
            ('c', 'o' | 'O') => format!("{c}\u{327}"),
            _ => symbols::text_accent(a, c).unwrap_or(c).to_string(),
        })
    }
}
