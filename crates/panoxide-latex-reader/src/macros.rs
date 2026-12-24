//! Macro definitions, expansion and the expandable primitives.

use crate::parser::{Fail, MAX_EXPANSION_DEPTH, P, R};
use crate::token::{Kind, Tok};
use crate::xparse::{self, XArg};
use panoxide_core::Error;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub(crate) enum Param {
    /// Undelimited argument.
    Plain,
    /// Argument ending at the following literal token.
    Delimited(Tok),
    /// Token that has to appear literally.
    Literal(Tok),
    /// `[...]` with a default value.
    Optional(Vec<Tok>),
    X(XArg),
}

#[derive(Debug, Clone)]
pub(crate) struct Macro {
    pub params: Vec<Param>,
    pub body: Vec<Tok>,
}

impl Macro {
    pub fn simple(body: Vec<Tok>) -> Macro {
        Macro { params: Vec::new(), body }
    }
}

/// Internal command that drops the rest of the input.
const STOP: &str = "panoxide stop";

/// Conditionals that count when looking for the matching `\fi`.
const CONDITIONALS: &[&str] = &[
    "if",
    "ifcase",
    "ifcat",
    "ifcsname",
    "ifdefined",
    "ifdim",
    "ifeof",
    "iffalse",
    "iffontchar",
    "ifhbox",
    "ifhmode",
    "ifincsname",
    "ifinner",
    "ifmmode",
    "ifnum",
    "ifodd",
    "iftrue",
    "ifvbox",
    "ifvmode",
    "ifvoid",
    "ifx",
];

impl P<'_> {
    /// Expands the control sequence on top of the stack until the next token is
    /// not expandable.
    pub fn expand_top(&mut self) -> R<()> {
        loop {
            let Some(top) = self.raw_top() else { return Ok(()) };
            if top.kind != Kind::Ctrl || top.noexpand {
                return Ok(());
            }
            let name = top.name();
            if let Some(m) = self.get_macro(name) {
                if !self.macros_on {
                    return Ok(());
                }
                let m = m.clone();
                let depth = top.depth;
                if depth >= MAX_EXPANSION_DEPTH {
                    let msg = format!("Loop encountered in expanding macro {name}");
                    return Err(Fail::Fatal(Error::Other(91, msg)));
                }
                if !self.expand_macro(&m, depth + 1)? {
                    self.freeze_top();
                    return Ok(());
                }
                continue;
            }
            // Cheap filter: every primitive starts with one of these letters.
            if name == "xspace" && self.st.in_math {
                self.raw_pop();
                if self.raw_top().is_some_and(|t| t.kind == Kind::Word) {
                    self.push_back(Tok::new(Kind::Spaces, " "));
                }
                continue;
            }
            if name == STOP {
                while self.raw_pop().is_some() {}
                return Ok(());
            }
            let done = match name.as_bytes().first() {
                Some(b'b' | b'e' | b'i' | b'I' | b'E' | b'f' | b'd' | b's' | b'U' | b'P') => {
                    let name = name.to_string();
                    !self.expand_primitive(&name)?
                }
                _ => true,
            };
            if done {
                return Ok(());
            }
        }
    }

    /// Marks the control sequence on top as not expandable.
    fn freeze_top(&mut self) {
        if let Some(mut t) = self.raw_pop() {
            t.noexpand = true;
            self.push_back(t);
        }
    }

    /// Whether the line end closing a macro body meets another one after the
    /// macro. It becomes a blank then, not an empty line.
    fn line_end_after(&self, body: &[Tok]) -> bool {
        let newline = |t: &Tok| t.kind == Kind::Newline;
        let last = body.last().is_some_and(newline) && !body.iter().rev().nth(1).is_some_and(newline);
        last && (0..).map_while(|n| self.raw_nth(n)).find(|t| t.kind != Kind::Spaces).is_some_and(newline)
    }

    fn expand_macro(&mut self, m: &Rc<Macro>, depth: u16) -> R<bool> {
        if m.params.is_empty() {
            self.raw_pop();
            if self.line_end_after(&m.body) {
                let head = &m.body[..m.body.len() - 1];
                self.push_back(Tok::new(Kind::Spaces, " "));
                self.push_all(head.iter().map(|t| substituted(t, depth)));
                return Ok(true);
            }
            let last = m.body.last().is_some_and(|t| t.kind == Kind::Ctrl);
            if last && self.raw_top().is_some_and(|t| t.kind == Kind::Word) {
                let mut body: Vec<Tok> = m.body.iter().map(|t| substituted(t, depth)).collect();
                separate(&mut body, self.raw_top().unwrap());
                self.push_all(body.into_iter());
                return Ok(true);
            }
            self.push_all(m.body.iter().map(|t| substituted(t, depth)));
            return Ok(true);
        }
        let old_expand = std::mem::replace(&mut self.expand, false);
        let args = self.attempt(|p| {
            p.raw_pop();
            p.macro_args(&m.params)
        })?;
        self.expand = old_expand;
        let Some(args) = args else { return Ok(false) };
        if m.body.iter().any(|t| matches!(t.kind, Kind::Arg { n, level: 1 } if n == 0 || n as usize > args.len())) {
            return self.fail();
        }
        let mut out = Vec::with_capacity(m.body.len() + args.iter().map(Vec::len).sum::<usize>());
        substitute(&m.body, &args, depth, &mut out);
        if self.line_end_after(&m.body) {
            *out.last_mut().unwrap() = Tok::new(Kind::Spaces, " ");
        } else if let Some(t) = self.raw_top() {
            separate(&mut out, t);
        }
        self.push_all(out.into_iter());
        Ok(true)
    }

    /// Reads macro arguments from the unexpanded input.
    fn macro_args(&mut self, params: &[Param]) -> R<Vec<Vec<Tok>>> {
        let mut args: Vec<Vec<Tok>> = Vec::new();
        let mut defaults: xparse::Defaults = Vec::new();
        for p in params {
            match p {
                Param::Literal(t) => match self.raw_pop() {
                    Some(n) if n.same(t) => {}
                    _ => return self.fail(),
                },
                Param::Plain => args.push(self.raw_arg()?),
                Param::Delimited(end) => {
                    let mut arg = Vec::new();
                    loop {
                        match self.raw_top() {
                            None => return self.fail(),
                            Some(t) if t.same(end) => break,
                            Some(t) if t.is_sym('{') => arg.extend(self.raw_group()?),
                            Some(_) => arg.extend(self.raw_pop()),
                        }
                    }
                    args.push(arg);
                }
                Param::Optional(default) => match self.raw_bracket(true)? {
                    Some(v) => args.push(v),
                    None => {
                        let n = self.raw_nth(0).is_some_and(|t| t.kind == Kind::Spaces) as usize;
                        if self.raw_nth(n).is_some_and(|t| t.is_sym('[')) {
                            return self.fail();
                        }
                        defaults.push((args.len(), default));
                        args.push(Vec::new());
                    }
                },
                Param::X(x) => xparse::grab(self, x, &mut args, &mut defaults)?,
            }
        }
        for (i, d) in defaults {
            let mut v = Vec::new();
            substitute(d, &args, 0, &mut v);
            args[i] = v;
        }
        Ok(args)
    }

    pub fn raw_skip_blanks(&mut self) {
        while self.raw_top().is_some_and(Tok::is_blank) {
            self.raw_pop();
        }
    }

    /// An undelimited argument: a braced group without its braces or one token.
    pub fn raw_arg(&mut self) -> R<Vec<Tok>> {
        self.raw_skip_blanks();
        match self.raw_top() {
            None => self.fail(),
            Some(t) if t.is_sym('{') => self.raw_group(),
            Some(t) if t.kind == Kind::Symbol && matches!(t.first_char(), '}' | '$' | '&' | '#' | '^' | '_' | '~') => {
                self.fail()
            }
            Some(_) => Ok(vec![self.raw_char().unwrap()]),
        }
    }

    /// One token; words are split into characters.
    pub fn raw_char(&mut self) -> Option<Tok> {
        let t = self.raw_pop()?;
        if t.kind == Kind::Word {
            let n = t.first_char().len_utf8();
            if n < t.text().len() {
                let (a, b) = t.split_at(n);
                self.push_back(b);
                return Some(a);
            }
        }
        Some(t)
    }

    /// The contents of `{...}`, which must be next.
    pub fn raw_group(&mut self) -> R<Vec<Tok>> {
        let mut depth = 0u32;
        let mut out = Vec::new();
        while let Some(t) = self.raw_pop() {
            if t.is_sym('{') {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            } else if t.is_sym('}') {
                depth -= 1;
                if depth == 0 {
                    return Ok(out);
                }
            } else if depth == 0 {
                return self.fail();
            }
            out.push(t);
        }
        self.hit_eof = true;
        self.fail()
    }

    /// The contents of `[...]` if one follows.
    pub fn raw_bracket(&mut self, spaces: bool) -> R<Option<Vec<Tok>>> {
        self.raw_delimited('[', ']', spaces, false)
    }

    /// An argument in the given delimiters. Groups are kept whole; delimiters
    /// nest only if `nest` is set.
    pub fn raw_delimited(&mut self, open: char, close: char, spaces: bool, nest: bool) -> R<Option<Vec<Tok>>> {
        let mut n = 0;
        while spaces && self.raw_nth(n).is_some_and(|t| t.kind == Kind::Spaces) {
            n += 1;
        }
        if !self.raw_nth(n).is_some_and(|t| t.is_sym(open)) {
            return Ok(None);
        }
        self.attempt(|p| {
            for _ in 0..=n {
                p.raw_pop();
            }
            let mut out = Vec::new();
            let mut depth = 0;
            loop {
                match p.raw_top() {
                    None => return p.fail(),
                    Some(t) if t.is_sym('}') => return p.fail(),
                    Some(t) if t.is_sym(close) && depth == 0 => {
                        p.raw_pop();
                        return Ok(out);
                    }
                    Some(t) if t.is_sym('{') => {
                        let open = t.clone();
                        out.push(open);
                        out.extend(p.raw_group()?);
                        out.push(Tok::new(Kind::Symbol, "}"));
                    }
                    Some(t) => {
                        if nest && t.is_sym(open) {
                            depth += 1;
                        } else if t.is_sym(close) {
                            depth -= 1;
                        }
                        out.extend(p.raw_pop());
                    }
                }
            }
        })
    }

    /// Reads `{name}` after `\begin` or `\end` without consuming it.
    pub fn raw_env_name(&self, from: usize) -> Option<(String, usize)> {
        let mut n = from;
        while self.raw_nth(n).is_some_and(|t| t.kind == Kind::Spaces) {
            n += 1;
        }
        if from > 0 && self.raw_nth(n)?.kind == Kind::Newline && self.raw_nth(from - 1)?.is_ctrl("end") {
            n += 1;
        }
        if !self.raw_nth(n)?.is_sym('{') {
            return None;
        }
        n += 1;
        let mut name = String::new();
        loop {
            let t = self.raw_nth(n)?;
            n += 1;
            if t.is_sym('}') {
                return Some((name, n));
            }
            if matches!(t.kind, Kind::Newline | Kind::Comment) || t.is_sym('{') {
                return None;
            }
            name.push_str(t.text());
        }
    }

    /// Tokens up to the matching `\end{name}`, which is consumed.
    pub fn raw_env_body(&mut self, name: &str) -> R<Vec<Tok>> {
        let mut out = Vec::new();
        let mut depth = 0;
        while let Some(t) = self.raw_top() {
            if t.kind == Kind::Ctrl {
                let (begin, end) = (t.name() == "begin", t.name() == "end");
                if begin || end {
                    if let Some((n, len)) = self.raw_env_name(1) {
                        if n == name {
                            if end && depth == 0 {
                                for _ in 0..len {
                                    self.raw_pop();
                                }
                                return Ok(out);
                            }
                            depth += if begin { 1 } else { -1 };
                        }
                    }
                }
            }
            out.extend(self.raw_pop());
        }
        self.hit_eof = true;
        self.fail()
    }

    // ------------------------------------------------------------ primitives

    fn expand_primitive(&mut self, name: &str) -> R<bool> {
        match name {
            "iftrue" => self.conditional(true),
            "iffalse" => self.conditional(false),
            "ifmmode" => self.conditional(self.st.in_math),
            "begin" | "end" if self.macros_on => {
                let Some((env, len)) = self.raw_env_name(1) else { return Ok(false) };
                let mac = if name == "end" { format!("end{env}") } else { env };
                if !self.has_macro(&mac) {
                    return Ok(false);
                }
                let (line, col, depth) = self.raw_top().map(|t| (t.line, t.col, t.depth)).unwrap();
                for _ in 0..len {
                    self.raw_pop();
                }
                let mut t = Tok::ctrl(&mac);
                (t.line, t.col, t.depth) = (line, col, depth);
                self.push_back(t);
                Ok(true)
            }
            "expandafter" => {
                let old = self.expand;
                self.raw_pop();
                let Some(mut first) = self.raw_pop() else { return Ok(true) };
                if matches!(first.name(), "def" | "gdef" | "edef" | "xdef")
                    && self.raw_top().is_some_and(|t| t.is_ctrl("csname"))
                {
                    let named = self.attempt(|p| {
                        p.raw_pop();
                        while let Some(t) = p.raw_pop() {
                            if t.is_ctrl("endcsname") {
                                return Ok(());
                            }
                            if t.kind == Kind::Ctrl {
                                break;
                            }
                        }
                        p.fail()
                    })?;
                    // Pandoc does not define such commands; the definition
                    // is dropped and its text stays.
                    if named.is_some() {
                        return Ok(true);
                    }
                }
                let done = self.expand_once()?;
                self.expand = old;
                if first.kind == Kind::Ctrl && self.raw_top().is_some_and(|t| t.kind == Kind::Word) && done {
                    // Joining `\foo` with following letters is what pandoc does.
                    let word = self.raw_pop().unwrap();
                    let (l, c) = (first.line, first.col);
                    first = Tok::new(Kind::Ctrl, &format!("\\{}{}", first.name(), word.text()));
                    (first.line, first.col) = (l, c);
                }
                self.push_back(first);
                Ok(true)
            }
            "ifstrequal" => self.with_args(|p| {
                let a = p.raw_arg()?;
                let b = p.raw_arg()?;
                let yes = p.raw_arg()?;
                let no = p.raw_optional_arg()?;
                Ok(if same_toks(&a, &b) { yes } else { no })
            }),
            "IfNoValueTF" | "IfNoValueT" | "IfNoValueF" => {
                self.x_conditional(name, |a| xparse::is_marker(a, "NoValue"))
            }
            "IfValueTF" | "IfValueT" | "IfValueF" => self.x_conditional(name, |a| !xparse::is_marker(a, "NoValue")),
            "IfBooleanTF" | "IfBooleanT" | "IfBooleanF" => {
                self.x_conditional(name, |a| xparse::is_marker(a, "BooleanTrue"))
            }
            "IfBlankTF" | "IfBlankT" | "IfBlankF" => self.x_conditional(name, |a| a.iter().all(Tok::is_blank)),
            "UseName" => self.with_args(|p| {
                let n = p.raw_arg()?;
                Ok(vec![Tok::new(Kind::Ctrl, &format!("\\{} ", crate::token::untokenize(&n).trim()))])
            }),
            "ExpandArgs" => self.with_args(xparse::expand_args),
            "ProcessList" => self.with_args(|p| {
                let list = p.raw_arg()?;
                let f = p.raw_arg()?;
                Ok(xparse::process_list(&list, &f))
            }),
            "inteval" => self.with_args(|p| p.evaluate(crate::expr::int_eval)),
            "fpeval" => self.with_args(|p| p.evaluate(crate::expr::fp_eval)),
            "dimeval" | "skipeval" => self.with_args(|p| p.evaluate(|_| None)),
            _ => Ok(false),
        }
    }

    /// Expands the top token once, if it can be expanded.
    fn expand_once(&mut self) -> R<bool> {
        let Some(top) = self.raw_top() else { return Ok(false) };
        if top.kind != Kind::Ctrl || top.noexpand {
            return Ok(false);
        }
        let name = top.name().to_string();
        let depth = top.depth;
        if let Some(m) = self.get_macro(&name).cloned() {
            if depth >= MAX_EXPANSION_DEPTH {
                let msg = format!("Loop encountered in expanding macro {name}");
                return Err(Fail::Fatal(Error::Other(91, msg)));
            }
            return self.expand_macro(&m, depth + 1);
        }
        self.expand_primitive(&name)
    }

    /// Replaces the top token and the arguments read by `f` with its result. If
    /// the arguments are missing the token is left alone.
    fn with_args(&mut self, f: impl FnOnce(&mut Self) -> R<Vec<Tok>>) -> R<bool> {
        let depth = self.raw_top().map_or(0, |t| t.depth);
        if depth >= MAX_EXPANSION_DEPTH {
            return Err(Fail::Fatal(Error::Other(91, "Loop encountered in expanding macro".into())));
        }
        let old = std::mem::replace(&mut self.expand, false);
        let r = self.attempt(|p| {
            p.raw_pop();
            f(p)
        })?;
        self.expand = old;
        match r {
            Some(toks) => {
                self.push_all(toks.iter().map(|t| substituted(t, depth + 1)));
                Ok(true)
            }
            None => {
                self.freeze_top();
                Ok(false)
            }
        }
    }

    fn x_conditional(&mut self, name: &str, test: impl Fn(&[Tok]) -> bool) -> R<bool> {
        let (t, f) = (name.ends_with("TF") || name.ends_with('T'), name.ends_with('F'));
        self.with_args(|p| {
            let arg = p.raw_arg()?;
            let yes = if t { p.raw_arg()? } else { Vec::new() };
            let no = if f { p.raw_arg()? } else { Vec::new() };
            Ok(if test(&arg) { yes } else { no })
        })
    }

    /// A trailing argument that may be left out.
    fn raw_optional_arg(&mut self) -> R<Vec<Tok>> {
        let mut n = 0;
        while self.raw_nth(n).is_some_and(Tok::is_blank) {
            n += 1;
        }
        if self.raw_nth(n).is_some_and(|t| t.is_sym('{')) {
            self.raw_arg()
        } else {
            Ok(Vec::new())
        }
    }

    fn evaluate(&mut self, f: impl Fn(&str) -> Option<String>) -> R<Vec<Tok>> {
        let arg = self.raw_arg()?;
        let arg = self.fully_expand(arg)?;
        let text = crate::token::untokenize(&arg);
        Ok(match f(&text) {
            Some(v) => crate::token::tokenize(&v),
            None => arg,
        })
    }

    /// Expands everything in a token list.
    pub fn fully_expand(&mut self, toks: Vec<Tok>) -> R<Vec<Tok>> {
        let floor = self.remaining();
        let mut out = Vec::with_capacity(toks.len());
        self.push_all(toks.into_iter());
        let old = std::mem::replace(&mut self.expand, true);
        while self.remaining() > floor {
            self.peek()?;
            if self.remaining() <= floor {
                break;
            }
            out.extend(self.raw_pop());
        }
        self.expand = old;
        Ok(out)
    }

    /// `\iftrue` or `\iffalse`: keeps the branch that applies.
    fn conditional(&mut self, value: bool) -> R<bool> {
        let old = std::mem::replace(&mut self.expand, false);
        let r = self.attempt(|p| {
            p.raw_pop();
            if value {
                let (yes, ended_by_else) = p.raw_branch(true)?;
                if ended_by_else {
                    p.raw_branch(false)?;
                }
                return Ok(yes);
            }
            let (_, ended_by_else) = p.raw_branch(true)?;
            if ended_by_else {
                Ok(p.raw_branch(false)?.0)
            } else {
                Ok(Vec::new())
            }
        })?;
        self.expand = old;
        match r {
            Some(toks) => {
                self.push_all(toks.into_iter());
                Ok(true)
            }
            None => {
                self.freeze_top();
                Ok(false)
            }
        }
    }

    /// Tokens up to the matching `\fi` (or `\else`), which is dropped. The flag
    /// tells whether `\else` ended the branch.
    fn raw_branch(&mut self, stop_at_else: bool) -> R<(Vec<Tok>, bool)> {
        let mut out = Vec::new();
        let mut depth = 0;
        let mut after_newif = false;
        while let Some(t) = self.raw_pop() {
            if t.kind == Kind::Ctrl {
                let name = t.name();
                match name {
                    "fi" if depth == 0 => return Ok((out, false)),
                    "fi" => depth -= 1,
                    "else" if depth == 0 && stop_at_else => return Ok((out, true)),
                    _ if !after_newif && name.starts_with("if") && self.is_conditional(name) => depth += 1,
                    _ => {}
                }
                after_newif = name == "newif";
            } else if !t.is_blank() {
                after_newif = false;
            }
            out.push(t);
        }
        self.fail()
    }

    fn is_conditional(&self, name: &str) -> bool {
        match self.get_macro(name) {
            Some(m) => {
                m.params.is_empty()
                    && m.body.len() == 1
                    && (m.body[0].is_ctrl("iftrue") || m.body[0].is_ctrl("iffalse"))
            }
            None => CONDITIONALS.binary_search(&name).is_ok(),
        }
    }

    // ------------------------------------------------------------ definitions

    /// Handles a definition command whose token is next. Returns whether the
    /// command was one.
    pub fn macro_definition(&mut self) -> R<bool> {
        if !self.macros_on {
            return Ok(false);
        }
        let Some(name) = self.raw_top().filter(|t| t.kind == Kind::Ctrl).map(|t| t.name()) else { return Ok(false) };
        if !is_definition(name) {
            return Ok(false);
        }
        let name = name.to_string();
        let old = std::mem::replace(&mut self.expand, false);
        self.raw_consume();
        let r = self.define_by(&name, false);
        self.expand = old;
        self.broken |= r.is_err() && self.groups == 0;
        r?;
        Ok(true)
    }

    /// Pops a token as consumed input.
    fn raw_consume(&mut self) {
        let old = std::mem::replace(&mut self.expand, false);
        let _ = self.next();
        self.expand = old;
    }

    fn define_by(&mut self, name: &str, global: bool) -> R<()> {
        match name {
            "global" => {
                self.skip_all_ws()?;
                let n =
                    self.raw_top().filter(|t| t.kind == Kind::Ctrl).map(|t| t.name().to_string()).unwrap_or_default();
                // `\footrue` made by `\newif`.
                if let Some(m) =
                    self.get_macro(&n).filter(|m| m.body.first().is_some_and(|t| t.is_ctrl("def"))).cloned()
                {
                    self.raw_consume();
                    self.push_all(m.body.iter().cloned());
                    self.raw_consume();
                    return self.define_by("def", true);
                }
                if !matches!(n.as_str(), "def" | "let" | "edef" | "gdef" | "xdef") {
                    return self.fail_here();
                }
                self.raw_consume();
                self.define_by(&n, true)
            }
            "def" | "gdef" | "edef" | "xdef" => {
                let target = self.def_target()?;
                let params = self.def_params()?;
                let body = self.captured_group()?;
                let body = if matches!(name, "edef" | "xdef") { self.fully_expand(body)? } else { body };
                self.define(&target, Macro { params, body }, global || matches!(name, "gdef" | "xdef"));
                Ok(())
            }
            "let" => {
                let target = self.def_target()?;
                while self.raw_top().is_some_and(|t| t.kind == Kind::Spaces) {
                    self.raw_consume();
                }
                if self.raw_top().is_some_and(|t| t.is_sym('=')) {
                    self.raw_consume();
                    while self.raw_top().is_some_and(|t| t.kind == Kind::Spaces) {
                        self.raw_consume();
                    }
                }
                let Some(mut value) = self.captured_char()? else { return self.fail_here() };
                if value.kind == Kind::Ctrl {
                    if let Some(m) = self.get_macro(value.name()).cloned() {
                        self.define_rc(&target, m, global);
                        return Ok(());
                    }
                    value.noexpand = !crate::macros::is_primitive(value.name());
                }
                self.define(&target, Macro::simple(vec![value]), global);
                Ok(())
            }
            "newcommand"
            | "renewcommand"
            | "providecommand"
            | "DeclareRobustCommand"
            | "newrobustcmd"
            | "renewrobustcmd"
            | "providerobustcmd" => {
                self.eat_sym('*')?;
                let target = self.command_target()?;
                let (params, _) = self.latex_params()?;
                let body = self.captured_arg()?;
                let keep = self.has_macro(&target) && !name.starts_with("renew") && name != "DeclareRobustCommand";
                if !keep {
                    self.define(&target, Macro { params, body }, false);
                }
                Ok(())
            }
            "DeclareMathOperator" => {
                self.eat_sym('*')?;
                let target = self.command_target()?;
                let body = self.captured_arg()?;
                let mut toks = vec![Tok::ctrl("mathop"), sym('{'), Tok::ctrl("mathrm"), sym('{')];
                toks.extend(body);
                toks.extend([sym('}'), sym('}')]);
                self.define(&target, Macro::simple(toks), false);
                Ok(())
            }
            "newenvironment" | "renewenvironment" | "provideenvironment" => {
                self.skip_all_ws()?;
                self.eat_sym('*')?;
                self.skip_all_ws()?;
                if !self.raw_top().is_some_and(|t| t.is_sym('{')) {
                    return self.fail_here();
                }
                let env = crate::token::untokenize(&self.captured_group()?).trim().to_string();
                let (params, _) = self.latex_params()?;
                let start = self.captured_arg()?;
                let end = self.captured_arg()?;
                if name != "renewenvironment" && self.has_macro(&env) {
                    return Ok(());
                }
                let mut body = vec![Tok::new(Kind::Ctrl, "\\bgroup ")];
                body.extend(start);
                self.define(&env, Macro { params, body }, false);
                let mut body = end;
                if let Some(i) = body.iter().position(|t| matches!(t.kind, Kind::Arg { level: 1, .. })) {
                    // LaTeX does not allow this; pandoc stops reading here.
                    body.truncate(i);
                    body.push(Tok::ctrl(STOP));
                } else {
                    body.push(Tok::new(Kind::Ctrl, "\\egroup "));
                }
                self.define(&format!("end{env}"), Macro::simple(body), false);
                Ok(())
            }
            "newif" => {
                self.skip_all_ws()?;
                let Some(t) = self.raw_top().filter(|t| t.kind == Kind::Ctrl).cloned() else { return self.fail_here() };
                self.raw_consume();
                let full = t.name().to_string();
                let base = full.strip_prefix("if").unwrap_or(&full).to_string();
                self.define(&full, Macro::simple(vec![Tok::ctrl("iffalse")]), false);
                for (suffix, value) in [("true", "iftrue"), ("false", "iffalse")] {
                    let body = vec![Tok::ctrl("def"), Tok::ctrl(&full), sym('{'), Tok::ctrl(value), sym('}')];
                    self.define(&format!("{base}{suffix}"), Macro::simple(body), false);
                }
                Ok(())
            }
            _ => xparse::define(self, name),
        }
    }

    pub fn fail_here<T>(&mut self) -> R<T> {
        self.soft = None;
        if let Some((l, c)) = self.raw_top().map(|t| (t.line, t.col)) {
            self.furthest = (l, c);
        } else {
            self.hit_eof = true;
        }
        self.fail()
    }

    /// The control sequence after `\def` or `\let`.
    fn def_target(&mut self) -> R<String> {
        match self.raw_top() {
            Some(t) if t.kind == Kind::Ctrl => {
                let n = t.name().to_string();
                self.raw_consume();
                Ok(n)
            }
            _ => self.fail_here(),
        }
    }

    /// The control sequence after `\newcommand`, braced or not.
    pub fn command_target(&mut self) -> R<String> {
        while self.raw_top().is_some_and(|t| t.kind == Kind::Spaces) {
            self.raw_consume();
        }
        if self.raw_top().is_some_and(|t| t.is_sym('{')) {
            self.raw_consume();
            self.skip_all_ws()?;
            let n = self.def_target()?;
            self.skip_all_ws()?;
            if !self.raw_top().is_some_and(|t| t.is_sym('}')) {
                return self.fail_here();
            }
            self.raw_consume();
            return Ok(n);
        }
        self.def_target()
    }

    /// `[n][default]` of `\newcommand`.
    fn latex_params(&mut self) -> R<(Vec<Param>, usize)> {
        self.skip_all_ws()?;
        let mut params = Vec::new();
        let mut n = 0;
        if self.raw_top().is_some_and(|t| t.is_sym('[')) {
            let v = self.captured_bracket()?;
            n = crate::token::untokenize(&v).trim().parse::<usize>().unwrap_or(0).min(100);
            self.skip_all_ws()?;
            if self.raw_top().is_some_and(|t| t.is_sym('[')) {
                let default = self.captured_bracket()?;
                self.skip_all_ws()?;
                params.push(Param::Optional(default));
            }
            while params.len() < n {
                params.push(Param::Plain);
            }
        }
        Ok((params, n))
    }

    /// Parameter text of `\def`.
    fn def_params(&mut self) -> R<Vec<Param>> {
        let mut raw = Vec::new();
        loop {
            match self.raw_top() {
                None => return self.fail_here(),
                Some(t) if t.is_sym('{') => break,
                Some(t) if matches!(t.kind, Kind::Symbol | Kind::Word | Kind::Arg { .. }) && !t.is_sym('}') => {
                    raw.push(t.clone());
                    self.raw_consume();
                }
                Some(_) => return self.fail_here(),
            }
        }
        let mut params = Vec::new();
        let mut it = raw.into_iter().peekable();
        while let Some(t) = it.next() {
            params.push(match (t.kind, it.peek()) {
                (Kind::Arg { .. }, Some(n)) if !matches!(n.kind, Kind::Arg { .. }) => Param::Delimited(n.clone()),
                (Kind::Arg { .. }, _) => Param::Plain,
                _ => Param::Literal(t),
            });
        }
        Ok(params)
    }

    /// `{...}` as consumed input.
    pub fn captured_group(&mut self) -> R<Vec<Tok>> {
        if !self.raw_top().is_some_and(|t| t.is_sym('{')) {
            return self.fail_here();
        }
        let mut depth = 0;
        let mut out = Vec::new();
        loop {
            let Some(t) = self.raw_top() else { return self.fail_here() };
            if t.is_sym('{') {
                depth += 1;
            } else if t.is_sym('}') {
                depth -= 1;
            }
            let t = t.clone();
            self.raw_consume();
            if depth == 0 {
                out.remove(0);
                return Ok(out);
            }
            out.push(t);
        }
    }

    /// A braced argument or a single token as consumed input.
    pub fn captured_arg(&mut self) -> R<Vec<Tok>> {
        self.skip_all_ws()?;
        match self.raw_top() {
            Some(t) if t.is_sym('{') => self.captured_group(),
            Some(t) if !t.is_sym('}') => Ok(self.captured_char()?.into_iter().collect()),
            _ => self.fail_here(),
        }
    }

    fn captured_char(&mut self) -> R<Option<Tok>> {
        if self.raw_top().is_some_and(|t| t.kind == Kind::Word) {
            let t = self.raw_char().unwrap();
            self.push_back(t);
        }
        self.next()
    }

    pub fn captured_bracket(&mut self) -> R<Vec<Tok>> {
        let mut out = Vec::new();
        let mut depth = 0;
        self.raw_consume();
        loop {
            let Some(t) = self.raw_top() else { return self.fail_here() };
            let t = t.clone();
            if depth == 0 && t.is_sym(']') {
                self.raw_consume();
                return Ok(out);
            }
            if t.is_sym('{') {
                depth += 1;
            } else if t.is_sym('}') {
                if depth == 0 {
                    return self.fail_here();
                }
                depth -= 1;
            }
            self.raw_consume();
            out.push(t);
        }
    }
}

/// Whether the command is replaced by something else without any macros, or
/// may define some.
pub(crate) fn is_expandable(name: &str) -> bool {
    (is_primitive(name) && !matches!(name, "begin" | "end")) || name.starts_with("If") || name == "xspace"
}

/// The text of all remaining tokens after expansion. If `definitions` is set,
/// definitions are carried out; they stay in any case.
pub(crate) fn untokenize_expanded(p: &mut P, definitions: bool) -> R<String> {
    let mut s = String::new();
    let mut scopes = Vec::new();
    p.st.in_math = true;
    while let Some(t) = p.peek()? {
        if t.is_sym('{') {
            scopes.push(p.scope_len());
        } else if t.is_sym('}') {
            if let Some(n) = scopes.pop() {
                p.end_scope(n);
            }
        } else if definitions && t.kind == Kind::Ctrl && is_definition(t.name()) {
            if let Some((_, toks)) = p.attempt(|p| p.capture(|p| p.macro_definition()))? {
                toks.iter().for_each(|t| crate::token::push_token(&mut s, t));
                continue;
            }
        }
        let t = p.next()?.unwrap();
        crate::token::push_token(&mut s, &t);
    }
    Ok(s)
}

fn is_primitive(name: &str) -> bool {
    matches!(
        name,
        "iftrue"
            | "iffalse"
            | "ifmmode"
            | "expandafter"
            | "begin"
            | "end"
            | "ifstrequal"
            | "inteval"
            | "fpeval"
            | "UseName"
    ) || is_definition(name)
}

pub(crate) fn is_definition(name: &str) -> bool {
    matches!(
        name,
        "def"
            | "gdef"
            | "edef"
            | "xdef"
            | "let"
            | "global"
            | "newcommand"
            | "renewcommand"
            | "providecommand"
            | "DeclareRobustCommand"
            | "DeclareMathOperator"
            | "newenvironment"
            | "renewenvironment"
            | "provideenvironment"
            | "newif"
    ) || xparse::is_definition(name)
}

pub(crate) fn sym(c: char) -> Tok {
    Tok::new(Kind::Symbol, c.encode_utf8(&mut [0; 4]))
}

pub(crate) fn same_toks(a: &[Tok], b: &[Tok]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y))
}

/// A body token as it appears in an expansion.
fn substituted(t: &Tok, depth: u16) -> Tok {
    let mut t = t.clone();
    if let Kind::Arg { n, level } = t.kind {
        // The text stays: math shows `##1`.
        if level > 1 {
            t.kind = Kind::Arg { n, level: level - 1 };
        }
    }
    t.depth = depth;
    t
}

/// Replaces parameters of the first level and lowers the level of the others.
pub(crate) fn substitute(body: &[Tok], args: &[Vec<Tok>], depth: u16, out: &mut Vec<Tok>) {
    // Where an argument meets the token before it.
    let mut seam = false;
    for t in body {
        match t.kind {
            Kind::Arg { n, level: 1 } => {
                if let Some(a) = args.get((n as usize).wrapping_sub(1)) {
                    if let Some(t) = a.first() {
                        separate(out, t);
                    }
                    out.extend(a.iter().cloned());
                }
                seam = true;
            }
            _ => {
                if std::mem::take(&mut seam) {
                    separate(out, t);
                }
                out.push(substituted(t, depth));
            }
        }
    }
}

/// Puts a blank between a command and a digit after it, as pandoc does in the
/// body of a macro.
pub(crate) fn separate_words(body: &mut [Tok]) {
    for i in 1..body.len() {
        let (head, tail) = body.split_at_mut(i);
        separate(head, &tail[0]);
    }
}

/// Keeps a word from becoming part of the name of the command before it.
fn separate(out: &mut [Tok], next: &Tok) {
    if next.kind != Kind::Word {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.kind == Kind::Ctrl && last.text().ends_with(char::is_alphabetic) {
            let mut t = Tok::new(Kind::Ctrl, &format!("{} ", last.text()));
            (t.line, t.col, t.depth, t.noexpand) = (last.line, last.col, last.depth, last.noexpand);
            *last = t;
        }
    }
}
