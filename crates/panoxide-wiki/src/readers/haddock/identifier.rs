// Ported from haddock-library 1.11.0, module Documentation.Haddock.Parser.Identifier
// (https://hackage.haskell.org/package/haddock-library).
// (c) Alec Theriault 2019. BSD-2-Clause license; the text is in licenses/haddock-library.txt.

//! Quoted Haskell identifiers and operators.

/// Parses an identifier or operator between quotes or backticks, with an
/// optional namespace prefix. Returns the prefix with the opening quote, the
/// name, the closing quote and the length of it all in bytes.
pub fn parse_identifier(s: &str) -> Option<(String, String, char, usize)> {
    let quote = |c: char| c == '\'' || c == '`';
    let body = s.strip_prefix(['v', 't']).unwrap_or(s).strip_prefix(quote)?;
    let start = s.len() - body.len();
    let len = wrapped(body)?;
    let close = body[len..].chars().next().filter(|c| quote(*c))?;
    Some((s[..start].to_string(), body[..len].to_string(), close, start + len + 1))
}

/// Length of a possibly parenthesized or backquoted name that is followed by
/// a closing quote.
fn wrapped(s: &str) -> Option<usize> {
    let quoted = |n: &usize| s[*n..].starts_with(['\'', '`']);
    let first = s.chars().next()?;
    match first {
        '(' if s[1..].starts_with([',', ')']) => {
            let commas = s[1..].bytes().take_while(|b| *b == b',').count();
            let n = commas + 2;
            (s[1 + commas..].starts_with(')') && quoted(&n)).then_some(n)
        }
        '(' | '`' => {
            let close = if first == '(' { ')' } else { '`' };
            general(&s[1..])
                .into_iter()
                .filter(|n| s[1 + n..].starts_with(close))
                .map(|n| n + 2)
                .find(quoted)
        }
        _ => general(s).into_iter().find(quoted),
    }
}

/// Possible ends of a qualified name, the longest first.
fn general(s: &str) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut i = 0;
    let mut ident_only = false;
    loop {
        let rest = &s[i..];
        if let Some(n) = ident_like(rest) {
            i += n;
            match s[i..].chars().next() {
                Some('`' | ')') => {
                    ends.push(i);
                    break;
                }
                Some('.') => {
                    i += 1;
                    ident_only = false;
                }
                Some('\'') => {
                    // All but the last of a run of quotes belong to the name.
                    i += s[i..].bytes().take_while(|b| matches!(b, b'\'' | b'`')).count() - 1;
                    ends.push(i);
                    i += 1;
                    ident_only = true;
                }
                _ => break,
            }
        } else {
            let n = rest.find(|c| !is_symbol_char(c)).unwrap_or(rest.len());
            if n > 0 && !ident_only {
                ends.push(i + n);
            }
            break;
        }
    }
    ends.reverse();
    ends
}

fn ident_like(s: &str) -> Option<usize> {
    s.chars().next().filter(|c| c.is_alphabetic() || *c == '_')?;
    let n = s.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(s.len());
    Some(n + s[n..].bytes().take_while(|b| *b == b'#').count())
}

fn is_symbol_char(c: char) -> bool {
    if c.is_ascii() {
        "!#$%&*+./<=>?@\\^|-~:".contains(c)
    } else {
        // Brackets and quotation marks are not symbols.
        !(c.is_alphanumeric() || c.is_whitespace() || c.is_control())
            && !matches!(c, '«' | '»' | '\u{2018}'..='\u{201F}' | '\u{2039}' | '\u{203A}' | '\u{27E6}'..='\u{27EF}')
    }
}
