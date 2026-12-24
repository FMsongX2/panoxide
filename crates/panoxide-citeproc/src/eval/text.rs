// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (text, labels and numbers).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Text, label and number elements.

use super::*;

const EN_DASH: char = '\u{2013}';

/// Punctuation that separates numbers in a list or range.
pub(super) fn is_range_punct(c: char) -> bool {
    matches!(c, ',' | ';' | '-' | EN_DASH)
}

/// True for lists and ranges of numbers with optional letters around them.
pub(super) fn is_numeric(t: &str) -> bool {
    t.split([',', '-', '&', EN_DASH]).all(|chunk| {
        let c = chunk.trim_matches(is_space).trim_end_matches(is_letter).trim_start_matches(is_letter);
        !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit())
    })
}

/// Splits into runs of separators and runs of anything else.
fn split_numbers<O>(t: &str) -> Vec<Val<O>> {
    let sep = |c: char| is_range_punct(c) || is_space(c);
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|d| sep(d) != sep(c)).unwrap_or(rest.len());
        let (chunk, tail) = rest.split_at(end);
        out.push(match read_int(chunk) {
            Some(n) => Val::Num(n),
            None if chunk == "-" => Val::Text(EN_DASH.to_string()),
            None => Val::Text(chunk.to_string()),
        });
        rest = tail;
    }
    out
}

impl<O: CiteprocOutput> Eval<'_, O> {
    pub(super) fn text(&mut self, t: &TextType) -> Out<O> {
        match t {
            TextType::Variable { short, var } => self.text_variable(*short, var),
            TextType::Macro(_) => Out::Null,
            TextType::Value(v) => Out::Literal(self.markup(v)),
            TextType::Term(t) => {
                let mut x = self.term(t);
                if &*t.name == "no date" {
                    if let Some(suffix) = self.year_suffix() {
                        x = Out::grouped(if t.form == TermForm::Long {
                            vec![x, Out::text(" "), suffix]
                        } else {
                            vec![x, suffix]
                        });
                    }
                }
                Out::tagged(Tag::Term(t.clone()), x)
            }
        }
    }

    fn text_variable(&mut self, short: bool, var: &Variable) -> Out<O> {
        let key = var.key();
        match key {
            "id" => {
                self.count_vars(1, 1);
                Out::text(&self.cur.entry.reference.id)
            }
            "type" => {
                self.count_vars(1, 1);
                Out::text(&self.cur.entry.reference.type_)
            }
            "locator" => {
                let Some(loc) = self.ctx.locator.clone() else {
                    self.count_vars(1, 0);
                    return Out::Null;
                };
                self.count_vars(1, 1);
                let mut loc = loc.to_string();
                if loc.contains('&') {
                    if let Some(and) = self.term_text(&Term::new("and", TermForm::Symbol)) {
                        loc = loc.replace('&', &and);
                    }
                }
                let x = if self.ctx.label.as_deref().is_none_or(|l| l == "page") {
                    self.page_range(&loc)
                } else {
                    Out::Literal(self.markup(&format_page_range(None, "\u{2013}", &loc)))
                };
                Out::tagged(Tag::Locator, x)
            }
            "year-suffix" => match self.cur.entry.disamb.as_ref().and_then(|d| d.year_suffix) {
                Some(n) => Out::tagged(Tag::YearSuffix(n), Out::text(&show_year_suffix(n))),
                None => Out::Null,
            },
            "citation-number" => match self.ask(key) {
                Some(Val::Num(n)) => Out::tagged(Tag::CitationNumber(n), Out::text(&n.to_string())),
                _ => {
                    self.warn(format!("citation-number not defined for {}", self.cur.entry.reference.id));
                    Out::Null
                }
            },
            "citation-label" => {
                let v = self.ask(key);
                let suffix = self.year_suffix();
                let x = match v {
                    Some(Val::Text(t)) => Out::text(&t),
                    Some(Val::Fancy(x)) => Out::Literal(x),
                    _ => {
                        self.warn(format!("citation-label of unknown type for {}", self.cur.entry.reference.id));
                        return Out::Null;
                    }
                };
                Out::tagged(Tag::CitationLabel, Out::grouped(std::iter::once(x).chain(suffix).collect()))
            }
            "doi" | "pmcid" | "pmid" | "url" => {
                let v = self.ask(key);
                self.suppress_substituted(var);
                match v.and_then(|v| v.to_text()) {
                    Some(t) => {
                        self.used_identifier = true;
                        Out::Linked(identifier_url(key, &t), vec![Out::text(&t)])
                    }
                    None => Out::Null,
                }
            }
            _ => self.plain_variable(short, var),
        }
    }

    fn plain_variable(&mut self, short: bool, var: &Variable) -> Out<O> {
        let v = if short {
            let short_var = Variable::new(&format!("{}-short", var.as_str()));
            // Both count as accessed.
            let abbreviated = self.ask(short_var.key());
            let long = self.ask(var.key());
            abbreviated.or(long).map(|v| self.abbreviation(var, &v).map_or(v, Val::Text))
        } else {
            self.ask(var.key())
        };
        let Some(v) = v else { return Out::Null };
        let is_page = var.is("page");
        let x = match v {
            Val::Text(t) if is_page => self.page_range(&t),
            Val::Fancy(x) if is_page => self.page_range(&x.to_text()),
            Val::Text(t) => Out::text(&t),
            Val::Fancy(x) => Out::Literal(x),
            Val::Num(n) => Out::text(&n.to_string()),
            _ => Out::Null,
        };
        self.suppress_substituted(var);
        if short {
            self.suppress_substituted(&Variable::new(&format!("{}-short", var.as_str())));
        }
        if var.is("title") && !x.is_null() {
            self.used_title = true;
            return Out::tagged(Tag::Title, x);
        }
        x
    }

    fn abbreviation(&self, var: &Variable, v: &Val<O>) -> Option<String> {
        let table = self.style.abbreviations.as_ref()?;
        let key = if variable_type(var) == VariableType::Number { "number" } else { var.key() };
        table.get(key)?.get(&fold_case(&v.to_text()?)).cloned()
    }

    pub(super) fn page_range(&self, x: &str) -> Out<O> {
        let delim = self.term_text(&Term::new("page-range-delimiter", TermForm::Long));
        let format = self.style.options.page_range_format;
        let mut ranges = Vec::new();
        let mut rest = x;
        while let Some(c) = rest.chars().next() {
            let end = if matches!(c, ',' | '&') { 1 } else { rest.find([',', '&']).unwrap_or(rest.len()) };
            let r = rest[..end].trim_matches(is_space);
            ranges.push(Out::text(&format_page_range(format, delim.as_deref().unwrap_or(""), r)));
            rest = &rest[end..];
        }
        Out::formatted(Formatting::delimited(" "), ranges)
    }

    pub(super) fn label(&mut self, var: &Variable, form: TermForm, plural: Pluralize, f: &Formatting) -> Out<O> {
        let locator = if var.is("locator") { self.ctx.locator.clone() } else { None };
        let term = match (locator, self.ctx.label.clone()) {
            (Some(loc), Some(label)) => self.label_term(var, &label, form, plural, &Val::Text(loc.to_string())),
            (Some(loc), None) => {
                if starts_with_space(&loc) || loc.trim_start_matches(is_letter).starts_with(". ") {
                    Out::Null
                } else {
                    self.label_term(var, "page", form, plural, &Val::Text(loc.to_string()))
                }
            }
            (None, _) => {
                let key = if var.is("editortranslator") { "editor" } else { var.key() };
                match self.lookup(key) {
                    Some(v) => self.label_term(var, var.as_str(), form, plural, &v),
                    None => Out::Null,
                }
            }
        };
        let mut f = f.clone();
        if let (Some(suffix), Out::Literal(x)) = (&f.suffix, &term) {
            if suffix.starts_with('.') && !f.strip_periods && x.to_text().ends_with('.') {
                f.suffix = (suffix.len() > 1).then(|| suffix[1..].into());
            }
        }
        Out::formatted(f, vec![term])
    }

    fn label_term(&self, var: &Variable, name: &str, form: TermForm, plural: Pluralize, v: &Val<O>) -> Out<O> {
        let is_plural = |t: &str| {
            (var.is("number-of-volumes") && t != "1" && t != "0")
                || (!t.contains("\\-") && split_numbers::<O>(t).len() > 1)
        };
        let plural = match plural {
            Pluralize::Always => true,
            Pluralize::Never => false,
            Pluralize::Contextual => match v {
                Val::Names(ns) => ns.len() > 1,
                v => v.to_text().is_some_and(|t| is_plural(&t)),
            },
        };
        let number = Some(if plural { TermNumber::Plural } else { TermNumber::Singular });
        self.term(&Term { number, ..Term::new(name, form) })
    }

    pub(super) fn number(&mut self, var: &Variable, form: NumberForm) -> Out<O> {
        let v = self.ask(var.key());
        let gender = self.terms(&Term::new(var.as_str(), TermForm::Long)).next().and_then(|(t, _)| t.gender);
        let parts = match &v {
            Some(Val::Num(n)) => vec![Val::Num(*n)],
            Some(Val::Fancy(x)) => split_numbers(&x.to_text()),
            Some(Val::Text(t)) => split_numbers(t),
            _ => Vec::new(),
        };
        if v.is_some() {
            self.suppress_substituted(var);
        }
        Out::grouped(parts.into_iter().map(|p| self.number_part(form, gender, p)).collect())
    }

    pub(super) fn number_part(&mut self, form: NumberForm, gender: Option<TermGender>, v: Val<O>) -> Out<O> {
        let n = match v {
            Val::Num(n) => n,
            Val::Text(t) => return Out::text(&t),
            _ => return Out::Null,
        };
        let term = |name: String| Term { gender_form: gender, ..Term::new(name, TermForm::Long) };
        match form {
            NumberForm::Numeric => Out::text(&n.to_string()),
            NumberForm::Roman => Out::text(&roman_numeral(n)),
            NumberForm::LongOrdinal => {
                let t = (1..=10).contains(&n).then(|| self.term_text(&term(format!("long-ordinal-{n:02}")))).flatten();
                match t {
                    Some(t) => Out::text(&t),
                    None => self.number_part(NumberForm::Ordinal, gender, Val::Num(n)),
                }
            }
            NumberForm::Ordinal => {
                let two = term(format!("ordinal-{:02}", n.rem_euclid(100)));
                let one = term(format!("ordinal-{:02}", n.rem_euclid(10)));
                let suffix = self
                    .terms(&two)
                    .find(|(t, _)| n <= 99 || t.match_ != Some(TermMatch::WholeNumber))
                    .or_else(|| {
                        self.terms(&one)
                            .find(|(t, _)| n <= 10 || matches!(t.match_, None | Some(TermMatch::LastDigit)))
                    })
                    .map(|(_, s)| s.clone())
                    .or_else(|| self.term_text(&Term::new("ordinal", TermForm::Long)));
                let mut x = O::from_text(&n.to_string());
                match suffix {
                    Some(s) => x.append(self.markup(&s)),
                    None => self.warn(format!("no ordinal suffix found for {n}")),
                }
                Out::Literal(x)
            }
        }
    }
}

fn format_page_range(format: Option<PageRangeFormat>, delim: &str, t: &str) -> String {
    if t.contains("\\-") {
        return t.replace("\\-", "-");
    }
    let parts: Vec<&str> = t.split(['-', EN_DASH]).map(|s| s.trim_matches(is_space)).collect();
    let (w, v) = match parts[..] {
        [w] => return w.to_string(),
        [w, v] => (w, v),
        _ => return t.to_string(),
    };
    let digits = |s: &str| s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (wp, x) = w.split_at(w.len() - digits(w));
    let (vp, y) = v.split_at(v.len() - digits(v));
    let Some(format) = format.filter(|_| wp == vp) else { return format!("{w}{delim}{v}") };
    // Complete an abbreviated second number: 121-5 is 121-125.
    let y = if y.len() < x.len() { format!("{}{y}", &x[..x.len() - y.len()]) } else { y.to_string() };
    let full = || format!("{wp}{x}{delim}{y}");
    let minimal = |threshold: usize| {
        let common = x.bytes().zip(y.bytes()).take_while(|(a, b)| a == b).count();
        if common == 0 || x.len() != y.len() {
            return full();
        }
        let keep = if y.len() - common < threshold && y.len() >= threshold { threshold } else { y.len() - common };
        format!("{wp}{x}{delim}{}", &y[y.len() - keep..])
    };
    let tens_zero = |s: &str| s.len() >= 2 && s.as_bytes()[s.len() - 2] == b'0';
    match format {
        PageRangeFormat::Expanded => format!("{wp}{x}{delim}{wp}{y}"),
        PageRangeFormat::Minimal => minimal(1),
        PageRangeFormat::MinimalTwo => minimal(2),
        PageRangeFormat::Chicago15 | PageRangeFormat::Chicago16 => {
            let changed = y.bytes().enumerate().filter(|(i, b)| x.as_bytes().get(*i) != Some(b)).count();
            if x.len() < 3 || x.ends_with("00") {
                full()
            } else if tens_zero(x) && tens_zero(&y) {
                minimal(1)
            } else if format == PageRangeFormat::Chicago15 && x.len() == 4 && changed >= 3 {
                full()
            } else {
                minimal(2)
            }
        }
    }
}

/// Lowercase roman numeral; numbers out of range stay decimal.
fn roman_numeral(mut n: i64) -> String {
    const DIGITS: &[(i64, &str)] = &[
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    if !(0..4000).contains(&n) {
        return n.to_string();
    }
    let mut out = String::new();
    for (v, d) in DIGITS {
        while n >= *v {
            out.push_str(d);
            n -= v;
        }
    }
    out
}
