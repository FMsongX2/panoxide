//! The part of the `pretty` layout engine that value representations need.
//!
//! Ported from pretty 1.1.3.6 (module `Text.PrettyPrint.Annotated.HughesPJ`).
//! Copyright 2004, The University Court of the University of Glasgow.
//! BSD-3-Clause; see licenses/pretty.txt.

use std::cell::LazyCell;
use std::rc::Rc;

type Thunk = LazyCell<Reduced, Box<dyn FnOnce() -> Reduced>>;

/// A reduced document. The constructors follow the Haskell original.
#[derive(Clone)]
enum Reduced {
    Empty,
    NoDoc,
    NilAbove(Rc<Thunk>),
    TextBeside(Rc<str>, i64, Rc<Thunk>),
    Nest(i64, Rc<Thunk>),
    Union(Rc<Thunk>, Rc<Thunk>),
}

use Reduced::*;

fn lazy(f: impl FnOnce() -> Reduced + 'static) -> Rc<Thunk> {
    Rc::new(LazyCell::new(Box::new(f)))
}

fn force(t: &Rc<Thunk>) -> Reduced {
    (***t).clone()
}

/// An unreduced document.
#[derive(Clone)]
pub enum Doc {
    Empty,
    Text(Rc<str>),
    /// Documents next to each other without a space.
    Beside(Rc<Vec<Doc>>),
    /// `sep` when true, `cat` otherwise.
    Sep(bool, Rc<Vec<Doc>>),
}

impl Doc {
    pub fn text(s: impl Into<Rc<str>>) -> Doc {
        Doc::Text(s.into())
    }

    pub fn hcat(ds: Vec<Doc>) -> Doc {
        let mut ds: Vec<Doc> = ds.into_iter().filter(|d| !matches!(d, Doc::Empty)).collect();
        match ds.len() {
            0 => Doc::Empty,
            1 => ds.remove(0),
            _ => Doc::Beside(Rc::new(ds)),
        }
    }

    pub fn cat(ds: Vec<Doc>) -> Doc {
        Doc::Sep(false, Rc::new(ds))
    }

    pub fn sep(ds: Vec<Doc>) -> Doc {
        Doc::Sep(true, Rc::new(ds))
    }

    pub fn enclose(open: &str, d: Doc, close: &str) -> Doc {
        Doc::hcat(vec![Doc::text(open), d, Doc::text(close)])
    }

    pub fn render(&self, width: i64, ribbon: i64) -> String {
        // The common case: everything fits on one line.
        let mut flat = String::new();
        if self.flat(&mut flat) && !flat.contains('\n') && (flat.chars().count() as i64) <= width.min(ribbon) {
            return flat;
        }
        let mut out = String::new();
        render(reduce(self), width, ribbon, &mut out);
        out
    }

    /// The single-line layout.
    fn flat(&self, out: &mut String) -> bool {
        match self {
            Doc::Empty => true,
            Doc::Text(s) => {
                out.push_str(s);
                true
            }
            Doc::Beside(ds) => ds.iter().all(|d| d.flat(out)),
            Doc::Sep(space, ds) => {
                let mut first = true;
                for d in ds.iter() {
                    let at = out.len();
                    if *space && !first {
                        out.push(' ');
                    }
                    let from = out.len();
                    if !d.flat(out) {
                        return false;
                    }
                    if out.len() == from && matches!(reduce(d), Empty) {
                        out.truncate(at);
                    } else {
                        first = false;
                    }
                }
                true
            }
        }
    }
}

/// Puts `sep` after every document but the last.
pub fn punctuate(sep: &str, ds: Vec<Doc>) -> Vec<Doc> {
    let n = ds.len();
    ds.into_iter()
        .enumerate()
        .map(|(i, d)| if i + 1 < n { Doc::hcat(vec![d, Doc::text(sep)]) } else { d })
        .collect()
}

fn text_beside(s: Rc<str>, rest: Rc<Thunk>) -> Reduced {
    let n = s.chars().count() as i64;
    TextBeside(s, n, rest)
}

fn reduce(d: &Doc) -> Reduced {
    match d {
        Doc::Empty => Empty,
        Doc::Text(s) => text_beside(s.clone(), lazy(|| Empty)),
        Doc::Beside(ds) => horizontal(ds.clone(), 0, false),
        Doc::Sep(space, ds) => sep_x(*space, ds.clone(), 0),
    }
}

/// `hcat` or `hsep` of the documents from index `i`.
fn horizontal(ds: Rc<Vec<Doc>>, i: usize, space: bool) -> Reduced {
    if i >= ds.len() {
        return Empty;
    }
    let first = reduce(&ds[i]);
    if matches!(first, Empty) {
        return horizontal(ds, i + 1, space);
    }
    if i + 1 == ds.len() {
        return first;
    }
    beside(first, space, lazy(move || horizontal(ds, i + 1, space)))
}

/// `vcat` of the documents from index `i`.
fn vertical(ds: Rc<Vec<Doc>>, i: usize) -> Reduced {
    if i >= ds.len() {
        return Empty;
    }
    let first = reduce(&ds[i]);
    if matches!(first, Empty) {
        return vertical(ds, i + 1);
    }
    if i + 1 == ds.len() {
        return first;
    }
    above_nest(first, 0, lazy(move || vertical(ds, i + 1)))
}

fn mk_nest(k: i64, p: Reduced) -> Reduced {
    match p {
        Nest(k1, p) => mk_nest(k + k1, force(&p)),
        NoDoc => NoDoc,
        Empty => Empty,
        p if k == 0 => p,
        p => Nest(k, lazy(move || p)),
    }
}

fn beside(p: Reduced, space: bool, q: Rc<Thunk>) -> Reduced {
    match p {
        NoDoc => NoDoc,
        Union(a, b) => {
            let q2 = q.clone();
            Union(
                lazy(move || beside(force(&a), space, q)),
                lazy(move || beside(force(&b), space, q2)),
            )
        }
        Empty => force(&q),
        Nest(k, p) => Nest(k, lazy(move || beside(force(&p), space, q))),
        NilAbove(p) => NilAbove(lazy(move || beside(force(&p), space, q))),
        TextBeside(s, n, p) => TextBeside(
            s,
            n,
            lazy(move || match force(&p) {
                Empty => nil_beside(space, force(&q)),
                p => beside(p, space, q),
            }),
        ),
    }
}

fn nil_beside(space: bool, p: Reduced) -> Reduced {
    match p {
        Empty => Empty,
        Nest(_, p) => nil_beside(space, force(&p)),
        p if space => text_beside(" ".into(), lazy(move || p)),
        p => p,
    }
}

fn above_nest(p: Reduced, k: i64, q: Rc<Thunk>) -> Reduced {
    match p {
        NoDoc => NoDoc,
        Union(a, b) => {
            let q2 = q.clone();
            Union(
                lazy(move || above_nest(force(&a), k, q)),
                lazy(move || above_nest(force(&b), k, q2)),
            )
        }
        Empty => mk_nest(k, force(&q)),
        Nest(k1, p) => Nest(k1, lazy(move || above_nest(force(&p), k - k1, q))),
        NilAbove(p) => NilAbove(lazy(move || above_nest(force(&p), k, q))),
        TextBeside(s, n, p) => TextBeside(
            s,
            n,
            lazy(move || match force(&p) {
                Empty => nil_above_nest(k - n, force(&q)),
                p => above_nest(p, k - n, q),
            }),
        ),
    }
}

fn nil_above_nest(k: i64, q: Reduced) -> Reduced {
    match q {
        Empty => Empty,
        Nest(k1, q) => nil_above_nest(k + k1, force(&q)),
        q if k > 0 => text_beside(" ".repeat(k as usize).into(), lazy(move || q)),
        q => NilAbove(lazy(move || mk_nest(k, q))),
    }
}

fn sep_x(space: bool, ds: Rc<Vec<Doc>>, i: usize) -> Reduced {
    if i >= ds.len() {
        return Empty;
    }
    let first = reduce(&ds[i]);
    sep1(space, first, 0, ds, i + 1)
}

fn sep1(space: bool, p: Reduced, k: i64, ds: Rc<Vec<Doc>>, i: usize) -> Reduced {
    match p {
        NoDoc => NoDoc,
        Union(p, q) => {
            let ds2 = ds.clone();
            Union(
                lazy(move || sep1(space, force(&p), k, ds, i)),
                lazy(move || above_nest(force(&q), k, lazy(move || vertical(ds2, i)))),
            )
        }
        Empty => mk_nest(k, sep_x(space, ds, i)),
        Nest(n, p) => Nest(n, lazy(move || sep1(space, force(&p), k - n, ds, i))),
        NilAbove(p) => NilAbove(lazy(move || above_nest(force(&p), k, lazy(move || vertical(ds, i))))),
        TextBeside(s, n, p) => TextBeside(s, n, lazy(move || sep_nb(space, force(&p), k - n, ds, i))),
    }
}

fn sep_nb(space: bool, p: Reduced, k: i64, ds: Rc<Vec<Doc>>, i: usize) -> Reduced {
    match p {
        Nest(_, p) => sep_nb(space, force(&p), k, ds, i),
        Empty => {
            let one = one_liner(nil_beside(space, horizontal(ds.clone(), i, space)));
            if matches!(one, Empty) {
                return Empty;
            }
            Union(lazy(move || one), lazy(move || nil_above_nest(k, vertical(ds, i))))
        }
        p => sep1(space, p, k, ds, i),
    }
}

fn one_liner(p: Reduced) -> Reduced {
    match p {
        NoDoc => NoDoc,
        Empty => Empty,
        NilAbove(_) => NoDoc,
        TextBeside(s, n, p) => TextBeside(s, n, lazy(move || one_liner(force(&p)))),
        Nest(k, p) => Nest(k, lazy(move || one_liner(force(&p)))),
        Union(p, _) => one_liner(force(&p)),
    }
}

/// Whether the first line of the best layout of `p` fits into `n` columns.
fn fits(mut n: i64, mut p: Reduced, width: i64, ribbon: i64, mut used: i64) -> bool {
    loop {
        if n < 0 {
            return false;
        }
        match p {
            NoDoc => return false,
            Empty | NilAbove(_) => return true,
            TextBeside(_, len, q) => {
                n -= len;
                used += len;
                p = force(&q);
            }
            Nest(_, q) => p = force(&q),
            Union(a, b) => p = choose(&a, &b, width, ribbon, used),
        }
    }
}

fn choose(a: &Rc<Thunk>, b: &Rc<Thunk>, width: i64, ribbon: i64, used: i64) -> Reduced {
    let first = force(a);
    if fits(width.min(ribbon) - used, first.clone(), width, ribbon, used) {
        first
    } else {
        force(b)
    }
}

fn render(mut p: Reduced, page: i64, ribbon: i64, out: &mut String) {
    // Width left for the current line, its indentation and the text on it.
    let (mut width, mut indent, mut used) = (page, 0i64, 0i64);
    let mut line_started = false;
    loop {
        match p {
            Empty | NoDoc => return,
            NilAbove(q) => {
                out.push('\n');
                width -= used;
                indent += used;
                used = 0;
                line_started = false;
                p = force(&q);
            }
            Nest(k, q) => {
                if !line_started {
                    indent += k;
                    width -= k;
                }
                p = force(&q);
            }
            TextBeside(s, n, q) => {
                if !line_started {
                    out.extend(std::iter::repeat_n(' ', indent.max(0) as usize));
                    line_started = true;
                }
                out.push_str(&s);
                used += n;
                p = force(&q);
            }
            Union(a, b) => p = choose(&a, &b, width, ribbon, used),
        }
    }
}
