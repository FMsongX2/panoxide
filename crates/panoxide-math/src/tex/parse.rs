//! Recursive-descent parser for TeX math.

use super::macros;
use crate::ast::{Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::symbols;
use crate::tables::Kind;

pub(super) type Res<T> = Result<T, ()>;

/// Nesting limit that keeps malicious input from exhausting the stack.
const MAX_DEPTH: usize = 400;

pub(super) struct Parser<'a> {
    pub(super) src: &'a str,
    pub(super) pos: usize,
    depth: usize,
    /// Furthest position at which parsing failed, for the error message.
    furthest: usize,
    /// Right operand of `\choose`, where another one is an error.
    in_choose: bool,
    /// Whether the next list ends at `\rVert`.
    in_vert: bool,
    /// Where a `\lVert` without a partner stands.
    open_verts: std::collections::HashSet<usize>,
    /// Placement of the last expression when it had no scripts.
    last: Placement,
}

/// Limits requested for the scripts of an atom.
#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Scripts,
    Movable,
    Limits,
}

/// Parses a formula; the error message names the unexpected input.
pub fn parse(tex: &str) -> Result<Vec<Exp>, String> {
    let src = macros::expand(tex);
    let mut p = Parser {
        src: &src,
        pos: 0,
        depth: 0,
        furthest: 0,
        in_choose: false,
        in_vert: false,
        open_verts: Default::default(),
        last: Placement::Scripts,
    };
    let r = p.list();
    p.skip_ignored();
    match r {
        Ok(l) if p.pos == src.len() => Ok(l),
        _ => Err(p.error()),
    }
}

/// Width in em of the one-character spacing commands.
pub(super) fn short_space(name: &str) -> f64 {
    match name {
        "," => 3.0 / 18.0,
        "!" => -3.0 / 18.0,
        ";" => 5.0 / 18.0,
        _ => 4.0 / 18.0,
    }
}

fn math_style(name: &str) -> Option<Style> {
    Some(match name {
        "mathrm" | "mathup" => Style::Normal,
        "mathbf" => Style::BoldRoman,
        "boldsymbol" | "bm" | "symbf" | "mathbold" | "pmb" | "mathbfup" => Style::Bold,
        "mathbfit" => Style::BoldItalic,
        "mathit" => Style::Italic,
        "mathtt" => Style::Mono,
        "mathsf" | "mathsfup" => Style::Sans,
        "mathbfsfup" => Style::SansBold,
        "mathsfit" => Style::SansItalic,
        "mathbfsfit" => Style::SansBoldItalic,
        "mathbb" | "mathds" => Style::DoubleStruck,
        "mathcal" | "mathscr" => Style::Script,
        "mathbfcal" | "mathbfscr" => Style::BoldScript,
        "mathfrak" => Style::Fraktur,
        "mathbffrak" => Style::BoldFraktur,
        _ => return None,
    })
}

fn text_style(name: &str) -> Option<Style> {
    Some(match name {
        "text" | "mbox" | "textrm" => Style::Normal,
        "textbf" => Style::Bold,
        "textit" => Style::Italic,
        "textsf" => Style::Sans,
        "texttt" => Style::Mono,
        _ => return None,
    })
}

fn atom_class(name: &str) -> Option<Class> {
    Some(match name {
        "mathop" => Class::Op,
        "mathbin" => Class::Bin,
        "mathrel" => Class::Rel,
        "mathord" => Class::Ord,
        "mathopen" => Class::Open,
        "mathclose" => Class::Close,
        "mathpunct" => Class::Punct,
        _ => return None,
    })
}

fn scale(name: &str) -> Option<f64> {
    let (stem, factor) = match name.strip_suffix(['l', 'r']).unwrap_or(name) {
        "big" => ("big", 1.2),
        "Big" => ("Big", 1.8),
        "bigg" => ("bigg", 2.4),
        "Bigg" => ("Bigg", 3.0),
        _ => return None,
    };
    debug_assert!(name.starts_with(stem));
    Some(factor)
}

/// Column alignments and delimiters of the matrix-like environments.
struct EnvSpec {
    cycle: &'static [Align],
    open: &'static str,
    close: &'static str,
}

fn environment(name: &str) -> Option<EnvSpec> {
    use Align::*;
    let e = |cycle, open, close| Some(EnvSpec { cycle, open, close });
    match name.strip_suffix('*').unwrap_or(name) {
        "matrix" | "smallmatrix" => e(&[Center], "", ""),
        "pmatrix" => e(&[Center], "(", ")"),
        "bmatrix" => e(&[Center], "[", "]"),
        "Bmatrix" => e(&[Center], "{", "}"),
        "vmatrix" => e(&[Center], "∣", "∣"),
        "Vmatrix" => e(&[Center], "∥", "∥"),
        "cases" => e(&[Left], "{", ""),
        "align" | "aligned" | "alignat" | "alignedat" | "split" => e(&[Right, Left], "", ""),
        "gather" | "gathered" | "multline" | "multlined" => e(&[Center], "", ""),
        "flalign" => e(&[Left, Right], "", ""),
        "eqnarray" => e(&[Right, Center, Left], "", ""),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    pub(super) fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    pub(super) fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    pub(super) fn advance(&mut self, c: char) {
        self.pos += c.len_utf8();
    }

    pub(super) fn eat(&mut self, p: &str) -> bool {
        let hit = self.rest().starts_with(p);
        if hit {
            self.pos += p.len();
        }
        hit
    }

    pub(super) fn expect(&mut self, p: &str) -> Res<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.fail()
        }
    }

    pub(super) fn fail<T>(&mut self) -> Res<T> {
        self.furthest = self.furthest.max(self.pos);
        Err(())
    }

    pub(super) fn enter(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.fail();
        }
        Ok(())
    }

    pub(super) fn leave(&mut self) {
        self.depth -= 1;
    }

    fn error(&self) -> String {
        let at = self.furthest.max(self.pos);
        let rest = &self.src[at..];
        let what = match rest.chars().next() {
            None => "unexpected end of input".to_string(),
            Some('\\') => {
                let n = rest[1..]
                    .bytes()
                    .take_while(|b| b.is_ascii_alphabetic())
                    .count();
                format!("unexpected control sequence {}", &rest[..n + 1])
            }
            Some(c) => format!("unexpected {:?}", c.to_string()),
        };
        what
    }

    pub(super) fn skip_space(&mut self) {
        let r = self.rest();
        self.pos += r.len() - r.trim_start().len();
    }

    /// Skips blanks, comments and commands without output.
    pub(super) fn skip_ignored(&mut self) {
        loop {
            self.skip_space();
            let start = self.pos;
            match self.peek() {
                Some('%') => {
                    let r = self.rest();
                    self.pos += r.find('\n').map_or(r.len(), |i| i + 1);
                }
                Some('\\') => match self.raw_command() {
                    Some("allowbreak" | "nonumber") => {}
                    Some("label" | "tag") => {
                        self.skip_space();
                        // Braces inside the argument are an error.
                        if self.braced_raw().is_none_or(|a| a.contains('{') && !a.contains("\\{")) {
                            self.pos = start;
                            return;
                        }
                    }
                    _ => {
                        self.pos = start;
                        return;
                    }
                },
                _ => return,
            }
        }
    }

    /// Control sequence name without the backslash.
    pub(super) fn raw_command(&mut self) -> Option<&'a str> {
        let r = self.rest().strip_prefix('\\')?;
        let n = r.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
        let name = if n > 0 {
            &r[..n]
        } else {
            &r[..r.chars().next()?.len_utf8()]
        };
        self.pos += 1 + name.len();
        Some(name)
    }

    fn peek_command(&self) -> Option<&'a str> {
        let mut q = Parser {
            src: self.src,
            pos: self.pos,
            depth: 0,
            furthest: 0,
            in_choose: false,
        in_vert: false,
        open_verts: Default::default(),
            last: Placement::Scripts,
        };
        q.raw_command()
    }

    /// Contents of a balanced `{...}` as source text.
    pub(super) fn braced_raw(&mut self) -> Option<&'a str> {
        let r = self.rest();
        if !r.starts_with('{') {
            return None;
        }
        let mut depth = 0;
        let mut escaped = false;
        for (i, b) in r.bytes().enumerate() {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos += i + 1;
                        return Some(&r[1..i]);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Optional `[...]` as source text.
    pub(super) fn bracketed_raw(&mut self) -> Option<&'a str> {
        let r = self.rest();
        if !r.starts_with('[') {
            return None;
        }
        let end = r.find(']')?;
        self.pos += end + 1;
        Some(&r[1..end])
    }

    // ---- lists ------------------------------------------------------------

    /// Expressions up to a token that cannot start one. The caller checks what
    /// follows.
    pub(super) fn list(&mut self) -> Res<Vec<Exp>> {
        self.list_until(false, false)
    }

    pub(super) fn list_until(&mut self, stop_at_bracket: bool, units: bool) -> Res<Vec<Exp>> {
        let mut l = self.raw_list(stop_at_bracket, units)?;
        normalize(&mut l);
        Ok(l)
    }

    fn raw_list(&mut self, stop_at_bracket: bool, units: bool) -> Res<Vec<Exp>> {
        self.enter()?;
        let in_vert = std::mem::take(&mut self.in_vert);
        let mut out = Vec::new();
        self.skip_ignored();
        while let Some(c) = self.peek() {
            match c {
                '}' | '&' | '$' | '#' | '"' => break,
                ']' if stop_at_bracket => break,
                '\\' => {
                    let start = self.pos;
                    let name = self.raw_command();
                    match name {
                        Some("\\" | "end" | "right" | "middle" | ")" | "]") => {
                            self.pos = start;
                            break;
                        }
                        Some("rVert") if in_vert => {
                            self.pos = start;
                            break;
                        }
                        Some(n @ ("choose" | "brack" | "brace")) => {
                            self.skip_ignored();
                            if std::mem::replace(&mut self.in_choose, true) {
                                return self.fail();
                            }
                            self.in_vert = in_vert;
                            let mut right = self.raw_list(stop_at_bracket, units)?;
                            // A sole operator stays one.
                            for side in [&mut out, &mut right] {
                                if side.len() > 1 {
                                    normalize(side);
                                }
                            }
                            self.in_choose = false;
                            let (open, close) = match n {
                                "choose" => ("(", ")"),
                                "brack" => ("[", "]"),
                                _ => ("{", "}"),
                            };
                            let e = binom(open, close, Exp::from_vec(out), Exp::from_vec(right));
                            self.leave();
                            return Ok(vec![e]);
                        }
                        _ => {}
                    }
                    self.pos = start;
                    if units {
                        if let Some(e) = self.unit()? {
                            out.push(e);
                            continue;
                        }
                    }
                    out.push(self.expr()?);
                }
                _ => out.push(self.expr()?),
            }
        }
        self.leave();
        Ok(out)
    }

    fn group(&mut self) -> Res<Exp> {
        Ok(self.group_atom()?.0)
    }

    /// `{...}` as one expression; a lone operator keeps its limits.
    fn group_atom(&mut self) -> Res<(Exp, Placement)> {
        self.last = Placement::Scripts;
        self.expect("{")?;
        let mut l = self.raw_list(false, false)?;
        if l.len() > 1 {
            normalize(&mut l);
        }
        let placement = if l.len() == 1 {
            self.last
        } else {
            Placement::Scripts
        };
        self.expect("}")?;
        self.skip_ignored();
        Ok((Exp::from_vec(l), placement))
    }

    /// `{...}` as a list, or a single-token argument.
    fn arg_list(&mut self) -> Res<Vec<Exp>> {
        self.skip_ignored();
        if self.eat("{") {
            let l = self.list()?;
            self.expect("}")?;
            self.skip_ignored();
            Ok(l)
        } else {
            let mut l = vec![self.arg()?];
            normalize(&mut l);
            Ok(l)
        }
    }

    // ---- expressions ------------------------------------------------------

    /// An atom with its scripts.
    fn expr(&mut self) -> Res<Exp> {
        self.enter()?;
        let start = self.pos;
        if let Some(name) = self.raw_command() {
            let skipped = match name {
                "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" => true,
                _ => {
                    self.pos = start;
                    false
                }
            };
            if skipped {
                self.skip_ignored();
                if let Some("displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle") =
                    self.peek_command()
                {
                    return self.fail();
                }
            }
        }
        let (base, placement) = match self.peek() {
            // Scripts without a base form an atom, which can take scripts again.
            Some('^' | '_') => {
                let e = Exp::Ident(String::new());
                (self.scripts(e, Placement::Scripts)?, Placement::Scripts)
            }
            _ => self.atom()?,
        };
        let placement = self.limits_modifier(placement);
        let bare = !matches!(self.peek(), Some('^' | '_' | '\''));
        let e = self.scripts(base, placement)?;
        self.last = if bare { placement } else { Placement::Scripts };
        self.leave();
        Ok(e)
    }

    fn limits_modifier(&mut self, placement: Placement) -> Placement {
        let r = match self.peek_command() {
            Some("limits") => Placement::Limits,
            Some("nolimits") => Placement::Scripts,
            _ => return placement,
        };
        self.raw_command();
        self.skip_ignored();
        r
    }

    fn scripts(&mut self, base: Exp, placement: Placement) -> Res<Exp> {
        self.enter()?;
        let (sub, sup) = match self.peek() {
            Some('_') => {
                let (a, p) = self.script_arg('_')?;
                let modifier = self.has_limits_modifier();
                match self.peek() {
                    _ if modifier => (Some(self.nested_scripts(a, p)?), None),
                    Some('^') => (Some(a), Some(self.script_arg('^')?.0)),
                    Some('\'') => (Some(a), Some(self.prime_script())),
                    Some('_') => (Some(self.nested_scripts(a, p)?), None),
                    _ => (Some(a), None),
                }
            }
            Some('^') => {
                let (a, p) = self.script_arg('^')?;
                let modifier = self.has_limits_modifier();
                match self.peek() {
                    _ if modifier => (None, Some(self.nested_scripts(a, p)?)),
                    Some('_') => (Some(self.script_arg('_')?.0), Some(a)),
                    Some('^' | '\'') => (None, Some(self.nested_scripts(a, p)?)),
                    _ => (None, Some(a)),
                }
            }
            Some('\'') => {
                let p = self.prime_script();
                match self.peek() {
                    Some('_') => (Some(self.script_arg('_')?.0), Some(p)),
                    _ => (None, Some(p)),
                }
            }
            _ => (None, None),
        };
        self.leave();
        if sub.is_none() && sup.is_none() {
            return Ok(base);
        }
        let base = Box::new(base);
        let (sub, sup) = (sub.map(Box::new), sup.map(Box::new));
        Ok(if placement == Placement::Scripts {
            Exp::Scripts { base, sub, sup }
        } else {
            Exp::Limits {
                movable: placement == Placement::Movable,
                base,
                under: sub,
                over: sup,
            }
        })
    }

    fn primes(&mut self) -> String {
        let mut n = 0;
        while self.eat("'") {
            n += 1;
            self.skip_ignored();
        }
        prime_string(n)
    }

    fn prime_script(&mut self) -> Exp {
        Exp::Sym(Class::Punct, self.primes())
    }

    fn has_limits_modifier(&self) -> bool {
        matches!(self.peek_command(), Some("limits" | "nolimits"))
    }

    /// Scripts of a script, as in `x_a_b`.
    fn nested_scripts(&mut self, base: Exp, placement: Placement) -> Res<Exp> {
        let placement = self.limits_modifier(placement);
        self.scripts(base, placement)
    }

    fn script_arg(&mut self, c: char) -> Res<(Exp, Placement)> {
        self.advance(c);
        self.skip_space();
        match self.peek() {
            Some('^' | '_') => {
                let e = Exp::Ident(String::new());
                Ok((self.scripts(e, Placement::Scripts)?, Placement::Scripts))
            }
            Some('%') => self.fail(),
            _ => {
                if matches!(
                    self.peek_command(),
                    Some("displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle")
                ) {
                    return Ok((self.expr()?, Placement::Scripts));
                }
                self.atom()
            }
        }
    }

    /// Argument of a command: a group, one digit, one symbol or an accent.
    pub(super) fn arg(&mut self) -> Res<Exp> {
        self.skip_ignored();
        match self.peek() {
            Some('{') => self.group(),
            Some(c) if c.is_ascii_digit() => {
                self.advance(c);
                self.skip_ignored();
                Ok(Exp::Num(c.to_string()))
            }
            Some('\\') => {
                let start = self.pos;
                let name = self.raw_command().unwrap_or("");
                let allowed = match name {
                    "sqrt" => {
                        self.skip_ignored();
                        return Ok(Exp::Sym(Class::Accent, "√".into()));
                    }
                    "not" => {
                        let base = Box::new(self.arg()?);
                        return Ok(overlay(base));
                    }
                    // Delimiters mean other characters here than elsewhere.
                    "|" | "Vert" | "vert" | "langle" | "rangle" | "llbracket" | "rrbracket" => {
                        self.skip_ignored();
                        let (class, s) = match name {
                            "vert" => (Class::Op, "|"),
                            "langle" => (Class::Open, "\u{2329}"),
                            "rangle" => (Class::Close, "\u{232a}"),
                            "llbracket" => (Class::Open, "\u{301a}"),
                            "rrbracket" => (Class::Close, "\u{301b}"),
                            _ => (Class::Op, "‖"),
                        };
                        return Ok(Exp::Sym(class, s.into()));
                    }
                    "lVert" | "rVert" | "lvert" | "rvert" => false,
                    "}" | "#" | "$" | "%" | "&" | "_" | "pmod" | "bmod" | "mod" | "pod"
                    | "quad" | "qquad" | "," | ":" | ";" | "!" | ">" | " " => true,
                    _ => {
                        symbols::accent(name).is_some()
                            || matches!(symbols::command(name), Some((_, k)) if k != Kind::Text)
                    }
                };
                self.pos = start;
                if !allowed {
                    return self.fail();
                }
                Ok(self.atom()?.0)
            }
            Some('}' | '$') | None => self.fail(),
            Some('.') => {
                self.advance('.');
                self.skip_ignored();
                Ok(Exp::Sym(Class::Ord, ".".into()))
            }
            Some(
                '+' | '-' | '*' | '/' | '=' | '<' | '>' | ',' | ';' | ':' | '!' | '?' | '@' | '~'
                | '\'',
            ) => Ok(self.atom()?.0),
            Some(c) => {
                self.advance(c);
                self.skip_ignored();
                Ok(Exp::Ident(c.to_string()))
            }
        }
    }

    /// Argument of `\mathrel` and the like: a group or any atom.
    fn atom_arg(&mut self) -> Res<Vec<Exp>> {
        self.skip_ignored();
        match self.peek() {
            Some('{') => self.arg_list(),
            Some('^' | '_') => Ok(vec![
                self.scripts(Exp::Ident(String::new()), Placement::Scripts)?
            ]),
            _ => Ok(vec![self.atom()?.0]),
        }
    }

    fn atom(&mut self) -> Res<(Exp, Placement)> {
        let Some(c) = self.peek() else {
            return self.fail();
        };
        let e = match c {
            '\\' => return self.command(),
            '{' => return self.group_atom(),
            '0'..='9' | '.' => match self.number() {
                Some(n) => Exp::Num(n),
                None => {
                    self.advance(c);
                    Exp::Sym(Class::Ord, c.to_string())
                }
            },
            '\'' => {
                let e = Exp::Sym(Class::Ord, self.primes());
                return Ok((e, Placement::Scripts));
            }
            '}' | '&' | '$' | '#' | '"' | '^' | '_' => return self.fail(),
            _ => {
                self.advance(c);
                match c {
                    '-' => Exp::Sym(Class::Bin, "−".into()),
                    '~' => Exp::Space(4.0 / 18.0),
                    '`' if self.eat("`") => Exp::Text(Style::Normal, "“".into()),
                    '`' => Exp::Text(Style::Normal, "‘".into()),
                    ':' if self.eat("=") => Exp::Sym(Class::Rel, ":=".into()),
                    _ => symbols::sym(symbols::char_kind(c), c.encode_utf8(&mut [0; 4])),
                }
            }
        };
        self.skip_ignored();
        let p = default_placement(&e);
        Ok((e, p))
    }

    /// `12`, `1.5` or `.5`.
    fn number(&mut self) -> Option<String> {
        let r = self.rest().as_bytes();
        let digits = |from: usize| r[from..].iter().take_while(|b| b.is_ascii_digit()).count();
        let mut n = digits(0);
        if r.get(n) == Some(&b'.') {
            let frac = digits(n + 1);
            if frac > 0 {
                n += 1 + frac;
            }
        }
        if n == 0 {
            return None;
        }
        let s = self.rest()[..n].to_string();
        self.pos += n;
        Some(s)
    }

    // ---- commands ---------------------------------------------------------

    fn command(&mut self) -> Res<(Exp, Placement)> {
        let start = self.pos;
        let Some(name) = self.raw_command() else {
            return self.fail();
        };
        self.enter()?;
        let r = self.command_body(name);
        self.leave();
        match r {
            Ok(r) => {
                self.skip_ignored();
                Ok(r)
            }
            Err(()) => {
                if self.furthest <= start + name.len() + 1 {
                    self.furthest = start;
                }
                Err(())
            }
        }
    }

    fn command_body(&mut self, name: &'a str) -> Res<(Exp, Placement)> {
        let plain = |e: Exp| Ok((e, Placement::Scripts));
        if let Some(style) = math_style(name) {
            let mut l = self.arg_list()?;
            if let [Exp::Group(inner)] = l.as_mut_slice() {
                l = std::mem::take(inner);
            }
            return plain(Exp::Styled(style, l));
        }
        if let Some(style) = text_style(name) {
            return plain(self.text_arg(style)?);
        }
        if let Some(size) = scale(name) {
            self.skip_ignored();
            let e = self.scaled_delimiter()?;
            return plain(Exp::Scaled(size, Box::new(e)));
        }
        if let Some(class) = atom_class(name) {
            let l = self.atom_arg()?;
            let e = reclass(class, l);
            let p = if class == Class::Op {
                default_placement(&e)
            } else {
                Placement::Scripts
            };
            return Ok((e, p));
        }
        if let Some((mark, below)) = symbols::accent(name) {
            let base = Box::new(self.arg()?);
            let class = match name {
                "overline" | "overbrace" | "overbracket" | "overparen" | "wideparen" => Class::Over,
                "underline" | "underbar" | "underbrace" | "underbracket" | "underparen" => {
                    Class::Under
                }
                _ => Class::Accent,
            };
            let mark = Some(Box::new(Exp::Sym(class, mark.to_string())));
            let (under, over) = if below { (mark, None) } else { (None, mark) };
            let e = Exp::Limits {
                movable: false,
                base,
                under,
                over,
            };
            let p = match name {
                "overbrace" | "overbracket" | "underbrace" | "underbracket" => Placement::Limits,
                _ => Placement::Scripts,
            };
            return Ok((e, p));
        }
        match name {
            "frac" | "dfrac" | "tfrac" => {
                let kind = match name {
                    "frac" => FracKind::Normal,
                    "dfrac" => FracKind::Display,
                    _ => FracKind::Text,
                };
                let a = self.arg()?;
                let b = self.arg()?;
                plain(Exp::Frac(kind, Box::new(a), Box::new(b)))
            }
            "binom" => {
                let a = self.arg()?;
                let b = self.arg()?;
                plain(binom("(", ")", a, b))
            }
            "genfrac" => self.genfrac().and_then(plain),
            "sqrt" => self.sqrt().and_then(plain),
            "surd" => {
                let a = self.arg()?;
                plain(Exp::Sqrt(Box::new(a)))
            }
            "left" => self.fenced().and_then(plain),
            "lVert" => {
                let e = self.norm();
                plain(e.unwrap_or_else(|| Exp::Sym(Class::Open, "∥".into())))
            }
            "begin" => self.environment().and_then(plain),
            "operatorname" => {
                let star = self.eat("*");
                self.skip_ignored();
                let l = if self.eat("{") {
                    let l = self.operator_name()?;
                    self.expect("}")?;
                    l
                } else {
                    vec![self.arg()?]
                };
                let e = match plain_text(&l) {
                    Some(s) => Exp::Func(s),
                    None => Exp::Styled(Style::Normal, vec![Exp::from_vec(l)]),
                };
                let p = if star {
                    Placement::Movable
                } else {
                    default_placement(&e)
                };
                Ok((e, p))
            }
            "overset" | "stackrel" | "underset" => {
                let mark = Some(Box::new(self.arg()?));
                let base = Box::new(self.arg()?);
                let (under, over) = if name == "underset" {
                    (mark, None)
                } else {
                    (None, mark)
                };
                plain(Exp::Limits {
                    movable: false,
                    base,
                    under,
                    over,
                })
            }
            "xrightarrow" | "xleftarrow" => {
                self.skip_ignored();
                let under = if self.eat("[") {
                    let l = self.list_until(true, false)?;
                    self.expect("]")?;
                    Some(Box::new(Exp::from_vec(l)))
                } else {
                    None
                };
                let over = Some(Box::new(self.arg()?));
                let arrow = if name == "xrightarrow" { "→" } else { "←" };
                plain(Exp::Limits {
                    movable: false,
                    base: Box::new(Exp::Sym(Class::Op, arrow.into())),
                    under,
                    over,
                })
            }
            "color" => {
                self.skip_ignored();
                if self.braced_raw().is_none() {
                    return self.fail();
                }
                let e = self.arg()?;
                let p = default_placement(&e);
                Ok((e, p))
            }
            "substack" => self.substack().and_then(plain),
            "phantom" => {
                let a = self.arg()?;
                plain(Exp::Phantom(Box::new(a)))
            }
            "boxed" => {
                let a = self.arg()?;
                plain(Exp::Boxed(Box::new(a)))
            }
            "cancel" | "bcancel" | "xcancel" => {
                let strike = match name {
                    "cancel" => Strike::Forward,
                    "bcancel" => Strike::Back,
                    _ => Strike::Cross,
                };
                let a = self.arg()?;
                plain(Exp::Cancel(strike, Box::new(a)))
            }
            "ensuremath" => {
                self.skip_ignored();
                self.group().and_then(plain)
            }
            "hspace" | "mspace" => {
                self.skip_ignored();
                let dimen = self.braced_raw();
                match dimen.and_then(|d| dimension(d, name == "mspace")) {
                    Some(w) => plain(Exp::Space(w)),
                    None => self.fail(),
                }
            }
            "quad" => plain(Exp::Space(1.0)),
            "qquad" => plain(Exp::Space(2.0)),
            "enspace" => plain(Exp::Space(0.5)),
            "," | ":" | ";" | "!" | ">" | " " | "\n" => plain(Exp::Space(short_space(name))),
            "bmod" | "mod" | "pmod" | "pod" => {
                self.skip_ignored();
                if matches!(self.peek(), None | Some('}')) {
                    return self.fail();
                }
                let a = self.expr()?;
                let med = 4.0 / 18.0;
                let func = || Exp::Func("mod".into());
                let mut l = Vec::with_capacity(6);
                l.push(Exp::Space(if name == "mod" { 2.0 * med } else { med }));
                match name {
                    "bmod" | "mod" => l.extend([func(), Exp::Space(med), a]),
                    _ => {
                        l.push(Exp::Sym(Class::Open, "(".into()));
                        if name == "pmod" {
                            l.extend([func(), Exp::Space(med)]);
                        }
                        l.extend([a, Exp::Sym(Class::Close, ")".into())]);
                    }
                }
                plain(Exp::Group(l))
            }
            "not" => self.not().and_then(plain),
            "num" | "ang" | "si" | "unit" | "SI" | "qty" | "SIrange" | "qtyrange" | "numrange"
            | "numlist" => self.siunitx(name).and_then(plain),
            "'" | "`" | "\"" | "~" | "=" | "." | "c" | "v" | "u" => {
                let s = self.math_accented(name)?;
                plain(Exp::Text(Style::Normal, s))
            }
            _ => match symbols::command(name) {
                Some((s, kind)) => {
                    let e = symbols::sym(kind, s);
                    let p = default_placement(&e);
                    Ok((e, p))
                }
                None => match name {
                    "|" => plain(Exp::Sym(Class::Close, "∥".into())),
                    "{" => plain(Exp::Sym(Class::Open, "{".into())),
                    "}" => plain(Exp::Sym(Class::Close, "}".into())),
                    "#" | "$" | "%" | "&" | "_" | "^" => plain(Exp::Sym(Class::Ord, name.into())),
                    _ => self.fail(),
                },
            },
        }
    }

    /// Contents of `\operatorname{...}`: atoms whose scripts stay separate.
    fn operator_name(&mut self) -> Res<Vec<Exp>> {
        self.enter()?;
        let mut out = Vec::new();
        self.skip_ignored();
        loop {
            match self.peek() {
                Some('}') => break,
                Some('^' | '_') => {
                    let e = Exp::Ident(String::new());
                    out.push(self.scripts(e, Placement::Scripts)?);
                }
                _ => out.push(self.atom()?.0),
            }
        }
        self.leave();
        Ok(out)
    }

    fn math_accented(&mut self, name: &str) -> Res<String> {
        let start = self.pos;
        match self.accented(name) {
            Ok(s) => Ok(s),
            Err(()) => {
                self.pos = start;
                if self.peek() == Some('{') && !self.eat("{}") {
                    return self.fail();
                }
                Ok(name.to_string())
            }
        }
    }

    fn sqrt(&mut self) -> Res<Exp> {
        let start = self.pos;
        self.skip_ignored();
        let index = if self.eat("[") {
            let l = self.list_until(true, false)?;
            self.expect("]")?;
            Some(Exp::from_vec(l))
        } else {
            None
        };
        match (self.arg(), index) {
            (Ok(a), None) => Ok(Exp::Sqrt(Box::new(a))),
            (Ok(a), Some(i)) => Ok(Exp::Root(Box::new(i), Box::new(a))),
            (Err(()), None) if self.peek() != Some('{') => {
                self.pos = start;
                Ok(Exp::Sym(Class::Accent, "√".into()))
            }
            _ => Err(()),
        }
    }

    fn genfrac(&mut self) -> Res<Exp> {
        let open = self.genfrac_delimiter()?;
        let close = self.genfrac_delimiter()?;
        self.skip_ignored();
        let Some(thickness) = self.braced_raw() else {
            return self.fail();
        };
        self.skip_ignored();
        if self.braced_raw().is_none() {
            return self.fail();
        }
        let a = self.arg()?;
        let b = self.arg()?;
        let kind = if thickness.trim() == "0pt" {
            FracKind::NoBar
        } else {
            FracKind::Normal
        };
        let frac = Exp::Frac(kind, Box::new(a), Box::new(b));
        Ok(fence(open, close, frac))
    }

    fn genfrac_delimiter(&mut self) -> Res<String> {
        self.skip_ignored();
        let braced = self.eat("{");
        let escaped = self.eat("\\");
        let c = match self.peek() {
            Some(c) if escaped && !matches!(c, '{' | '}' | '|') => {
                let _ = c;
                return self.fail();
            }
            Some(c) if escaped || !matches!(c, '{' | '}') => c,
            _ => return self.fail(),
        };
        self.advance(c);
        if braced {
            self.expect("}")?;
        }
        Ok(if escaped && c == '|' { '∥' } else { c }.to_string())
    }

    fn substack(&mut self) -> Res<Exp> {
        self.skip_ignored();
        self.expect("{")?;
        let mut rows = Vec::new();
        loop {
            let l = self.list()?;
            rows.push(vec![vec![Exp::from_vec(l)]]);
            if !self.row_end()? {
                break;
            }
        }
        self.expect("}")?;
        Ok(Exp::Array(vec![Align::Center], rows))
    }

    fn not(&mut self) -> Res<Exp> {
        self.skip_ignored();
        match self.peek() {
            Some('{') => {
                let base = Box::new(self.group()?);
                Ok(overlay(base))
            }
            Some('\\') => {
                let start = self.pos;
                let name = self.raw_command().unwrap_or("");
                match symbols::command(name) {
                    Some((s, Kind::Rel)) => Ok(Exp::Sym(Class::Rel, negate(s))),
                    Some((s, Kind::Ident)) => Ok(Exp::Ident(negate(s))),
                    _ => {
                        self.pos = start;
                        self.fail()
                    }
                }
            }
            Some(c) if c.is_ascii_digit() => {
                self.advance(c);
                Ok(Exp::Num(negate(c.encode_utf8(&mut [0; 4]))))
            }
            Some(c) => {
                let s = negate(c.encode_utf8(&mut [0; 4]));
                let e = match (c, symbols::char_kind(c)) {
                    ('<' | '>' | '=' | ':', _) => Exp::Sym(Class::Rel, s),
                    ('|' | '(' | ')' | '[' | ']' | '^' | '_', _) => Exp::Ident(s),
                    (_, Kind::Ident) => Exp::Ident(s),
                    _ if !c.is_ascii() => Exp::Ident(s),
                    _ => return self.fail(),
                };
                self.advance(c);
                Ok(e)
            }
            None => self.fail(),
        }
    }

    // ---- delimiters -------------------------------------------------------

    /// Delimiter after `\left`, `\right` or `\middle`.
    fn delimiter(&mut self) -> Res<String> {
        self.skip_ignored();
        let start = self.pos;
        let s = match self.peek() {
            Some(c @ ('(' | ')' | '[' | ']' | '|')) => {
                self.advance(c);
                c.to_string()
            }
            Some('.') => {
                self.advance('.');
                String::new()
            }
            Some('<') => {
                self.advance('<');
                "⟨".into()
            }
            Some('>') => {
                self.advance('>');
                "⟩".into()
            }
            Some('\\') => {
                let name = self.raw_command().unwrap_or("");
                match name {
                    "{" | "}" => name.into(),
                    "|" => "∥".into(),
                    _ if is_delimiter_command(name) => {
                        symbols::command(name).map_or("", |c| c.0).to_string()
                    }
                    _ => {
                        self.pos = start;
                        return self.fail();
                    }
                }
            }
            _ => return self.fail(),
        };
        self.skip_ignored();
        Ok(s)
    }

    fn scaled_delimiter(&mut self) -> Res<Exp> {
        match self.peek() {
            Some('\\') => {
                let at = self.pos;
                let name = self.raw_command().unwrap_or("");
                if matches!(name, "{" | "}" | "|") || is_delimiter_command(name) {
                    self.pos = at;
                    return Ok(self.command()?.0);
                }
                self.pos = at;
                self.fail()
            }
            Some(
                '(' | ')' | '[' | ']' | '|' | '/' | '<' | '>' | '+' | '-' | '=' | '!' | ',' | ';'
                | ':' | '\'' | '*' | '~' | '?' | '@',
            ) => Ok(self.atom()?.0),
            Some('.') => {
                self.advance('.');
                Ok(Exp::Sym(Class::Ord, ".".into()))
            }
            _ => self.fail(),
        }
    }

    /// `\lVert ... \rVert` in the same group, which stretches; `None` without
    /// consuming anything if there is no `\rVert`.
    fn norm(&mut self) -> Option<Exp> {
        let start = self.pos;
        if self.open_verts.contains(&start) {
            return None;
        }
        let (depth, in_choose) = (self.depth, self.in_choose);
        self.in_vert = true;
        let body = self.list_until(false, false);
        self.in_vert = false;
        if let Ok(body) = body {
            if self.raw_command() == Some("rVert") {
                let body = body.into_iter().map(Fence::Exp).collect();
                return Some(Exp::Fenced { open: "‖".into(), close: "‖".into(), body });
            }
        }
        (self.pos, self.depth, self.in_choose) = (start, depth, in_choose);
        self.open_verts.insert(start);
        None
    }

    fn fenced(&mut self) -> Res<Exp> {
        let open = self.delimiter()?;
        let mut body = Vec::new();
        loop {
            let l = self.cell()?;
            body.extend(l.into_iter().map(Fence::Exp));
            let at = self.pos;
            match self.raw_command() {
                Some("middle") => body.push(Fence::Middle(self.delimiter()?)),
                Some("right") => {
                    let close = self.delimiter()?;
                    return Ok(Exp::Fenced { open, close, body });
                }
                // A missing \right counts as an empty delimiter.
                _ => {
                    self.pos = at;
                    let close = String::new();
                    return Ok(Exp::Fenced { open, close, body });
                }
            }
        }
    }

    // ---- environments -----------------------------------------------------

    fn environment_name(&mut self) -> Res<&'a str> {
        self.skip_space();
        match self.braced_raw() {
            Some(n) => Ok(n.trim()),
            None => self.fail(),
        }
    }

    fn environment(&mut self) -> Res<Exp> {
        let start = self.pos;
        let name = self.environment_name()?;
        self.skip_ignored();
        let result = match name {
            "equation" | "equation*" => {
                let l = self.list()?;
                Exp::from_vec(l)
            }
            "array" => {
                let Some(spec) = self.braced_raw() else {
                    return self.fail();
                };
                let Some(aligns) = column_spec(spec) else {
                    return self.fail();
                };
                self.skip_ignored();
                let rows = self.rows()?;
                Exp::Array(aligns, rows)
            }
            _ => {
                let Some(spec) = environment(name) else {
                    self.pos = start;
                    return self.fail();
                };
                if name.starts_with("alignat") || name.starts_with("alignedat") {
                    if self.braced_raw().is_none() {
                        return self.fail();
                    }
                    self.skip_ignored();
                }
                let rows = self.rows()?;
                // Uniform columns are counted in the first row only.
                let cols = if spec.cycle.len() == 1 {
                    rows[0].len()
                } else {
                    rows.iter().map(Vec::len).max().unwrap_or(0)
                };
                let aligns = spec.cycle.iter().copied().cycle().take(cols).collect();
                let array = Exp::Array(aligns, rows);
                if spec.open.is_empty() {
                    array
                } else {
                    fence(spec.open.into(), spec.close.into(), array)
                }
            }
        };
        self.expect("\\end")?;
        if self.environment_name()? != name {
            return self.fail();
        }
        Ok(result)
    }

    fn rows(&mut self) -> Res<Vec<Vec<Vec<Exp>>>> {
        let mut rows = Vec::new();
        loop {
            self.skip_rules();
            let mut row = vec![self.cell()?];
            while self.eat("&") {
                row.push(self.cell()?);
            }
            rows.push(row);
            if !self.row_end()? {
                return Ok(rows);
            }
        }
    }

    /// A list in which braces around everything do not count.
    fn cell(&mut self) -> Res<Vec<Exp>> {
        let mut l = self.list()?;
        if let [Exp::Group(inner)] = l.as_mut_slice() {
            l = std::mem::take(inner);
        }
        Ok(l)
    }

    fn skip_rules(&mut self) {
        loop {
            self.skip_ignored();
            if self.peek_command() != Some("hline") {
                return;
            }
            self.raw_command();
        }
    }

    /// `\\` with its optional argument.
    fn row_end(&mut self) -> Res<bool> {
        if !self.eat("\\\\") {
            return Ok(false);
        }
        if self.peek() == Some('[') && self.bracketed_raw().is_none() {
            return self.fail();
        }
        Ok(true)
    }
}

fn is_delimiter_command(name: &str) -> bool {
    matches!(
        name,
        "Vert"
            | "lVert"
            | "langle"
            | "lbrace"
            | "lbrack"
            | "lceil"
            | "lfloor"
            | "llbracket"
            | "lvert"
            | "rVert"
            | "rangle"
            | "rbrace"
            | "rbrack"
            | "rceil"
            | "rfloor"
            | "rrbracket"
            | "rvert"
            | "ulcorner"
            | "urcorner"
            | "vert"
    )
}

fn default_placement(e: &Exp) -> Placement {
    if symbols::has_movable_limits(e) {
        Placement::Movable
    } else {
        Placement::Scripts
    }
}

pub(super) fn prime_string(n: usize) -> String {
    match n {
        1 => "′".into(),
        2 => "″".into(),
        3 => "‴".into(),
        _ => {
            "⁗".repeat(n / 4)
                + &if n.is_multiple_of(4) {
                    String::new()
                } else {
                    prime_string(n % 4)
                }
        }
    }
}

fn fence(open: String, close: String, body: Exp) -> Exp {
    Exp::Fenced {
        open,
        close,
        body: vec![Fence::Exp(body)],
    }
}

fn binom(open: &str, close: &str, a: Exp, b: Exp) -> Exp {
    let frac = Exp::Frac(FracKind::NoBar, Box::new(a), Box::new(b));
    fence(open.into(), close.into(), frac)
}

/// `\not` applied to an argument.
fn overlay(base: Box<Exp>) -> Exp {
    Exp::Limits {
        movable: false,
        base,
        under: None,
        over: Some(Box::new(Exp::Sym(Class::Accent, "\u{338}".into()))),
    }
}

/// Adds a long solidus overlay, composed when Unicode has the character.
fn negate(s: &str) -> String {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if let Some(n) = symbols::negated(c) {
            return n.to_string();
        }
    }
    format!("{s}\u{338}")
}

/// `1.5em`, `-3pt`, ... in em; with `mu`, a number of math units.
fn dimension(s: &str, mu: bool) -> Option<f64> {
    let n = s
        .bytes()
        .take_while(|b| matches!(b, b'0'..=b'9' | b'.' | b'-'))
        .count();
    let (number, unit) = s.split_at(n);
    let unsigned = number.strip_prefix('-').unwrap_or(number);
    if unsigned.is_empty() || unsigned.ends_with('.') || unsigned.contains('-') {
        return None;
    }
    if mu && (unsigned != number || unsigned.contains('.')) {
        return None;
    }
    let v: f64 = number.parse().ok()?;
    Some(match (unit, mu) {
        ("mu", true) => v / 18.0,
        ("em", false) => v,
        ("pt", false) => v / 12.0,
        ("in", false) => v * 6.0,
        ("cm", false) => v * 50.0 / 21.0,
        _ => return None,
    })
}

fn column_spec(spec: &str) -> Option<Vec<Align>> {
    let mut out = Vec::new();
    columns(spec, 0, &mut out)?;
    Some(out)
}

fn columns(spec: &str, depth: usize, out: &mut Vec<Align>) -> Option<()> {
    if depth > 10 || out.len() > 10_000 {
        return None;
    }
    let mut p = Parser {
        src: spec,
        pos: 0,
        depth: 0,
        furthest: 0,
        in_choose: false,
        in_vert: false,
        open_verts: Default::default(),
        last: Placement::Scripts,
    };
    loop {
        p.skip_space();
        let Some(c) = p.peek() else { return Some(()) };
        p.advance(c);
        match c {
            'l' => out.push(Align::Left),
            'c' | 'C' | 'X' => out.push(Align::Center),
            'r' => out.push(Align::Right),
            'p' | 'm' | 'b' => {
                p.skip_space();
                p.braced_raw()?;
                out.push(Align::Left);
            }
            '|' => {}
            '@' | '!' | '>' | '<' => {
                p.skip_space();
                p.braced_raw()?;
            }
            '*' => {
                p.skip_space();
                let n: usize = p.braced_raw()?.trim().parse().ok()?;
                p.skip_space();
                let inner = p.braced_raw()?;
                if n > 1000 {
                    return None;
                }
                for _ in 0..n {
                    columns(inner, depth + 1, out)?;
                }
            }
            _ => out.push(Align::Center),
        }
    }
}

/// TeX's rule that a binary operator without operands is an ordinary symbol.
pub(crate) fn normalize(list: &mut [Exp]) {
    for i in 0..list.len() {
        if !matches!(list[i], Exp::Sym(Class::Bin, _)) {
            continue;
        }
        let after = match i.checked_sub(1).map(|j| &list[j]) {
            None => true,
            Some(Exp::Sym(c, _)) => matches!(
                c,
                Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct
            ),
            Some(_) => false,
        };
        let before = matches!(
            list.get(i + 1),
            Some(Exp::Sym(Class::Rel | Class::Close | Class::Punct, _))
        );
        if after || before {
            if let Exp::Sym(c, _) = &mut list[i] {
                *c = Class::Ord;
            }
        }
    }
}

/// `\mathop{...}`, `\mathrel{...}`, ...
fn reclass(class: Class, mut l: Vec<Exp>) -> Exp {
    if l.len() == 1 {
        match l.pop() {
            Some(Exp::Ident(s) | Exp::Sym(_, s) | Exp::Text(Style::Normal, s)) => {
                return Exp::Sym(class, s)
            }
            Some(Exp::Text(style, s)) => {
                return Exp::Styled(style, vec![Exp::Sym(class, s)]);
            }
            Some(e) => l.push(e),
            None => {}
        }
    }
    if class == Class::Op {
        if let [Exp::Group(inner)] = l.as_slice() {
            return Exp::Func(loose_text(inner));
        }
        return Exp::Func(loose_text(&l));
    }
    Exp::Group(l)
}

fn loose_text(l: &[Exp]) -> String {
    l.iter()
        .filter_map(|e| plain_text(std::slice::from_ref(e)))
        .collect()
}

/// Text of an operator name; `None` when it contains more than symbols.
fn plain_text(l: &[Exp]) -> Option<String> {
    let mut s = String::new();
    for e in l {
        push_text(e, Style::Normal, &mut s)?;
    }
    Some(s)
}

fn push_text(e: &Exp, style: Style, out: &mut String) -> Option<()> {
    let mut push = |s: &str| {
        for c in s.chars() {
            match c {
                '−' => out.push('-'),
                '′' => out.push('\''),
                '″' => out.push_str("''"),
                '‴' => out.push_str("'''"),
                '⁗' => out.push_str("''''"),
                _ => out.push(crate::alphabets::styled(style, c)),
            }
        }
    };
    match e {
        Exp::Num(s) | Exp::Ident(s) | Exp::Func(s) | Exp::Sym(_, s) => push(s),
        Exp::Text(st, s) => out.push_str(&crate::alphabets::styled_str(*st, s)),
        Exp::Space(w) => out.push_str(&crate::space::characters(*w)),
        Exp::Styled(st, l) => {
            for e in l {
                push_text(e, *st, out)?;
            }
        }
        _ => return None,
    }
    Some(())
}
