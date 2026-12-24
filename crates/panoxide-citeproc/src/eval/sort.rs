// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (sorting).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Sorting of the bibliography and of items within citations.

use super::*;
use crate::collate::SortKey;
use crate::out::Renderer;
use std::cmp::Ordering;

/// Value of one `cs:key`; `None` sorts after everything else in both directions.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct KeyValue {
    descending: bool,
    words: Option<Vec<SortKey>>,
}

pub(super) type Keys = HashMap<Str, Vec<KeyValue>>;

pub(super) fn compare_keys(a: &[KeyValue], b: &[KeyValue]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let o = match (&x.words, &y.words) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(s), Some(t)) if x.descending => t.cmp(s),
            (Some(s), Some(t)) => s.cmp(t),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

pub(super) fn keys_of<'k>(keys: &'k Keys, id: &Str) -> &'k [KeyValue] {
    keys.get(id).map_or(&[], |v| v)
}

impl<O: CiteprocOutput> Eval<'_, O> {
    /// Sorted ids and their keys. Renumbers the references accordingly.
    pub(super) fn sort_bibliography(&mut self, ids: &[Str], cite_order: Vec<Str>) -> (Vec<Str>, Keys) {
        let Some(layout) = &self.style.bibliography else { return Default::default() };
        let keys: Keys = ids.iter().map(|id| (id.clone(), self.sort_keys(layout, id))).collect();
        let sorted = if layout.sort_keys.is_empty() {
            cite_order
        } else {
            let mut v = ids.to_vec();
            v.sort_by(|a, b| compare_keys(keys_of(&keys, a), keys_of(&keys, b)));
            v
        };
        let reverse = match layout.sort_keys.first() {
            Some(SortKeySpec::Variable(true, v)) => v.is("citation-number"),
            Some(k @ SortKeySpec::Macro(..)) => k.descending(),
            _ => false,
        };
        if reverse {
            let mut r = sorted.clone();
            r.reverse();
            self.assign_citation_numbers(&r);
        } else {
            self.assign_citation_numbers(&sorted);
        }
        (sorted, keys)
    }

    /// Items with a prefix or suffix stay in place; runs of the others are sorted.
    pub(super) fn sort_citation_items(&mut self, citations: &[Citation<O>]) -> Vec<Citation<O>> {
        let layout = &self.style.citation;
        let ids: BTreeSet<&Str> = citations.iter().flat_map(|c| &c.items).map(|i| &i.id).collect();
        let keys: Keys = ids.into_iter().map(|id| (id.clone(), self.sort_keys(layout, id))).collect();
        let mut out = citations.to_vec();
        for c in &mut out {
            let plain = |i: &CitationItem<O>| i.prefix.is_none() && i.suffix.is_none();
            for run in c.items.chunk_by_mut(|a, b| plain(a) && plain(b)) {
                run.sort_by(|a, b| compare_keys(keys_of(&keys, &a.id), keys_of(&keys, &b.id)));
            }
        }
        out
    }

    fn sort_keys(&mut self, layout: &Layout, id: &Str) -> Vec<KeyValue> {
        let saved = self.ctx.clone();
        self.ctx.in_sort_key = true;
        self.ctx.name_format = Rc::new(layout.name_format.clone());
        let keys = layout
            .sort_keys
            .iter()
            .map(|k| {
                let words = match k {
                    SortKeySpec::Macro(_, nf, name) => self.macro_key(nf, name, id),
                    SortKeySpec::Variable(_, v) => self.variable_key(v, id),
                };
                KeyValue { descending: k.descending(), words }
            })
            .collect();
        self.ctx = saved;
        keys
    }

    fn macro_key(&mut self, nf: &NameFormat, name: &str, id: &Str) -> Option<Vec<SortKey>> {
        let style = self.style;
        let es = style.macros.get(name);
        if es.is_none() {
            self.warn(format!("undefined macro {name}"));
        }
        let entry = self.refs.get(id)?.clone();
        self.set_current(entry);
        let saved = self.ctx.clone();
        self.ctx.name_format = Rc::new(nf.or(&self.ctx.name_format));
        let xs = es.map_or_else(Vec::new, |es| self.elements(es));
        self.ctx = saved;
        let text = Renderer::new(CiteprocOptions::default(), self.locale).render(&Out::grouped(xs)).to_text();
        Some(self.normalize(&text))
    }

    fn variable_key(&mut self, v: &Variable, id: &Str) -> Option<Vec<SortKey>> {
        let r = self.refs.get(id)?.reference.clone();
        Some(match lookup(&r, v.key())? {
            Val::Text(t) => self.normalize(&t),
            Val::Fancy(x) => self.normalize(&x.to_text()),
            Val::Num(n) => vec![self.collator.sort_key(&format!("{n:09}"))],
            Val::Names(ns) => {
                let names: Vec<String> = ns.iter().map(|n| self.name_key(n)).collect();
                self.normalize(&names.join(","))
            }
            Val::Date(d) => vec![self.collator.sort_key(&to_lower(None, &date_key(&d)))],
            Val::Substituted => return None,
        })
    }

    fn name_key(&self, n: &Name) -> String {
        let cat = |a: &Option<String>, b: &Option<String>| {
            format!("{}{}", a.as_deref().unwrap_or(""), b.as_deref().unwrap_or(""))
        };
        let text = |a: &Option<String>| a.clone().unwrap_or_default();
        if let Some(l) = &n.literal {
            return l.clone();
        }
        if !is_byzantine_name(n) {
            return [text(&n.family), text(&n.given)].join(" ");
        }
        let (family, particle) = match self.style.options.demote_non_dropping_particle {
            DemoteNonDroppingParticle::Never => {
                (cat(&n.non_dropping_particle, &n.family), text(&n.dropping_particle))
            }
            _ => (text(&n.family), cat(&n.dropping_particle, &n.non_dropping_particle)),
        };
        [family, particle, text(&n.given), text(&n.suffix)].join(" ")
    }

    /// Case-folded words, which are compared one by one.
    fn normalize(&self, t: &str) -> Vec<SortKey> {
        fold_case(t)
            .split(|c| is_space(c) || matches!(c, '\'' | '’' | ',' | 'ʾ' | 'ʿ'))
            .filter(|w| !w.is_empty())
            .map(|w| self.collator.sort_key(w))
            .collect()
    }
}

/// Text that sorts by date, years before the common era first.
fn date_key(d: &Date) -> String {
    d.parts
        .iter()
        .map(|p| {
            let Some(&y) = p.first() else { return String::new() };
            let year = if y < 0 { format!("N{:09}", 999_999_999 + y) } else { format!("P{y:09}") };
            format!("{year}{:02}{:02}", p.get(1).unwrap_or(&0), p.get(2).unwrap_or(&0))
        })
        .collect()
}
