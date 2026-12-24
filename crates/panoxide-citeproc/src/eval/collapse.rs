// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (grouping and collapsing).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Grouping and collapsing of the items of rendered citations.

use super::*;

const EN_DASH: &str = "\u{2013}";

struct Item<O> {
    out: Out<O>,
    prefixed: bool,
    suffixed: bool,
    /// Names, or else the date, that decide which items belong together.
    key: Option<Out<O>>,
}

fn delimited<O>(d: Option<Str>, xs: Vec<Out<O>>) -> Out<O> {
    Out::Formatted(Formatting { delimiter: d, ..Default::default() }, xs)
}

pub(super) fn group_and_collapse<O: CiteprocOutput>(style: &Style, x: Out<O>) -> Out<O> {
    let layout = &style.citation;
    let group_delim: Str = match &style.options.cite_group_delimiter {
        Some(d) => d.clone(),
        None if layout.collapse.is_some() => ", ".into(),
        None => return x,
    };
    let Out::Formatted(f, xs) = x else { return x };
    let inner = Formatting { delimiter: None, ..f.clone() };
    let after = layout.after_collapse_delimiter.clone();
    match layout.collapse {
        None => {
            let groups = group_items(xs).into_iter().map(|g| delimited(Some(group_delim.clone()), g)).collect();
            Out::Formatted(f, groups)
        }
        Some(Collapsing::CitationNumber) => {
            let mut out = Vec::new();
            let runs = runs_by(xs, adjacent_numbers);
            let n = runs.len();
            for (i, mut run) in runs.into_iter().enumerate() {
                let delim = if run.len() >= 3 {
                    let last = run.pop();
                    run.truncate(1);
                    run.extend(last);
                    out.push(delimited(Some(EN_DASH.into()), run));
                    &after
                } else {
                    out.push(delimited(f.delimiter.clone(), run));
                    &f.delimiter
                };
                if i + 1 < n {
                    out.push(delim.as_deref().map_or(Out::Null, Out::text));
                }
            }
            Out::Formatted(inner, out)
        }
        Some(collapse) => {
            let groups = group_items(xs);
            let n = groups.len();
            let suffix_delim = &layout.year_suffix_delimiter;
            let out = groups
                .into_iter()
                .enumerate()
                .map(|(i, g)| collapse_group(collapse, &group_delim, suffix_delim, &after, &f.delimiter, g, i + 1 == n))
                .collect();
            Out::Formatted(inner, out)
        }
    }
}

/// Groups items with the same names. Items are never moved past a prefix or suffix.
fn group_items<O: CiteprocOutput>(xs: Vec<Out<O>>) -> Vec<Vec<Out<O>>> {
    let has = |x: &Out<O>, t: &Tag| x.find(|y| matches!(y, Out::Tagged(u, _) if u == t).then_some(())).is_some();
    let mut rest: Vec<Item<O>> = xs
        .into_iter()
        .map(|out| Item {
            prefixed: has(&out, &Tag::Prefix),
            suffixed: has(&out, &Tag::Suffix),
            key: grouping_key(&out),
            out,
        })
        .collect();
    let mut groups = Vec::new();
    while !rest.is_empty() {
        let first = rest.remove(0);
        let mut group = Vec::new();
        if !first.suffixed {
            let end = rest.iter().position(|i| i.prefixed || i.suffixed).unwrap_or(rest.len());
            let tail = rest.split_off(end);
            let (same, other): (Vec<_>, Vec<_>) = rest.into_iter().partition(|i| same_names(&first, i));
            group.extend(same.into_iter().map(|i| i.out));
            rest = other;
            rest.extend(tail);
        }
        group.insert(0, first.out);
        groups.push(group);
    }
    groups
}

fn grouping_key<O: CiteprocOutput>(x: &Out<O>) -> Option<Out<O>> {
    let items = x.collect(|y| match y {
        Out::Tagged(Tag::Item(t, _), _) if *t != CitationItemType::AuthorOnly => Some(y),
        _ => None,
    });
    let first = |f: &dyn Fn(&Tag) -> bool| {
        items.iter().find_map(|i| i.find(|y| matches!(y, Out::Tagged(t, _) if f(t)).then(|| y.clone())))
    };
    first(&|t| matches!(t, Tag::Names(..))).or_else(|| first(&|t| matches!(t, Tag::Date(_))))
}

fn same_names<O: CiteprocOutput>(a: &Item<O>, b: &Item<O>) -> bool {
    match (&a.key, &b.key) {
        (Some(Out::Tagged(Tag::Names(v1, _, n1), x1)), Some(Out::Tagged(Tag::Names(v2, _, n2), x2))) => {
            v1 == v2 && ((n1 == n2 && !n1.is_empty()) || x1 == x2)
        }
        (Some(Out::Tagged(Tag::Date(_), _)), Some(Out::Tagged(Tag::Date(_), _))) => true,
        _ => false,
    }
}

fn collapse_group<O: CiteprocOutput>(
    collapse: Collapsing,
    group_delim: &Str,
    suffix_delim: &Option<Str>,
    after: &Option<Str>,
    layout_delim: &Option<Str>,
    group: Vec<Out<O>>,
    is_last: bool,
) -> Out<O> {
    let mut nameless: Vec<Out<O>> = Vec::with_capacity(group.len());
    for (i, x) in group.iter().enumerate() {
        if i == 0 {
            nameless.push(x.clone());
            continue;
        }
        let y = x.clone().transform(&mut |x| match x {
            Out::Tagged(Tag::Names(..), _) => Out::Null,
            x => x,
        });
        // A cite without a date has nothing left to show.
        if !y.to_text().is_empty() {
            nameless.push(y);
        }
    }
    let ws = match collapse {
        Collapsing::YearSuffix => collapse_year_suffixes(false, suffix_delim, nameless.clone()),
        Collapsing::YearSuffixRanged => collapse_year_suffixes(true, suffix_delim, nameless.clone()),
        _ => nameless.clone(),
    };
    let unchanged = ws == group;
    let same_suffixes = ws == nameless;
    let year_only = collapse == Collapsing::Year;
    let after = after.clone().or_else(|| layout_delim.clone());
    let has_locator =
        ws.iter().any(|x| x.find(|y| matches!(y, Out::Tagged(Tag::Locator, _)).then_some(())).is_some());
    let between = if unchanged || (same_suffixes && !(year_only && has_locator)) {
        Some(group_delim.clone())
    } else {
        after.clone()
    };
    let suffix = if is_last {
        None
    } else if unchanged && !year_only {
        layout_delim.clone()
    } else {
        after
    };
    let n = ws.len();
    let with_suffix = |suffix| Formatting { suffix, ..Default::default() };
    let parts = ws
        .into_iter()
        .enumerate()
        .map(|(i, w)| if i + 1 < n { Out::Formatted(with_suffix(between.clone()), vec![w]) } else { w })
        .collect();
    Out::Formatted(with_suffix(suffix), parts)
}

/// Shows only the year suffix for further works of the same year.
fn collapse_year_suffixes<O: CiteprocOutput>(ranged: bool, delim: &Option<Str>, xs: Vec<Out<O>>) -> Vec<Out<O>> {
    let mut groups: Vec<Vec<Out<O>>> = Vec::new();
    for x in xs {
        match groups.last_mut() {
            Some(g) if years(&g[0]) == years(&x) => g.push(x.transform(&mut |x| match x {
                Out::Tagged(Tag::Date(d), y) => {
                    let suffix = y
                        .find(|z| matches!(z, Out::Tagged(Tag::YearSuffix(_), _)).then(|| z.clone()))
                        .unwrap_or(Out::Null);
                    Out::tagged(Tag::Date(d), suffix)
                }
                x => x,
            })),
            _ => groups.push(vec![x]),
        }
    }
    groups
        .into_iter()
        .map(|mut g| {
            if g.len() == 1 {
                return g.remove(0);
            }
            if ranged {
                g = runs_by(g, successive_suffixes)
                    .into_iter()
                    .map(|mut run| match run.len() {
                        1 => run.remove(0),
                        2 => delimited(delim.clone(), run),
                        n => {
                            let last = run.swap_remove(n - 1);
                            delimited(Some(EN_DASH.into()), vec![run.swap_remove(0), last])
                        }
                    })
                    .collect();
            }
            delimited(delim.clone(), g)
        })
        .collect()
}

fn years<O: CiteprocOutput>(x: &Out<O>) -> Vec<Vec<Option<i64>>> {
    x.collect(|y| match y {
        Out::Tagged(Tag::Date(d), _) if d.literal.is_none() => {
            Some(d.parts.iter().map(|p| p.first().copied()).collect())
        }
        _ => None,
    })
}

fn runs_by<O>(xs: Vec<Out<O>>, adjacent: impl Fn(&Out<O>, &Out<O>) -> bool) -> Vec<Vec<Out<O>>> {
    let mut runs: Vec<Vec<Out<O>>> = Vec::new();
    for x in xs {
        match runs.last_mut() {
            Some(r) if r.last().is_some_and(|l| adjacent(l, &x)) => r.push(x),
            _ => runs.push(vec![x]),
        }
    }
    runs
}

fn successive_suffixes<O: CiteprocOutput>(a: &Out<O>, b: &Out<O>) -> bool {
    let suffixes = |x: &Out<O>| {
        x.collect(|y| match y {
            Out::Tagged(Tag::YearSuffix(n), _) => Some(*n),
            _ => None,
        })
    };
    matches!((&suffixes(a)[..], &suffixes(b)[..]), ([c], [d]) if *d == c + 1)
}

fn adjacent_numbers<O>(a: &Out<O>, b: &Out<O>) -> bool {
    /// Citation number, and whether it has formatting of its own.
    fn number<O>(x: &Out<O>) -> Option<(i64, bool)> {
        let Out::Tagged(Tag::Item(..), x) = x else { return None };
        match &**x {
            Out::Tagged(Tag::CitationNumber(n), _) => Some((*n, false)),
            Out::Formatted(_, xs) => match &xs[..] {
                [Out::Tagged(Tag::CitationNumber(n), _)] => Some((*n, true)),
                _ => None,
            },
            _ => None,
        }
    }
    matches!((number(a), number(b)), (Some((m, f)), Some((n, g))) if f == g && n == m + 1)
}
