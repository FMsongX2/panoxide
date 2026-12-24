//! Notes, references, metadata, acronyms, graphics and languages.

use crate::inline::{attr, push_extracting, span, str, Inlines};
use crate::parser::{P, R};
use crate::token::{untokenize, Kind, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, trim_inlines};
use panoxide_core::translations::{self, Term};
use std::collections::HashMap;

/// Marks a `\footnotemark` until the text of the note is known.
const NOTE_MARK: &str = "\u{0}footnotemark";

/// Label, form and whether the plural is used, for an acronym command.
fn acronym_form(name: &str) -> Option<(&'static str, bool)> {
    let mut lower = name.to_string();
    lower[..1].make_ascii_lowercase();
    Some(match lower.as_str() {
        "gls" | "ac" => ("short", false),
        "glspl" | "acp" => ("short", true),
        "glsdesc" | "acrlong" | "acl" => ("long", false),
        "glsdescplural" | "aclp" => ("long", true),
        "acrshort" | "acs" => ("abbrv", false),
        "acsp" => ("abbrv", true),
        "acrfull" | "acf" => ("full", false),
        "acfp" => ("full", true),
        _ => return None,
    })
}

pub(crate) fn is_acronym(name: &str) -> bool {
    name.is_ascii() && !name.is_empty() && acronym_form(name).is_some()
}

impl P<'_> {
    pub fn acronym(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        if !is_acronym(name) {
            return Ok(false);
        }
        let (form, plural) = acronym_form(name).unwrap();
        self.next()?;
        self.eat_sym('*')?;
        let label = untokenize(&self.braced()?);
        let number = if plural { "plural" } else { "singular" };
        let text = if plural { format!("{label}s") } else { label.clone() };
        let kvs = [("acronym-label", label.as_str()), ("acronym-form", &format!("{number}+{form}"))];
        push_inline(out, span(&[], &kvs, vec![str(text)]));
        Ok(true)
    }

    // ------------------------------------------------------------ notes

    /// `\footnote{...}`, or `\thanks{...}` without a number.
    pub fn footnote(&mut self, numbered: bool, out: &mut Inlines) -> R<()> {
        let mut v = Vec::new();
        self.st.note_num += numbered as i64;
        let quote = std::mem::take(&mut self.st.quote);
        let outer = self.st.in_note;
        if numbered {
            self.st.in_note = Some(self.st.note_num);
        }
        self.block_arg(&mut v)?;
        self.st.in_note = outer;
        self.st.quote = quote;
        push_inline(out, Inline::Note(v));
        Ok(())
    }

    /// `\footnotemark[n]` and `\footnotetext[n]{...}`.
    pub fn split_footnote(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        self.next()?;
        let here = self.peek_sym('[')?;
        let n = if here { self.bracketed()?.map(|t| untokenize(&t)) } else { None };
        if name == "footnotemark" {
            // Counters such as `\value{footnote}` are not evaluated.
            let key = n.filter(|n| !n.starts_with('\\')).unwrap_or_else(|| {
                self.st.note_num += 1;
                self.st.note_num.to_string()
            });
            push_inline(out, Inline::Span(Attr(NOTE_MARK.into(), vec![key], vec![]), vec![]));
        } else {
            let key = n.unwrap_or_else(|| self.st.note_num.to_string());
            let mut v = Vec::new();
            let outer = self.st.in_note.replace(self.st.note_num);
            self.block_arg(&mut v)?;
            self.st.in_note = outer;
            self.notes.insert(key, v);
        }
        Ok(())
    }

    // ------------------------------------------------------------ references

    pub fn reference(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        let done = self.attempt(|p| {
            p.next()?;
            if p.peek_sym('*')? {
                if !matches!(name, "ref" | "autoref") {
                    return p.fail();
                }
                p.next()?;
            }
            if name == "lettrine" {
                p.skip_opts()?;
                let a = p.inline_arg()?;
                let b = p.inline_arg()?;
                let mut v = Vec::new();
                push_extracting(&mut v, a, |a| span(&["lettrine"], &[], a));
                push_extracting(&mut v, b, Inline::SmallCaps);
                return Ok(v);
            }
            if !p.peek_sym('{')? {
                return p.fail();
            }
            let label = untokenize(&p.braced()?);
            if name == "label" {
                p.set_last_label(Some(&label));
                if let Some(n) = p.st.in_note {
                    p.set_label(&label, vec![str(n.to_string())]);
                }
                return Ok(vec![Inline::Span(Attr(label.clone(), vec![], vec![("label".into(), label)]), vec![])]);
            }
            let kind = match name {
                "cref" | "autoref" => "ref+label",
                "Cref" => "ref+Label",
                "eqref" => "eqref",
                _ => "ref",
            };
            let a = attr("", &[], &[("reference-type", kind), ("reference", &label)]);
            Ok(vec![Inline::Link(a, vec![str(format!("[{label}]"))], Target(format!("#{label}"), String::new()))])
        })?;
        match done {
            Some(v) => {
                for i in v {
                    push_inline(out, i);
                }
                Ok(true)
            }
            None if name == "lettrine" => self.raw_inline(out),
            None => {
                self.next()?;
                self.skip_ws()?;
                self.fail_here()
            }
        }
    }

    // ------------------------------------------------------------ graphics

    pub fn graphics(&mut self) -> R<Inline> {
        self.eat_sym('*')?;
        self.skip_spaces()?;
        let bracket = self.before_bracket().is_some();
        let opts = self.expanded_key_values()?;
        if bracket {
            self.skip_ws()?;
        }
        if !self.peek_sym('{')? {
            return self.fail_here();
        }
        let toks: Vec<_> =
            self.braced()?.into_iter().filter(|t| !matches!(t.kind, Kind::Comment | Kind::Newline)).collect();
        let src = untokenize(&toks);
        let src = src.trim().trim_matches('"');
        let mut a = Attr::empty();
        let mut alt = vec![str("image")];
        for (k, v) in &opts {
            match k.as_str() {
                "width" | "height" => a.2.push((k.clone(), dimension(v))),
                "alt" => alt = vec![str(v.clone())],
                _ => {}
            }
        }
        let mut url = src.replace("\\space", " ").replace(['{', '}'], "");
        for c in ["\\%", "\\#", "\\_", "\\&", "\\$", "\\~"] {
            if url.contains(c) {
                url = url.replace(c, &c[1..]);
            }
        }
        if !self.opts.default_image_extension.is_empty() && !url.rsplit('/').next().is_some_and(|f| f.contains('.')) {
            url = format!("{url}.{}", self.opts.default_image_extension.trim_start_matches('.'));
        }
        if !url.rsplit('/').next().is_some_and(|f| f.contains('.')) {
            // Without an extension the image is the first file that exists.
            let exts = ["pdf", "png", "jpg", "mps", "jpeg", "jbig2", "jb2"];
            if let Some(f) = exts.iter().map(|e| format!("{url}.{e}")).find(|f| self.env.read_file(f).is_ok()) {
                url = f;
            }
        }
        Ok(Inline::Image(a, alt, Target(url, String::new())))
    }

    fn expanded_key_values(&mut self) -> R<Vec<(String, String)>> {
        let Some(toks) = self.bracketed()? else { return Ok(Vec::new()) };
        let toks: Vec<_> = toks.into_iter().filter(|t| t.kind != Kind::Comment).collect();
        if toks.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut depth = 0;
        let mut start = 0;
        for i in 0..=toks.len() {
            if let Some(t) = toks.get(i) {
                if t.is_sym('{') {
                    depth += 1;
                } else if t.is_sym('}') {
                    depth -= 1;
                }
                if depth != 0 || !t.is_sym(',') {
                    continue;
                }
            }
            let item = &toks[start..i];
            let last = i == toks.len() && start > 0;
            start = i + 1;
            if last && item.iter().all(Tok::is_blank) {
                break;
            }
            // Keys are plain words, and a value follows after `=`.
            let mut words = item.iter().filter(|t| !t.is_blank()).skip_while(|t| t.kind == Kind::Word);
            let named = item.iter().find(|t| !t.is_blank()).is_some_and(|t| t.kind == Kind::Word);
            let valued = words.next().is_none_or(|t| t.is_sym('=') && words.next().is_some());
            if !named || !valued {
                return self.fail_here();
            }
            let part = untokenize(item);
            let (k, v) = part.split_once('=').unwrap_or((&part, ""));
            let v = v.trim();
            let v = v.strip_prefix('{').and_then(|v| v.strip_suffix('}')).unwrap_or(v);
            if !k.trim().is_empty() {
                out.push((k.trim().to_string(), v.to_string()));
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ languages

    /// `\foreignlanguage{french}{...}` and `\textfrench{...}`.
    pub fn language_command(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        let tag = if name == "foreignlanguage" {
            self.next()?;
            let l = untokenize(&self.braced()?);
            crate::lang::babel_to_bcp47(&l)
        } else {
            let Some(l) = name.strip_prefix("text") else { return Ok(false) };
            if crate::lang::polyglossia_to_bcp47(l, "").is_none() {
                return Ok(false);
            }
            self.next()?;
            let opts = self.bracketed()?.map(|t| untokenize(&t)).unwrap_or_default();
            crate::lang::polyglossia_to_bcp47(l, &opts)
        };
        let v = self.inline_arg()?;
        match tag {
            Some(t) if name == "foreignlanguage" => push_inline(out, span(&[], &[("lang", &t)], v)),
            Some(t) => push_extracting(out, v, |v| span(&[], &[("lang", &t)], v)),
            None => append_inlines(out, v),
        }
        Ok(true)
    }

    /// A localized word. pandoc translates only if a language is given on the
    /// command line; the document may then change it.
    pub fn translate(&mut self, term: Term) -> String {
        let lang = self.env.lang.clone().map(|l| self.st.lang.as_deref().map_or(l, str::to_string));
        translations::term(self.env, lang.as_deref(), term).to_string()
    }

    // ------------------------------------------------------------ metadata

    /// Adds a metadata value; repeated fields become lists.
    pub fn add_meta(&mut self, key: &str, v: MetaValue) {
        let meta = self.meta_mut(key);
        match meta.get_mut(key) {
            Some(MetaValue::MetaList(l)) => l.push(v),
            Some(old) => {
                let first = std::mem::replace(old, MetaValue::MetaBool(false));
                *old = MetaValue::MetaList(vec![first, v]);
            }
            None => {
                meta.insert(key.to_string(), v);
            }
        }
    }

    pub fn add_bibliography(&mut self, files: &str) {
        let items: Vec<MetaValue> = files
            .split(',')
            .filter(|_| !files.is_empty())
            .map(str::trim)
            .map(|f| {
                // The extension starts at the last dot of the file name.
                let name = f.rfind('/').map_or(0, |i| i + 1);
                format!("{}.bib", f[name..].rfind('.').map_or(f, |i| &f[..name + i]))
            })
            .map(|f| MetaValue::MetaInlines(vec![str(f)]))
            .collect();
        match self
            .meta_mut("bibliography")
            .entry("bibliography".into())
            .or_insert_with(|| MetaValue::MetaList(Vec::new()))
        {
            MetaValue::MetaList(l) => l.extend(items),
            other => *other = MetaValue::MetaList(items),
        }
    }

    pub fn metadata(&mut self, name: &str) -> R<()> {
        self.skip_opts()?;
        match name {
            "author" | "signature" => {
                self.skip_ws()?;
                let authors = self.authors()?;
                match self.meta_mut("author").entry("author".into()).or_insert_with(|| MetaValue::MetaList(Vec::new()))
                {
                    MetaValue::MetaList(l) => l.extend(authors),
                    other => *other = MetaValue::MetaList(authors),
                }
            }
            "title" => {
                self.skip_ws()?;
                if !self.peek_sym('{')? {
                    return self.fail_here();
                }
                if let Some(v) = self.attempt(|p| p.inline_arg())? {
                    self.add_meta(name, MetaValue::MetaInlines(v));
                    return Ok(());
                }
                let mut v = Vec::new();
                self.block_arg(&mut v)?;
                self.add_meta(name, MetaValue::MetaBlocks(v));
            }
            _ => {
                let v = self.inline_arg()?;
                self.add_meta(name, MetaValue::MetaInlines(v));
            }
        }
        Ok(())
    }

    fn at_author_end(&mut self) -> R<bool> {
        Ok(self.peek()?.is_none_or(|t| t.is_sym('}') || t.is_ctrl("and")))
    }

    /// Authors separated by `\and`; each needs some input of its own.
    fn authors(&mut self) -> R<Vec<MetaValue>> {
        self.expect_sym('{')?;
        let mut out = Vec::new();
        if self.eat_sym('}')? {
            return Ok(out);
        }
        loop {
            let before = self.remaining();
            let mut v = Vec::new();
            // Whether an empty line ended what is in `v`.
            let mut blank = false;
            loop {
                let mut part = Vec::new();
                self.inlines(&mut part)?;
                let mut end = false;
                if self.at_blank_line() {
                    self.skip_all_ws()?;
                    join_author(&mut v, part, &mut blank);
                    blank = !v.is_empty();
                } else {
                    join_author(&mut v, part, &mut blank);
                    let mut blocks = Vec::new();
                    let left = self.remaining();
                    end = self.at_author_end()? || !self.block(&mut blocks)? && self.remaining() == left;
                    let part = panoxide_core::util::blocks_to_inlines(&blocks, &[Inline::LineBreak]);
                    if !part.is_empty() {
                        blank = !v.is_empty();
                        join_author(&mut v, part, &mut blank);
                    }
                    blank = !end && !v.is_empty();
                }
                if end {
                    break;
                }
            }
            if self.remaining() == before {
                self.note_position()?;
                return self.fail();
            }
            let more = self.peek()?.is_some_and(|t| t.is_ctrl("and"));
            if more && blank {
                push_inline(&mut v, Inline::LineBreak);
            }
            out.push(MetaValue::MetaInlines(v));
            if more {
                self.next()?;
            } else {
                self.expect_sym('}')?;
                return Ok(out);
            }
        }
    }
}

/// Adds a part of an author, after a line break if a paragraph ended before.
fn join_author(v: &mut Inlines, mut part: Inlines, blank: &mut bool) {
    trim_inlines(&mut part);
    if part.is_empty() {
        return;
    }
    if std::mem::take(blank) {
        push_inline(v, Inline::LineBreak);
    }
    v.extend(part);
}

/// `0.5\textwidth` as a percentage; anything else is kept.
fn dimension(v: &str) -> String {
    let v = v.trim();
    for unit in ["\\textwidth", "\\linewidth", "\\textheight"] {
        if let Some(n) = v.strip_suffix(unit).map(str::trim_end) {
            let ok = n.starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(|c: char| c.is_ascii_digit());
            if let (true, Ok(x)) = (ok, n.parse::<f64>()) {
                let p = (x * 100.0 * 1e10).round() / 1e10;
                return format!("{p}%");
            }
        }
    }
    v.to_string()
}

/// Footnotes are not looked up for marks in the metadata.
pub(crate) struct KeepMarks;

impl panoxide_core::walk::Visitor for KeepMarks {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Span(Attr(id, key, kvs), _) = i {
            if id == NOTE_MARK {
                id.clear();
                kvs.push(("note-num".into(), key.remove(0)));
                key.push("footnote-mark".into());
            }
        }
    }
}

/// Fills in footnotes and the numbers of references once everything is read.
pub(crate) struct Resolve<'a> {
    pub notes: &'a HashMap<String, Vec<Block>>,
    pub labels: &'a HashMap<String, std::rc::Rc<[Inline]>>,
}

impl panoxide_core::walk::Visitor for Resolve<'_> {
    fn inline(&mut self, i: &mut Inline) {
        match i {
            Inline::Span(Attr(id, key, _), _) if id == NOTE_MARK => {
                *i = match self.notes.get(&key[0]) {
                    Some(b) => Inline::Note(b.clone()),
                    None => str(""),
                };
            }
            Inline::Link(Attr(_, _, kvs), v, _) => {
                if let [(k1, kind), (k2, label)] = kvs.as_slice() {
                    if k1 == "reference-type" && k2 == "reference" && kind.starts_with("ref") {
                        if let Some(l) = self.labels.get(label) {
                            *v = l.to_vec();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
