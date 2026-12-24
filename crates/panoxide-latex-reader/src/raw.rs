//! Macros and raw TeX for the readers of other formats, Markdown above all.
//!
//! These readers keep TeX as it is, but have to know how far it reaches. That
//! is found by letting the LaTeX parser consume it.

use crate::macros::{is_definition, untokenize_expanded, Macro};
use crate::math::is_math_env;
use crate::parser::{Fail, P, R};
use crate::token::{tokenize, tokenize_with, Kind, Tok};
use panoxide_core::{Env, ReaderOptions};
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

/// Macro definitions collected from a document. Cloning is cheap.
#[derive(Debug, Clone, Default)]
pub struct Macros(Rc<HashMap<Rc<str>, Rc<Macro>>>);

impl Macros {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

/// Raw TeX found at the beginning of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTex {
    /// Number of bytes it takes up in the source.
    pub len: usize,
    /// Its text, with macros expanded if that was asked for.
    pub text: String,
}

/// Nesting allowed inside raw TeX; callers may run on a small stack.
const MAX_DEPTH: u32 = 100;

/// Size of the first piece of text that is looked at.
const WINDOW: usize = 512;

static OPTIONS: LazyLock<ReaderOptions> = LazyLock::new(ReaderOptions::default);

/// Reads macro definitions at the beginning of `s`, adds them to `macros` and
/// returns their length, without the blank space after them.
pub fn parse_macro_definitions(s: &str, macros: &mut Macros) -> Option<usize> {
    if !s.starts_with('\\') {
        return None;
    }
    windowed(s, macros, true, &mut false, |p| {
        let mut end = None;
        loop {
            let m = p.mark();
            p.gap(end.is_some());
            if !p.raw_top().is_some_and(|t| t.kind == Kind::Ctrl && is_definition(t.name())) || !p.defined()? {
                p.reset(m);
                return Ok(end);
            }
            p.commit(m);
            end = Some(p.remaining());
        }
    })
}

/// Expands macros and conditionals in math. Definitions in it have no effect.
pub fn apply_macros(macros: &Macros, s: &str) -> String {
    expand(macros, s, false).into_owned()
}

fn expand<'a>(macros: &Macros, s: &'a str, definitions: bool) -> Cow<'a, str> {
    if !s.contains('\\') || (macros.is_empty() && !has_primitive(s)) {
        return Cow::Borrowed(s);
    }
    let mut env = Env::default();
    let toks = tokenize(s);
    let mut p = new_parser(toks, macros, true, &mut env);
    match untokenize_expanded(&mut p, definitions) {
        Ok(mut t) => {
            // The blank after a final command stays.
            let blank = &s[s.trim_end_matches([' ', '\t']).len()..];
            if !blank.is_empty() && !t.ends_with([' ', '\t']) {
                t.push_str(blank);
            }
            Cow::Owned(t)
        }
        Err(_) => Cow::Borrowed(s),
    }
}

/// Whether there may be something to expand without any macros.
fn has_primitive(s: &str) -> bool {
    s.match_indices('\\').any(|(i, _)| {
        let name = &s[i + 1..];
        let name = &name[..name.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(name.len())];
        crate::macros::is_expandable(name)
    })
}

/// Length of the raw TeX that a paragraph may contain at the beginning of `s`.
pub fn raw_latex_inline(s: &str) -> Option<usize> {
    raw_inline(s, &mut Macros::default(), false).map(|r| r.len)
}

/// Length of the raw TeX forming a block of its own at the beginning of `s`.
pub fn raw_latex_block(s: &str) -> Option<usize> {
    raw_block(s, &mut Macros::default(), false).map(|r| r.len)
}

/// Raw inline TeX at the beginning of `s`. With `expand` (`latex_macros`),
/// definitions are added to `macros` and macros are expanded.
pub fn raw_inline(s: &str, macros: &mut Macros, expand_macros: bool) -> Option<RawTex> {
    if !starts_command(s) {
        return None;
    }
    if let Some(name) = begin_name(s) {
        if !is_math_env(name) {
            return None;
        }
        let len = environment_end(s, name)?;
        return Some(finish(&s[..len], macros, expand_macros));
    }
    let before = macros.clone();
    let len = windowed(s, macros, expand_macros, &mut false, |p| {
        let name = p.raw_top().map(|t| t.name().to_string()).unwrap_or_default();
        if is_definition(&name) {
            return Ok(p.defined()?.then(|| p.remaining()));
        }
        if name == "end" {
            return Ok(None);
        }
        p.peek()?;
        // A macro need not stand for a command.
        let command = p.raw_top().is_some_and(|t| t.kind == Kind::Ctrl);
        let done = !command || p.inline(&mut Vec::new())?;
        Ok(done.then(|| p.remaining()))
    })?;
    let mut len = s[..len].trim_end_matches('\n').len();
    let name = command_name(s);
    if s[len..].starts_with("{}")
        && s[1 + name.len()..len].trim_matches(['*', ' ']).is_empty()
        && !before.contains(name)
    {
        // `\LaTeX{}`
        len += 2;
    }
    let raw = &s[..len];
    if let Some(text) = repeated_comment(s, len).filter(|_| expand_macros) {
        return Some(RawTex { len, text });
    }
    if expand_macros && is_definition(command_name(raw)) {
        return Some(RawTex { len, text: raw.into() });
    }
    Some(finish(raw, &before, expand_macros))
}

/// Raw TeX that forms a block of its own at the beginning of `s`: definitions,
/// environments and commands, as long as they follow each other without an
/// empty line. What follows on the same line is not part of it.
pub fn raw_block(s: &str, macros: &mut Macros, expand_macros: bool) -> Option<RawTex> {
    let mut len = 0;
    let mut text = String::new();
    let mut at_letter = false;
    loop {
        let rest = &s[len..];
        let gap = if len == 0 { 0 } else { gap_len(rest) };
        let item = &rest[gap..];
        if !starts_command(item) {
            break;
        }
        let Some((n, t)) = raw_block_item(item, macros, expand_macros, &mut at_letter) else { break };
        text.push_str(&rest[..gap]);
        text.push_str(&t);
        len += gap + n;
    }
    (len > 0).then_some(RawTex { len, text })
}

fn raw_block_item<'a>(
    s: &'a str,
    macros: &mut Macros,
    expand_macros: bool,
    at_letter: &mut bool,
) -> Option<(usize, Cow<'a, str>)> {
    if let Some(name) = begin_name(s) {
        if is_math_env(name) {
            return None;
        }
        let len = if name == "document" { s.trim_end().len() } else { environment_end(s, name)? };
        let raw = if expand_macros { repeat_comments(&s[..len], true) } else { Cow::Borrowed(&s[..len]) };
        let text = match raw {
            Cow::Borrowed(raw) if expand_macros => expand(macros, raw, true),
            raw => raw,
        };
        return Some((len, trim_end(text)));
    }
    let before = macros.clone();
    let len = windowed(s, macros, expand_macros, at_letter, |p| {
        let mut name = p.raw_top().map(|t| t.name().to_string()).unwrap_or_default();
        if name == "long" {
            p.raw_pop();
            name = p.raw_top().filter(|t| t.kind == Kind::Ctrl).map(|t| t.name().to_string()).unwrap_or_default();
            if !is_definition(&name) {
                return p.fail();
            }
        }
        if is_definition(&name) {
            return Ok(p.defined()?.then(|| p.remaining()));
        }
        if name == "end" {
            return Ok(None);
        }
        p.peek()?;
        let done = match p.raw_top() {
            Some(t) if t.kind == Kind::Ctrl => {
                let name = t.name().to_string();
                // What a macro stands for need not be a block.
                let inside = t.depth > 0 && (matches!(name.as_str(), "begin" | "end") || p.is_inline_command(&name));
                if inside {
                    p.drop_expansion();
                    p.at_line_end()?
                } else {
                    p.raw_block_command(&name)?
                }
            }
            _ => {
                p.drop_expansion();
                p.at_line_end()?
            }
        };
        Ok(done.then(|| p.remaining()))
    })?;
    let raw = s[..len].trim_end();
    if raw.is_empty() {
        return None;
    }
    let name = command_name(raw);
    match name {
        "makeatletter" => *at_letter = true,
        "makeatother" => *at_letter = false,
        _ => {}
    }
    let text = if expand_macros && !is_definition(name) && name != "long" {
        expand(&before, raw, true)
    } else {
        Cow::Borrowed(raw)
    };
    Some((raw.len(), trim_end(text)))
}

fn trim_end(s: Cow<str>) -> Cow<str> {
    match s {
        Cow::Borrowed(s) => Cow::Borrowed(s.trim_end()),
        Cow::Owned(mut s) => {
            s.truncate(s.trim_end().len());
            Cow::Owned(s)
        }
    }
}

fn finish(raw: &str, macros: &Macros, expand_macros: bool) -> RawTex {
    let text = if expand_macros { expand(macros, raw, true).into_owned() } else { raw.to_string() };
    RawTex { len: raw.len(), text }
}

fn starts_command(s: &str) -> bool {
    s.strip_prefix('\\').is_some_and(|r| r.starts_with(char::is_alphabetic))
}

fn command_name(s: &str) -> &str {
    let s = s.strip_prefix('\\').unwrap_or(s);
    &s[..s.find(|c: char| !c.is_alphabetic()).unwrap_or(s.len())]
}

/// Blank space with at most one line end.
fn gap_len(s: &str) -> usize {
    let blank = |s: &str| s.len() - s.trim_start_matches([' ', '\t']).len();
    let n = blank(s);
    if s[n..].starts_with('\n') {
        let n = n + 1;
        n + blank(&s[n..])
    } else {
        n
    }
}

fn new_parser<'e>(toks: Vec<Tok>, macros: &Macros, expand: bool, env: &'e mut Env) -> P<'e> {
    let mut p = P::new(toks, &OPTIONS, env);
    p.set_macros(macros.0.clone());
    p.raw_tex = true;
    p.macros_on = expand;
    p.max_depth = MAX_DEPTH;
    p
}

/// Runs `f` on the beginning of `s`, on a longer one as long as `f` runs into
/// its end. `f` returns the number of tokens left, which becomes the number of
/// bytes consumed.
fn windowed(
    s: &str,
    macros: &mut Macros,
    expand: bool,
    at_letter: &mut bool,
    f: impl Fn(&mut P) -> R<Option<usize>>,
) -> Option<usize> {
    let mut size = WINDOW;
    let mut env = Env::default();
    loop {
        let mut end = size.min(s.len());
        while !s.is_char_boundary(end) {
            end += 1;
        }
        let toks = tokenize_with(&s[..end], *at_letter);
        let first = toks.first()?.clone();
        let mut p = new_parser(toks, macros, expand, &mut env);
        let r = f(&mut p);
        // The last token may be cut off.
        if end < s.len() && (p.hit_eof || p.remaining() <= 2) {
            size *= 4;
            continue;
        }
        return match r {
            Ok(Some(left)) => {
                let len = p.source_position(left, &first, end);
                if len == 0 {
                    return None;
                }
                let table = p.take_macros();
                macros.0 = table;
                Some(len)
            }
            Ok(None) | Err(Fail::Parse) | Err(Fail::Fatal(_)) => None,
        };
    }
}

impl P<'_> {
    /// Skips blanks and a line end if `skip` is set.
    fn gap(&mut self, skip: bool) {
        if !skip {
            return;
        }
        let mut lines = 0;
        while let Some(t) = self.raw_top() {
            match t.kind {
                Kind::Spaces => {}
                Kind::Newline if lines == 0 => lines += 1,
                _ => break,
            }
            self.raw_pop();
        }
    }

    /// Runs a definition, or skips it when macros are off.
    fn defined(&mut self) -> R<bool> {
        if self.macros_on {
            return self.macro_definition();
        }
        self.definition_text()?;
        Ok(true)
    }

    fn drop_expansion(&mut self) {
        while self.raw_top().is_some_and(|t| t.depth > 0) {
            self.raw_pop();
        }
    }

    /// Whether only blanks follow on the line.
    pub fn at_line_end(&mut self) -> R<bool> {
        if self.raw_top().is_some_and(|t| t.kind == Kind::Spaces) {
            self.raw_pop();
        }
        if self.raw_top().is_none() {
            self.hit_eof = true;
        }
        Ok(self.raw_top().is_none_or(|t| t.kind == Kind::Newline))
    }

    /// The number of bytes before the token at height `left` of the stack.
    /// Tokens of a macro's expansion on top of it count as consumed.
    fn source_position(&self, left: usize, first: &Tok, len: usize) -> usize {
        let mut pos = len;
        for t in self.stack_from_bottom(left) {
            if t.depth > 0 || !t.same_source(first) || t.end as usize != pos {
                break;
            }
            pos = t.start as usize;
        }
        pos
    }
}

/// The name in `\begin{name}` at the beginning of the text.
fn begin_name(s: &str) -> Option<&str> {
    environment_name(s, "\\begin").map(|(n, _)| n)
}

/// The environment named after `command` and the length of both.
fn environment_name<'a>(s: &'a str, command: &str) -> Option<(&'a str, usize)> {
    let r = s.strip_prefix(command)?;
    let r = r.trim_start_matches([' ', '\t']);
    let r = if command == "\\end" { r.strip_prefix('\n').unwrap_or(r) } else { r };
    let r = r.strip_prefix('{')?;
    let n = r.find(['}', '\n', '{'])?;
    if !r[n..].starts_with('}') {
        return None;
    }
    Some((&r[..n], s.len() - r.len() + n + 1))
}

/// Environments whose contents are not looked at when searching for an end.
pub(crate) fn is_opaque(name: &str) -> bool {
    is_math_env(name)
        || matches!(
            name,
            "verbatim" | "Verbatim" | "BVerbatim" | "lstlisting" | "minted" | "comment" | "code" | "filecontents"
        )
}

/// Length of the environment at the beginning of `s`.
fn environment_end(s: &str, name: &str) -> Option<usize> {
    let (_, start) = environment_name(s, "\\begin")?;
    let mut first = None;
    let mut depth = 0;
    let mut i = start;
    let opaque = is_opaque(name);
    while let Some(n) = s[i..].find(['\\', '%']) {
        i += n;
        let r = &s[i..];
        if r.starts_with('%') {
            i += r.find('\n').unwrap_or(r.len());
            continue;
        }
        if let Some((n, len)) = environment_name(r, "\\end") {
            i += len;
            if n == name {
                if depth == 0 {
                    return Some(i);
                }
                first.get_or_insert(i);
                depth -= 1;
            }
            continue;
        }
        if !opaque {
            if let Some((n, len)) = environment_name(r, "\\begin") {
                if n == name {
                    depth += 1;
                } else if is_opaque(n) {
                    if let Some(len) = environment_end(r, n) {
                        i += len;
                        continue;
                    }
                }
                i += len;
                continue;
            }
            if let Some(len) = verb_len(r) {
                i += len;
                continue;
            }
        }
        i += 1 + r[1..].chars().next().map_or(0, char::len_utf8);
    }
    // An unclosed inner environment of the same name is no environment.
    first
}

/// Length of `\verb|...|` or `\lstinline|...|`.
fn verb_len(s: &str) -> Option<usize> {
    let r = s.strip_prefix("\\verb").or_else(|| s.strip_prefix("\\lstinline"))?;
    if r.starts_with(char::is_alphabetic) {
        return None;
    }
    let r = r.strip_prefix('*').unwrap_or(r);
    let open = r.chars().next().filter(|c| !c.is_whitespace())?;
    let close = if open == '{' { '}' } else { open };
    let r = &r[open.len_utf8()..];
    let n = r.find([close, '\n'])?;
    r[n..].starts_with(close).then(|| s.len() - r.len() + n + close.len_utf8())
}

/// Positions of `%` without a backslash before it.
fn percent_signs(s: &str) -> impl DoubleEndedIterator<Item = usize> + '_ {
    s.match_indices('%').map(|(i, _)| i).filter(|i| !s[..*i].ends_with('\\'))
}

/// The parts of a line from each `%` in `arg` on; `arg` begins at `at`.
fn comments(s: &str, at: usize, arg: &str) -> Vec<String> {
    let line_end = s[at..].find('\n').map_or(s.len(), |n| at + n);
    percent_signs(arg).filter(|i| at + i < line_end).map(|i| s[at + i..line_end].to_string()).collect()
}

/// The beginning and the end of the first argument of a command that takes a
/// URL or verbatim text, and whether it is the latter.
fn literal_argument(s: &str) -> Option<(usize, usize, bool)> {
    for c in ["\\url{", "\\nolinkurl{", "\\href{"] {
        if let Some(r) = s.strip_prefix(c) {
            let n = r.find('}')?;
            return Some((c.len(), c.len() + n, false));
        }
    }
    let len = verb_len(s)?;
    let open = s[1..].find(|c: char| !c.is_ascii_alphabetic() && c != '*')? + 1;
    let start = open + s[open..].chars().next()?.len_utf8();
    let close = s[..len].char_indices().next_back()?.0;
    Some((start, close, true))
}

/// Pandoc repeats parts of the line when such an argument contains `%`, which
/// it takes for a comment at first.
fn repeated_comment(s: &str, len: usize) -> Option<String> {
    let (start, end, verb) = literal_argument(s)?;
    let arg = &s[start..end];
    let first = percent_signs(arg).next()?;
    let c = comments(s, start, arg);
    let mut out = s[..start + first].to_string();
    out.push_str(c.first()?);
    if verb {
        let line = &s[end..];
        out.push_str(&line[..line.find('\n').unwrap_or(line.len())]);
        if !line.starts_with('}') {
            out.push_str(&line[..line.chars().next()?.len_utf8()]);
        }
        return Some(out);
    }
    out.extend(c.iter().map(String::as_str));
    out.extend(c[..c.len() - 1].iter().map(String::as_str));
    let last = start + percent_signs(arg).next_back()?;
    let same_line = !s[last..len].contains('\n');
    out.push_str(&s[last..if same_line { end } else { len }]);
    Some(out)
}

/// The same inside an environment, where the rest of the text follows.
pub(crate) fn repeat_comments(s: &str, markdown: bool) -> Cow<'_, str> {
    if !s.contains('%') || !["\\url{", "\\nolinkurl{", "\\href{", "\\verb", "\\lstinline"].iter().any(|c| s.contains(c))
    {
        return Cow::Borrowed(s);
    }
    let Some((name, start)) = environment_name(s, "\\begin") else { return Cow::Borrowed(s) };
    if is_opaque(name) {
        return Cow::Borrowed(s);
    }
    let mut out = s[..start].to_string();
    let mut i = start;
    let mut depth = 0;
    while let Some(n) = s[i..].find(['\\', '%', '{', '}']) {
        out.push_str(&s[i..i + n]);
        i += n;
        let r = &s[i..];
        let mut len = 1;
        match r.as_bytes()[0] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'%' => len = r.find('\n').unwrap_or(r.len()),
            _ => {
                let literal = if depth == 0 { literal_argument(r) } else { None };
                if let Some((from, to, verb)) = literal {
                    let c = comments(r, from, &r[from..to]);
                    if let Some(first) = percent_signs(&r[from..to]).next().filter(|_| !c.is_empty()) {
                        out.push_str(&r[..from + first]);
                        out.push_str(&c[0]);
                        if verb {
                            if markdown && !r[to..].starts_with('}') {
                                let line = &r[to..];
                                out.push_str(&line[..line.find('\n').unwrap_or(line.len())]);
                            }
                            i += to;
                        } else {
                            out.extend(c[..c.len() - 1].iter().map(String::as_str));
                            let last = from + percent_signs(&r[from..to]).next_back().unwrap_or(0);
                            if markdown && r[last..to].contains('\n') {
                                out.push_str(&c[c.len() - 1]);
                            }
                            i += last;
                            let rest = &s[i..];
                            let n = rest.find('\n').unwrap_or(rest.len()).min(to - last);
                            out.push_str(&rest[..n]);
                            i += n;
                        }
                        continue;
                    }
                }
                len += r[1..].chars().next().map_or(0, char::len_utf8);
            }
        }
        out.push_str(&r[..len]);
        i += len;
    }
    out.push_str(&s[i..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inline(s: &str) -> Option<&str> {
        raw_latex_inline(s).map(|n| &s[..n])
    }

    fn block(s: &str) -> Option<&str> {
        raw_latex_block(s).map(|n| &s[..n])
    }

    #[test]
    fn inline_commands_take_their_arguments() {
        assert_eq!(inline("\\cite[a][b]{c}{d} e"), Some("\\cite[a][b]{c}"));
        assert_eq!(inline("\\foo[a]{b}{c} d"), Some("\\foo[a]{b}{c}"));
        assert_eq!(inline("\\emph b c"), Some("\\emph b"));
        assert_eq!(inline("\\verb|a}| c"), Some("\\verb|a}|"));
        assert_eq!(inline("\\LaTeX{} a"), Some("\\LaTeX{}"));
        assert_eq!(inline("\\begin{align}a\\end{align} b"), Some("\\begin{align}a\\end{align}"));
        assert_eq!(inline("\\foo{a"), None);
        assert_eq!(inline("\\section{a}"), None);
        assert_eq!(inline("\\begin{foo}a\\end{foo}"), None);
    }

    #[test]
    fn long_arguments_are_followed_to_their_end() {
        let s = format!("\\foo{{{}}} b", "word ".repeat(2000));
        assert_eq!(raw_latex_inline(&s), Some(s.len() - 2));
    }

    #[test]
    fn blocks_end_at_the_line_or_the_environment() {
        assert_eq!(block("\\foo{a}\nb"), Some("\\foo{a}"));
        assert_eq!(block("\\foo{a} b"), None);
        assert_eq!(block("\\foo\n\\begin{x}a\\end{x} b"), Some("\\foo\n\\begin{x}a\\end{x}"));
        assert_eq!(
            block("\\begin{x}\n% \\end{x}\n\\verb|\\end{x}|\n\\end{x}\n"),
            Some("\\begin{x}\n% \\end{x}\n\\verb|\\end{x}|\n\\end{x}")
        );
        assert_eq!(block("\\begin{x}a\\end{y}"), None);
    }

    #[test]
    fn macros_are_defined_and_expanded() {
        let mut m = Macros::default();
        let s = "\\newcommand{\\x}[2][o]{(#1,#2)}\n\\def\\y{\\alpha}\n\nz";
        assert_eq!(parse_macro_definitions(s, &mut m), Some(s.len() - 3));
        assert_eq!(apply_macros(&m, "\\x{a} \\x[b]c \\y d \\z"), "(o,a) (b,c) \\alpha d \\z");
        assert_eq!(
            raw_inline("\\foo{\\y} e", &mut m, true).map(|r| (r.len, r.text)),
            Some((8, "\\foo{\\alpha}".into()))
        );
        assert_eq!(raw_inline("\\foo{\\y} e", &mut m, false).map(|r| r.text), Some("\\foo{\\y}".into()));
    }

    #[test]
    fn a_macro_calling_itself_is_left_alone() {
        let mut m = Macros::default();
        parse_macro_definitions("\\def\\x{a\\x}", &mut m);
        assert_eq!(apply_macros(&m, "\\x"), "\\x");
    }
}
