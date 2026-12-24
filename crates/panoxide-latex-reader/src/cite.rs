//! Citations: cite, natbib and biblatex commands.

use crate::inline::{str, Inlines};
use crate::parser::{P, R};
use crate::token::{untokenize, Kind};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};

use CitationMode::{AuthorInText, NormalCitation, SuppressAuthor};

/// Mode of the first citation and whether the command takes several
/// `[pre][post]{keys}` groups.
fn command(name: &str) -> Option<(CitationMode, bool)> {
    let lower = {
        let mut c = name.chars();
        let first = c.next()?.to_ascii_lowercase();
        format!("{first}{}", c.as_str())
    };
    let capital = lower != name;
    Some(match lower.as_str() {
        "cite" | "parencite" | "autocite" | "footcite" | "footcitetext" | "smartcite" => (NormalCitation, false),
        "supercite" | "citep" | "citealp" if !capital => (NormalCitation, false),
        "textcite" => (AuthorInText, false),
        "citet" | "citealt" | "citeauthor" if !capital => (AuthorInText, false),
        "citeyear" | "citeyearpar" if !capital => (SuppressAuthor, false),
        "cites" | "parencites" | "autocites" | "footcites" => (NormalCitation, true),
        "supercites" | "footcitetexts" if !capital => (NormalCitation, true),
        "textcites" => (AuthorInText, true),
        _ => return None,
    })
}

pub(crate) fn is_citation(name: &str) -> bool {
    name == "citetext" || command(name).is_some()
}

fn citation(id: String, mode: CitationMode) -> Citation {
    Citation { id, prefix: vec![], suffix: vec![], mode, note_num: 0, hash: 0 }
}

impl P<'_> {
    /// Handles a citation command whose token is next.
    pub fn citation(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        if name == "citetext" {
            self.citetext(out)?;
            return Ok(true);
        }
        let Some((mode, multi)) = command(name) else { return Ok(false) };
        self.next()?;
        let mut shown = format!("\\{name}");
        let mut mode = mode;
        let base = name.to_ascii_lowercase();
        if !multi && self.eat_sym('*')? {
            if matches!(base.as_str(), "cite" | "parencite" | "autocite") {
                mode = SuppressAuthor;
            }
            if base != "citeauthor" {
                shown.push('*');
            }
        }
        let (citations, toks) = self.capture(|p| if multi { p.cite_groups() } else { p.cite_group() })?;
        let mut citations = citations;
        for (i, c) in citations.iter_mut().enumerate() {
            c.mode = if mode == AuthorInText && i > 0 { NormalCitation } else { mode };
        }
        shown.push_str(&untokenize(&toks));
        let cite = Inline::Cite(citations, vec![Inline::RawInline("latex".into(), shown)]);
        push_inline(
            out,
            if base.starts_with("foot") { Inline::Note(vec![Block::Para(vec![cite, str(".")])]) } else { cite },
        );
        Ok(true)
    }

    /// `[pre][post]{key,...}`.
    fn cite_group(&mut self) -> R<Vec<Citation>> {
        let first = self.cite_note()?;
        let second = if first.is_some() { self.cite_note()? } else { None };
        let mut citations = self.cite_keys()?;
        let (prefix, suffix) = match (first, second) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (vec![], a),
            _ => (vec![], vec![]),
        };
        if let Some(c) = citations.first_mut() {
            c.prefix = prefix;
        }
        if let Some(c) = citations.last_mut() {
            c.suffix = suffix;
        }
        Ok(citations)
    }

    fn cite_note(&mut self) -> R<Option<Inlines>> {
        let mut v = self.inline_opt()?;
        if let Some(v) = &mut v {
            // Of blanks at the ends only a final line break goes.
            if matches!(v.last(), Some(Inline::SoftBreak)) {
                v.pop();
            }
        }
        Ok(v)
    }

    fn cite_keys(&mut self) -> R<Vec<Citation>> {
        self.skip_ws()?;
        self.unexpanded(|p| {
            if !p.raw_top().is_some_and(|t| t.is_sym('{')) {
                return p.fail_here();
            }
            p.next()?;
            let mut out = Vec::new();
            let mut key = String::new();
            let mut need_key = false;
            loop {
                let Some(t) = p.raw_top().cloned() else { return p.fail_here() };
                let end = t.is_sym('}');
                if end || t.is_sym(',') || t.is_blank() {
                    if !key.is_empty() {
                        out.push(citation(std::mem::take(&mut key), NormalCitation));
                        need_key = false;
                    }
                    if t.is_sym(',') {
                        if need_key || out.is_empty() {
                            return p.fail_here();
                        }
                        need_key = true;
                    }
                } else if t.kind == Kind::Ctrl || t.is_sym('{') {
                    return p.fail_here();
                } else {
                    key.push_str(t.text());
                }
                p.next()?;
                if end {
                    return Ok(out);
                }
            }
        })
    }

    /// `(multipre)(multipost)` and one or more groups.
    fn cite_groups(&mut self) -> R<Vec<Citation>> {
        let mut notes = Vec::new();
        while notes.len() < 2 && self.peek_sym('(')? {
            notes.push(self.parenthesized()?);
        }
        let (pre, post) = match notes.len() {
            0 => (vec![], vec![]),
            1 => (vec![], notes.pop().unwrap()),
            _ => {
                let post = notes.pop().unwrap();
                (notes.pop().unwrap(), post)
            }
        };
        let mut all = self.cite_group()?;
        while let Some(more) = self.attempt(|p| {
            if !(p.peek_sym('[')? || p.peek_sym('{')?) {
                return p.fail();
            }
            p.cite_group()
        })? {
            all.extend(more);
        }
        if let Some(c) = all.first_mut().filter(|_| !pre.is_empty()) {
            let mut p = pre;
            if !c.prefix.is_empty() {
                p.push(Inline::Space);
                p.append(&mut c.prefix);
            }
            c.prefix = p;
        }
        if let Some(c) = all.last_mut().filter(|_| !post.is_empty()) {
            c.suffix.push(str(","));
            c.suffix.push(Inline::Space);
            c.suffix.extend(post);
        }
        Ok(all)
    }

    fn parenthesized(&mut self) -> R<Inlines> {
        self.next()?;
        let mut v = Vec::new();
        while !self.peek_sym(')')? {
            if !self.inline(&mut v)? {
                return self.fail();
            }
        }
        self.next()?;
        Ok(v)
    }

    /// `\citetext{see \citealp{a}; ...}`: only the citations count.
    fn citetext(&mut self, out: &mut Inlines) -> R<()> {
        self.next()?;
        let (v, toks) = self.capture(|p| p.inline_arg())?;
        let mut citations = Vec::new();
        for i in v {
            if let Inline::Cite(c, _) = i {
                citations.extend(c);
            }
        }
        if citations.is_empty() {
            return self.fail_here();
        }
        let raw = Inline::RawInline("latex".into(), format!("\\citetext{}", untokenize(&toks)));
        push_inline(out, Inline::Cite(citations, vec![raw]));
        Ok(())
    }

    pub fn nocite(&mut self) -> R<()> {
        let (c, toks) = self.capture(|p| p.cite_keys())?;
        let raw = Inline::RawInline("latex".into(), format!("\\nocite{}", untokenize(&toks)));
        self.add_meta("nocite", MetaValue::MetaInlines(vec![Inline::Cite(c, vec![raw])]));
        Ok(())
    }

    /// The citation of `\blockcquote[pre][post]{key}`.
    pub fn citation_of_quote(&mut self) -> R<Inlines> {
        let c = self.cite_group()?;
        let mut v = Vec::new();
        append_inlines(&mut v, vec![Inline::Cite(c, vec![])]);
        Ok(v)
    }
}
