//! Math: kept as TeX with macros expanded.

use crate::inline::Inlines;
use crate::parser::{P, R};
use crate::token::{untokenize, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder::push_inline;

/// Environments whose contents are displayed without the environment itself.
const BARE: &[&str] = &["displaymath", "math", "dmath", "dmath*", "subequations"];

/// Environments kept in the TeX source.
const KEPT: &[&str] = &[
    "align",
    "align*",
    "alignat",
    "alignat*",
    "darray",
    "darray*",
    "dgroup",
    "dgroup*",
    "eqnarray",
    "eqnarray*",
    "equation",
    "equation*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "multline",
    "multline*",
];

pub(crate) fn is_math_env(name: &str) -> bool {
    KEPT.binary_search(&name).is_ok() || BARE.contains(&name)
}

/// Trims blanks, but not the one of a final `\ `.
fn trim(s: &str) -> &str {
    let t = s.trim();
    if t.ends_with('\\') && s.trim_start().len() > t.len() && (t.len() - t.trim_end_matches('\\').len()) % 2 == 1 {
        let start = s.len() - s.trim_start().len();
        return &s[start..start + t.len() + 1];
    }
    t
}

fn push_math(out: &mut Inlines, kind: MathType, tex: &str) {
    push_inline(out, Inline::Math(kind, tex.to_string()));
}

impl P<'_> {
    /// `$...$` or `$$...$$`.
    pub fn dollar_math(&mut self, out: &mut Inlines) -> R<()> {
        self.next()?;
        let old = std::mem::replace(&mut self.st.in_math, true);
        if self.peek_sym('$')? {
            // A single `$` before the end is an error.
            let display = self.attempt(|p| {
                p.next()?;
                let toks = p.math_until(true, |p| Ok(p.raw_top().is_some_and(|t| t.is_sym('$'))))?;
                let closed = p.raw_top().is_some_and(|t| t.is_sym('$'));
                if closed {
                    p.next()?;
                }
                Ok(closed.then_some(toks))
            })?;
            self.st.in_math = old;
            match display {
                Some(Some(toks)) => push_math(out, MathType::DisplayMath, trim(&untokenize(&toks))),
                Some(None) => return self.fail_here(),
                None => {
                    self.next()?;
                    push_math(out, MathType::InlineMath, "");
                }
            }
            return Ok(());
        }
        let toks = self.math_until(true, |p| Ok(p.raw_top().is_some_and(|t| t.is_sym('$'))))?;
        self.st.in_math = old;
        push_math(out, MathType::InlineMath, trim(&untokenize(&toks)));
        Ok(())
    }

    /// Tokens up to the terminator at brace level 0; the terminator's first
    /// token is consumed.
    /// Tokens up to `end`, which counts inside braces too unless `nested`.
    fn math_until(&mut self, nested: bool, end: impl Fn(&mut Self) -> R<bool>) -> R<Vec<Tok>> {
        let mut depth = 0;
        let mut out = Vec::new();
        loop {
            self.peek()?;
            if (depth == 0 || !nested) && end(self)? {
                self.next()?;
                return Ok(out);
            }
            let Some(t) = self.next()? else { return self.fail() };
            if t.is_sym('{') {
                depth += 1;
            } else if t.is_sym('}') {
                if depth == 0 && nested {
                    return self.fail();
                }
                depth -= 1;
            }
            out.push(t);
        }
    }

    /// `\(...\)` and `\[...\]`.
    pub fn delimited_math(&mut self, out: &mut Inlines, close: &str, kind: MathType) -> R<()> {
        self.next()?;
        let old = std::mem::replace(&mut self.st.in_math, true);
        let toks = self.math_until(false, |p| Ok(p.raw_top().is_some_and(|t| t.is_ctrl(close))))?;
        self.st.in_math = old;
        push_math(out, kind, trim(&untokenize(&toks)));
        Ok(())
    }

    pub fn math_environment(&mut self, env: &str, out: &mut Inlines) -> R<()> {
        self.environment_name()?;
        let old = std::mem::replace(&mut self.st.in_math, true);
        let toks = self.environment_tokens(env)?;
        self.st.in_math = old;
        let mut body = untokenize(&toks);
        let line = body.trim_start_matches([' ', '\t']);
        if line.starts_with('\n') {
            body.drain(..body.len() - line.len());
        }
        if env == "math" {
            push_math(
                out,
                MathType::InlineMath,
                body.strip_prefix('\n').unwrap_or(&body).trim_end_matches([' ', '\t', '\n', '\r']),
            );
        } else if BARE.contains(&env) {
            push_math(out, MathType::DisplayMath, trim(&body));
        } else {
            let env = if env.starts_with("dgroup") || env.starts_with("darray") { "aligned" } else { env };
            let sep = if body.starts_with('\n') { "" } else { "\n" };
            let tex =
                format!("\\begin{{{env}}}{sep}{}\n\\end{{{env}}}", body.trim_end_matches([' ', '\t', '\n', '\r']));
            push_math(out, MathType::DisplayMath, &tex);
        }
        Ok(())
    }

    /// Tokens up to `\end{env}`, which is consumed. Macros are expanded.
    pub fn environment_tokens(&mut self, env: &str) -> R<Vec<Tok>> {
        let mut out = Vec::new();
        let mut depth = 0;
        loop {
            let at = self.peek()?.filter(|t| t.is_ctrl("end") || t.is_ctrl("begin")).map(|t| t.name() == "end");
            if let Some(end) = at {
                if let Some((n, len)) = self.raw_env_name(1).filter(|(n, _)| n == env).map(|(_, l)| (end, l)) {
                    if n && depth == 0 {
                        for _ in 0..len {
                            self.next()?;
                        }
                        return Ok(out);
                    }
                    depth += if n { -1 } else { 1 };
                }
            }
            let Some(t) = self.next()? else { return self.fail() };
            out.push(t);
        }
    }

    /// Consumes `\begin{name}` and returns the name.
    pub fn environment_name(&mut self) -> R<String> {
        self.peek()?;
        let Some((name, len)) = self.raw_env_name(1) else { return self.fail_here() };
        for _ in 0..len {
            self.next()?;
        }
        Ok(name)
    }
}
