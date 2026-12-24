//! Raw LaTeX in Markdown: which commands stand alone, how far their arguments
//! reach, and macro expansion.

use crate::parser::{blank_at, is_blank, line_at, Parser};
use crate::state::State;
use panoxide_core::ast::*;
use panoxide_core::builder::push_inline;
use panoxide_core::ext::{LATEX_MACROS, RAW_TEX};
use panoxide_core::util::{is_alnum, is_alpha};
use panoxide_core::Error;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Part of a paragraph.
    Inline,
    /// Interrupts a paragraph.
    Block,
    /// A block when alone on its line, otherwise inline.
    Either,
    /// A block at the start of a block, otherwise inline.
    Start,
}

/// Arguments of the known commands. In the argument string, `g` stands for any
/// number of `[..]` and `{..}`, `{` for a group, `o` for an optional `[..]`,
/// `O` for up to two of them, `t` for a group or a single token, `v` and `w`
/// for a group whose content must be valid inline or block text, `e` for an
/// optional empty group, `l` for an optional `\label{..}`, `?` for "nothing instead of failing" on what follows,
/// `T` for `t` without a check of the content, `W` for `t` with block content,
/// which makes the command a block, `r` for the rest of the paragraph, `R` for the rest of the document, `p`
/// for `(..)` groups.
const COMMANDS: &[(Class, &str, &str)] = {
    use Class::*;
    &[
        (Inline, "e", "AA AE L LaTeX O OE P S TeX aa ae backslash bar bibname bshyp colonhyp contentsname copyright dothyp dots euro faCheck faClose figurename fshyp hyp hyphen i j l ldots newline o oe pagename pounds qed refname sim slash ss tablename textasciicircum textasciitilde textbackslash textbullet textcopyright textdagger textdegree textdollar textgreater textless textmu textparagraph textquotedblleft textquotedblright textquoteleft textquoteright textquotesingle textregistered textsection textsterling textyen today vdots"),
        (Inline, "t", "NoCaseChange autocap emph hl mkbibquote nhttfamily nohyphens pandocbounded passthrough sout st textbf textit textmd textnhtt textnormal textrm textsc textsf textsl textsubscript textsuperscript texttt textup ul uline underline"),
        (Inline, "Ov", "Autocite Cite Parencite Smartcite Textcite autocite cite citealp citealt citeauthor citep citet citeyear citeyearpar footcite nocite parencite smartcite supercite textcite"),
        (Inline, "{", "Ac Acf Acrfull Acrlong Acrshort Gls Glsdesc Glspl ac acf acl acp acrfull acrlong acrshort acs bibstring ensuremath gls glsdesc glspl nolinkurl url"),
        (Inline, "!", "RN Rn and begin citetext end hskip ifdim vskip ShowCommand"),
        (Block, "Ovl", "chapter framesubtitle frametitle minisec paragraph part section subparagraph subsection subsubsection"),
        (Either, "", "Huge LARGE Large footnotesize hfil hfill huge large normalsize scriptsize small tiny vfil vfill"),
        (Inline, "g", "Cref autoref cref eqref hbox index label lettrine mbox noindent ref vbox vref"),
        (Inline, "?t", "G H b c d f h k r t u v"),
        (Inline, "r", "bf bfseries em it itshape rm scshape sl slshape tt ttfamily"),
        (Inline, "ot", "MakeLowercase MakeTitlecase MakeUppercase lowercase textenglish textfrench textgerman textlatin uppercase"),
        (Block, "g", "addcontentsline addtocounter bibliographystyle listoffigures listoftables makeindex maketitle markboth markright"),
        (Block, "Ot", "centerline date dedication extratitle lowertitleback publishers subject subtitle uppertitleback"),
        (Block, "", "ExplSyntaxOff ExplSyntaxOn hrule pfbreak raggedright strut"),
        (Start, "g", "clearpage expandableinput hspace newpage pagebreak vspace"),
        (Block, "{", "DeclareTitlecaseExclusions fancybreak plainbreak theoremstyle"),
        (Inline, "pg", "autocites cites footcites parencites textcites"),
        (Inline, "{t", "foreignlanguage foreignquote href hyperlink hyphenquote"),
        (Block, "O{w", "DeclareLowercaseMapping DeclareUppercaseMapping blockcquote parbox"),
        (Inline, "o{", "footnotetext includegraphics includesvg lstinline"),
        (Block, "O", "ProcessKeyOptions item par"),
        (Block, "O?{", "include subfile usepackage"),
        (Start, "{", "newtoggle togglefalse toggletrue"),
        (Block, "{{{", "PackageError plainfancybreak"),
        (Inline, "Ot", "alert enquote"),
        (Block, "{{", "epigraph foreignblockquote"),
        (Block, "o{", "lstinputlisting setmainlanguage"),
        (Inline, "O{{", "mintinline numrange"),
        (Inline, "{{", "NewEnvironmentCopy"),
        (Block, "otl", "caption"),
        (Block, "O{R", "documentclass"),
        (Block, "R", "endinput"),
        (Inline, "o", "footnotemark"),
        (Start, "O?{", "input"),
        (Block, "o{{", "inputminted"),
        (Block, "{o?to", "newtheorem"),
        (Block, "Ott", "rule"),
        (Inline, "tt", "texorpdfstring"),
        (Block, "{o{{{{", "titleformat"),
        (Inline, "{{{{", "ifstrequal"),
        (Inline, "Ow", "footnote thanks"),
        (Block, "Ow", "author blockquote title"),
        (Block, "O{", "DeclareKeys SetKeys addbibresource bibliography"),
        (Inline, "O{", "ang num numlist"),
        (Inline, "O{T", "SI qty"),
        (Inline, "o{T", "SIlist qtylist"),
        (Inline, "O{{T", "SIrange qtyrange"),
        (Inline, "OT", "si unit"),
        (Inline, "O{W", "colorbox textcolor"),
        (Inline, "{W", "hypertarget"),
        (Inline, "ov", "hyperref"),
    ]
};

/// Environments that are part of a paragraph.
const MATH_ENVIRONMENTS: &[&str] = &[
    "align",
    "align*",
    "alignat",
    "alignat*",
    "darray",
    "dgroup",
    "displaymath",
    "dmath",
    "dmath*",
    "eqnarray",
    "eqnarray*",
    "equation",
    "equation*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "math",
    "multline",
    "multline*",
    "subequations",
];

/// Environments ending at the first `\end` with their name.
const VERBATIM_ENVIRONMENTS: &[&str] =
    &["BVerbatim", "Verbatim", "comment", "lstlisting", "tikzcd", "tikzpicture", "verbatim"];

static TABLE: std::sync::LazyLock<HashMap<&'static str, (Class, &'static str)>> = std::sync::LazyLock::new(|| {
    COMMANDS.iter().flat_map(|&(c, spec, names)| names.split(' ').map(move |n| (n, (c, spec)))).collect()
});

/// One parameter of a macro.
#[derive(Debug, Clone, PartialEq)]
enum Param {
    /// A group or token, followed by literal text (`\def` only).
    Required(String),
    Optional(String),
    Star,
}

#[derive(Debug, Clone, PartialEq)]
struct Macro {
    params: Vec<Param>,
    body: String,
    /// Closing part of an environment.
    end: Option<String>,
}

/// Macros defined so far; environments are stored as `begin{name}`.
#[derive(Debug, Clone, Default)]
pub struct Macros(HashMap<String, Macro>);

/// Name of the control sequence at the start of `s`, which begins with `\`.
fn control_name(s: &str) -> &str {
    name_with(s, false)
}

/// Like [`control_name`], optionally counting `@` as a letter.
fn name_with(s: &str, at_letter: bool) -> &str {
    let rest = &s[1..];
    let n = rest.find(|c| !(is_alpha(c) || at_letter && c == '@')).unwrap_or(rest.len());
    match n {
        0 => &rest[..rest.chars().next().map_or(0, char::len_utf8)],
        n => &rest[..n],
    }
}

/// Whether only spaces precede `pos` on its line.
fn line_start(s: &str, pos: usize) -> bool {
    let before = s[..pos].trim_end_matches([' ', '\t']);
    before.is_empty() || before.ends_with('\n')
}

fn skip_spaces(s: &str, mut i: usize) -> usize {
    while matches!(s.as_bytes().get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    i
}

/// Skips spaces and newlines, but not a blank line.
fn skip_line_space(s: &str, i: usize) -> usize {
    let mut i = skip_spaces(s, i);
    if s.as_bytes().get(i) == Some(&b'\n') {
        i = skip_spaces(s, i + 1);
    }
    i
}

/// End of the `open`..`close` group at `i`, minding escapes, comments and nesting.
fn group(s: &str, i: usize, close: u8) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0usize;
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            c if c == close && depth == 0 => return Some(j + 1),
            b'\\' => j += 1,
            b'%' => j += line_at(s, j).len(),
            b'{' => depth += 1,
            b'}' if depth > 0 => depth -= 1,
            _ => {}
        }
        j += 1;
    }
    None
}

/// Skips white space, blank lines and comments.
fn skip_blanks(s: &str, mut i: usize) -> usize {
    loop {
        i += s[i..].len() - s[i..].trim_start().len();
        if !s[i..].starts_with('%') {
            return i;
        }
        i += line_at(s, i).len();
    }
}

/// End of the group or single character at `i`, after whitespace including
/// blank lines.
fn token(s: &str, i: usize) -> Option<usize> {
    let i = skip_blanks(s, i);
    match *s.as_bytes().get(i)? {
        b'{' => group(s, i, b'}'),
        b'\\' => Some(i + 1 + control_name(&s[i..]).len()),
        b'}' | b'$' | b'~' | b'^' | b'_' | b'&' | b'#' | b'%' => None,
        _ => Some(i + s[i..].chars().next()?.len_utf8()),
    }
}

/// End of a number with an optional unit at `i`, as after `\hsize=2pt`.
fn dimension(s: &str, i: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut j = i;
    if b.get(j) == Some(&b'=') {
        j += 1;
    }
    if b.get(j) == Some(&b'-') {
        j += 1;
    }
    let digits = |j: usize| b[j..].iter().take_while(|c| c.is_ascii_digit()).count();
    let whole = digits(j);
    j += whole;
    if b.get(j) == Some(&b'.') {
        let n = digits(j + 1);
        if n > 0 {
            j += 1 + n;
        } else if whole > 0 && b.get(j + 1).is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
    }
    if !b[..j].last().is_some_and(u8::is_ascii_digit) || j == i {
        return None;
    }
    const UNITS: [&str; 12] = ["pt", "pc", "in", "bp", "cm", "mm", "dd", "cc", "sp", "ex", "em", "px"];
    if UNITS.iter().any(|u| s[j..].starts_with(u)) {
        j += 2;
    }
    (!s[j..].starts_with(|c: char| c.is_alphanumeric())).then_some(j)
}

/// End of a beamer overlay specification such as `<1-2>` at `i`.
fn overlay(s: &str, i: usize) -> Option<usize> {
    let rest = s[i..].strip_prefix('<')?;
    let n = rest.find(|c: char| !(c.is_ascii_digit() || "+-,. ".contains(c)))?;
    (n > 0 && rest.as_bytes()[n] == b'>').then_some(i + n + 2)
}

struct Command {
    end: usize,
    class: Class,
    /// Trailing spaces that belong to the raw text, included in `end`.
    spaces: usize,
}

impl<'s> Parser<'s, '_, '_> {
    /// End of a macro argument at `i`: a group, a command or a single character.
    fn argument_end(&self, i: usize) -> Option<usize> {
        let s = self.src;
        let j = skip_blanks(s, i);
        if !s[j..].starts_with('\\') {
            return token(s, j);
        }
        if control_name(&s[j..]).starts_with(is_alpha) {
            return self.tex_at(j).filter(|c| c.class != Class::Block).map(|c| c.end);
        }
        if let Some(open @ (b'(' | b'[')) = s.as_bytes().get(j + 1) {
            let close = if *open == b'(' { "\\)" } else { "\\]" };
            return line_at(s, j).find(close).map(|n| j + n + 2);
        }
        // An escaped newline belongs to the argument unless the text ends there.
        let escaped = control_name(&s[j..]).len();
        Some(
            j + 1
                + if s[j + 1..].starts_with('\n') && is_blank(line_at(s, (j + 2).min(s.len()))) { 0 } else { escaped },
        )
    }

    /// The command or environment starting with the backslash at `pos`.
    fn tex_at(&self, pos: usize) -> Option<Command> {
        self.command_at(pos, true)
    }

    /// Like [`Self::tex_at`]; without `definitions`, those of macros are
    /// treated like other commands.
    fn command_at(&self, pos: usize, definitions: bool) -> Option<Command> {
        let s = self.src;
        let name = name_with(&s[pos..], self.st.at_letter);
        if !name.starts_with(is_alpha) && !(self.st.at_letter && name.starts_with('@')) {
            return None;
        }
        let mut i = pos + 1 + name.len();
        if name == "begin" {
            return self.environment(pos);
        }
        if name == "verb" || name == "Verb" {
            let delim = s[i..].chars().next().filter(|c| !c.is_whitespace())?;
            let start = i + delim.len_utf8();
            let n = line_at(s, start).find(delim)?;
            return Some(Command { end: start + n + delim.len_utf8(), class: Class::Inline, spaces: 0 });
        }
        let done = |end| Some(Command { end, class: Class::Start, spaces: 0 });
        if let Some(def) = definition(s, pos, self.st.at_letter).filter(|_| definitions) {
            return done(def?.1);
        }
        if name == "write" {
            let j = i + s[i..].bytes().take_while(u8::is_ascii_digit).count();
            return done(group(s, (s.as_bytes().get(j) == Some(&b'{')).then_some(j)?, b'}')?);
        }
        let star = skip_spaces(s, i);
        if s.as_bytes().get(star) == Some(&b'*') {
            i = star + 1;
        }
        i = overlay(s, skip_spaces(s, i)).unwrap_or(i);
        let line_start = line_start(s, pos);
        if let Some(env) = name.strip_prefix("start").filter(|n| !n.is_empty() && line_start) {
            // ConTeXt environments.
            let stop = format!("\\stop{env}");
            if let Some(n) = s[i..].find(&stop) {
                return Some(Command { end: i + n + stop.len(), class: Class::Block, spaces: 0 });
            }
        }
        let (mut class, spec) = match TABLE.get(name) {
            Some(t) if !self.st.macros.0.contains_key(name) => *t,
            _ => (Class::Either, "n"),
        };
        let mut groups = false;
        let mut specs = spec.bytes().peekable();
        while let Some(c) = specs.next() {
            match c {
                b'!' => return None,
                b'{' | b'v' | b'w' => {
                    let j = skip_line_space(s, i);
                    if s.as_bytes().get(j) != Some(&b'{') {
                        return None;
                    }
                    i = group(s, j, b'}')?;
                    if c != b'{' && !self.valid_content(j + 1..i - 1, c == b'v') {
                        return None;
                    }
                    groups = true;
                }
                b'l' => {
                    let j = skip_blanks(s, i);
                    if s[j..].starts_with("\\label{") {
                        i = group(s, j + 6, b'}').unwrap_or(i);
                    }
                }
                b'e' => {
                    if s[i..].starts_with("{}") {
                        i += 2;
                        groups = true;
                    }
                }
                b't' | b'T' | b'W' => {
                    let e = self.argument_end(i)?;
                    let j = skip_blanks(s, i);
                    if c != b'T' && s.as_bytes()[j] == b'{' && !self.valid_content(j + 1..e - 1, true) {
                        if c == b't' || !self.valid_content(j + 1..e - 1, false) {
                            return None;
                        }
                        class = Class::Block;
                    }
                    i = e;
                    groups = true;
                }
                b'?' => {
                    let next = specs.next();
                    let j = skip_spaces(s, i);
                    let end = match (next, s.as_bytes().get(j)) {
                        (Some(b'{'), Some(b'{')) => group(s, j, b'}'),
                        (Some(b't'), _) => self.argument_end(i),
                        _ => None,
                    };
                    if let Some(e) = end {
                        i = e;
                        groups = true;
                    }
                }
                b'o' | b'O' => {
                    for _ in 0..if c == b'O' { 2 } else { 1 } {
                        let j = skip_spaces(s, i);
                        if s.as_bytes().get(j) == Some(&b'[') {
                            match group(s, j, b']') {
                                Some(e) => {
                                    i = e;
                                    groups = true;
                                }
                                None if class == Class::Inline => return None,
                                None => {}
                            }
                        }
                    }
                }
                b'p' => {
                    while s.as_bytes().get(i) == Some(&b'(') {
                        i = group(s, i, b')')?;
                    }
                }
                b'r' => {
                    // Everything up to the end of the group or paragraph.
                    let mut limit = i;
                    while limit < s.len() && (limit == i || !is_blank(line_at(s, limit))) {
                        limit += line_at(s, limit).len() + 1;
                    }
                    let end = self.content_end(i..limit.min(s.len()), true)?;
                    let text = s[i..end].trim_end_matches('\n');
                    if text.is_empty() {
                        break;
                    }
                    return Some(Command { end: i + text.len(), class, spaces: 0 });
                }
                b'R' => return Some(Command { end: s.trim_end().len().max(i), class, spaces: 0 }),
                _ => {
                    // Arguments of an arbitrary command.
                    let mut sized = false;
                    loop {
                        let option = skip_line_space(s, i);
                        let j = if s.as_bytes().get(option) == Some(&b'[') { option } else { skip_spaces(s, i) };
                        match s.as_bytes().get(j) {
                            Some(b'[') if !sized => match group(s, j, b']') {
                                Some(e) => i = e,
                                None => break,
                            },
                            Some(b'{') => {
                                if self.last_end("}") < j {
                                    return None;
                                }
                                i = group(s, j, b'}')?;
                                groups = true;
                                while s.as_bytes().get(i) == Some(&b'{') {
                                    i = group(s, i, b'}')?;
                                }
                                break;
                            }
                            _ if c == b'n' && !sized => match dimension(s, skip_line_space(s, i)) {
                                Some(e) => {
                                    i = e;
                                    sized = true;
                                }
                                None => break,
                            },
                            _ => break,
                        }
                    }
                }
            }
        }
        let ends_in_digit = s[..i].ends_with(|c: char| c.is_ascii_digit()) || dimension_ends(&s[pos..i]);
        let spaces = if groups || ends_in_digit { 0 } else { skip_spaces(s, i) - i };
        Some(Command { end: i + spaces, class, spaces })
    }

    /// Whether the content of a group can be parsed as LaTeX text.
    fn valid_content(&self, range: std::ops::Range<usize>, inline: bool) -> bool {
        let end = range.end;
        self.content_end(range, inline).is_some_and(|e| e >= end)
    }

    /// How far LaTeX text goes in a range; `None` if it has unclosed math.
    fn content_end(&self, range: std::ops::Range<usize>, inline: bool) -> Option<usize> {
        let b = self.src.as_bytes();
        let mut i = range.start;
        // Start of the outermost open group, and the number of open groups.
        let (mut group, mut depth) = (0, 0);
        while i < range.end {
            let stop = match b[i] {
                b'{' => {
                    if depth == 0 {
                        group = i;
                    }
                    depth += 1;
                    false
                }
                b'}' if depth == 0 => true,
                b'}' => {
                    depth -= 1;
                    false
                }
                b'#' => b.get(i + 1).is_some_and(u8::is_ascii_digit),
                b'%' => {
                    i += line_at(self.src, i).len();
                    false
                }
                b'\n' => inline && blank_at(self.src, i + 1),
                b'$' if inline => {
                    i += self.src[i + 1..range.end].find('$')? + 1;
                    false
                }
                b'\\' => match b.get(i + 1) {
                    Some(c @ (b'(' | b'[')) if inline => {
                        let close = if *c == b'(' { "\\)" } else { "\\]" };
                        match self.src[i..range.end].find(close) {
                            Some(n) => {
                                i += n + 1;
                                false
                            }
                            None => true,
                        }
                    }
                    _ if control_name(&self.src[i..]).starts_with(is_alpha) => match self.tex_at(i) {
                        Some(c) if c.end <= range.end + 1 && !(inline && c.class == Class::Block) => {
                            i = c.end;
                            continue;
                        }
                        _ => true,
                    },
                    _ => {
                        i += 1;
                        false
                    }
                },
                _ => false,
            };
            if stop {
                return Some(if depth > 0 { group } else { i });
            }
            i += 1;
        }
        Some(if depth > 0 { group } else { range.end })
    }

    fn environment(&self, pos: usize) -> Option<Command> {
        let s = self.src;
        let open = skip_spaces(s, pos + "\\begin".len());
        if s.as_bytes().get(open) != Some(&b'{') {
            return None;
        }
        let name_end = open + 1 + s[open + 1..].find('}')?;
        let name = &s[open + 1..name_end];
        if self.last_end(&format!("\\end{{{name}}}")) < name_end && self.last_end("\\end ") < name_end {
            return None;
        }
        let math = MATH_ENVIRONMENTS.contains(&name);
        let class = if math { Class::Inline } else { Class::Block };
        let nests = !math && !VERBATIM_ENVIRONMENTS.contains(&name);
        let b = s.as_bytes();
        let mut depth = 1;
        let mut i = name_end + 1;
        while i < b.len() {
            match b[i] {
                b'%' if nests || math => i += line_at(s, i).len(),
                b'\\' => {
                    let cmd = control_name(&s[i..]);
                    if cmd != "begin" && cmd != "end" {
                        i += 1 + cmd.len();
                        continue;
                    }
                    let j = skip_spaces(s, i + 1 + cmd.len());
                    let same =
                        s[j..].strip_prefix('{').and_then(|r| r.strip_prefix(name)).is_some_and(|r| r.starts_with('}'));
                    i = j;
                    if same {
                        i += name.len() + 2;
                        if cmd == "end" {
                            depth -= 1;
                        } else if nests {
                            depth += 1;
                        }
                        if depth == 0 {
                            let end = if name == "document" { s.trim_end().len() } else { i };
                            return Some(Command { end, class, spaces: 0 });
                        }
                    }
                }
                _ => i += 1,
            }
        }
        None
    }

    /// End of the inline LaTeX at `pos`, for skipping it.
    pub fn tex_inline_end(&self, pos: usize) -> Option<usize> {
        self.tex_at(pos).map(|c| c.end)
    }

    /// Raw LaTeX inside a paragraph; `None` when a block starts here.
    pub fn raw_tex_inline(&mut self, out: &mut Vec<Inline>) -> Option<bool> {
        if !self.has(RAW_TEX) {
            return Some(false);
        }
        let Some(cmd) = self.tex_at(self.pos) else { return Some(false) };
        if cmd.class == Class::Block {
            return None;
        }
        let end = cmd.end - cmd.spaces;
        let mut text = self.st.expand_macros(&self.src[self.pos..end], true);
        // Definitions take what follows like other commands.
        let mut end = cmd.end;
        let name = control_name(self.rest());
        while cmd.spaces == 0 && !matches!(name, "begin" | "verb" | "Verb") && self.src[end..].starts_with("{}") {
            text.push_str("{}");
            end += 2;
        }
        if definition(self.src, self.pos, self.st.at_letter).is_some() {
            if !self.src[..end].ends_with('}') {
                let spaces = skip_spaces(self.src, end);
                text.push_str(&self.src[end..spaces]);
                end = spaces;
            }
        } else {
            text.push_str(&self.src[cmd.end - cmd.spaces..cmd.end]);
        }
        let resume = self.tex_resume(self.pos, end);
        if resume < end && !self.has(LATEX_MACROS) {
            text = self.src[self.pos..resume].trim_end_matches('\n').to_string();
        }
        self.pos = resume;
        push_inline(out, Inline::RawInline("tex".into(), text));
        Some(true)
    }

    /// Where the text goes on after raw TeX. Every backslash at the end of a
    /// line in it hides one line, which is read again as Markdown.
    fn tex_resume(&self, start: usize, end: usize) -> usize {
        let raw = &self.src[start..end];
        let mut resume = end;
        let mut escaped = false;
        let mut hidden = 0;
        for (i, c) in raw.bytes().enumerate() {
            if escaped && c == b'\n' && raw.as_bytes().get(i + 1).is_some_and(|c| *c != b'\n') {
                hidden += 1;
            }
            escaped = c == b'\\' && !escaped;
        }
        for k in 0..hidden {
            let line = self.src[start..resume - usize::from(k > 0)].rfind('\n');
            let Some(line) = line else { break };
            resume = start + line + 1;
        }
        resume
    }

    /// Commands and environments that form a block of their own.
    pub fn raw_tex_block(&mut self) -> Option<Block> {
        if !self.has(RAW_TEX) || self.byte(0) != b'\\' {
            return None;
        }
        let start = self.pos;
        let outer = self.st.at_letter;
        // End of the block, and of what will belong to it if the line consists
        // of commands only.
        let mut end = start;
        let mut next = start;
        // Whether the last command only counts if the line has nothing else.
        let mut pending = false;
        while self.src[next..].starts_with('\\') {
            let Some(cmd) = self.command_at(next, !pending) else { break };
            let stop = cmd.end - cmd.spaces;
            let after = skip_spaces(self.src, stop);
            let alone = matches!(self.src.as_bytes().get(after), None | Some(b'\n'));
            match cmd.class {
                Class::Inline => break,
                Class::Block if pending && (!alone || self.src[next..].starts_with("\\begin")) => break,
                _ if !alone && (pending || cmd.class == Class::Either) => {
                    pending = true;
                    next = after;
                    continue;
                }
                _ => {}
            }
            match control_name(&self.src[next..]) {
                "makeatletter" => self.st.at_letter = true,
                "makeatother" => self.st.at_letter = false,
                _ => {}
            }
            end = stop;
            pending = false;
            if self.tex_resume(next, end) < end {
                break;
            }
            next = if alone && after < self.src.len() { skip_spaces(self.src, after + 1) } else { after };
        }
        self.st.at_letter = outer;
        if end == start {
            return None;
        }
        let resume = self.tex_resume(start, end);
        if resume < end {
            self.pos = resume;
            if !self.has(LATEX_MACROS) {
                end = resume;
            }
            let text = self.st.expand_macros(self.src[start..end].trim_end_matches('\n'), true);
            return Some(Block::RawBlock("tex".into(), text));
        }
        self.pos = skip_spaces(self.src, end);
        if self.byte(0) == b'\n' {
            self.pos += 1;
        }
        let text = self.st.expand_macros(&self.src[start..end], true);
        Some(Block::RawBlock("tex".into(), text))
    }
}

/// Whether raw text ends with a number and unit rather than a command name.
fn dimension_ends(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() > 2 && b[b.len() - 3].is_ascii_digit() && b[b.len() - 1].is_ascii_alphabetic()
}

/// Parses macro arguments from `i`; returns them and the end of the last one.
fn arguments(s: &str, mut i: usize, params: &[Param]) -> Option<(Vec<String>, usize)> {
    let mut out = Vec::new();
    for p in params {
        match p {
            Param::Star => {
                let star = s.as_bytes().get(i) == Some(&b'*');
                i += usize::from(star);
                out.push(if star { "\\BooleanTrue " } else { "\\BooleanFalse " }.to_string());
            }
            Param::Optional(default) => {
                let j = skip_line_space(s, i);
                let end = if s.as_bytes().get(j) == Some(&b'[') { group(s, j, b']') } else { None };
                match end {
                    Some(e) => {
                        out.push(s[j + 1..e - 1].to_string());
                        i = e;
                    }
                    None => out.push(default.clone()),
                }
            }
            Param::Required(after) if after.is_empty() => {
                let e = token(s, i)?;
                let text = s[i..e].trim_start();
                out.push(text.strip_prefix('{').map_or(text, |t| &t[..t.len() - 1]).to_string());
                i = e;
            }
            Param::Required(after) => {
                let j = skip_line_space(s, i);
                let n = s[j..].find(after.as_str())?;
                out.push(s[j..j + n].to_string());
                i = j + n + after.len();
            }
        }
    }
    Some((out, i))
}

enum Definition {
    /// Name, macro and whether an existing definition is replaced.
    Macro(String, Macro, bool),
    /// A copy of another control sequence.
    Alias(String, String),
}

/// Parses a definition at `pos`. `None` when it is another command,
/// `Some(None)` when the definition is malformed.
fn definition(s: &str, pos: usize, at_letter: bool) -> Option<Option<(Definition, usize)>> {
    let name = control_name(&s[pos..]);
    let i = pos + 1 + name.len();
    Some(match name {
        "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
            new_command(s, i, name == "renewcommand" || name == "DeclareRobustCommand")
        }
        "newenvironment" | "renewenvironment" | "provideenvironment" => new_environment(s, i, name.starts_with("re")),
        "NewDocumentCommand" | "RenewDocumentCommand" | "ProvideDocumentCommand" | "DeclareDocumentCommand" => {
            document_command(s, i, !name.starts_with("New") && !name.starts_with("Pro"))
        }
        "DeclareMathOperator" => math_operator(s, i),
        "def" | "edef" | "gdef" | "xdef" => primitive_def(s, i, at_letter),
        "let" => alias(s, i, at_letter),
        _ => return None,
    })
}

/// `{\name}` or `\name`.
fn defined_name(s: &str, i: usize) -> Option<(String, usize)> {
    let i = skip_line_space(s, i);
    let braced = s.as_bytes().get(i) == Some(&b'{');
    let j = if braced { skip_spaces(s, i + 1) } else { i };
    if s.as_bytes().get(j) != Some(&b'\\') {
        return None;
    }
    let name = control_name(&s[j..]).to_string();
    let mut end = j + 1 + name.len();
    if braced {
        end = skip_spaces(s, end);
        if s.as_bytes().get(end) != Some(&b'}') {
            return None;
        }
        end += 1;
    }
    Some((name, end))
}

fn skip_star(s: &str, i: usize) -> usize {
    i + usize::from(s.as_bytes().get(i) == Some(&b'*'))
}

/// `[count][default]`.
fn parameter_count(s: &str, i: usize) -> Option<(Vec<Param>, usize)> {
    let bracket = |i: usize| {
        let j = skip_line_space(s, i);
        (s.as_bytes().get(j) == Some(&b'[')).then(|| group(s, j, b']').map(|e| (&s[j + 1..e - 1], e))).flatten()
    };
    let Some((count, mut end)) = bracket(i) else { return Some((Vec::new(), i)) };
    let n: usize = count.trim().parse().ok().filter(|n| *n <= 9)?;
    let mut params = vec![Param::Required(String::new()); n];
    if let Some((default, e)) = bracket(end) {
        end = e;
        *params.first_mut()? = Param::Optional(default.to_string());
    }
    Some((params, end))
}

/// The text of the `{..}` group after `i`, and its end.
fn braced(s: &str, i: usize) -> Option<(String, usize)> {
    let j = skip_line_space(s, i);
    if s.as_bytes().get(j) != Some(&b'{') {
        return None;
    }
    let e = group(s, j, b'}')?;
    Some((s[j + 1..e - 1].to_string(), e))
}

fn new_command(s: &str, i: usize, replace: bool) -> Option<(Definition, usize)> {
    let (name, i) = defined_name(s, skip_star(s, i))?;
    let (params, i) = parameter_count(s, i)?;
    let j = skip_line_space(s, i);
    let (body, end) = match braced(s, i) {
        Some(b) => b,
        None if s.as_bytes().get(j) == Some(&b'{') => return None,
        None => {
            let e = token(s, i)?;
            (s[i..e].trim_start().to_string(), e)
        }
    };
    Some((Definition::Macro(name, Macro { params, body, end: None }, replace), end))
}

fn new_environment(s: &str, i: usize, replace: bool) -> Option<(Definition, usize)> {
    let (name, i) = braced(s, skip_star(s, i))?;
    let (params, i) = parameter_count(s, i)?;
    let (body, i) = braced(s, i)?;
    let (close, end) = braced(s, i)?;
    let m = Macro { params, body, end: Some(close) };
    Some((Definition::Macro(format!("begin{{{name}}}"), m, replace), end))
}

fn document_command(s: &str, i: usize, replace: bool) -> Option<(Definition, usize)> {
    let (name, i) = defined_name(s, i)?;
    let (spec, i) = braced(s, i)?;
    let (body, end) = braced(s, i)?;
    let mut params = Vec::new();
    let mut k = 0;
    while k < spec.len() {
        let c = spec.as_bytes()[k];
        k += 1;
        match c {
            b'm' => params.push(Param::Required(String::new())),
            b'o' => params.push(Param::Optional("\\NoValue ".into())),
            b's' => params.push(Param::Star),
            b'O' => {
                let (default, e) = braced(&spec, k)?;
                params.push(Param::Optional(default));
                k = e;
            }
            b' ' | b'+' | b'\n' => {}
            _ => return None,
        }
    }
    Some((Definition::Macro(name, Macro { params, body, end: None }, replace), end))
}

fn math_operator(s: &str, i: usize) -> Option<(Definition, usize)> {
    let (name, i) = defined_name(s, skip_star(s, i))?;
    let (text, end) = braced(s, i)?;
    let m = Macro { params: Vec::new(), body: format!("\\mathop{{\\mathrm{{{text}}}}}"), end: None };
    Some((Definition::Macro(name, m, false), end))
}

fn primitive_def(s: &str, i: usize, at_letter: bool) -> Option<(Definition, usize)> {
    let j = skip_spaces(s, i);
    if s.as_bytes().get(j) != Some(&b'\\') {
        return None;
    }
    let name = name_with(&s[j..], at_letter).to_string();
    let mut k = j + 1 + name.len();
    let open = k + s[k..].find('{')?;
    let mut params = Vec::new();
    let pattern = &s[k..open];
    if pattern.contains('\n') {
        return None;
    }
    for (n, part) in pattern.split('#').enumerate() {
        if n == 0 {
            if !part.trim().is_empty() {
                return None;
            }
            continue;
        }
        let rest = part.strip_prefix(|c: char| c.is_ascii_digit())?;
        params.push(Param::Required(rest.to_string()));
    }
    k = group(s, open, b'}')?;
    let body = s[open + 1..k - 1].to_string();
    Some((Definition::Macro(name, Macro { params, body, end: None }, true), k))
}

fn alias(s: &str, i: usize, at_letter: bool) -> Option<(Definition, usize)> {
    let j = skip_spaces(s, i);
    if s.as_bytes().get(j) != Some(&b'\\') {
        return None;
    }
    let name = name_with(&s[j..], at_letter).to_string();
    let mut k = skip_spaces(s, j + 1 + name.len());
    if s.as_bytes().get(k) == Some(&b'=') {
        k = skip_spaces(s, k + 1);
    }
    let end = match s.as_bytes().get(k)? {
        b'\n' => return None,
        b'\\' => k + 1 + name_with(&s[k..], at_letter).len(),
        _ => k + s[k..].chars().next()?.len_utf8(),
    };
    // Spaces after a command belong to it.
    let body = if s[..end].ends_with(is_alpha) && end > k + 1 { skip_spaces(s, end) } else { end };
    Some((Definition::Alias(name, s[k..body].to_string()), end))
}

/// Text produced by macro expansion may not exceed this size.
const MAX_EXPANSION: usize = 1 << 20;

impl State<'_> {
    fn define(&mut self, d: Definition) {
        let (name, m, replace) = match d {
            Definition::Macro(name, m, replace) => (name, m, replace),
            Definition::Alias(name, target) => {
                let old = target.trim_end().strip_prefix('\\').and_then(|t| self.macros.0.get(t)).cloned();
                (name, old.unwrap_or(Macro { params: Vec::new(), body: target, end: None }), true)
            }
        };
        if replace {
            self.macros.0.insert(name, m);
        } else {
            self.macros.0.entry(name).or_insert(m);
        }
    }

    /// Records the macro definitions in `text` and expands macros used in it.
    ///
    /// Definitions in math (`define` is not set) have no effect.
    pub fn expand_macros(&mut self, text: &str, define: bool) -> String {
        if !self.has(LATEX_MACROS) || !text.contains('\\') {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        self.no_definitions = !define;
        self.expand_into(text, &mut out, 0);
        out
    }

    fn expand_into(&mut self, s: &str, out: &mut String, depth: usize) {
        let mut i = 0;
        // Whether the text at `i` follows an expansion rather than its source.
        let mut expanded = true;
        while let Some(n) = s[i..].find(['\\', '%']) {
            if expanded {
                push_tex(out, &s[i..i + n]);
            } else {
                out.push_str(&s[i..i + n]);
            }
            i += n;
            if s.as_bytes()[i] == b'%' {
                let l = line_at(s, i).len();
                out.push_str(&s[i..i + l]);
                i += l;
                continue;
            }
            if self.error.is_some() || out.len() > MAX_EXPANSION {
                break;
            }
            let len = out.len();
            let next = self.expand_command(s, i, out, depth);
            expanded = out.len() - len.min(out.len()) != next - i || !out.ends_with(&s[i..next]);
            i = next;
        }
        if expanded {
            push_tex(out, &s[i..]);
        } else {
            out.push_str(&s[i..]);
        }
    }

    /// Handles the command at `i`; returns where to continue.
    fn expand_command(&mut self, s: &str, i: usize, out: &mut String, depth: usize) -> usize {
        let name = name_with(&s[i..], self.at_letter);
        let mut end = i + 1 + name.len();
        match name {
            "makeatletter" => self.at_letter = true,
            "makeatother" => self.at_letter = false,
            _ => {}
        }
        if depth == 0 && !self.no_definitions {
            if let Some(Some((d, e))) = definition(s, i, self.at_letter) {
                self.define(d);
                out.push_str(&s[i..e]);
                return e;
            }
        }
        if name == "ifstrequal" {
            let four = [const { Param::Required(String::new()) }; 4];
            if let Some((args, e)) = arguments(s, end, &four) {
                self.expand_into(if args[0] == args[1] { &args[2] } else { &args[3] }, out, depth + 1);
                return e;
            }
        }
        if name == "xspace" {
            let next = s[end..].trim_start_matches([' ', '\t']);
            if next.starts_with(char::is_alphanumeric) {
                out.push(' ');
            }
            return s.len() - next.len();
        }
        let mut key = name.to_string();
        if name == "begin" || name == "end" {
            if let Some((env, e)) = braced(s, end) {
                if self.macros.0.contains_key(&format!("begin{{{env}}}")) {
                    key = format!("begin{{{env}}}");
                    end = e;
                } else if name == "begin" && self.macros.0.contains_key(&env) {
                    // As in TeX, `\begin{x}` runs `\x`.
                    key = env;
                    end = e;
                }
            }
        }
        let Some(m) = self.macros.0.get(&key).cloned() else {
            push_tex(out, &s[i..end]);
            return end;
        };
        if name == "end" {
            self.expand_into(&m.end.unwrap_or_default(), out, depth + 1);
            push_tex(out, "\\egroup");
            return end;
        }
        if depth > 100 {
            self.error = Some(Error::Other(91, format!("Loop encountered in expanding macro {name}")));
            return s.len();
        }
        let Some((args, e)) = arguments(s, end, &m.params) else {
            push_tex(out, &s[i..end]);
            return end;
        };
        if m.end.is_some() {
            out.push_str("\\bgroup ");
        }
        self.expand_into(&substitute(&m.body, &args), out, depth + 1);
        // Spaces after a command without arguments belong to the command.
        if m.params.is_empty() && depth == 0 && name.starts_with(is_alpha) {
            skip_spaces(s, e)
        } else {
            e
        }
    }
}

/// Replaces `#1`..`#9`.
fn substitute(body: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        let arg = chars.peek().filter(|_| c == '#').and_then(|d| d.to_digit(10)).and_then(|d| args.get(d as usize - 1));
        match arg {
            Some(a) => {
                push_tex(&mut out, a);
                chars.next();
            }
            None => out.push(c),
        }
    }
    out
}

/// Appends TeX source, separating a command name from a following letter.
fn push_tex(out: &mut String, s: &str) {
    if s.starts_with(is_alnum) {
        // Looks for a command name of reasonable length.
        let n = out.chars().rev().take(100).take_while(|c| is_alpha(*c)).map(char::len_utf8).sum::<usize>();
        let head = &out[..out.len() - n];
        if head.len() < out.len() && head.ends_with('\\') && !head.ends_with("\\\\") {
            out.push(' ');
        }
    }
    out.push_str(s);
}
