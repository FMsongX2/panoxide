//! Macro definitions at the start of a formula and their expansion.

use std::borrow::Cow;

struct Command {
    name: String,
    args: usize,
    default: Option<String>,
    body: String,
}

struct Environment {
    name: String,
    args: usize,
    default: Option<String>,
    begin: String,
    end: String,
}

const MAX_PASSES: usize = 20;
const MAX_LEN: usize = 1 << 20;

struct Scan<'a> {
    s: &'a str,
}

impl<'a> Scan<'a> {
    fn skip_space(&mut self) {
        loop {
            self.s = self.s.trim_start();
            if !self.s.starts_with('%') {
                return;
            }
            self.s = self.s.find('\n').map_or("", |i| &self.s[i + 1..]);
        }
    }

    fn eat(&mut self, p: &str) -> bool {
        match self.s.strip_prefix(p) {
            Some(r) => {
                self.s = r;
                true
            }
            None => false,
        }
    }

    /// `{...}`: the contents.
    fn braced(&mut self) -> Option<&'a str> {
        self.skip_space();
        let len = balanced(self.s, '{', '}')?;
        let r = &self.s[1..len - 1];
        self.s = &self.s[len..];
        Some(r)
    }

    fn bracketed(&mut self) -> Option<&'a str> {
        self.skip_space();
        let len = balanced(self.s, '[', ']')?;
        let r = &self.s[1..len - 1];
        self.s = &self.s[len..];
        Some(r)
    }

    fn command(&mut self) -> Option<&'a str> {
        self.skip_space();
        let r = command_name(self.s)?;
        self.s = &self.s[r.len() + 1..];
        Some(r)
    }

    fn arg(&mut self) -> Option<&'a str> {
        self.skip_space();
        if self.s.starts_with('{') {
            return self.braced();
        }
        let len = match command_name(self.s) {
            Some(n) => n.len() + 1,
            None => self.s.chars().next()?.len_utf8(),
        };
        let r = &self.s[..len];
        self.s = &self.s[len..];
        Some(r)
    }
}

/// Name of the control sequence at the start of `s`.
fn command_name(s: &str) -> Option<&str> {
    let r = s.strip_prefix('\\')?;
    let n = r.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    if n > 0 {
        Some(&r[..n])
    } else {
        r.chars().next().map(|c| &r[..c.len_utf8()])
    }
}

/// Byte length of the balanced group at the start of `s`.
fn balanced(s: &str, open: char, close: char) -> Option<usize> {
    if !s.starts_with(open) {
        return None;
    }
    let mut depth = 0usize;
    let mut braces = 0usize;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == open && braces == 0 {
            depth += 1;
        } else if c == close && braces == 0 {
            depth -= 1;
            if depth == 0 {
                return Some(i + c.len_utf8());
            }
        } else if open != '{' && c == '{' {
            braces += 1;
        } else if open != '{' && c == '}' {
            braces = braces.checked_sub(1)?;
        }
    }
    None
}

/// Applies the definitions a formula starts with; the rest is returned expanded.
pub fn expand(tex: &str) -> Cow<'_, str> {
    let mut p = Scan { s: tex };
    let mut commands: Vec<Command> = Vec::new();
    let mut environments: Vec<Environment> = Vec::new();
    loop {
        p.skip_space();
        let start = p.s;
        if definition(&mut p, &mut commands, &mut environments).is_none() {
            p.s = start;
            break;
        }
    }
    if commands.is_empty() && environments.is_empty() {
        return Cow::Borrowed(tex);
    }
    let mut cur = p.s.to_string();
    for _ in 0..MAX_PASSES {
        match pass(&cur, &commands, &environments) {
            Some(next) if next.len() <= MAX_LEN => cur = next,
            _ => break,
        }
    }
    Cow::Owned(cur)
}

fn definition(
    p: &mut Scan,
    commands: &mut Vec<Command>,
    environments: &mut Vec<Environment>,
) -> Option<()> {
    match p.command()? {
        "newcommand" | "renewcommand" | "providecommand" => {
            p.eat("*");
            p.skip_space();
            let name = if p.s.starts_with('{') {
                Scan { s: p.braced()? }.command()?
            } else {
                p.command()?
            };
            let (args, default) = signature(p)?;
            let body = p.braced()?.to_string();
            commands.retain(|c| c.name != name);
            commands.push(Command {
                name: name.to_string(),
                args,
                default,
                body,
            });
        }
        "DeclareMathOperator" => {
            let star = if p.eat("*") { "*" } else { "" };
            p.skip_space();
            let name = if p.s.starts_with('{') {
                Scan { s: p.braced()? }.command()?
            } else {
                p.command()?
            };
            let body = format!("\\operatorname{star}{{{}}}", p.braced()?);
            commands.retain(|c| c.name != name);
            commands.push(Command {
                name: name.to_string(),
                args: 0,
                default: None,
                body,
            });
        }
        "newenvironment" | "renewenvironment" => {
            p.eat("*");
            let name = p.braced()?.to_string();
            let (args, default) = signature(p)?;
            let begin = p.braced()?.to_string();
            let end = p.braced()?.to_string();
            environments.retain(|e| e.name != name);
            environments.push(Environment {
                name,
                args,
                default,
                begin,
                end,
            });
        }
        _ => return None,
    }
    Some(())
}

/// `[n][default]`
fn signature(p: &mut Scan) -> Option<(usize, Option<String>)> {
    let args = match p.bracketed() {
        Some(n) => n.trim().parse().ok()?,
        None => return Some((0, None)),
    };
    Some((args, p.bracketed().map(str::to_string)))
}

/// One left-to-right expansion pass; `None` when nothing was expanded.
fn pass(s: &str, commands: &[Command], environments: &[Environment]) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    let mut p = Scan { s };
    while let Some(i) = p.s.find('\\') {
        out.push_str(&p.s[..i]);
        p.s = &p.s[i..];
        let Some(name) = command_name(p.s) else { break };
        let after = &p.s[name.len() + 1..];
        let found = if name == "begin" || name == "end" {
            let mut q = Scan { s: after };
            q.braced()
                .and_then(|n| environments.iter().find(|e| e.name == n))
                .and_then(|e| {
                    if name == "end" {
                        Some(e.end.clone())
                    } else {
                        substitute(&mut q, &e.begin, e.args, &e.default)
                    }
                })
                .map(|t| (t, q.s))
        } else {
            commands
                .iter()
                .rev()
                .find(|c| c.name == name)
                .and_then(|c| {
                    let mut q = Scan { s: after };
                    substitute(&mut q, &c.body, c.args, &c.default)
                        .map(|t| (format!("{{{t}}}"), q.s))
                })
        };
        match found {
            Some((text, rest)) => {
                changed = true;
                out.push_str(&text);
                if name == "begin" && text_ends_in_command(&text) {
                    out.push(' ');
                }
                p.s = rest;
            }
            None => {
                out.push('\\');
                out.push_str(name);
                p.s = after;
            }
        }
    }
    out.push_str(p.s);
    changed.then_some(out)
}

fn text_ends_in_command(s: &str) -> bool {
    let t = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    t.len() < s.len() && t.ends_with('\\')
}

fn substitute(p: &mut Scan, body: &str, args: usize, default: &Option<String>) -> Option<String> {
    let mut values: Vec<&str> = Vec::with_capacity(args);
    if let (Some(d), true) = (default, args > 0) {
        values.push(p.bracketed().unwrap_or(d));
    }
    while values.len() < args {
        values.push(p.arg()?);
    }
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(i) = rest.find('#') {
        out.push_str(&rest[..i]);
        let n = rest[i + 1..].chars().next().and_then(|c| c.to_digit(10));
        match n.and_then(|n| values.get((n as usize).wrapping_sub(1))) {
            Some(v) => {
                out.push_str(v);
                rest = &rest[i + 2..];
            }
            None => {
                out.push('#');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
}
