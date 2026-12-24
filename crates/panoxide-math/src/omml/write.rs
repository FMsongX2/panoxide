//! Expression tree to OMML.

use crate::ast::{alternates, Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::symbols;
use crate::xml::Element;

/// `<m:oMath>` element for a formula.
pub fn write(display: bool, exps: &[Exp]) -> Element {
    let w = Writer {
        display,
        style: None,
    };
    match exps {
        [Exp::Group(l)] if l.is_empty() => el("oMath"),
        [Exp::Group(l)] => el("oMath").children(w.list(l)),
        _ => el("oMath").children(w.list(exps)),
    }
}

fn el(name: &str) -> Element {
    Element::new(match name {
        // The names used most often need no allocation.
        "r" => "m:r".into(),
        "t" => "m:t".into(),
        "e" => "m:e".into(),
        _ => std::borrow::Cow::Owned(format!("m:{name}")),
    })
}

fn val(name: &str, value: impl Into<String>) -> Element {
    el(name).attr("m:val", value)
}

/// Run properties of a style: `m:scr` and `m:sty`.
fn style_properties(style: Style) -> (Option<&'static str>, &'static str) {
    match style {
        Style::Normal => (None, "p"),
        Style::Bold | Style::BoldRoman => (None, "b"),
        Style::Italic => (None, "i"),
        Style::BoldItalic => (None, "bi"),
        Style::Mono => (Some("monospace"), "p"),
        Style::Sans => (Some("sans-serif"), "p"),
        Style::SansBold => (Some("sans-serif"), "b"),
        Style::SansItalic => (Some("sans-serif"), "i"),
        Style::SansBoldItalic => (Some("sans-serif"), "bi"),
        Style::DoubleStruck => (Some("double-struck"), "p"),
        Style::Script => (Some("script"), "p"),
        Style::BoldScript => (Some("script"), "b"),
        Style::Fraktur => (Some("fraktur"), "p"),
        Style::BoldFraktur => (Some("fraktur"), "b"),
    }
}

fn properties(style: Style) -> Vec<Element> {
    let (scr, sty) = style_properties(style);
    scr.map(|s| val("scr", s))
        .into_iter()
        .chain([val("sty", sty)])
        .collect()
}

fn run(props: Vec<Element>, text: &str) -> Element {
    let mut r = el("r");
    if !props.is_empty() {
        r = r.child(el("rPr").children(props));
    }
    r.child(el("t").text(text))
}

fn is_greek_capital(s: &str) -> bool {
    let mut c = s.chars();
    matches!((c.next(), c.next()), (Some('Α'..='Ω'), None))
}

#[derive(Clone, Copy)]
struct Writer {
    display: bool,
    style: Option<Style>,
}

impl Writer {
    fn list(&self, l: &[Exp]) -> Vec<Element> {
        let mut out = Vec::with_capacity(l.len());
        let mut i = 0;
        while i < l.len() {
            i += self.item(&l[i..], true, &mut out);
        }
        out
    }

    /// Writes the expression at the start of `l` with whatever it absorbs;
    /// returns the number of expressions used.
    fn item(&self, l: &[Exp], pair_scaled: bool, out: &mut Vec<Element>) -> usize {
        if let Some(nary) = self.nary(&l[0], false) {
            let mut body = Vec::new();
            let used = if l.len() > 1 {
                self.item(&l[1..], pair_scaled, &mut body)
            } else {
                0
            };
            out.push(nary.child(self.filled("e", body)));
            return used + 1;
        }
        if let (Exp::Scaled(_, d), true) = (&l[0], pair_scaled) {
            if let Exp::Sym(Class::Open, open) = &**d {
                if let Some(n) = closing(l) {
                    if let Exp::Scaled(_, c) = &l[n] {
                        if let Exp::Sym(_, close) = &**c {
                            let body = el("e").children(self.list(&l[1..n]));
                            out.push(el("d").child(delimiters(open, "", close)).child(body));
                            return n + 1;
                        }
                    }
                }
            }
        }
        self.exp(&l[0], self.display, out);
        1
    }

    fn exps(&self, e: &Exp) -> Vec<Element> {
        match e {
            Exp::Group(l) if !l.is_empty() => self.group(l),
            _ => {
                // Alone, an operator keeps its limits and is no n-ary object.
                let mut out = Vec::new();
                self.exp(e, true, &mut out);
                out
            }
        }
    }

    /// Contents of a group. An operator with both limits and its operand form
    /// an n-ary object.
    fn group(&self, l: &[Exp]) -> Vec<Element> {
        if let [op, operand] = l {
            let both = matches!(
                op,
                Exp::Scripts {
                    sub: Some(_),
                    sup: Some(_),
                    ..
                } | Exp::Limits {
                    under: Some(_),
                    over: Some(_),
                    ..
                }
            );
            if let (true, Some(nary)) = (both, self.nary(op, true)) {
                let body = self.list(std::slice::from_ref(operand));
                return vec![nary.child(self.filled("e", body))];
            }
        }
        self.list(l)
    }

    /// Container that shows a zero-width space when empty.
    fn filled(&self, name: &str, l: Vec<Element>) -> Element {
        if l.is_empty() {
            el(name).child(self.plain("\u{200b}"))
        } else {
            el(name).children(l)
        }
    }

    fn plain(&self, s: &str) -> Element {
        run(self.style.map_or(vec![], properties), s)
    }

    fn arg(&self, name: &str, e: &Exp) -> Element {
        el(name).children(self.exps(e))
    }

    fn opt(&self, name: &str, e: Option<&Exp>) -> Element {
        self.filled(name, e.map_or(vec![], |e| self.exps(e)))
    }

    /// n-ary operator with limits, still lacking its operand.
    /// With `any_operator`, operators unknown to Word count as well.
    fn nary(&self, e: &Exp, any_operator: bool) -> Option<Element> {
        let (base, sub, sup, under) = match e {
            Exp::Scripts { base, sub, sup } => (base, sub, sup, false),
            Exp::Limits {
                movable,
                base,
                under,
                over,
            } => (base, under, over, self.display || !movable),
            _ => return None,
        };
        let Exp::Sym(Class::Op, s) = &**base else {
            return None;
        };
        let mut chars = s.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return None;
        };
        let known = matches!(c, '\u{222b}'..='\u{2230}' | '∏' | '∐' | '∑');
        if !known && !any_operator {
            return None;
        }
        let under = under || known && matches!(e, Exp::Limits { .. });
        let hide = |e: &Option<Box<Exp>>| match e.as_deref() {
            None => "on",
            Some(Exp::Group(l)) if l.is_empty() => "on",
            Some(_) => "off",
        };
        let pr = el("naryPr")
            .child(val("chr", s.as_str()))
            .child(val("limLoc", if under { "undOvr" } else { "subSup" }))
            .child(val("subHide", hide(sub)))
            .child(val("supHide", hide(sup)));
        Some(
            el("nary")
                .child(pr)
                .child(self.opt("sub", sub.as_deref()))
                .child(self.opt("sup", sup.as_deref())),
        )
    }

    fn symbol(&self, class: Class, s: &str) -> Element {
        let style = self.style.unwrap_or(Style::Normal);
        let r = run(properties(style), s);
        let mut c = s.chars();
        let operator = matches!((c.next(), c.next()), (Some(c), None) if !symbols::is_letter(c));
        if operator || !matches!(class, Class::Op | Class::Bin | Class::Rel) {
            return r;
        }
        // Word does not know the operator; it must be told.
        el("box")
            .child(el("boxPr").child(val("opEmu", "on")))
            .child(el("e").child(r))
    }

    fn scripts(&self, base: &Exp, sub: Option<&Exp>, sup: Option<&Exp>) -> Element {
        let e = self.arg("e", base);
        match (sub, sup) {
            (Some(a), Some(b)) => el("sSubSup")
                .child(e)
                .child(self.arg("sub", a))
                .child(self.arg("sup", b)),
            (Some(a), None) => el("sSub").child(e).child(self.arg("sub", a)),
            (None, Some(b)) => el("sSup").child(e).child(self.arg("sup", b)),
            (None, None) => e,
        }
    }

    fn over(&self, base: Element, mark: &Exp) -> Element {
        if let Exp::Sym(class, s) = mark {
            match (class, s.as_str()) {
                (Class::Accent, _) => {
                    return el("acc")
                        .child(el("accPr").child(val("chr", s.as_str())))
                        .child(base)
                }
                (Class::Over, "¯") => {
                    return el("bar")
                        .child(el("barPr").child(val("pos", "top")))
                        .child(base)
                }
                (_, "⎴" | "⏜" | "⏞") => return group_char(s, "top", "bot", base),
                (_, "⎵" | "⏝" | "⏟") => return group_char(s, "bot", "top", base),
                _ => {}
            }
        }
        el("limUpp").child(base).child(self.arg("lim", mark))
    }

    fn under(&self, base: Element, mark: &Exp) -> Element {
        if let Exp::Sym(Class::Under, s) = mark {
            if s == "_" {
                return el("bar")
                    .child(el("barPr").child(val("pos", "bot")))
                    .child(base);
            }
        }
        el("limLow").child(base).child(self.arg("lim", mark))
    }

    fn exp(&self, e: &Exp, limits: bool, out: &mut Vec<Element>) {
        let r = match e {
            Exp::Num(s) => run(self.style.map_or(vec![], properties), s),
            Exp::Ident(s) => {
                let style = match self.style {
                    None if is_greek_capital(s) => Some(Style::Normal),
                    Some(Style::Bold | Style::BoldRoman) if !is_greek_capital(s) => {
                        Some(Style::BoldItalic)
                    }
                    st => st,
                };
                let s = if s.is_empty() { "\u{200b}" } else { s };
                run(style.map_or(vec![], properties), s)
            }
            Exp::Func(s) => {
                let mut p = properties(Style::Normal);
                if let Some(st) = self.style {
                    p.extend(properties(st));
                }
                run(p, s)
            }
            Exp::Sym(c, s) => self.symbol(*c, s),
            Exp::Space(w) => self.plain(crate::space::omml(*w)),
            Exp::Text(style, s) => run(
                if *style == Style::Normal {
                    vec![el("nor")]
                } else {
                    properties(*style)
                },
                s,
            ),
            Exp::Styled(style, l) => {
                let w = Writer {
                    style: Some(*style),
                    ..*self
                };
                out.extend(w.list(l));
                return;
            }
            Exp::Group(l) => {
                out.extend(self.group(l));
                if l.is_empty() {
                    out.push(self.plain("\u{200b}"));
                }
                return;
            }
            Exp::Fenced { open, close, body } => self.fenced(open, close, body),
            Exp::Frac(kind, a, b) => {
                let t = match kind {
                    FracKind::Normal | FracKind::Display => "bar",
                    FracKind::Text => "lin",
                    FracKind::NoBar => "noBar",
                };
                el("f")
                    .child(el("fPr").child(val("type", t)))
                    .child(self.arg("num", a))
                    .child(self.arg("den", b))
            }
            Exp::Sqrt(a) => el("rad")
                .child(el("radPr").child(val("degHide", "on")))
                .child(el("deg"))
                .child(self.arg("e", a)),
            Exp::Root(i, a) => el("rad").child(self.arg("deg", i)).child(self.arg("e", a)),
            Exp::Scripts { base, sub, sup } => self.scripts(base, sub.as_deref(), sup.as_deref()),
            Exp::Limits {
                movable: true,
                base,
                under,
                over,
            } if !limits => self.scripts(base, under.as_deref(), over.as_deref()),
            Exp::Limits {
                base, under, over, ..
            } => {
                let mut inner = self.arg("e", base);
                if let (Some(m), Some(u)) = (over, under) {
                    inner = el("e").child(self.over(inner, m));
                    self.under(inner, u)
                } else if let Some(m) = over {
                    self.over(inner, m)
                } else if let Some(u) = under {
                    self.under(inner, u)
                } else {
                    out.extend(self.exps(base));
                    return;
                }
            }
            Exp::Phantom(a) => el("phant")
                .child(el("phantPr").child(val("show", "off")))
                .child(self.arg("e", a)),
            Exp::Boxed(a) => el("borderBox").child(self.arg("e", a)),
            Exp::Cancel(k, a) => {
                let mut pr = el("borderBoxPr")
                    .children(["hideTop", "hideBot", "hideLeft", "hideRight"].map(|n| val(n, "1")));
                if *k != Strike::Back {
                    pr = pr.child(val("strikeBLTR", "1"));
                }
                if *k != Strike::Forward {
                    pr = pr.child(val("strikeTLBR", "1"));
                }
                el("borderBox").child(pr).child(self.arg("e", a))
            }
            Exp::Scaled(_, a) => return self.exp(a, limits, out),
            Exp::Array(aligns, rows) => self.array(aligns, rows),
        };
        out.push(r);
    }

    fn fenced(&self, open: &str, close: &str, body: &[Fence]) -> Element {
        let sep = body
            .iter()
            .find_map(|f| match f {
                Fence::Middle(s) => Some(s.as_str()),
                Fence::Exp(_) => None,
            })
            .unwrap_or("");
        let mut d = el("d").child(delimiters(open, sep, close));
        // Scaled delimiters pair up everywhere but here.
        let list = |l: &[Exp]| {
            let mut out = Vec::with_capacity(l.len());
            let mut i = 0;
            while i < l.len() {
                i += self.item(&l[i..], false, &mut out);
            }
            out
        };
        let mut part: Vec<Exp> = Vec::new();
        for f in body {
            match f {
                Fence::Exp(e) => part.push(e.clone()),
                Fence::Middle(_) => {
                    d = d.child(el("e").children(list(&part)));
                    part.clear();
                }
            }
        }
        d.child(el("e").children(list(&part)))
    }

    fn array(&self, aligns: &[Align], rows: &[Vec<Vec<Exp>>]) -> Element {
        if alternates(aligns) {
            return el("eqArr").children(rows.iter().map(|r| {
                let mut l = Vec::new();
                for (i, cell) in r.iter().enumerate() {
                    if i > 0 {
                        l.push(run(vec![], "&"));
                    }
                    l.extend(self.list(cell));
                }
                el("e").children(l)
            }));
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let padded = aligns
            .iter()
            .copied()
            .chain(std::iter::repeat(Align::Center));
        let columns = el("mcs").children(padded.take(columns).map(|a| {
            let jc = match a {
                Align::Left => "left",
                Align::Center => "center",
                Align::Right => "right",
            };
            el("mc").child(el("mcPr").child(val("count", "1")).child(val("mcJc", jc)))
        }));
        let pr = el("mPr")
            .child(val("baseJc", "center"))
            .child(val("plcHide", "on"))
            .child(columns);
        el("m").child(pr).children(
            rows.iter()
                .map(|r| el("mr").children(r.iter().map(|cell| el("e").children(self.list(cell))))),
        )
    }
}

/// Index of the scaled closing delimiter matching the scaled opening one at 0.
fn closing(l: &[Exp]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, e) in l.iter().enumerate() {
        if let Exp::Scaled(_, d) = e {
            match &**d {
                Exp::Sym(Class::Open, _) => depth += 1,
                Exp::Sym(Class::Close, _) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn delimiters(open: &str, sep: &str, close: &str) -> Element {
    el("dPr")
        .child(val("begChr", open))
        .child(val("sepChr", sep))
        .child(val("endChr", close))
        .child(el("grow"))
}

fn group_char(c: &str, pos: &str, jc: &str, base: Element) -> Element {
    el("groupChr")
        .child(
            el("groupChrPr")
                .child(val("chr", c))
                .child(val("pos", pos))
                .child(val("vertJc", jc)),
        )
        .child(base)
}
