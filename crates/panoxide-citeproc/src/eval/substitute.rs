// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (subsequent author substitution).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Replacement of repeated authors in the bibliography.

use super::*;

pub(super) fn subsequent_author_substitutes<O: CiteprocOutput>(
    text: &str,
    rule: SubstituteRule,
    entries: Vec<Out<O>>,
) -> Vec<Out<O>> {
    let text: Out<O> = Out::text(text);
    let mut out = Vec::with_capacity(entries.len());
    let mut current: (Rc<Vec<Name>>, Out<O>) = (Rc::default(), Out::Null);
    for (i, e) in entries.into_iter().enumerate() {
        if i > 0 {
            if let Some(e) = replace(&e, rule, &text, &current.0, &current.1) {
                out.push(e);
                continue;
            }
        }
        // The first entry of the next group.
        current = match &e {
            Out::Formatted(_, xs) => xs.first().and_then(|x| {
                x.find(|y| match y {
                    Out::Tagged(Tag::Names(_, _, ns), r) => Some((ns.clone(), (**r).clone())),
                    _ => None,
                })
            }),
            _ => None,
        }
        .unwrap_or((Rc::default(), Out::Null));
        out.push(e);
    }
    out
}

fn replace<O: CiteprocOutput>(
    x: &Out<O>,
    rule: SubstituteRule,
    text: &Out<O>,
    names: &Rc<Vec<Name>>,
    raw: &Out<O>,
) -> Option<Out<O>> {
    match x {
        Out::Tagged(t @ Tag::Item(..), y) => Some(Out::tagged(t.clone(), replace(y, rule, text, names, raw)?)),
        Out::Formatted(f, ys) => {
            let first = replace(ys.first()?, rule, text, names, raw)?;
            Some(Out::Formatted(f.clone(), std::iter::once(first).chain(ys[1..].iter().cloned()).collect()))
        }
        Out::Tagged(Tag::Names(v, nf, ns), r) => {
            let replace_if = |f: &dyn Fn(&Name) -> bool| {
                x.clone().transform(&mut |y| match y {
                    Out::Tagged(Tag::Name(n), _) if f(&n) => Out::tagged(Tag::Name(n), text.clone()),
                    y => y,
                })
            };
            let common = ns.iter().zip(names.iter()).take_while(|(a, b)| a == b).count();
            match if names.is_empty() { SubstituteRule::CompleteAll } else { rule } {
                SubstituteRule::CompleteAll => same_rendered_names(raw, r).then(|| {
                    let y = if ns.is_empty() {
                        text.clone()
                    } else {
                        // Labels such as "ed." stay.
                        let removed = (**r).clone().transform(&mut |y| match y {
                            Out::Tagged(Tag::Name(_) | Tag::Term(_), _) => Out::Null,
                            y => y,
                        });
                        match removed {
                            Out::Formatted(f, mut xs) => {
                                xs.insert(0, text.clone());
                                Out::Formatted(f, xs)
                            }
                            _ => text.clone(),
                        }
                    };
                    Out::tagged(Tag::Names(v.clone(), nf.clone(), ns.clone()), y)
                }),
                SubstituteRule::CompleteEach => (ns == names).then(|| replace_if(&|n| names.contains(n))),
                SubstituteRule::PartialEach => (common > 0).then(|| replace_if(&|n| ns[..common].contains(n))),
                SubstituteRule::PartialFirst => (common > 0).then(|| replace_if(&|n| *n == ns[0])),
            }
        }
        _ => None,
    }
}

/// Compares names as they are shown, since different name lists can look the same.
fn same_rendered_names<O: CiteprocOutput>(a: &Out<O>, b: &Out<O>) -> bool {
    let names = |x: &Out<O>| {
        x.collect(|y| match y {
            Out::Tagged(Tag::Name(_), n) => Some(n.to_text()),
            _ => None,
        })
    };
    let (x, y) = (names(a), names(b));
    if x.is_empty() && y.is_empty() {
        a.to_text() == b.to_text()
    } else {
        x == y
    }
}
