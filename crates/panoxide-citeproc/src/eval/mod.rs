// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Evaluation of styles over references and citations.

mod collapse;
mod dates;
mod disambiguate;
mod names;
mod sort;
mod substitute;
mod text;

use crate::collate::Collator;
use crate::out::{identifier_url, Out, Tag};
use crate::types::*;
use panoxide_bib::case::TextCase;
use panoxide_bib::lang::Lang;
use panoxide_bib::markup::parse_csl_json;
use panoxide_bib::model::*;
use panoxide_bib::output::*;
use panoxide_bib::unicode::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// Macros nested deeper than this are taken to be recursive.
const MAX_MACRO_DEPTH: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameHint {
    Initials,
    GivenName,
    InitialsIfPrimary,
    GivenNameIfPrimary,
}

/// Adjustments that make a reference distinguishable from others.
#[derive(Debug, Clone, PartialEq, Default)]
struct Disambiguation {
    year_suffix: Option<i64>,
    name_hints: Rc<HashMap<Name, NameHint>>,
    et_al_names: Option<i64>,
    condition: bool,
}

#[derive(Clone)]
struct RefEntry<O> {
    reference: Rc<Reference<O>>,
    disamb: Option<Rc<Disambiguation>>,
}

/// Where a reference was cited last.
#[derive(Debug, Clone, PartialEq)]
struct LastCited {
    group: i64,
    note: Option<i64>,
    pos: i64,
    alone: bool,
    label: Option<String>,
    locator: Option<String>,
}

/// Settings that apply to the elements being evaluated.
#[derive(Clone)]
struct Context {
    locator: Option<Rc<str>>,
    label: Option<Rc<str>>,
    position: Rc<[Position]>,
    in_substitute: bool,
    in_sort_key: bool,
    in_bibliography: bool,
    substitute_names_format: Option<Rc<NamesFormat>>,
    name_format: Rc<NameFormat>,
}

/// The reference being rendered.
struct Current<O> {
    entry: RefEntry<O>,
    lang: Option<Rc<Lang>>,
    /// Variables suppressed because they were used as substitutes.
    substituted: Vec<Variable>,
}

#[derive(Clone, Default)]
struct PositionState {
    last_cited: HashMap<Str, LastCited>,
    /// Items cited in each note.
    notes: HashMap<i64, HashSet<Str>>,
}

struct Eval<'s, O> {
    style: &'s Style,
    locale: &'s Locale,
    quotes: Quotes,
    collator: Collator,
    ctx: Context,
    /// Variables accessed so far, and how many of them were not empty.
    var_count: (i64, i64),
    positions: PositionState,
    refs: BTreeMap<Str, RefEntry<O>>,
    cur: Current<O>,
    used_year_suffix: bool,
    used_identifier: bool,
    used_title: bool,
    macro_depth: usize,
    warnings: BTreeSet<String>,
}

pub struct Evaluated<O> {
    pub citations: Vec<Out<O>>,
    pub bibliography: Vec<(Str, Out<O>)>,
    pub warnings: Vec<String>,
}

/// Evaluates all citations and the bibliography.
pub fn eval_style<O: CiteprocOutput>(
    style: &Style,
    locale: &Locale,
    lang: Option<&Lang>,
    refs: Vec<Reference<O>>,
    citations: &[Citation<O>],
) -> Evaluated<O> {
    // Of several references with the same id the last one counts.
    let item_data = citations.iter().flat_map(|c| &c.items).filter_map(|i| i.data.clone());
    let mut map = BTreeMap::new();
    let mut ids: Vec<Str> = Vec::new();
    for r in refs.into_iter().chain(item_data).collect::<Vec<_>>().into_iter().rev() {
        let id: Str = r.id.as_str().into();
        map.entry(id.clone()).or_insert_with(|| {
            ids.push(id);
            RefEntry { reference: Rc::new(r), disamb: None }
        });
    }
    ids.reverse();
    let mut ev = Eval {
        style,
        locale,
        quotes: locale.quotes(),
        collator: Collator::for_lang(lang),
        ctx: Context {
            locator: None,
            label: None,
            position: Rc::new([]),
            in_substitute: false,
            in_sort_key: false,
            in_bibliography: false,
            substitute_names_format: None,
            name_format: Rc::new(style.options.name_format.clone()),
        },
        var_count: (0, 0),
        positions: PositionState::default(),
        refs: map,
        cur: Current {
            entry: RefEntry { reference: Rc::default(), disamb: None },
            lang: None,
            substituted: Vec::new(),
        },
        used_year_suffix: false,
        used_identifier: false,
        used_title: false,
        macro_depth: 0,
        warnings: BTreeSet::new(),
    };
    let (citations, bibliography) = ev.citations_and_bibliography(&ids, citations);
    Evaluated { citations, bibliography, warnings: ev.warnings.into_iter().collect() }
}

/// Bibliography entries with the identifiers of their references.
type Entries<O> = Vec<(Str, Out<O>)>;

impl<O: CiteprocOutput> Eval<'_, O> {
    /// The order of the phases matters: sort keys may depend on citation numbers, which depend
    /// on the order of the bibliography, which is rendered after disambiguation.
    fn citations_and_bibliography(
        &mut self,
        ids: &[Str],
        citations: &[Citation<O>],
    ) -> (Vec<Out<O>>, Entries<O>) {
        let style = self.style;
        let mut first_cited: HashMap<&Str, usize> = HashMap::new();
        for (n, item) in citations.iter().flat_map(|c| &c.items).enumerate() {
            first_cited.entry(&item.id).or_insert(n);
        }
        let mut cite_order = ids.to_vec();
        cite_order.sort_by_key(|id| first_cited.get(id).copied().unwrap_or(usize::MAX));
        self.assign_citation_numbers(&cite_order);
        let (bib_ids, bib_keys) = self.sort_bibliography(ids, cite_order);
        let sorted = self.sort_citation_items(citations);
        let rendered = self.disambiguate_citations(&bib_keys, sorted);
        let citations = rendered
            .into_iter()
            .map(|c| {
                let c = collapse::group_and_collapse(style, c);
                suppress_authors(split_author_only(style.options.is_note_style, c))
            })
            .collect();
        let bib = self.eval_bibliography(bib_ids);
        (citations, bib)
    }

    fn assign_citation_numbers(&mut self, ids: &[Str]) {
        for (n, id) in ids.iter().enumerate() {
            if let Some(e) = self.refs.get_mut(id) {
                let r = Rc::make_mut(&mut e.reference);
                if r.get("citation-label").is_none() {
                    let label = citation_label(r);
                    r.insert("citation-label", Val::Text(label));
                }
                r.insert("citation-number", Val::Num(n as i64 + 1));
                r.insert("citation-key", Val::Text(id.to_string()));
            }
        }
    }

    fn eval_bibliography(&mut self, ids: Vec<Str>) -> Vec<(Str, Out<O>)> {
        let Some(layout) = &self.style.bibliography else { return Vec::new() };
        let saved = self.ctx.clone();
        self.ctx.in_bibliography = true;
        let mut out: Vec<Out<O>> = ids
            .iter()
            .enumerate()
            .map(|(n, id)| self.eval_layout(layout, n as i64 + 1, &Citation::new(vec![CitationItem::new(id)])))
            .collect();
        self.ctx = saved;
        if let Some((text, rule)) = &self.style.options.subsequent_author_substitute {
            out = substitute::subsequent_author_substitutes(text, *rule, out);
        }
        ids.into_iter().zip(out).collect()
    }

    // ------------------------------------------------------------ layouts

    fn eval_layout(&mut self, layout: &Layout, group: i64, citation: &Citation<O>) -> Out<O> {
        let saved = self.ctx.clone();
        self.ctx.name_format = Rc::new(layout.name_format.or(&self.ctx.name_format));
        // An author-only item followed by a suppress-author item must not count
        // against a later "ibid".
        let first_pos =
            i64::from(citation.items.first().is_none_or(|i| i.type_ != CitationItemType::AuthorOnly));
        if citation.reset_position {
            self.positions = PositionState::default();
        }
        let last = citation.items.len().saturating_sub(1);
        let mut items = Vec::with_capacity(citation.items.len());
        for (i, item) in citation.items.iter().enumerate() {
            let mut prefix = item.prefix.clone();
            let mut suffix = item.suffix.clone();
            if let (0, Some(p)) = (i, &citation.prefix) {
                let mut p = p.clone();
                p.append(prefix.unwrap_or_default());
                prefix = Some(p);
            }
            if i == last {
                if let Some(s) = &citation.suffix {
                    suffix.get_or_insert_with(O::default).append(s.clone());
                }
            }
            items.push(self.eval_cite(layout, group, citation, first_pos + i as i64, item, prefix, suffix));
        }
        self.ctx = saved;
        let mut f = layout.formatting.clone();
        if let Some(s) = f.suffix.clone() {
            if move_suffix_inside_display(&mut items, &s) {
                f.suffix = None;
            }
        }
        Out::formatted(f, items)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_cite(
        &mut self,
        layout: &Layout,
        group: i64,
        citation: &Citation<O>,
        pos: i64,
        item: &CitationItem<O>,
        prefix: Option<O>,
        suffix: Option<O>,
    ) -> Out<O> {
        let in_bib = self.ctx.in_bibliography;
        let position = if in_bib { Vec::new() } else { self.position(group, citation.note_number, item, pos) };
        let mut xs = self.eval_item(layout, position, item);
        if !in_bib {
            self.record_cited(group, pos, citation, item);
        }
        if in_bib && self.style.options.second_field_align {
            xs = second_field_align(xs);
        }
        if let (true, Some(p)) = (self.style.options.is_note_style, &prefix) {
            // The prefix is a sentence of its own.
            let t = p.to_text();
            if t.ends_with(". ") && t.matches(' ').count() > 1 {
                capitalize_initial_term(&mut xs);
            }
        }
        let mut x = Out::grouped(xs);
        if item.type_ == CitationItemType::AuthorOnly {
            x = x.authors();
        }
        if !x.is_null() {
            x = Out::tagged(Tag::Item(item.type_, item.id.clone()), x);
        }
        if let Some(s) = suffix {
            x = Out::grouped(vec![x, Out::tagged(Tag::Suffix, Out::Literal(s))]);
        }
        if let Some(p) = prefix {
            x = Out::grouped(vec![Out::tagged(Tag::Prefix, Out::Literal(p)), x]);
        }
        x
    }

    fn set_current(&mut self, entry: RefEntry<O>) {
        self.cur = Current {
            lang: entry.reference.get("language").and_then(Val::to_text).and_then(|t| Lang::parse(&t)).map(Rc::new),
            entry,
            substituted: Vec::new(),
        };
    }

    fn eval_item(&mut self, layout: &Layout, position: Vec<Position>, item: &CitationItem<O>) -> Vec<Out<O>> {
        let Some(entry) = self.refs.get(&item.id).cloned() else {
            self.warn(format!("citation {} not found", item.id));
            return vec![Out::Literal(O::from_text(&format!("{}?", item.id)).font_weight(FontWeight::Bold))];
        };
        let r = entry.reference.clone();
        self.set_current(entry);
        self.used_year_suffix = false;
        self.used_identifier = false;
        self.used_title = false;
        let saved = self.ctx.clone();
        self.ctx.locator = item.locator.as_deref().map(Into::into);
        self.ctx.label = item.label.as_deref().map(Into::into);
        self.ctx.position = position.into();
        let mut xs = self.elements(&layout.elements);
        self.ctx = saved;

        // Link the title, or else the whole entry, when no identifier was rendered.
        if self.ctx.in_bibliography && !self.used_identifier {
            let ident = ["doi", "pmcid", "pmid", "url"]
                .into_iter()
                .find_map(|v| Some(identifier_url(v, &lookup(&r, v)?.to_text()?)));
            if let Some(url) = ident {
                if self.used_title {
                    let mut link = |x: Out<O>| match x {
                        Out::Tagged(Tag::Title, _) => Out::Linked(url.clone(), vec![x]),
                        x => x,
                    };
                    xs = xs.into_iter().map(|x| x.transform(&mut link)).collect();
                } else {
                    xs = vec![Out::Linked(url, xs)];
                }
            }
        }
        if let Some(lang) = self.cur.lang.clone() {
            let mut set_lang = |x: Out<O>| match x {
                Out::Formatted(mut f, ys) => {
                    f.lang = Some(lang.clone());
                    Out::Formatted(f, ys)
                }
                x => x,
            };
            xs = xs.into_iter().map(|x| x.transform(&mut set_lang)).collect();
        }
        xs
    }

    // ------------------------------------------------------------ positions

    fn record_cited(&mut self, group: i64, pos: i64, citation: &Citation<O>, item: &CitationItem<O>) {
        let note = citation.note_number;
        if let Some(n) = note {
            self.positions.notes.entry(n).or_default().insert(item.id.clone());
        }
        if self.style.options.is_note_style && !self.positions.last_cited.contains_key(&item.id) {
            if let Some(e) = self.refs.get_mut(&item.id) {
                Rc::make_mut(&mut e.reference)
                    .insert("first-reference-note-number", Val::Num(note.unwrap_or(group)));
            }
        }
        if item.type_ != CitationItemType::AuthorOnly {
            let alone = match &citation.items[..] {
                [_] => true,
                [x, y] => {
                    x.id == y.id
                        && x.type_ == CitationItemType::AuthorOnly
                        && y.type_ == CitationItemType::SuppressAuthor
                }
                _ => false,
            };
            let last = LastCited {
                group,
                note,
                pos,
                alone,
                label: item.label.clone(),
                locator: item.locator.clone(),
            };
            self.positions.last_cited.insert(item.id.clone(), last);
        }
    }

    fn position(&self, group: i64, note: Option<i64>, item: &CitationItem<O>, pos: i64) -> Vec<Position> {
        let Some(prev) = self.positions.last_cited.get(&item.id) else { return vec![Position::First] };
        let prev_note = prev.note.unwrap_or(prev.group);
        let alone = prev.alone && self.positions.notes.get(&prev_note).is_none_or(|s| s.len() <= 1);
        let mut out = Vec::new();
        if self.style.options.is_note_style
            && note.unwrap_or(group) - prev_note < self.style.options.near_note_distance.unwrap_or(5)
        {
            out.push(Position::NearNote);
        }
        let near = note.zip(prev.note).is_none_or(|(a, b)| a - b <= 1);
        let ibid = (group == prev.group && pos == prev.pos + 1)
            || (group == prev.group + 1 && near && pos == 1 && alone);
        if ibid {
            match (&prev.locator, &item.locator) {
                (None, None) => out.push(Position::Ibid),
                (Some(_), None) => {}
                (Some(a), Some(b)) if a == b && item.label == prev.label => out.push(Position::Ibid),
                _ => out.extend([Position::IbidWithLocator, Position::Ibid]),
            }
        }
        out.push(Position::Subsequent);
        out
    }

    // ------------------------------------------------------------ elements

    fn elements(&mut self, es: &[Element]) -> Vec<Out<O>> {
        let mut out = Vec::new();
        for e in es {
            self.element(e, &mut out);
        }
        out
    }

    fn element(&mut self, e: &Element, out: &mut Vec<Out<O>>) {
        let f = &e.formatting;
        out.push(match &e.kind {
            ElementKind::Text(TextType::Macro(name)) => {
                let style = self.style;
                match style.macros.get(name) {
                    Some(es) if self.macro_depth < MAX_MACRO_DEPTH => {
                        self.macro_depth += 1;
                        let x = self.group(true, f, es);
                        self.macro_depth -= 1;
                        x
                    }
                    Some(_) => {
                        self.warn(format!("recursive macro {name}"));
                        return;
                    }
                    None => {
                        self.warn(format!("undefined macro {name}"));
                        return;
                    }
                }
            }
            ElementKind::Text(t) => {
                let x = self.text(t);
                self.with_formatting(f, x)
            }
            ElementKind::Number { var, form } => {
                let x = self.number(var, *form);
                self.with_formatting(f, x)
            }
            ElementKind::Group(es) => self.group(false, f, es),
            ElementKind::Choose(parts) => {
                for (m, conds, es) in parts {
                    let ok = match m {
                        Match::All => conds.iter().all(|c| self.test(c)),
                        Match::Any => conds.iter().any(|c| self.test(c)),
                        Match::None => !conds.iter().any(|c| self.test(c)),
                    };
                    if ok {
                        for e in es {
                            self.element(e, out);
                        }
                        break;
                    }
                }
                return;
            }
            ElementKind::Label { var, form, pluralize } => self.label(var, *form, *pluralize, f),
            ElementKind::Date { var, type_, show, parts } => self.date(var, *type_, *show, parts, f),
            ElementKind::Names { vars, format, substitute } => self.names(vars, format, substitute, f),
        });
    }

    /// A group is dropped when it refers to variables and all of them are empty.
    fn group(&mut self, is_macro: bool, f: &Formatting, es: &[Element]) -> Out<O> {
        let before = self.var_count;
        let xs = self.elements(es);
        let after = self.var_count;
        if after.0 != before.0 && after.1 == before.1 {
            return Out::Null;
        }
        if is_macro {
            // A macro counts as a non-empty variable for the group that contains it.
            self.count_vars(1, 1);
        }
        Out::formatted(f.clone(), xs)
    }

    fn with_formatting(&self, f: &Formatting, x: Out<O>) -> Out<O> {
        if f.is_default() {
            return x;
        }
        let mut f = f.clone();
        // Title case only applies to English.
        let lang = self.cur.lang.as_deref().or(self.locale.language.as_ref());
        if f.text_case == Some(TextCase::TitleCase) && lang.is_none_or(|l| l.language != "en") {
            f.text_case = None;
        }
        Out::formatted(f, vec![x])
    }

    fn test(&self, c: &Condition) -> bool {
        match c {
            Condition::HasVariable(v) if v.is("locator") => self.ctx.locator.is_some(),
            Condition::HasVariable(v) => self.lookup(v.key()).is_some_and(|v| v.is_nonempty()),
            Condition::HasType(ts) => {
                let t = &self.cur.entry.reference.type_;
                !t.is_empty() && ts.contains(t)
            }
            Condition::IsUncertainDate(v) => matches!(self.lookup(v.key()), Some(Val::Date(d)) if d.circa),
            Condition::IsNumeric(v) if v.is("locator") => {
                self.ctx.locator.as_deref().is_some_and(text::is_numeric)
            }
            Condition::IsNumeric(v) => match self.lookup(v.key()) {
                Some(Val::Num(_)) => true,
                Some(Val::Text(t)) => text::is_numeric(&t),
                Some(Val::Fancy(x)) => text::is_numeric(&x.to_text()),
                _ => false,
            },
            Condition::HasLocatorType(t) => match self.ctx.label.as_deref() {
                Some("sub verbo") => t.is("sub-verbo"),
                Some(l) => fold_case(l) == t.key(),
                None => t.is("page") && self.ctx.locator.is_some(),
            },
            Condition::HasPosition(p) => self.ctx.position.contains(p),
            Condition::WouldDisambiguate => self.cur.entry.disamb.as_ref().is_some_and(|d| d.condition),
        }
    }

    // ------------------------------------------------------------ variables and terms

    fn warn(&mut self, msg: String) {
        self.warnings.insert(msg);
    }

    fn count_vars(&mut self, total: i64, nonempty: i64) {
        self.var_count.0 += total;
        self.var_count.1 += nonempty;
    }

    fn lookup(&self, key: &str) -> Option<Val<O>> {
        if self.cur.substituted.iter().any(|v| v.is(key)) {
            return Some(Val::Substituted);
        }
        lookup(&self.cur.entry.reference, key)
    }

    /// Value of a variable, counting the access for the enclosing group.
    fn ask(&mut self, key: &str) -> Option<Val<O>> {
        if key == "page-first" {
            let first = |t: &str| t.split(text::is_range_punct).next().unwrap_or("").to_string();
            return match self.ask("page")? {
                Val::Text(t) => Some(Val::Text(first(&t))),
                Val::Fancy(x) => Some(Val::Text(first(&x.to_text()))),
                Val::Num(n) => Some(Val::Num(n)),
                _ => None,
            };
        }
        let v = self.lookup(key).filter(|v| v.is_nonempty() && *v != Val::Substituted);
        self.count_vars(1, i64::from(v.is_some()));
        v
    }

    /// Keeps variables used inside `cs:substitute` from being rendered again.
    fn suppress_substituted(&mut self, v: &Variable) {
        if self.ctx.in_substitute {
            self.cur.substituted.push(v.clone());
        }
    }

    fn terms(&self, t: &Term) -> impl Iterator<Item = &(Rc<Term>, Str)> {
        let t = if &*t.name == "sub verbo" { Term { name: "sub-verbo".into(), ..t.clone() } } else { t.clone() };
        self.locale.terms.get(&t.name).into_iter().flatten().filter(move |(u, _)| t.matches(u))
    }

    fn term_text(&self, t: &Term) -> Option<Str> {
        self.terms(t).next().map(|(_, s)| s.clone())
    }

    /// Output for a term, falling back to longer forms.
    fn term(&self, t: &Term) -> Out<O> {
        let mut t = t.clone();
        loop {
            if let Some(s) = self.term_text(&t) {
                return if s.is_empty() { Out::Null } else { Out::Literal(self.markup(&s)) };
            }
            t.form = match t.form {
                TermForm::VerbShort => TermForm::Verb,
                TermForm::Symbol => TermForm::Short,
                TermForm::Verb | TermForm::Short => TermForm::Long,
                TermForm::Long => return Out::Null,
            };
        }
    }

    fn markup(&self, s: &str) -> O {
        parse_csl_json(&self.quotes, self.locale.language.as_ref(), s)
    }

    /// The year suffix, once per reference, unless the style renders it as a variable.
    fn year_suffix(&mut self) -> Option<Out<O>> {
        let n = self.cur.entry.disamb.as_ref()?.year_suffix?;
        if self.style.options.uses_year_suffix_variable || self.used_year_suffix {
            return None;
        }
        self.used_year_suffix = true;
        Some(Out::tagged(Tag::YearSuffix(n), Out::text(&show_year_suffix(n))))
    }
}

/// Value of a variable, computing the ones that are not stored.
fn lookup<O: CiteprocOutput>(r: &Reference<O>, key: &str) -> Option<Val<O>> {
    let text = |t: &str| (!t.is_empty()).then(|| Val::Text(t.to_string()));
    match key {
        "id" => text(&r.id),
        "type" => text(&r.type_),
        "page-first" => r.get(key).cloned().or_else(|| match r.get("pages")? {
            Val::Num(n) => Some(Val::Num(*n)),
            v => {
                let t = v.to_text()?;
                let digits = t.find(|c: char| !c.is_ascii_digit()).map_or(&t[..], |i| &t[..i]);
                read_int(digits).map(Val::Num)
            }
        }),
        _ => r.get(key).cloned(),
    }
}

/// 1 is a, 26 is z, 27 is aa.
fn show_year_suffix(mut n: i64) -> String {
    let mut s = Vec::new();
    while n > 0 {
        s.push(char::from(b'a' + ((n - 1) % 26) as u8));
        n = (n - 1) / 26;
    }
    s.iter().rev().collect()
}

/// Short label made of names and year, e.g. `Doe99`.
fn citation_label<O>(r: &Reference<O>) -> String {
    let names = r
        .get("author")
        .or_else(|| r.vars.iter().find(|(k, _)| variable_type(k) == VariableType::Name).map(|(_, v)| v));
    let mut out = match names {
        Some(Val::Names(ns)) => {
            let n = match ns.len() {
                1 => 4,
                n if n >= 4 => 1,
                _ => 2,
            };
            ns.iter().take(4).flat_map(|x| x.family.as_deref().unwrap_or("").chars().take(n)).collect()
        }
        Some(_) => String::new(),
        None => "Xyz".into(),
    };
    if let Some(Val::Date(d)) = r.get("issued") {
        if let Some(y) = d.parts.first().and_then(|p| p.first()) {
            out.push_str(&format!("{:02}", y.rem_euclid(100)));
        }
    }
    out
}

/// Moves the layout suffix into a trailing element with a display attribute.
fn move_suffix_inside_display<O: CiteprocOutput>(xs: &mut [Out<O>], suffix: &str) -> bool {
    let (f, ys) = match xs.last_mut() {
        Some(Out::Tagged(Tag::Item(..), x)) => match &mut **x {
            Out::Formatted(_, ys) => return move_suffix_inside_display(ys, suffix),
            _ => return false,
        },
        Some(Out::Formatted(f, ys)) => (f, ys),
        _ => return false,
    };
    if f.display.is_some() {
        f.suffix = Some(format!("{}{suffix}", f.suffix.as_deref().unwrap_or("")).into());
        return true;
    }
    move_suffix_inside_display(ys, suffix)
}

fn second_field_align<O: CiteprocOutput>(mut xs: Vec<Out<O>>) -> Vec<Out<O>> {
    if xs.is_empty() {
        return xs;
    }
    if let [Out::Linked(url, ys)] = &mut xs[..] {
        if !ys.is_empty() {
            let first = ys.remove(0);
            let rest = Out::Linked(std::mem::take(url), std::mem::take(ys));
            xs = vec![first, rest];
        }
    }
    let rest = xs.split_off(1);
    let display = |d| Formatting { display: Some(d), ..Default::default() };
    vec![Out::formatted(display(Display::LeftMargin), xs), Out::formatted(display(Display::RightInline), rest)]
}

fn capitalize_initial_term<O: CiteprocOutput>(xs: &mut [Out<O>]) {
    fn go<O: CiteprocOutput>(x: &mut Out<O>) {
        match x {
            Out::Tagged(Tag::Term(_), y) => {
                let f = Formatting { text_case: Some(TextCase::CapitalizeFirst), ..Default::default() };
                let old = std::mem::replace(&mut **y, Out::Null);
                **y = Out::formatted(f, vec![old]);
            }
            Out::Tagged(_, y) => go(y),
            Out::Formatted(_, ys) => capitalize_initial_term(ys),
            _ => {}
        }
    }
    if let Some(x) = xs.first_mut() {
        go(x);
    }
}

/// Removes the names from cites that suppress the author.
fn suppress_authors<O: CiteprocOutput>(x: Out<O>) -> Out<O> {
    x.transform(&mut |x| match x {
        Out::Tagged(t @ Tag::Item(CitationItemType::SuppressAuthor, _), y) => {
            let author = y.authors();
            Out::tagged(t, y.transform(&mut |z| if z == author { Out::Null } else { z }))
        }
        x => x,
    })
}

/// Separates an author-only item at the start of a citation from the rest,
/// which goes to a note in note styles.
fn split_author_only<O: CiteprocOutput>(is_note: bool, x: Out<O>) -> Out<O> {
    fn is_author_only<O>(x: &Out<O>) -> bool {
        matches!(x, Out::Tagged(Tag::Item(CitationItemType::AuthorOnly, _), _))
    }
    let wrap = |author: Out<O>, rest: Option<Out<O>>, keep_group: bool| {
        let mut parts = vec![author];
        if let Some(r) = rest {
            if is_note {
                parts.push(Out::InNote(Box::new(r)));
            } else {
                parts.push(Out::text(" "));
                parts.push(r);
            }
        }
        if keep_group && !is_note {
            Out::Formatted(Formatting::default(), parts)
        } else {
            Out::grouped(parts)
        }
    };
    match x {
        Out::Formatted(f, mut xs) if xs.first().is_some_and(is_author_only) => {
            let author = xs.remove(0);
            let rest = (!xs.is_empty()).then(|| Out::formatted(f, xs));
            wrap(author, rest, false)
        }
        Out::Formatted(f, mut ys)
            if matches!(ys.first(), Some(Out::Formatted(_, xs)) if xs.first().is_some_and(is_author_only)) =>
        {
            let Out::Formatted(f2, mut xs) = ys.remove(0) else { unreachable!("checked by the guard") };
            let author = xs.remove(0);
            let rest = (!xs.is_empty() || !ys.is_empty()).then(|| {
                ys.insert(0, Out::formatted(f2, xs));
                Out::formatted(f, ys)
            });
            wrap(author, rest, true)
        }
        x if is_note => Out::InNote(Box::new(x)),
        x => x,
    }
}
