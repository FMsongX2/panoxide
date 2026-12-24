// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (disambiguation).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Making cites of different works distinguishable.

use super::names::initialize;
use super::sort::{compare_keys, keys_of, Keys};
use super::*;

/// What one cite looks like, for finding ambiguous ones.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DisambData {
    item: Str,
    names: Vec<Name>,
    dates: Vec<Date>,
    rendered: String,
}

/// A rendered citation and what is needed to render it again on its own.
struct Rendered<O> {
    /// Part of the position state from just before the citation that affects it.
    positions: PositionState,
    out: Out<O>,
    data: Vec<DisambData>,
}

type DisambStates = HashMap<Str, Option<Rc<Disambiguation>>>;

impl<O: CiteprocOutput> Eval<'_, O> {
    /// Renders the citations so that different works are cited differently.
    pub(super) fn disambiguate_citations(&mut self, bib_keys: &Keys, citations: Vec<Citation<O>>) -> Vec<Out<O>> {
        let opts = &self.style.options;
        let (add_names, given_rule, add_suffix) =
            (opts.disambiguate_add_names, opts.disambiguate_add_given_names, opts.disambiguate_add_year_suffix);
        // Cites are compared without affixes and locators. Every reference is cited once more,
        // so that works in the bibliography that are not cited are taken into account.
        let clean = citations
            .iter()
            .map(|c| {
                let mut c = c.clone();
                if let [a, b, ..] = &mut c.items[..] {
                    if a.type_ == CitationItemType::AuthorOnly && b.type_ == CitationItemType::SuppressAuthor {
                        b.type_ = CitationItemType::NormalCite;
                        c.items.remove(0);
                    }
                }
                for i in &mut c.items {
                    (i.label, i.locator, i.prefix, i.suffix) = (None, None, None, None);
                }
                c
            })
            .chain(self.refs.keys().map(|id| Citation::new(vec![CitationItem::new(id)])))
            .collect::<Vec<_>>();
        let mut cites = self.render_all(&clean);
        if let Some(rule) = given_rule.filter(|r| *r != GivenNameRule::ByCite) {
            self.disambiguate_all_names(rule, &cites);
            cites = self.render_all(&clean);
        }

        let mut states = self.disamb_states();
        let mut ambiguous = group_ambiguities(&cites);
        if !ambiguous.is_empty() {
            if add_names {
                for group in &ambiguous {
                    self.try_add_names(given_rule, group);
                }
                ambiguous = self.refresh(&clean, &mut cites, &mut states);
            }
            if given_rule == Some(GivenNameRule::ByCite) && !ambiguous.is_empty() {
                for group in &ambiguous {
                    self.try_add_given_names(group);
                }
                ambiguous = self.refresh(&clean, &mut cites, &mut states);
            }
            if add_suffix && !ambiguous.is_empty() {
                self.add_year_suffixes(bib_keys, &ambiguous);
                ambiguous = self.refresh(&clean, &mut cites, &mut states);
            }
            for d in ambiguous.iter().flatten() {
                self.disamb_mut(&d.item, |d| d.condition = true);
            }
        }
        drop(cites);
        self.positions = PositionState::default();
        let layout = &self.style.citation;
        citations.iter().enumerate().map(|(n, c)| self.eval_layout(layout, n as i64 + 1, c)).collect()
    }

    fn render_all(&mut self, citations: &[Citation<O>]) -> Vec<Rendered<O>> {
        self.positions = PositionState::default();
        citations
            .iter()
            .enumerate()
            .map(|(n, c)| {
                let positions = self.relevant_positions(n as i64 + 1, c);
                self.render_one(n, c, positions)
            })
            .collect()
    }

    fn render_one(&mut self, n: usize, c: &Citation<O>, positions: PositionState) -> Rendered<O> {
        let out = self.eval_layout(&self.style.citation, n as i64 + 1, c);
        let data = disamb_data(&out);
        Rendered { positions, out, data }
    }

    fn relevant_positions(&self, group: i64, c: &Citation<O>) -> PositionState {
        let mut p = PositionState::default();
        let mut notes: Vec<i64> = vec![c.note_number.unwrap_or(group)];
        for i in &c.items {
            if let Some(l) = self.positions.last_cited.get(&i.id) {
                notes.push(l.note.unwrap_or(l.group));
                p.last_cited.insert(i.id.clone(), l.clone());
            }
        }
        for n in notes {
            if let Some(s) = self.positions.notes.get(&n) {
                p.notes.entry(n).or_insert_with(|| s.clone());
            }
        }
        p
    }

    fn disamb_states(&self) -> DisambStates {
        self.refs.iter().map(|(k, e)| (k.clone(), e.disamb.clone())).collect()
    }

    /// Renders again the citations of references whose disambiguation data changed.
    fn refresh(
        &mut self,
        citations: &[Citation<O>],
        cites: &mut [Rendered<O>],
        states: &mut DisambStates,
    ) -> Vec<Vec<DisambData>> {
        let new = self.disamb_states();
        for (n, c) in citations.iter().enumerate() {
            if c.items.iter().any(|i| new.get(&i.id) != states.get(&i.id)) {
                self.positions = cites[n].positions.clone();
                let positions = std::mem::take(&mut cites[n].positions);
                cites[n] = self.render_one(n, c, positions);
            }
        }
        *states = new;
        group_ambiguities(cites)
    }

    fn disamb_mut(&mut self, id: &Str, f: impl FnOnce(&mut Disambiguation)) {
        if let Some(e) = self.refs.get_mut(id) {
            f(Rc::make_mut(e.disamb.get_or_insert_with(Rc::default)));
        }
    }

    /// Adds given names or initials wherever names are ambiguous, not only where cites are.
    fn disambiguate_all_names(&mut self, rule: GivenNameRule, cites: &[Rendered<O>]) {
        let primary = matches!(rule, GivenNameRule::PrimaryName | GivenNameRule::PrimaryNameWithInitials);
        let mut seen = HashSet::new();
        // Names by family name with particle; "dos Santos" and "Santos" are not ambiguous.
        let mut families: HashMap<(Option<String>, String), Vec<Name>> = HashMap::new();
        for c in cites {
            for ns in c.out.collect(|x| match x {
                Out::Tagged(Tag::Names(_, _, ns), _) => Some(ns.clone()),
                _ => None,
            }) {
                for n in ns.iter().take(if primary { 1 } else { usize::MAX }) {
                    if let Some(f) = &n.family {
                        if seen.insert(n.clone()) {
                            families
                                .entry((n.non_dropping_particle.clone(), f.clone()))
                                .or_default()
                                .push(n.clone());
                        }
                    }
                }
            }
        }
        let lang = self.locale.language.as_ref();
        let mut hints = HashMap::new();
        for group in families.into_values().filter(|g| g.len() > 1) {
            for n in &group {
                let same_initials = group.iter().any(|m| m != n && initials_match(lang, n, m));
                let hint = match (rule, same_initials) {
                    (GivenNameRule::AllNamesWithInitials | GivenNameRule::PrimaryNameWithInitials, true) => continue,
                    (GivenNameRule::PrimaryName, true) => NameHint::GivenNameIfPrimary,
                    (_, true) => NameHint::GivenName,
                    (GivenNameRule::PrimaryName | GivenNameRule::PrimaryNameWithInitials, false) => {
                        NameHint::InitialsIfPrimary
                    }
                    (_, false) => NameHint::Initials,
                };
                hints.insert(n.clone(), hint);
            }
        }
        let hints = Rc::new(hints);
        for e in self.refs.values_mut() {
            Rc::make_mut(e.disamb.get_or_insert_with(Rc::default)).name_hints = hints.clone();
        }
    }

    fn try_add_names(&mut self, rule: Option<GivenNameRule>, group: &[DisambData]) {
        if rule == Some(GivenNameRule::ByCite) {
            // Counting names assumes that given names are added where needed.
            self.try_add_given_names(group);
        }
        let mut rest: Vec<&DisambData> = group.iter().collect();
        let mut n = 1;
        while n <= rest.iter().map(|d| d.names.len()).max().unwrap_or(0) {
            let shown: Vec<Vec<Name>> = rest.iter().map(|d| self.comparable_names(rule, n, d)).collect();
            let unique: Vec<bool> = (0..rest.len())
                .map(|i| (0..rest.len()).all(|j| rest[i] == rest[j] || shown[i] != shown[j]))
                .collect();
            if unique.contains(&true) {
                for d in &rest {
                    self.disamb_mut(&d.item, |x| x.et_al_names = Some(n as i64));
                }
                let mut it = unique.iter();
                rest.retain(|_| !it.next().expect("one flag per entry"));
            }
            n += 1;
        }
    }

    /// The first names reduced to what the style can show of them.
    fn comparable_names(&self, rule: Option<GivenNameRule>, n: usize, d: &DisambData) -> Vec<Name> {
        let lang = self.locale.language.as_ref();
        let names = d.names.iter().take(n).enumerate();
        names
            .map(|(i, name)| {
                let mut name = name.clone();
                let initials = |g: Option<String>| g.map(|g| initialize(lang, true, false, "", &g));
                match rule {
                    Some(GivenNameRule::AllNames | GivenNameRule::ByCite) => {}
                    Some(GivenNameRule::AllNamesWithInitials) => name.given = initials(name.given),
                    Some(GivenNameRule::PrimaryName) if i == 0 => {}
                    Some(GivenNameRule::PrimaryNameWithInitials) if i == 0 => name.given = initials(name.given),
                    _ => name.given = None,
                }
                name
            })
            .collect()
    }

    fn try_add_given_names(&mut self, group: &[DisambData]) {
        let positions = group.iter().map(|d| d.names.len()).max().unwrap_or(0);
        let mut unhinted: HashSet<&Str> = group.iter().map(|d| &d.item).collect();
        for i in 0..positions {
            // Later names are left alone when there is a hint for a name of every work.
            if unhinted.is_empty() {
                break;
            }
            let column: Vec<(&Str, &Name)> = {
                // Entries with fewer names do not leave a gap.
                let mut names = Vec::new();
                for d in group {
                    names.extend(d.names.get(i));
                }
                group.iter().map(|d| &d.item).zip(names).collect()
            };
            for &(item, name) in &column {
                let lang = self.locale.language.as_ref();
                let mut same_family = column.iter().map(|(_, n)| *n).filter(|n| {
                    *n != name
                        && n.family == name.family
                        && n.non_dropping_particle == name.non_dropping_particle
                });
                let Some(first) = same_family.next() else { continue };
                let same_initials =
                    initials_match(lang, name, first) || same_family.any(|n| initials_match(lang, name, n));
                let hint = if same_initials { NameHint::GivenName } else { NameHint::Initials };
                unhinted.remove(item);
                self.disamb_mut(item, |d| {
                    Rc::make_mut(&mut d.name_hints).insert(name.clone(), hint);
                });
            }
        }
    }

    fn add_year_suffixes(&mut self, bib_keys: &Keys, groups: &[Vec<DisambData>]) {
        let mut sorted: BTreeSet<Vec<&DisambData>> = BTreeSet::new();
        for g in groups {
            let mut g: Vec<&DisambData> = g.iter().collect();
            g.sort_by(|a, b| compare_keys(keys_of(bib_keys, &a.item), keys_of(bib_keys, &b.item)));
            sorted.insert(g);
        }
        for g in sorted {
            for (n, d) in g.into_iter().enumerate() {
                self.disamb_mut(&d.item, |x| x.year_suffix = Some(n as i64 + 1));
            }
        }
    }
}

fn initials_match(lang: Option<&Lang>, a: &Name, b: &Name) -> bool {
    match (&a.given, &b.given) {
        (Some(x), Some(y)) => initialize(lang, true, false, "", x) == initialize(lang, true, false, "", y),
        _ => false,
    }
}

/// Cites that look the same but refer to different works.
fn group_ambiguities<O>(cites: &[Rendered<O>]) -> Vec<Vec<DisambData>> {
    let mut data: Vec<&DisambData> = cites.iter().flat_map(|c| &c.data).collect();
    data.sort_by(|a, b| a.rendered.cmp(&b.rendered));
    data.chunk_by(|a, b| a.rendered == b.rendered)
        .filter(|g| g.len() > 1 && !g[0].rendered.is_empty())
        .filter_map(|g| {
            let mut seen = HashSet::new();
            let unique: Vec<DisambData> = g.iter().filter(|d| seen.insert(&d.item)).map(|d| (*d).clone()).collect();
            (unique.len() > 1).then_some(unique)
        })
        .collect()
}

fn disamb_data<O: CiteprocOutput>(x: &Out<O>) -> Vec<DisambData> {
    x.collect(|y| match y {
        Out::Tagged(Tag::Item(CitationItemType::NormalCite, id), z) => Some((id, z)),
        _ => None,
    })
    .into_iter()
    .filter(|(_, z)| {
        // Two "ibid." are not ambiguous.
        z.find(|t| matches!(t, Out::Tagged(Tag::Term(t), _) if &*t.name == "ibid").then_some(())).is_none()
    })
    .map(|(id, z)| {
        let mut names = Vec::new();
        let mut dates = Vec::new();
        z.visit(&mut |t| {
            match t {
                Out::Tagged(Tag::Names(_, _, ns), _) => names.extend(ns.iter().cloned()),
                Out::Tagged(Tag::Date(d), _) => dates.push((**d).clone()),
                _ => {}
            }
            true
        });
        DisambData { item: id.clone(), names, dates, rendered: z.to_text() }
    })
    .collect()
}
