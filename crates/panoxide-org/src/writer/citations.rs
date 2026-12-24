//! Citations in org-cite syntax.

use super::Writer;
use panoxide_core::ast::*;
use panoxide_core::Result;
use panoxide_layout::{literal, Doc};

impl Writer<'_> {
    pub(super) fn cite(&mut self, citations: &[Citation]) -> Result<Doc> {
        let style = match citations {
            [Citation { mode: CitationMode::AuthorInText, .. }, ..] => "/t",
            [Citation { mode: CitationMode::SuppressAuthor, .. }] => "/na",
            _ => "",
        };
        let mut out = literal(&format!("[cite{style}:"));
        for (i, c) in citations.iter().enumerate() {
            if i > 0 {
                out += "; ";
            }
            let key = literal(&format!("@{}", c.id));
            let (locator, suffix) = split_locator(&c.suffix);
            let citation = self.inlines(&c.prefix)?.beside(key).beside(literal(&locator));
            out += citation.beside(self.inlines(&suffix)?);
        }
        Ok(out + "]")
    }
}

/// Abbreviations and names of locators, e.g. in `chap. 3`.
const LABELS: &[&str] = &[
    "bk.",
    "bks.",
    "book",
    "chap.",
    "chaps.",
    "chapter",
    "col.",
    "cols.",
    "column",
    "fig.",
    "figs.",
    "figure",
    "fol.",
    "fols.",
    "folio",
    "no.",
    "nos.",
    "number",
    "l.",
    "ll.",
    "line",
    "n.",
    "nn.",
    "note",
    "op.",
    "opp.",
    "opus",
    "p.",
    "pp.",
    "page",
    "p",
    "para.",
    "paras.",
    "paragraph",
    "¶",
    "¶¶",
    "pt.",
    "pts.",
    "part",
    "sec.",
    "secs.",
    "section",
    "§",
    "§§",
    "s.v.",
    "s.vv.",
    "sub verbo",
    "v.",
    "vv.",
    "verse",
    "vol.",
    "vols.",
    "volume",
];

#[derive(Clone)]
enum Token {
    Word(String),
    Punct(char),
    /// A space, with its text.
    Space(Inline),
    /// Formatted text, with its plain text.
    Formatted(Inline, String),
    Other(Inline),
}

impl Token {
    fn into_inline(self) -> Inline {
        match self {
            Token::Word(s) => Inline::Str(s),
            Token::Punct(c) => Inline::Str(c.into()),
            Token::Space(i) | Token::Formatted(i, _) | Token::Other(i) => i,
        }
    }

    fn is(&self, c: char) -> bool {
        matches!(self, Token::Punct(d) if *d == c)
    }

    fn is_space(&self) -> bool {
        matches!(self, Token::Space(_))
    }

    fn push_text(&self, out: &mut String) {
        match self {
            Token::Word(s) | Token::Formatted(_, s) => out.push_str(s),
            Token::Punct(c) => out.push(*c),
            Token::Space(_) => out.push(' '),
            Token::Other(_) => {}
        }
    }
}

fn is_punctuation(c: char) -> bool {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
    c.general_category_group() == GeneralCategoryGroup::Punctuation
}

fn tokenize(inlines: &[Inline]) -> Vec<Token> {
    let mut out = Vec::new();
    for i in inlines {
        match i {
            Inline::Str(s) => {
                let mut word = String::new();
                for c in s.chars() {
                    let separator = match c {
                        '\u{a0}' => Token::Space(Inline::Str(c.into())),
                        c if c != ':' && is_punctuation(c) => Token::Punct(c),
                        c => {
                            word.push(c);
                            continue;
                        }
                    };
                    if !word.is_empty() {
                        out.push(Token::Word(std::mem::take(&mut word)));
                    }
                    out.push(separator);
                }
                if !word.is_empty() {
                    out.push(Token::Word(word));
                }
            }
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(Token::Space(i.clone())),
            Inline::Math(..) | Inline::RawInline(..) => out.push(Token::Other(i.clone())),
            i => out.push(Token::Formatted(i.clone(), panoxide_core::util::stringify(std::slice::from_ref(i)))),
        }
    }
    out
}

/// Splits a suffix into the text of its locator (possibly empty) and the rest.
/// Without a locator, a suffix that starts with text gets a comma.
fn split_locator(suffix: &[Inline]) -> (String, Vec<Inline>) {
    let tokens = tokenize(suffix);
    let mut start = usize::from(tokens.first().is_some_and(|t| t.is(',')));
    start += tokens[start..].iter().take_while(|t| t.is_space()).count();
    let found = if tokens.get(start).is_some_and(|t| t.is('{')) {
        braced(&tokens, start)
    } else {
        number(&tokens, start).map(|end| (start, end, end))
    };
    if let Some((from, to, end)) = found {
        let mut text = String::new();
        tokens[from..to].iter().filter(|t| !t.is('{') && !t.is('}')).for_each(|t| t.push_text(&mut text));
        return (text.trim_start().to_string(), tokens.into_iter().skip(end).map(Token::into_inline).collect());
    }
    let mut rest = suffix.to_vec();
    let separated = match tokens.first() {
        None => suffix.is_empty(),
        Some(Token::Punct(_)) => true,
        Some(Token::Space(i)) => *i == Inline::Space,
        Some(Token::Word(w)) => w.starts_with(':'),
        _ => false,
    };
    if !separated {
        rest.splice(0..0, [Inline::Str(",".into()), Inline::Space]);
    }
    (String::new(), rest)
}

/// Contents of the braces that open at `start`, and the position after them.
fn braced(tokens: &[Token], start: usize) -> Option<(usize, usize, usize)> {
    let mut depth = 0;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        if t.is('{') {
            depth += 1;
        } else if t.is('}') {
            depth -= 1;
            if depth == 0 {
                return Some((start + 1, i, i + 1));
            }
        }
    }
    None
}

/// End of a locator that starts at `start`: numbers, possibly after a label.
fn number(tokens: &[Token], start: usize) -> Option<usize> {
    let label = label(tokens, start);
    let labeled = label.is_some();
    let mut first = label.unwrap_or(start);
    first += tokens[first..].iter().take_while(|t| t.is_space()).count();
    let mut end = word(tokens, first, labeled)?;
    loop {
        let mut next = end;
        next += usize::from(tokens.get(next).is_some_and(|t| t.is(',')));
        next += usize::from(tokens.get(next).is_some_and(Token::is_space));
        match word(tokens, next, labeled) {
            Some(e) if next > end => end = e,
            _ => return Some(end),
        }
    }
}

/// End of the longest label at `start`.
fn label(tokens: &[Token], start: usize) -> Option<usize> {
    let longest = LABELS.iter().map(|l| l.len()).max().unwrap_or(0);
    let mut text = String::new();
    let mut end = None;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        t.push_text(&mut text);
        if matches!(t, Token::Other(_)) || text.len() > longest {
            break;
        }
        if LABELS.contains(&text.to_lowercase().as_str()) {
            end = Some(i + 1);
        }
    }
    end
}

/// End of a word with a digit; after a label, roman numerals count as well.
fn word(tokens: &[Token], start: usize, labeled: bool) -> Option<usize> {
    let is_number = |t: &Token, roman: bool| match t {
        Token::Word(s) => s.contains(|c: char| c.is_ascii_digit()) || (roman && is_roman(s)),
        Token::Formatted(_, s) => s.contains(|c: char| c.is_ascii_digit()),
        _ => false,
    };
    let is_dash = |t: &Token| t.is('-') || t.is('–');
    let is_text = |t: &Token| matches!(t, Token::Word(_) | Token::Formatted(..)) || is_dash(t);
    // Periods belong to a word if more of it follows.
    let continues = |i: usize| match tokens.get(i) {
        Some(t) if t.is('.') => tokens.get(i + 1).is_some_and(is_text),
        Some(t) => is_text(t),
        None => false,
    };
    let mut roman = labeled;
    let mut found = false;
    let mut i = start;
    while let Some(t) = tokens.get(i) {
        if let Some(close) = [('(', ')'), ('[', ']'), ('{', '}')].iter().find(|b| t.is(b.0)).map(|b| b.1) {
            let len = (i + 1..).take_while(|&j| continues(j)).count();
            if !tokens.get(i + 1 + len).is_some_and(|t| t.is(close)) {
                break;
            }
            found |= tokens[i + 1..i + 1 + len].iter().any(|t| is_number(t, roman));
            i += len + 2;
            continue;
        }
        if !continues(i) {
            break;
        }
        roman &= !is_dash(t);
        found |= is_number(t, roman);
        i += 1;
    }
    found.then_some(i)
}

fn is_roman(s: &str) -> bool {
    let value = |c: char| match c.to_ascii_lowercase() {
        'i' => 1,
        'v' => 5,
        'x' => 10,
        'l' => 50,
        'c' => 100,
        'd' => 500,
        'm' => 1000,
        _ => 0,
    };
    let mut n = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let v = value(c);
        if v == 0 {
            return false;
        }
        n += if chars.peek().is_some_and(|d| value(*d) > v) { -v } else { v };
    }
    n > 0 && panoxide_writer::lists::roman(n).eq_ignore_ascii_case(s)
}
