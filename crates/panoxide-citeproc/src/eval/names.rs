// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (names).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Names elements and the formatting of personal names.

use super::*;

impl<O: CiteprocOutput> Eval<'_, O> {
    pub(super) fn names(
        &mut self,
        vars: &[Variable],
        format: &Rc<NamesFormat>,
        substitute: &[Element],
        f: &Formatting,
    ) -> Out<O> {
        let inherited = self.ctx.name_format.clone();
        let mut f = f.clone();
        if f.delimiter.is_none() {
            f.delimiter.clone_from(&inherited.delimiter);
        }
        let format = match &self.ctx.substitute_names_format {
            None => format.clone(),
            Some(subs) => Rc::new(NamesFormat {
                label: if self.ctx.in_sort_key {
                    None
                } else {
                    format.label.clone().or_else(|| subs.label.clone())
                },
                et_al: format.et_al.clone().or_else(|| subs.et_al.clone()),
                name: format.name.clone().or_else(|| subs.name.clone()),
                label_before_name: if format.name.is_some() && format.label.is_some() {
                    format.label_before_name
                } else {
                    subs.label_before_name
                },
            }),
        };

        // Editors who are also the translators are named once.
        let mut vars = vars.to_vec();
        if vars.iter().any(|v| v.is("editor")) && vars.iter().any(|v| v.is("translator")) {
            let same = self.ask("editor") == self.ask("translator");
            let form = format.label.as_ref().map_or(TermForm::Long, |l| l.0);
            if same && !self.term(&Term::new("editortranslator", form)).is_null() {
                vars.retain(|v| !v.is("editor") && !v.is("translator"));
                vars.insert(0, "editortranslator".into());
            }
        }

        let (name_format, name_formatting) = match &format.name {
            None => ((*inherited).clone(), Formatting::default()),
            Some((nf, f)) => (nf.or(&inherited), f.clone()),
        };
        let name_formatting =
            name_formatting.or(&Formatting { prefix: None, suffix: None, delimiter: None, ..f.clone() });
        let values: Vec<(Variable, Option<Val<O>>)> = vars
            .into_iter()
            .map(|v| {
                let val = self.ask(if v.is("editortranslator") { "editor" } else { v.key() });
                (v, val)
            })
            .collect();

        if values.iter().all(|(_, v)| v.is_none()) {
            if substitute.is_empty() || self.ctx.in_substitute {
                return Out::Null;
            }
            let saved = self.ctx.clone();
            self.ctx.in_substitute = true;
            self.ctx.substitute_names_format = Some(format.clone());
            let mut res = Vec::new();
            for e in substitute {
                self.element(e, &mut res);
                res.retain(|x| !x.is_null());
                res.truncate(1);
                if !res.is_empty() {
                    break;
                }
            }
            self.ctx = saved;
            if !matches!(res.first(), Some(Out::Tagged(Tag::Names(..), _))) {
                // Whatever stands in for the names counts as names for disambiguation.
                let tag = Tag::Names("".into(), format, Rc::default());
                res = vec![Out::tagged(tag, Out::grouped(res))];
            }
            return Out::formatted(f, res);
        }

        let xs: Vec<Out<O>> = values
            .iter()
            .map(|(var, val)| match val {
                Some(Val::Names(ns)) => self.name_list(&format, &name_format, &name_formatting, var, ns),
                Some(_) => {
                    self.warn(format!("ignoring non-name value for variable {}", var.as_str()));
                    Out::Null
                }
                None => Out::Null,
            })
            .collect();
        for (var, val) in &values {
            if val.is_some() {
                self.suppress_substituted(var);
            }
        }
        if name_format.form == Some(NameForm::Count) {
            let n: usize =
                xs.iter().map(|x| x.collect(|y| matches!(y, Out::Tagged(Tag::Name(_), _)).then_some(())).len()).sum();
            return Out::text(&n.to_string());
        }
        let outer = Formatting { prefix: f.prefix, suffix: f.suffix, delimiter: f.delimiter, ..Default::default() };
        Out::formatted(outer, xs)
    }

    fn name_list(
        &mut self,
        format: &Rc<NamesFormat>,
        nf: &NameFormat,
        f: &Formatting,
        var: &Variable,
        names: &[Name],
    ) -> Out<O> {
        let subsequent = !self.ctx.in_bibliography && self.ctx.position.contains(&Position::Subsequent);
        let (et_al_min, use_first) = if subsequent {
            (nf.et_al_subsequent_min.or(nf.et_al_min), nf.et_al_subsequent_use_first.or(nf.et_al_use_first))
        } else {
            (nf.et_al_min, nf.et_al_use_first)
        };
        let in_sort_key = self.ctx.in_sort_key;
        let count = names.len() as i64;
        let suffix_space = f.suffix.as_deref().map(|s| (starts_with_space(s), ends_with_space(s)));
        let prefix_space = f.prefix.as_deref().map(|s| (starts_with_space(s), ends_with_space(s)));
        let mut delim: &str = f.delimiter.as_deref().or(nf.delimiter.as_deref()).unwrap_or(", ");
        if suffix_space.is_some_and(|s| s.0) {
            delim = delim.trim_start_matches(is_space);
        }
        if prefix_space.is_some_and(|s| s.1) {
            delim = delim.trim_end_matches(is_space);
        }
        let label = match &format.label {
            Some((form, pl, lf)) if !in_sort_key => Some(self.label(var, *form, *pl, lf)),
            _ => None,
        };
        let and_term: Option<Str> = match nf.and_style {
            Some(TermForm::Symbol) => {
                Some(self.term_text(&Term::new("and", TermForm::Symbol)).unwrap_or_else(|| "&".into()))
            }
            Some(_) => self.term_text(&Term::new("and", TermForm::Long)),
            None => None,
        };
        // BibTeX files use "others" for "et al.".
        let others = names.last().is_some_and(|n| n.literal.as_deref() == Some("others"));
        let use_last = nf.et_al_use_last.unwrap_or(false);
        let et_al_names = self.cur.entry.disamb.as_ref().and_then(|d| d.et_al_names);
        let threshold = et_al_min.and_then(|min| {
            if count >= min {
                match (et_al_names, use_first) {
                    (Some(n), Some(m)) => Some(n.max(m)),
                    (_, m) => m,
                }
            } else {
                others.then_some(count - 1)
            }
        });
        let inverted = |i: i64| {
            i >= 1
                && names.get(i as usize - 1).is_some_and(|n| n.family.is_some())
                && match nf.as_sort_order {
                    Some(NameAsSortOrder::All) => true,
                    Some(NameAsSortOrder::First) => i == 1,
                    None => false,
                }
        };
        let pre_space = if suffix_space.is_some_and(|s| s.1) { "" } else { " " };
        let before_last = if and_term.is_none() {
            delim
        } else {
            let precedes = match nf.delimiter_precedes_last.unwrap_or(DelimiterPrecedes::Contextual) {
                DelimiterPrecedes::Contextual => count > 2,
                DelimiterPrecedes::AfterInvertedName => inverted(count - 1),
                DelimiterPrecedes::Always => true,
                DelimiterPrecedes::Never => false,
            };
            if precedes {
                delim
            } else {
                ""
            }
        };
        let last_prefix = match and_term {
            None => before_last.to_string(),
            Some(t) => {
                let pre = match before_last {
                    "" => pre_space,
                    d if ends_with_space(d) => "",
                    _ => " ",
                };
                let post = if prefix_space.is_some_and(|s| s.0) { "" } else { " " };
                format!("{before_last}{pre}{t}{post}")
            }
        };
        let et_al_delim = match nf.delimiter_precedes_et_al.unwrap_or(DelimiterPrecedes::Contextual) {
            DelimiterPrecedes::Contextual => count > 2 && threshold.is_some_and(|t| t > 1),
            DelimiterPrecedes::AfterInvertedName => threshold.is_some_and(inverted),
            DelimiterPrecedes::Always => true,
            DelimiterPrecedes::Never => false,
        };
        let before_et_al = if et_al_delim { delim } else { pre_space };

        let mut out = Vec::with_capacity(names.len() + 1);
        for (i, name) in names.iter().enumerate() {
            let idx = i as i64 + 1;
            let skipped = threshold == Some(0) || (idx > 1 && threshold.is_some_and(|t| idx > t));
            if !skipped {
                let x = self.name(nf, f, idx, name);
                out.push(if idx == 1 || in_sort_key {
                    x
                } else {
                    let prefix = if idx == count { last_prefix.as_str() } else { delim };
                    Out::formatted(Formatting::prefixed(prefix), vec![x])
                });
            } else if threshold == Some(idx - 1) && threshold != Some(0) {
                if !in_sort_key {
                    out.push(self.et_al(format, before_et_al, use_last && !others));
                }
            } else if idx == count && use_last && threshold != Some(0) {
                let x = self.name(nf, f, idx, name);
                out.push(x);
            }
        }
        if let Some(l) = label {
            if format.label_before_name {
                out.insert(0, l);
            } else {
                out.push(l);
            }
        }
        Out::tagged(Tag::Names(var.clone(), format.clone(), Rc::new(names.to_vec())), Out::grouped(out))
    }

    fn et_al(&self, format: &NamesFormat, before: &str, ellipsis: bool) -> Out<O> {
        let (term, x) = match &format.et_al {
            Some((term, f)) => {
                let mut prefix = format!("{before}{}", f.prefix.as_deref().unwrap_or(""));
                while prefix.contains("  ") {
                    prefix = prefix.replace("  ", " ");
                }
                let f = Formatting { prefix: Some(prefix.into()), ..f.clone() };
                (term.clone(), self.with_formatting(&f, self.term(&Term::new(term.clone(), TermForm::Long))))
            }
            None => {
                let term: Str = "et-al".into();
                let x = if ellipsis {
                    Out::text("\u{2026} ")
                } else {
                    self.term(&Term::new(term.clone(), TermForm::Long))
                };
                (term, Out::Formatted(Formatting::prefixed(before), vec![x]))
            }
        };
        Out::tagged(Tag::Term(Rc::new(Term::new(term, TermForm::Long))), x)
    }

    fn name(&mut self, nf: &NameFormat, f: &Formatting, order: i64, name: &Name) -> Out<O> {
        let hint = self.cur.entry.disamb.as_ref().and_then(|d| d.name_hints.get(name).copied());
        let expand = |full: bool| NameFormat {
            form: Some(NameForm::Long),
            initialize: if full { Some(false) } else { nf.initialize },
            ..nf.clone()
        };
        let expanded = match hint {
            Some(NameHint::Initials) => Some(expand(false)),
            Some(NameHint::GivenName) => Some(expand(true)),
            Some(NameHint::InitialsIfPrimary) if order == 1 => Some(expand(false)),
            Some(NameHint::GivenNameIfPrimary) if order == 1 => Some(expand(true)),
            _ => None,
        };
        let x = match &name.literal {
            Some(t) => {
                let x = match &nf.family_formatting {
                    None => Out::text(t),
                    Some(ff) => Out::Formatted(ff.clone(), vec![Out::text(t)]),
                };
                Out::formatted(f.clone(), vec![x])
            }
            None => self.display_name(expanded.as_ref().unwrap_or(nf), f, order, name),
        };
        Out::tagged(Tag::Name(Rc::new(name.clone())), x)
    }

    fn display_name(&self, nf: &NameFormat, f: &Formatting, order: i64, name: &Name) -> Out<O> {
        use DemoteNonDroppingParticle as Demote;
        let in_sort_key = self.ctx.in_sort_key;
        let demote = self.style.options.demote_non_dropping_particle;
        let byzantine = is_byzantine_name(name);
        let separator: Str = nf.sort_separator.clone().unwrap_or_else(|| ", ".into());

        // Joins with a space unless the first part ends with an apostrophe, hyphen or space.
        let join = |x: Out<O>, y: Out<O>| join_names(x, y, byzantine);
        let comma = |x: Out<O>, y: Out<O>| {
            if y.is_null() {
                return x;
            }
            match untagged(x) {
                Out::Null => y,
                x => Out::formatted(Formatting::delimited(separator.clone()), vec![x, y]),
            }
        };
        let affixes = |pf: &Option<Formatting>, x: Out<O>| {
            let f = pf.as_ref().map_or_else(Formatting::default, |p| Formatting {
                prefix: p.prefix.clone(),
                suffix: p.suffix.clone(),
                ..Default::default()
            });
            Out::formatted(f, vec![x])
        };
        let inner = |pf: &Option<Formatting>, t: Option<&str>| match t {
            None => Out::Null,
            Some(t) => {
                let f = pf.as_ref().map_or_else(Formatting::default, |p| Formatting {
                    prefix: None,
                    suffix: None,
                    ..p.clone()
                });
                Out::formatted(f, vec![Out::text(t)])
            }
        };
        let family_affixes = |x| affixes(&nf.family_formatting, x);
        let given_affixes = |x| affixes(&nf.given_formatting, x);
        let given_text = name.given.as_deref().map(|g| match (&name.family, &nf.initialize_with) {
            (Some(_), Some(with)) => initialize(
                self.locale.language.as_ref(),
                nf.initialize.unwrap_or(true),
                self.style.options.initialize_with_hyphen,
                with,
                g,
            ),
            _ => g.to_string(),
        });
        let ndp = inner(&nf.family_formatting, name.non_dropping_particle.as_deref());
        let dp = inner(&nf.given_formatting, name.dropping_particle.as_deref());
        let given = inner(&nf.given_formatting, given_text.as_deref());
        let family = inner(&nf.family_formatting, name.family.as_deref());
        let suffix = name.suffix.as_deref().map_or(Out::Null, Out::text);
        let as_sort = match nf.as_sort_order {
            Some(NameAsSortOrder::All) => true,
            Some(NameAsSortOrder::First) => order == 1,
            None => false,
        };
        let x = match (byzantine, nf.form.unwrap_or(NameForm::Long)) {
            (_, NameForm::Count) => Out::Null,
            (true, NameForm::Short) => family_affixes(join(ndp, family)),
            (false, NameForm::Short) => family_affixes(family),
            (false, NameForm::Long) => Out::grouped(vec![family_affixes(family), given_affixes(given)]),
            (true, NameForm::Long) if in_sort_key || as_sort => {
                let keep_particle = match demote {
                    Demote::Never => true,
                    Demote::SortOnly => !in_sort_key,
                    Demote::DisplayAndSort => false,
                };
                let (fam, giv) = if keep_particle {
                    (join(ndp, family), join(given, dp))
                } else {
                    (family, join(join(given, dp), ndp))
                };
                comma(comma(family_affixes(fam), given_affixes(giv)), suffix)
            }
            (true, NameForm::Long) => {
                let fam = join(join(dp, ndp), family);
                let fam = if name.comma_suffix { comma(fam, suffix) } else { join(fam, suffix) };
                join(given_affixes(given), family_affixes(fam))
            }
        };
        Out::formatted(f.clone(), vec![x])
    }
}

/// Removes tags around the outermost node.
fn untagged<O>(x: Out<O>) -> Out<O> {
    match x {
        Out::Tagged(_, x) | Out::InNote(x) => untagged(*x),
        x => x,
    }
}

fn join_names<O: CiteprocOutput>(x: Out<O>, y: Out<O>, byzantine: bool) -> Out<O> {
    if y.is_null() {
        return x;
    }
    let mut delimiter = Some(" ");
    let x = match untagged(x) {
        Out::Null => return y,
        Out::Literal(x) => {
            let t = x.to_text();
            if !byzantine || t.ends_with(['’', '\'', '-', '\u{2013}', '\u{a0}']) {
                delimiter = None;
            }
            Out::Literal(x)
        }
        Out::Formatted(f, xs) => {
            if f.suffix.as_deref().is_some_and(ends_with_space) {
                delimiter = None;
            }
            Out::formatted(f, xs)
        }
        x => x,
    };
    Out::formatted(Formatting { delimiter: delimiter.map(Into::into), ..Default::default() }, vec![x, y])
}

/// Abbreviates given names to initials.
pub(super) fn initialize(
    lang: Option<&Lang>,
    make_initials: bool,
    with_hyphen: bool,
    suffix: &str,
    given: &str,
) -> String {
    // Words, and whether they are already initials.
    let mut words: Vec<(bool, String)> = Vec::new();
    let mut cur = String::new();
    for c in given.chars() {
        match c {
            '.' if cur.is_empty() => {}
            '.' => words.push((true, std::mem::take(&mut cur))),
            '-' => {
                if !cur.is_empty() {
                    words.push((false, std::mem::take(&mut cur)));
                }
                cur.push('-');
            }
            ' ' if cur.is_empty() => {}
            ' ' => words.push((cur.chars().nth(1).is_none(), std::mem::take(&mut cur))),
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push((cur.chars().nth(1).is_none(), cur));
    }
    let mut out = String::new();
    let with_suffix = |out: &mut String, t: &str| {
        if !t.is_empty() {
            out.push_str(t);
            out.push_str(suffix);
        }
    };
    for (is_initial, w) in &words {
        if *is_initial {
            with_suffix(&mut out, w);
        } else if w.chars().all(is_lower) {
            if !ends_with_space(suffix) {
                out.push(' ');
            }
            out.push_str(w);
            out.push(' ');
        } else if make_initials {
            with_suffix(&mut out, &initial(lang, with_hyphen, w));
        } else {
            out.push_str(w);
            out.push(' ');
        }
    }
    out.replace(" -", "-").trim_matches(' ').to_string()
}

fn initial(lang: Option<&Lang>, with_hyphen: bool, w: &str) -> String {
    let mut cs = w.chars();
    let Some(c) = cs.next() else { return String::new() };
    if c == '-' {
        // Ji-ping is J., not J.-p.
        return match cs.next() {
            Some(d) if is_upper(d) => {
                let d = to_upper(lang, &d.to_string());
                if with_hyphen {
                    format!("-{d}")
                } else {
                    d
                }
            }
            _ => String::new(),
        };
    }
    if !is_upper(c) {
        return w.to_string();
    }
    if let Some(d) = cs.next() {
        let rest = cs.as_str();
        if is_upper(d) && !rest.is_empty() && rest.chars().all(is_lower) {
            // Abbreviations such as "PHilip" keep two letters.
            return format!("{c}{}", to_lower(lang, &d.to_string()));
        }
    }
    c.to_string()
}
