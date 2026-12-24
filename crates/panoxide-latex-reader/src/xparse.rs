//! `\NewDocumentCommand` and related LaTeX3 definitions.

use crate::macros::{substitute, sym, Macro, Param};
use crate::parser::{P, R};
use crate::token::{untokenize, Kind, Tok};

#[derive(Debug, Clone)]
pub(crate) struct XArg {
    kind: XKind,
    /// `!`: no blanks before an optional argument.
    tight: bool,
    processors: Vec<Processor>,
}

#[derive(Debug, Clone)]
enum XKind {
    Mandatory,
    /// Delimited argument with its default, if any; `required` ones have to appear.
    Delimited {
        open: char,
        close: char,
        default: Option<Vec<Tok>>,
    },
    Verbatim,
    Token(Tok),
    Embellishments(Vec<(Tok, Option<Vec<Tok>>)>),
    Body(String),
    VerbatimBody(String),
}

#[derive(Debug, Clone)]
enum Processor {
    TrimSpaces,
    ReverseBoolean,
    SplitArgument(usize, Tok),
    SplitList(Tok),
}

pub(crate) type Defaults<'a> = Vec<(usize, &'a [Tok])>;

pub(crate) fn marker(name: &str) -> Vec<Tok> {
    vec![Tok::new(Kind::Ctrl, &format!("\\{name} "))]
}

pub(crate) fn is_marker(arg: &[Tok], name: &str) -> bool {
    let mut it = arg.iter().filter(|t| !t.is_blank());
    it.next().is_some_and(|t| t.is_ctrl(name)) && it.next().is_none()
}

pub(crate) fn is_definition(name: &str) -> bool {
    let Some(rest) = ["New", "Renew", "Provide", "Declare"].iter().find_map(|p| name.strip_prefix(p)) else {
        return false;
    };
    matches!(
        rest,
        "DocumentCommand" | "ExpandableDocumentCommand" | "DocumentEnvironment" | "CommandCopy" | "EnvironmentCopy"
    )
}

/// Carries out a definition; the command itself has been consumed.
pub(crate) fn define(p: &mut P, name: &str) -> R<()> {
    let overwrite = name.starts_with("Renew") || name.starts_with("Declare");
    if name.ends_with("CommandCopy") {
        let new = p.command_target()?;
        let old = p.command_target()?;
        if overwrite || !p.has_macro(&new) {
            copy(p, &new, &old);
        }
        return Ok(());
    }
    if name.ends_with("Environment") || name.ends_with("EnvironmentCopy") {
        let env = untokenize(&p.captured_arg()?).trim().to_string();
        if name.ends_with("Copy") {
            let old = untokenize(&p.captured_arg()?).trim().to_string();
            if overwrite || !p.has_macro(&env) {
                if p.has_macro(&old) {
                    copy(p, &env, &old);
                    copy(p, &format!("end{env}"), &format!("end{old}"));
                } else {
                    for (new, cmd) in [(env.clone(), "\\begin"), (format!("end{env}"), "\\end")] {
                        let mut begin = Tok::new(Kind::Ctrl, cmd);
                        begin.noexpand = true;
                        let mut body = vec![begin, sym('{')];
                        body.extend(crate::token::tokenize(&old));
                        body.push(sym('}'));
                        p.define(&new, Macro::simple(body), false);
                    }
                }
            }
            return Ok(());
        }
        let spec = p.captured_arg()?;
        let Some(params) = parse_spec(&spec, &env) else { return p.fail() };
        let start = p.captured_arg()?;
        let end = p.captured_arg()?;
        if !overwrite && p.has_macro(&env) {
            return Ok(());
        }
        let closer = format!("\\pandocxparseenvend{env} ");
        let mut body =
            vec![Tok::new(Kind::Ctrl, "\\bgroup "), Tok::ctrl("def"), Tok::new(Kind::Ctrl, &closer), sym('{')];
        body.extend(end);
        body.push(sym('}'));
        body.extend(start);
        p.define(&env, Macro { params, body }, false);
        let finish = vec![Tok::new(Kind::Ctrl, &closer), Tok::new(Kind::Ctrl, "\\egroup ")];
        p.define(&format!("end{env}"), Macro::simple(finish), false);
        return Ok(());
    }
    let target = p.command_target()?;
    let spec = p.captured_arg()?;
    let Some(params) = parse_spec(&spec, "") else { return p.fail() };
    let body = p.captured_arg()?;
    if overwrite || !p.has_macro(&target) {
        p.define(&target, Macro { params, body }, false);
    }
    Ok(())
}

fn copy(p: &mut P, new: &str, old: &str) {
    if let Some(m) = p.get_macro(old).cloned() {
        p.define_rc(new, m, false);
    } else {
        let mut t = Tok::ctrl(old);
        t.noexpand = true;
        p.define(new, Macro::simple(vec![t]), false);
    }
}

/// Parses an argument specification; `None` if it uses an unknown letter.
fn parse_spec(spec: &[Tok], env: &str) -> Option<Vec<Param>> {
    // Letters of adjacent specifiers form one word, so work on characters.
    let mut toks: Vec<Tok> = Vec::with_capacity(spec.len());
    for t in spec {
        if t.kind == Kind::Word {
            let mut t = t.clone();
            while t.first_char().len_utf8() < t.text().len() {
                let (a, b) = t.split_at(t.first_char().len_utf8());
                toks.push(a);
                t = b;
            }
            toks.push(t);
        } else if !t.is_blank() {
            toks.push(t.clone());
        }
    }
    let mut it = Cursor { toks: &toks, i: 0 };
    let mut out = Vec::new();
    let (mut tight, mut processors) = (false, Vec::new());
    while let Some(t) = it.next() {
        let simple = |kind| XArg { kind, tight: false, processors: Vec::new() };
        let mut arg = match t.text() {
            "+" => continue,
            "!" => {
                tight = true;
                continue;
            }
            "=" => {
                it.arg()?;
                continue;
            }
            ">" => {
                if let Some(p) = parse_processor(it.arg()?) {
                    processors.push(p);
                }
                continue;
            }
            "m" => simple(XKind::Mandatory),
            "o" => simple(XKind::Delimited { open: '[', close: ']', default: Some(marker("NoValue")) }),
            "O" => simple(XKind::Delimited { open: '[', close: ']', default: Some(it.arg()?.to_vec()) }),
            c @ ("d" | "D" | "r" | "R") => {
                let open = it.next()?.first_char();
                let close = it.next()?.first_char();
                let default = if matches!(c, "D" | "R") { it.arg()?.to_vec() } else { marker("NoValue") };
                simple(XKind::Delimited { open, close, default: Some(default) })
            }
            "v" => simple(XKind::Verbatim),
            "s" => simple(XKind::Token(sym('*'))),
            "t" => simple(XKind::Token(it.next()?.clone())),
            "e" => simple(XKind::Embellishments(
                it.arg()?.iter().filter(|t| !t.is_blank()).map(|t| (t.clone(), None)).collect(),
            )),
            "E" => {
                let toks: Vec<Tok> = it.arg()?.iter().filter(|t| !t.is_blank()).cloned().collect();
                let mut d = Cursor { toks: it.arg()?, i: 0 };
                simple(XKind::Embellishments(toks.into_iter().map(|t| (t, d.arg().map(<[Tok]>::to_vec))).collect()))
            }
            "b" if !env.is_empty() => simple(XKind::Body(env.to_string())),
            "c" if !env.is_empty() => simple(XKind::VerbatimBody(env.to_string())),
            _ => return None,
        };
        arg.tight = std::mem::take(&mut tight);
        arg.processors = std::mem::take(&mut processors);
        out.push(Param::X(arg));
    }
    Some(out)
}

struct Cursor<'a> {
    toks: &'a [Tok],
    i: usize,
}

impl<'a> Cursor<'a> {
    fn next(&mut self) -> Option<&'a Tok> {
        self.i += 1;
        self.toks.get(self.i - 1)
    }

    /// A braced group without its braces or a single token.
    fn arg(&mut self) -> Option<&'a [Tok]> {
        while self.toks.get(self.i).is_some_and(Tok::is_blank) {
            self.i += 1;
        }
        let start = self.i;
        if !self.next()?.is_sym('{') {
            return Some(&self.toks[start..self.i]);
        }
        let mut depth = 1;
        loop {
            let t = self.next()?;
            if t.is_sym('{') {
                depth += 1;
            } else if t.is_sym('}') {
                depth -= 1;
                if depth == 0 {
                    return Some(&self.toks[start + 1..self.i - 1]);
                }
            }
        }
    }
}

fn parse_processor(toks: &[Tok]) -> Option<Processor> {
    let mut c = Cursor { toks, i: 0 };
    let first = c.next()?;
    if first.kind != Kind::Ctrl {
        return None;
    }
    match first.name() {
        "TrimSpaces" => Some(Processor::TrimSpaces),
        "ReverseBoolean" => Some(Processor::ReverseBoolean),
        "SplitArgument" => {
            let n = untokenize(c.arg()?).trim().parse::<usize>().ok()?;
            Some(Processor::SplitArgument(n.min(100), c.arg()?.first()?.clone()))
        }
        "SplitList" => Some(Processor::SplitList(c.arg()?.first()?.clone())),
        _ => None,
    }
}

/// Reads one argument and appends its value(s) to `args`. Defaults, which may
/// refer to other arguments, are recorded for later.
pub(crate) fn grab<'a>(p: &mut P, x: &'a XArg, args: &mut Vec<Vec<Tok>>, defaults: &mut Defaults<'a>) -> R<()> {
    let value = match &x.kind {
        XKind::Mandatory => p.raw_arg()?,
        XKind::Delimited { open, close, default } => {
            let found = optional(p, x.tight, |p| p.raw_delimited(*open, *close, false, true))?;
            match found {
                Some(v) => v,
                None => {
                    if let Some(d) = default {
                        defaults.push((args.len(), d));
                    }
                    args.push(Vec::new());
                    return Ok(());
                }
            }
        }
        XKind::Token(t) => {
            let found =
                optional(p, x.tight, |p| Ok(if p.raw_top().is_some_and(|n| n.same(t)) { p.raw_pop() } else { None }))?;
            marker(if found.is_some() { "BooleanTrue" } else { "BooleanFalse" })
        }
        XKind::Verbatim => verbatim(p)?,
        XKind::Embellishments(list) => {
            let mut found: Vec<Option<Vec<Tok>>> = vec![None; list.len()];
            loop {
                let hit = optional(p, x.tight, |p| {
                    let i = p.raw_top().and_then(|t| list.iter().position(|(e, _)| e.same(t)));
                    match i {
                        Some(i) if found[i].is_none() => {
                            p.raw_pop();
                            Ok(Some((i, embellishment(p)?)))
                        }
                        _ => Ok(None),
                    }
                })?;
                match hit {
                    Some((i, v)) => found[i] = Some(v),
                    None => break,
                }
            }
            for (f, (_, default)) in found.into_iter().zip(list) {
                let v = f.or_else(|| default.clone()).unwrap_or_else(|| marker("NoValue"));
                args.push(process(v, &x.processors));
            }
            return Ok(());
        }
        XKind::Body(env) => {
            let mut body = body(p, env)?;
            if !x.tight {
                trim(&mut body);
            }
            body
        }
        XKind::VerbatimBody(env) => {
            let text = untokenize(&body(p, env)?);
            let text = text.trim_start_matches([' ', '\t']);
            let text = text.strip_prefix('\n').unwrap_or(text);
            let text = text.strip_suffix('\n').unwrap_or(text);
            let mut out = Vec::new();
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    out.push(Tok::ctrl("\\"));
                }
                if !line.is_empty() {
                    out.push(Tok::new(Kind::Literal, &line.replace([' ', '\t'], "\u{2423}")));
                }
            }
            out
        }
    };
    args.push(process(value, &x.processors));
    Ok(())
}

/// Tries `f` after blanks; without a match the blanks stay in the input.
fn optional<T>(p: &mut P, tight: bool, f: impl FnOnce(&mut P) -> R<Option<T>>) -> R<Option<T>> {
    p.attempt(|p| {
        if !tight {
            p.skip_ws()?;
        }
        match f(p)? {
            Some(v) => Ok(v),
            None => p.fail(),
        }
    })
}

fn embellishment(p: &mut P) -> R<Vec<Tok>> {
    p.raw_skip_blanks();
    match p.raw_top() {
        Some(t) if t.is_sym('{') => p.raw_group(),
        Some(t) if !t.is_sym('}') => Ok(p.raw_pop().into_iter().collect()),
        _ => p.fail(),
    }
}

/// The environment body, leaving `\end{name}` in place.
fn body(p: &mut P, env: &str) -> R<Vec<Tok>> {
    let body = p.raw_env_body(env)?;
    let mut end = vec![Tok::ctrl("end"), sym('{')];
    end.extend(crate::token::tokenize(env));
    end.push(sym('}'));
    p.push_all(end.into_iter());
    Ok(body)
}

fn trim(v: &mut Vec<Tok>) {
    while v.last().is_some_and(|t| matches!(t.kind, Kind::Spaces | Kind::Newline)) {
        v.pop();
    }
    let n = v.iter().take_while(|t| matches!(t.kind, Kind::Spaces | Kind::Newline)).count();
    v.drain(..n);
}

fn verbatim(p: &mut P) -> R<Vec<Tok>> {
    let text = if p.raw_top().is_some_and(|t| t.is_sym('{')) {
        untokenize(&p.raw_group()?)
    } else {
        match p.verbatim_delimited()? {
            Some(t) => t,
            None => return p.fail(),
        }
    };
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        let blank = c == ' ';
        let n = rest.find(|d| (d == ' ') != blank).unwrap_or(rest.len());
        out.push(Tok::new(if blank { Kind::Spaces } else { Kind::Literal }, &rest[..n]));
        rest = &rest[n..];
    }
    Ok(out)
}

fn process(mut v: Vec<Tok>, processors: &[Processor]) -> Vec<Tok> {
    if is_marker(&v, "NoValue") {
        return v;
    }
    for p in processors.iter().rev() {
        v = match p {
            Processor::TrimSpaces => {
                trim(&mut v);
                v
            }
            Processor::ReverseBoolean => {
                marker(if is_marker(&v, "BooleanTrue") { "BooleanFalse" } else { "BooleanTrue" })
            }
            Processor::SplitArgument(n, sep) => {
                let mut parts = split(&v, sep);
                parts.truncate(n + 1);
                while parts.len() < n + 1 {
                    parts.push(marker("NoValue"));
                }
                braced(parts)
            }
            Processor::SplitList(sep) => braced(split(&v, sep)),
        };
    }
    v
}

fn braced(parts: Vec<Vec<Tok>>) -> Vec<Tok> {
    let mut out = Vec::new();
    for p in parts {
        out.push(sym('{'));
        out.extend(p);
        out.push(sym('}'));
    }
    out
}

/// Splits at separators outside of braces and trims the parts.
fn split(v: &[Tok], sep: &Tok) -> Vec<Vec<Tok>> {
    let mut parts = vec![Vec::new()];
    let mut depth = 0;
    for t in v {
        if t.is_sym('{') {
            depth += 1;
        } else if t.is_sym('}') {
            depth -= 1;
        }
        if depth == 0 && t.same(sep) {
            parts.push(Vec::new());
        } else {
            parts.last_mut().unwrap().push(t.clone());
        }
    }
    parts.iter_mut().for_each(trim);
    parts
}

/// `\ProcessList{{a}{b}}{\f}` becomes `\f{a}\f{b}`.
pub(crate) fn process_list(list: &[Tok], f: &[Tok]) -> Vec<Tok> {
    let mut c = Cursor { toks: list, i: 0 };
    let mut out = Vec::new();
    while let Some(item) = c.arg() {
        out.extend(f.iter().cloned());
        out.push(sym('{'));
        out.extend(item.iter().cloned());
        out.push(sym('}'));
    }
    out
}

/// `\ExpandArgs{Nc}\cmd...`: turns arguments into command names or expands them.
pub(crate) fn expand_args(p: &mut P) -> R<Vec<Tok>> {
    let spec = untokenize(&p.raw_arg()?);
    p.raw_skip_blanks();
    let mut out: Vec<Tok> = p.raw_pop().into_iter().collect();
    for c in spec.chars() {
        let arg = p.raw_arg()?;
        match c {
            'c' => out.push(Tok::new(Kind::Ctrl, &format!("\\{} ", untokenize(&arg).trim()))),
            'N' => out.extend(arg),
            'e' | 'x' => {
                let arg = p.fully_expand(arg)?;
                out.extend(braced(vec![arg]));
            }
            'o' | 'V' => {
                let mut v = arg;
                if let Some(m) = v.first().filter(|t| t.kind == Kind::Ctrl).and_then(|t| p.get_macro(t.name())).cloned()
                {
                    if m.params.is_empty() {
                        let mut e = Vec::new();
                        substitute(&m.body, &[], 1, &mut e);
                        e.extend(v.drain(1..));
                        v = e;
                    }
                }
                out.extend(braced(vec![v]));
            }
            _ => out.extend(braced(vec![arg])),
        }
    }
    Ok(out)
}
