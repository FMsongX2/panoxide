//! OMML to an expression tree.

use panoxide_core::xml::{Element, Node};

use crate::ast::{Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::{alphabets, symbols};

const MAX_DEPTH: usize = 400;

/// Reads `<m:oMath>` or `<m:oMathPara>`. Elements that are not understood or
/// lack a part are left out.
pub fn read(math: &Element) -> Vec<Exp> {
    if math.name == "oMathPara" {
        let formulas = math.elements().filter(|c| is_math(c) && c.name == "oMath");
        let mut formulas: Vec<Vec<Exp>> = formulas.map(read).collect();
        return match formulas.len() {
            1 => formulas.remove(0),
            _ => formulas.into_iter().map(Exp::from_vec).collect(),
        };
    }
    merge_styles(flat_children(math, 0, true))
}

fn is_math(e: &Element) -> bool {
    e.prefix.as_deref() != Some("w")
}

fn children(e: &Element, depth: usize) -> Vec<Exp> {
    flat_children(e, depth, false)
}

/// `flat`: the contents of boxes join the surrounding row.
fn flat_children(e: &Element, depth: usize, flat: bool) -> Vec<Exp> {
    let mut out = Vec::new();
    if depth < MAX_DEPTH {
        for c in e.elements() {
            element(c, depth + 1, flat, &mut out);
        }
    }
    if out.len() > 1 {
        out.retain(|e| !matches!(e, Exp::Text(_, s) if s.is_empty()));
    }
    out
}

fn element(e: &Element, depth: usize, flat: bool, out: &mut Vec<Exp>) {
    if !is_math(e) {
        // Revision marks, links and the like.
        if e.name != "r" && !e.name.ends_with("Pr") {
            out.extend(flat_children(e, depth, flat));
        }
        return;
    }
    match e.name.as_str() {
        "r" => run(e, out),
        "box" => {
            if let Some(b) = e.child("e") {
                let l = flat_children(b, depth, flat);
                if flat {
                    out.extend(l);
                } else {
                    out.push(Exp::from_vec(l));
                }
            }
        }
        "nary" => {
            if let Some(l) = nary(e, depth) {
                out.extend(l);
            }
        }
        "func" => {
            if let (Some(f), Some(b)) = (part(e, "fName", depth), part(e, "e", depth)) {
                out.push(f);
                out.push(b);
            }
        }
        "sPre" => {
            if let (Some(sub), Some(sup), Some(b)) = (
                joined(e, "sub", depth),
                joined(e, "sup", depth),
                part(e, "e", depth),
            ) {
                out.push(Exp::Scripts {
                    base: Box::new(Exp::Sym(Class::Ord, String::new())),
                    sub: Some(Box::new(sub)),
                    sup: Some(Box::new(sup)),
                });
                out.push(b);
            }
        }
        _ => out.extend(structure(e, depth)),
    }
}

/// A named child as one expression.
fn part(e: &Element, name: &str, depth: usize) -> Option<Exp> {
    Some(Exp::from_vec(children(e.child(name)?, depth)))
}

/// Like [`part`] for arguments whose runs of equal style are joined.
fn joined(e: &Element, name: &str, depth: usize) -> Option<Exp> {
    let l = flat_children(e.child(name)?, depth, true);
    Some(Exp::from_vec(merge_styles(l)))
}

/// Value of a property of an element.
fn property<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    let properties = e.elements().find(|c| c.name.ends_with("Pr"))?;
    properties.child(name)?.attr("val")
}

fn is_on(e: &Element, name: &str) -> bool {
    matches!(property(e, name), Some("1" | "on" | "true"))
}

fn structure(e: &Element, depth: usize) -> Option<Exp> {
    let part = |name: &str| part(e, name, depth).map(Box::new);
    let joined = |name: &str| joined(e, name, depth).map(Box::new);
    let over = |base: Exp, mark: Exp| Exp::Limits {
        movable: false,
        base: Box::new(base),
        under: None,
        over: Some(Box::new(mark)),
    };
    Some(match e.name.as_str() {
        "sSup" => Exp::Scripts {
            base: part("e")?,
            sub: None,
            sup: Some(joined("sup")?),
        },
        "sSub" => Exp::Scripts {
            base: part("e")?,
            sub: Some(joined("sub")?),
            sup: None,
        },
        "sSubSup" => Exp::Scripts {
            base: part("e")?,
            sub: Some(joined("sub")?),
            sup: Some(joined("sup")?),
        },
        "f" => {
            let kind = match property(e, "type") {
                Some("noBar") => FracKind::NoBar,
                _ => FracKind::Normal,
            };
            Exp::Frac(kind, joined("num")?, joined("den")?)
        }
        "rad" => {
            let degree = joined("deg")?;
            let body = part("e")?;
            match *degree {
                Exp::Group(l) if l.is_empty() => Exp::Sqrt(body),
                _ => Exp::Root(degree, body),
            }
        }
        "d" => delimited(e, depth),
        "acc" => {
            let mark = property(e, "chr").unwrap_or("\u{302}");
            over(*part("e")?, Exp::Sym(Class::Accent, mark.into()))
        }
        "bar" => {
            let base = part("e")?;
            if property(e, "pos") == Some("top") {
                over(*base, Exp::Sym(Class::Over, "¯".into()))
            } else {
                Exp::Limits {
                    movable: false,
                    base,
                    under: Some(Box::new(Exp::Sym(Class::Under, "_".into()))),
                    over: None,
                }
            }
        }
        "groupChr" => {
            let base = part("e")?;
            let top = property(e, "pos") == Some("top");
            let mark = property(e, "chr").unwrap_or(if top { "︷" } else { "︸" });
            let mark = Exp::Sym(Class::Over, mark.into());
            if top {
                over(*base, mark)
            } else {
                over(mark, Exp::from_vec(vec_of(*base)))
            }
        }
        "limLow" => limit(*part("e")?, *joined("lim")?, true),
        "limUpp" => limit(*part("e")?, *joined("lim")?, false),
        "m" => {
            let rows: Vec<Vec<Vec<Exp>>> = e
                .children("mr")
                .map(|r| r.children("e").map(|c| children(c, depth)).collect())
                .collect();
            let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
            Exp::Array(vec![Align::Center; columns], rows)
        }
        "eqArr" => {
            let rows: Vec<Vec<Vec<Exp>>> = e
                .children("e")
                .map(|r| {
                    children(r, depth)
                        .split(|x| matches!(x, Exp::Sym(_, s) if s == "&"))
                        .map(<[Exp]>::to_vec)
                        .collect()
                })
                .collect();
            let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
            let aligns = [Align::Right, Align::Left].into_iter().cycle();
            Exp::Array(aligns.take(columns).collect(), rows)
        }
        "borderBox" => {
            let body = part("e")?;
            match (is_on(e, "strikeBLTR"), is_on(e, "strikeTLBR")) {
                (true, true) => Exp::Cancel(Strike::Cross, body),
                (true, false) => Exp::Cancel(Strike::Forward, body),
                (false, true) => Exp::Cancel(Strike::Back, body),
                _ => Exp::Boxed(body),
            }
        }
        "phant" => Exp::Phantom(part("e")?),
        _ => return None,
    })
}

/// Combining marks act as accents.
fn is_mark(e: &Exp) -> bool {
    let Exp::Sym(_, s) = e else { return false };
    s.starts_with(|c| matches!(c, '\u{300}'..='\u{36f}' | '\u{20d0}'..='\u{20ff}'))
}

/// `limLow` and `limUpp`, where stretched braces are accents too.
fn limit(base: Exp, limit: Exp, below: bool) -> Exp {
    let brace = matches!(&limit, Exp::Sym(_, s) if matches!(s.as_str(), "⏞" | "⏟" | "⎴" | "⎵"));
    let accent = brace || is_mark(&limit);
    // Has no accent command.
    let is_macron_below = matches!(&limit, Exp::Sym(_, s) if s == "\u{331}");
    let limit = Some(Box::new(match limit {
        Exp::Sym(..) if !accent => Exp::Group(vec![limit]),
        e => e,
    }));
    let (under, over) = if below { (limit, None) } else { (None, limit) };
    Exp::Limits {
        movable: !accent || is_macron_below,
        base: Box::new(base),
        under,
        over,
    }
}

fn vec_of(e: Exp) -> Vec<Exp> {
    match e {
        Exp::Group(l) => l,
        e => vec![e],
    }
}

fn nary(e: &Element, depth: usize) -> Option<Vec<Exp>> {
    let operator = match property(e, "chr") {
        None | Some("") => "∫",
        Some(c) => c,
    };
    let base = match operator.chars().next().map(token) {
        Some(Exp::Sym(c, _)) => Exp::Sym(c, operator.into()),
        _ => Exp::Ident(operator.into()),
    };
    let base = Box::new(base);
    let sub = Some(Box::new(joined(e, "sub", depth)?));
    let sup = Some(Box::new(joined(e, "sup", depth)?));
    let movable = match &*base {
        Exp::Sym(Class::Op, _) => true,
        Exp::Sym(_, s) => s == "→" || s == "←",
        _ => false,
    };
    let limits = |base, under, over| Exp::Limits {
        movable: false,
        base,
        under,
        over,
    };
    let mut out = vec![if !(movable && property(e, "limLoc") == Some("undOvr")) {
        Exp::Scripts { base, sub, sup }
    } else if sup.as_deref().is_some_and(is_mark) {
        limits(Box::new(limits(base, sub, None)), None, sup)
    } else if sub.as_deref().is_some_and(is_mark) {
        limits(Box::new(limits(base, None, sup)), sub, None)
    } else {
        Exp::Limits {
            movable: true,
            base,
            under: sub,
            over: sup,
        }
    }];
    out.extend(part(e, "e", depth));
    Some(out)
}

fn delimited(e: &Element, depth: usize) -> Exp {
    // An empty delimiter shows up as a blank.
    let delimiter = |name: &str, default: &str| match property(e, name) {
        None => default.to_string(),
        Some("") => " ".to_string(),
        Some(s) => s.to_string(),
    };
    let separator = delimiter("sepChr", "|");
    let mut body = Vec::new();
    for (i, c) in e.children("e").enumerate() {
        if i > 0 {
            body.push(Fence::Middle(separator.clone()));
        }
        body.extend(children(c, depth).into_iter().map(Fence::Exp));
    }
    if body.is_empty() {
        body.push(Fence::Exp(Exp::Sym(Class::Ord, String::new())));
    }
    Exp::Fenced {
        open: delimiter("begChr", "("),
        close: delimiter("endChr", ")"),
        body,
    }
}

/// Joins neighbouring runs of the same style.
fn merge_styles(l: Vec<Exp>) -> Vec<Exp> {
    let mut out: Vec<Exp> = Vec::with_capacity(l.len());
    for e in l {
        match (out.last_mut(), e) {
            (Some(Exp::Styled(a, x)), Exp::Styled(b, y)) if *a == b => x.extend(y),
            (Some(Exp::Text(a, x)), Exp::Text(b, y)) if *a == b => x.push_str(&y),
            (_, e) => out.push(e),
        }
    }
    out
}

fn run(e: &Element, out: &mut Vec<Exp>) {
    let mut text = String::new();
    for n in &e.nodes {
        if let Node::Elem(c) = n {
            match c.name.as_str() {
                "t" => text.push_str(&c.own_text()),
                "br" => text.push('\n'),
                "tab" => text.push('\t'),
                "sym" if c.attr("font") == Some("Symbol") => {
                    text.extend(c.attr("char").and_then(super::symbol_font::character))
                }
                _ => {}
            }
        }
    }
    let properties = e.elements().find(|c| is_math(c) && c.name == "rPr");
    let has = |name: &str| properties.is_some_and(|p| p.child(name).is_some());
    if has("nor") || has("lit") {
        out.push(Exp::Text(Style::Normal, text));
        return;
    }
    let value = |name: &str| {
        properties
            .and_then(|p| p.child(name))
            .and_then(|c| c.attr("val"))
    };
    let bold = matches!(value("sty"), Some("b" | "bi"));
    let style = match value("scr") {
        Some("double-struck") => Some(Style::DoubleStruck),
        Some("script") if bold => Some(Style::BoldScript),
        Some("script") => Some(Style::Script),
        Some("fraktur") if bold => Some(Style::BoldFraktur),
        Some("fraktur") => Some(Style::Fraktur),
        Some("sans-serif") => Some(match value("sty") {
            Some("b") => Style::SansBold,
            Some("bi") => Style::SansBoldItalic,
            Some("i") => Style::SansItalic,
            _ => Style::Sans,
        }),
        Some("monospace") => Some(Style::Mono),
        _ => match value("sty") {
            Some("b") => Some(Style::Bold),
            Some("bi") => Some(Style::BoldItalic),
            Some("i") => Some(Style::Italic),
            _ => None,
        },
    };
    let plain = |c: char| match (style, alphabets::unstyled(c)) {
        (Some(st), Some((own, p))) if st == own => p,
        (Some(Style::Script), _) if c == 'ℓ' => 'l',
        _ => c,
    };
    let tokens = if symbols::is_function(&text) {
        vec![Exp::Func(text)]
    } else if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        vec![Exp::Num(text)]
    } else {
        text.chars()
            .filter(|c| !matches!(c, '\u{2061}'..='\u{2064}' | '\u{fe00}'))
            .map(|c| token(plain(c)))
            .collect()
    };
    match style {
        // An empty run only leaves its style.
        Some(st) => out.push(Exp::Styled(st, tokens)),
        None => out.extend(tokens),
    }
}

fn token(c: char) -> Exp {
    let space = |mu: f64| Exp::Space(mu / 18.0);
    match c {
        ' ' | '\u{a0}' | '\u{2005}' | '\u{205f}' => return space(4.0),
        '\u{2000}' | '\u{2002}' => return space(9.0),
        '\u{2001}' | '\u{2003}' => return space(18.0),
        '\u{2004}' | '\u{2007}' => return space(6.0),
        '\u{2006}' | '\u{2008}' | '\u{2009}' | '\u{202f}' => return space(3.0),
        '\u{200a}' => return space(2.0),
        '\u{200b}' => return space(0.0),
        '\'' => return Exp::Sym(Class::Ord, "′".into()),
        _ => {}
    }
    if c.is_numeric() && c.is_ascii() {
        return Exp::Num(c.into());
    }
    let class = symbols::run_class(c);
    if class == Class::Ord && c.is_alphabetic() && !matches!(c, 'ℼ' | 'ⅅ'..='ⅉ') {
        return Exp::Ident(c.into());
    }
    Exp::Sym(class, c.into())
}
