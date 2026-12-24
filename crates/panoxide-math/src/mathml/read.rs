//! Presentation MathML to an expression tree.

use panoxide_core::xml::{Element, Node};

use crate::alphabets;
use crate::ast::{Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::symbols;
use crate::tex_tables::{Form, OPERATORS};

type Res<T> = Result<T, String>;

const MAX_DEPTH: usize = 400;

pub fn read(math: &Element) -> Res<Vec<Exp>> {
    let r = Reader {
        depth: 0,
        style: None,
        outer: 0,
        script: false,
        accent: None,
        root: true,
    };
    Ok(match r.row(math)? {
        Exp::Group(l) => l,
        e => vec![e],
    })
}

/// A child of a row before fences are matched.
enum Item {
    Exp(Exp),
    Open(String),
    Close(String),
    Middle(String),
    /// Closing fence that carries a sub- or superscript.
    CloseWith(String, Script),
}

enum Script {
    Sub(Exp),
    Sup(Exp),
}

impl Script {
    fn on(self, base: Exp) -> Exp {
        let (sub, sup) = match self {
            Script::Sub(e) => (Some(Box::new(e)), None),
            Script::Sup(e) => (None, Some(Box::new(e))),
        };
        Exp::Scripts {
            base: Box::new(base),
            sub,
            sup,
        }
    }
}

#[derive(Clone, Copy)]
struct Reader {
    depth: usize,
    style: Option<Style>,
    /// Bits of the styles of all surrounding elements.
    outer: u32,
    /// Inside a sub- or superscript, where fences stay ordinary symbols.
    script: bool,
    /// Whether an enclosing element says that operators are accents.
    accent: Option<bool>,
    /// At the outermost row, the only one that shows empty groups.
    root: bool,
}

fn forms(c: char) -> (Form, Form, Form) {
    let c = c as u32;
    let i = OPERATORS.partition_point(|r| r.1 < c);
    match OPERATORS.get(i) {
        Some(r) if r.0 <= c => (r.2, r.3, r.4),
        _ => (Form::Tight, Form::Tight, Form::Tight),
    }
}

fn variant(s: &str) -> Option<Style> {
    Some(match s {
        "normal" => Style::Normal,
        "bold" => Style::Bold,
        "italic" => Style::Italic,
        "bold-italic" => Style::BoldItalic,
        "monospace" => Style::Mono,
        "sans-serif" => Style::Sans,
        "bold-sans-serif" => Style::SansBold,
        "sans-serif-italic" => Style::SansItalic,
        "sans-serif-bold-italic" => Style::SansBoldItalic,
        "double-struck" => Style::DoubleStruck,
        "script" => Style::Script,
        "bold-script" => Style::BoldScript,
        "fraktur" => Style::Fraktur,
        "bold-fraktur" => Style::BoldFraktur,
        _ => return None,
    })
}

/// Operators of several characters that the operator dictionary knows.
const DIGRAPHS: &[&str] = &[
    "≂̸", "≎̸", "≏̸", "≦̸", "≪̸", "≫̸", "≿̸", "⊏̸", "⊐̸", "⧏̸", "⧐̸", "⩽̸", "⩾̸", "⪡̸", "⪢̸", "⪯̸", "⪰̸", "⫝̸", "⊂⃒",
    "⊃⃒", "!!", "!=", "&&", "**", "*=", "++", "+=", "--", "-=", "->", "//", "/=", ":=", "<=", "<>",
    "==", ">=", "..", "...",
];

/// Width in math units of a MathML length.
fn length(s: &str) -> Option<f64> {
    let mu = |n: i32| Some(f64::from(n));
    match s {
        "veryverythinmathspace" => return mu(1),
        "verythinmathspace" => return mu(2),
        "thinmathspace" => return mu(3),
        "mediummathspace" => return mu(4),
        "thickmathspace" => return mu(5),
        "verythickmathspace" => return mu(6),
        "veryverythickmathspace" => return mu(7),
        "negativeveryverythinmathspace" => return mu(-1),
        "negativeverythinmathspace" => return mu(-2),
        "negativethinmathspace" => return mu(-3),
        "negativemediummathspace" => return mu(-4),
        "negativethickmathspace" => return mu(-5),
        "negativeverythickmathspace" => return mu(-6),
        "negativeveryverythickmathspace" => return mu(-7),
        _ => {}
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    let n = digits
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    let (number, unit) = digits.split_at(n);
    if !number.starts_with(|c: char| c.is_ascii_digit()) || number.ends_with('.') {
        return None;
    }
    let v: f64 = number.parse().ok()?;
    let v = if digits.len() < s.len() { -v } else { v };
    let ems = match unit {
        "em" => return Some((v * 18.0).round_ties_even()),
        "mu" => return Some(v.trunc()),
        "ex" => 0.43,
        "pt" => 0.1,
        "pc" => 1.2,
        "in" => 7.227,
        "cm" => 2.845_275,
        "mm" => 0.284_527_5,
        _ => return None,
    };
    let mu = v * ems * 18.0;
    Some(if mu < 0.0 {
        (mu - 1e-6).ceil()
    } else {
        (mu + 1e-6).floor()
    })
}

/// Combining characters, braces and brackets, which are accents in any case.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{20d0}'..='\u{20ff}' | '⎴'..='⏡')
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

impl Reader {
    fn deeper(&self) -> Res<Reader> {
        if self.depth >= MAX_DEPTH {
            return Err("MathML nested too deeply".into());
        }
        Ok(Reader {
            depth: self.depth + 1,
            root: false,
            ..*self
        })
    }

    /// Children of an element with an inferred row.
    fn row(&self, e: &Element) -> Res<Exp> {
        self.row_of(&e.elements().collect::<Vec<_>>())
    }

    fn row_of(&self, children: &[&Element]) -> Res<Exp> {
        let mut r = self.deeper()?;
        r.root = self.root
            && matches!(children, [c] if c.is("mrow") || c.is("mstyle") && r.new_style(c).is_none());
        let visible = |e: &&Element| !(e.is("mrow") && e.elements().next().is_none());
        let first = children.iter().position(visible).unwrap_or(0);
        let last = children.iter().rposition(visible).unwrap_or(0);
        let mut items = Vec::with_capacity(children.len());
        for (i, c) in children.iter().enumerate() {
            let position = if children.len() == 1 {
                Position::Alone
            } else if i == first {
                Position::First
            } else if i == last {
                Position::Last
            } else {
                Position::Inner
            };
            r.item(c, position, &mut items)?;
        }
        let mut l = group(items, self.accent.is_none());
        if !self.root && l.len() > 1 {
            l.retain(|e| !matches!(e, Exp::Group(g) if g.is_empty()));
        }
        Ok(Exp::from_vec(l))
    }

    fn item(&self, e: &Element, position: Position, out: &mut Vec<Item>) -> Res<()> {
        match e.name.as_str() {
            "mo" => out.push(match self.operator(e, position) {
                Item::Open(s) | Item::Close(s) | Item::Middle(s) if self.script => {
                    Item::Exp(match s.chars().next() {
                        None => Exp::Func(s),
                        Some(c) => Exp::Sym(self.class(c), s),
                    })
                }
                i => i,
            }),
            name @ ("msub" | "msup") => {
                let position = match position {
                    Position::Alone => Position::Inner,
                    p => p,
                };
                let fence = match e.elements().next() {
                    Some(b) if b.is("mo") && !self.script => self.operator(b, position),
                    _ => Item::Exp(Exp::Group(vec![])),
                };
                if let Item::Exp(_) = fence {
                    let base = self.child(e, 0)?;
                    let script = Some(self.script(e, 1)?);
                    let (sub, sup) = if name == "msub" {
                        (script, None)
                    } else {
                        (None, script)
                    };
                    self.arity(e, 2)?;
                    out.push(Item::Exp(Exp::Scripts { base, sub, sup }));
                    return Ok(());
                }
                let script = *self.script(e, 1)?;
                // A script on an infix fence always ends up below the line.
                let script = if name == "msub" || matches!(fence, Item::Middle(_)) {
                    Script::Sub(script)
                } else {
                    Script::Sup(script)
                };
                match fence {
                    Item::Close(s) => out.push(Item::CloseWith(s, script)),
                    fence => {
                        out.push(fence);
                        out.push(Item::Exp(script.on(Exp::Group(vec![]))));
                    }
                }
            }
            "munder" | "mover" if matches!(position, Position::First | Position::Last) => {
                let mut x = self.exp(e)?;
                if let Exp::Limits { base, .. } = &mut x {
                    let direct = e.elements().next().is_some_and(|b| b.is("mo"));
                    if direct && matches!(**base, Exp::Sym(_, ref s) if s == "|") {
                        **base = Exp::Sym(Class::Ord, "|".into());
                    }
                }
                out.push(Item::Exp(x));
            }
            _ => out.push(Item::Exp(self.exp(e)?)),
        }
        Ok(())
    }

    /// Class of an operator that is not a fence.
    fn class(&self, c: char) -> Class {
        match self.accent {
            None => symbols::operator_class(c),
            Some(false) => symbols::run_class(c),
            Some(true) => match symbols::operator_class(c) {
                class @ (Class::Open | Class::Close) => class,
                _ => Class::Accent,
            },
        }
    }

    fn operator(&self, e: &Element, position: Position) -> Item {
        if let Some(accent) = e.attr("accent") {
            let r = Reader {
                accent: Some(accent == "true"),
                ..*self
            };
            return r.operator_of(e, position);
        }
        self.operator_of(e, position)
    }

    fn operator_of(&self, e: &Element, position: Position) -> Item {
        match self.plain_operator(e, position) {
            Item::Exp(Exp::Sym(..) | Exp::Func(_)) if self.accent == Some(true) => {
                let text = e.own_text();
                let s = self.plain(text.trim_matches(is_space));
                Item::Exp(Exp::Sym(Class::Accent, s))
            }
            item => item,
        }
    }

    fn plain_operator(&self, e: &Element, position: Position) -> Item {
        let text = e.own_text();
        let s = text.trim_matches(is_space);
        let stretchy = e.attr("stretchy") == Some("true");
        let Some(c) = s.chars().next() else {
            return if stretchy && position == Position::Inner {
                Item::Middle(String::new())
            } else {
                Item::Exp(Exp::Func(String::new()))
            };
        };
        if s.len() > c.len_utf8() && !matches!(s, "||" | "|||") {
            let s = self.plain(s);
            return Item::Exp(if DIGRAPHS.contains(&&*s) {
                Exp::Sym(Class::Ord, s)
            } else {
                Exp::Func(s)
            });
        }
        if ('\u{2061}'..='\u{2064}').contains(&c) {
            return Item::Exp(Exp::Sym(Class::Ord, String::new()));
        }
        let (infix, prefix, postfix) = forms(c);
        let is_fence = [infix, prefix, postfix]
            .iter()
            .any(|f| matches!(f, Form::Open | Form::Close));
        let form = match e.attr("form") {
            Some("prefix") => prefix,
            Some("postfix") => postfix,
            Some("infix") => infix,
            _ => match position {
                Position::First => prefix,
                Position::Last => postfix,
                Position::Inner | Position::Alone => infix,
            },
        };
        let form = match e.attr("stretchy") {
            None if e.attr("fence") == Some("true") && form == Form::Spaced => Form::Tight,
            Some("false") => match form {
                Form::Tight | Form::Spaced => form,
                _ => symbols::unstretched_form(c),
            },
            Some("true") => match form {
                Form::Tight | Form::Spaced if !is_fence => Form::Middle,
                _ => form,
            },
            _ => form,
        };
        let s = self.plain(s);
        match form {
            _ if position == Position::Alone => Item::Exp(Exp::Sym(self.class(c), s)),
            Form::Open => Item::Open(s),
            Form::Close => Item::Close(s),
            Form::Middle => Item::Middle(s),
            Form::Tight if e.attr("fence") == Some("true") => Item::Exp(Exp::Sym(Class::Ord, s)),
            _ => Item::Exp(Exp::Sym(self.class(c), s)),
        }
    }

    fn style_of(&self, e: &Element) -> Option<Style> {
        e.attr("mathvariant").and_then(variant)
    }

    fn child(&self, e: &Element, i: usize) -> Res<Box<Exp>> {
        match e.elements().nth(i) {
            Some(c) => Ok(Box::new(self.deeper()?.exp(c)?)),
            None => Err(format!("<{}> lacks an argument", e.name)),
        }
    }

    fn arity(&self, e: &Element, n: usize) -> Res<()> {
        if e.elements().count() == n {
            Ok(())
        } else {
            Err(format!("<{}> needs {n} arguments", e.name))
        }
    }

    fn script(&self, e: &Element, i: usize) -> Res<Box<Exp>> {
        let r = Reader {
            script: true,
            ..*self
        };
        Ok(match *r.child(e, i)? {
            // Only a single prime turns into an apostrophe.
            x @ Exp::Sym(..) if matches!(&x, Exp::Sym(_, s) if matches!(s.as_str(), "″" | "‴" | "⁗")) => {
                Box::new(Exp::Group(vec![x]))
            }
            x => Box::new(x),
        })
    }

    /// Script above or below, which is an accent only when it is an `<mo>`.
    fn accent(&self, e: &Element, i: usize) -> Res<Box<Exp>> {
        let x = self.script(e, i)?;
        Ok(match *x {
            Exp::Sym(_, ref s)
                if e.elements().nth(i).is_some_and(|c| {
                    !c.is("mo")
                        || self.accent == Some(false)
                            && c.attr("accent") != Some("true")
                            && !s.starts_with(is_mark)
                }) =>
            {
                Box::new(Exp::Group(vec![*x]))
            }
            _ => x,
        })
    }

    fn exp(&self, e: &Element) -> Res<Exp> {
        match e.attr("accent").or(e.attr("accentunder")) {
            Some(accent) if !e.is("mo") => Reader {
                accent: Some(accent == "true"),
                ..*self
            }
            .exp_of(e),
            _ => self.exp_of(e),
        }
    }

    fn exp_of(&self, e: &Element) -> Res<Exp> {
        match e.name.as_str() {
            "mfrac" | "mroot" | "munder" | "mover" => self.arity(e, 2)?,
            "msubsup" | "munderover" => self.arity(e, 3)?,
            _ => {}
        }
        Ok(match e.name.as_str() {
            "mi" => self.identifier(e),
            "mn" => {
                let t = e.own_text();
                Exp::Num(self.plain(t.trim_matches(is_space)))
            }
            "mo" => match self.operator(e, Position::Alone) {
                Item::Exp(x) => x,
                _ => Exp::Group(vec![]),
            },
            "mtext" => {
                let text = e.own_text();
                match text.trim_matches(is_space) {
                    "" => symbol(String::new()),
                    "\u{a0}" => Exp::Space(4.0 / 18.0),
                    s => Exp::Text(self.style_of(e).unwrap_or(Style::Normal), self.plain(s)),
                }
            }
            "ms" => {
                let (l, r) = (
                    e.attr("lquote").unwrap_or("“"),
                    e.attr("rquote").unwrap_or("”"),
                );
                Exp::Text(
                    self.style_of(e).unwrap_or(Style::Normal),
                    format!("{l}{}{r}", e.own_text().trim_matches(is_space)),
                )
            }
            "mspace" => Exp::Space(e.attr("width").and_then(length).unwrap_or(0.0) / 18.0),
            "mrow" | "mpadded" | "math" => self.row(e)?,
            "mstyle" => match self.new_style(e) {
                None => self.row(e)?,
                Some(st) => Exp::Styled(st, vec_of(self.within(st).row(e)?)),
            },
            "mphantom" => Exp::Phantom(Box::new(self.row(e)?)),
            "msqrt" => Exp::Sqrt(Box::new(self.row(e)?)),
            "mroot" => Exp::Root(self.child(e, 1)?, self.child(e, 0)?),
            "mfrac" => {
                let thickness = e.attr("linethickness").unwrap_or("");
                // Thin lines still count in units smaller than an em.
                let thin = !thickness.ends_with("em")
                    && thickness.contains(|c| matches!(c, '1'..='9'));
                let kind = if length(thickness) == Some(0.0) && !thin {
                    FracKind::NoBar
                } else {
                    FracKind::Normal
                };
                Exp::Frac(kind, self.child(e, 0)?, self.child(e, 1)?)
            }
            "msub" | "msup" => {
                let mut items = Vec::new();
                self.item(e, Position::Alone, &mut items)?;
                Exp::from_vec(group(items, self.accent.is_none()))
            }
            "msubsup" => Exp::Scripts {
                base: self.child(e, 0)?,
                sub: Some(self.script(e, 1)?),
                sup: Some(self.script(e, 2)?),
            },
            "munder" => Exp::Limits {
                movable: false,
                base: self.limit_base(e)?,
                under: Some(self.accent(e, 1)?),
                over: None,
            },
            "mover" => Exp::Limits {
                movable: false,
                base: self.limit_base(e)?,
                under: None,
                over: Some(self.accent(e, 1)?),
            },
            "munderover" => Exp::Limits {
                movable: false,
                base: self.child(e, 0)?,
                under: Some(self.accent(e, 1)?),
                over: Some(self.accent(e, 2)?),
            },
            "mmultiscripts" => self.multiscripts(e)?,
            "mtable" => self.table(e)?,
            "mfenced" => self.mfenced(e)?,
            "menclose" => {
                let body = Box::new(self.row(e)?);
                match e.attr("notation") {
                    Some("box") => Exp::Boxed(body),
                    Some("updiagonalstrike") => Exp::Cancel(Strike::Forward, body),
                    Some("downdiagonalstrike") => Exp::Cancel(Strike::Back, body),
                    Some("updiagonalstrike downdiagonalstrike") => Exp::Cancel(Strike::Cross, body),
                    _ => *body,
                }
            }
            "merror" | "maligngroup" | "malignmark" => Exp::Group(vec![]),
            "maction" | "semantics" => match e.elements().next() {
                Some(c) => self.deeper()?.exp(c)?,
                None => Exp::Group(vec![]),
            },
            n => return Err(format!("unexpected element <{n}>")),
        })
    }

    /// Base of a single limit; a lone bar counts as a large operator.
    fn limit_base(&self, e: &Element) -> Res<Box<Exp>> {
        let mut base = self.child(e, 0)?;
        let bar = |b: &Element| b.is("mo") || b.is("mrow") || b.is("mstyle");
        if e.elements().next().is_some_and(bar) {
            if let Exp::Sym(c, s) = &mut *base {
                if s == "|" {
                    *c = Class::Op;
                }
            }
        }
        Ok(base)
    }

    fn identifier(&self, e: &Element) -> Exp {
        let text = e.own_text();
        let s = text.trim_matches(is_space);
        if symbols::is_function(s) {
            return Exp::Func(s.to_string());
        }
        match self.new_style(e) {
            None => Exp::Ident(self.plain(s)),
            Some(st) => Exp::Styled(st, vec![Exp::Ident(self.within(st).plain(s))]),
        }
    }

    /// Style an element switches to, unless it already applies.
    fn new_style(&self, e: &Element) -> Option<Style> {
        let current = self.style.unwrap_or(Style::Normal);
        self.style_of(e).filter(|st| *st != current)
    }

    fn within(&self, style: Style) -> Reader {
        Reader {
            style: Some(style),
            outer: self.outer | 1 << style as u32,
            ..*self
        }
    }

    /// Replaces characters of a mathematical alphabet by plain ones where the
    /// alphabet is that of a surrounding style.
    fn plain(&self, s: &str) -> String {
        if self.outer == 0 {
            return s.to_string();
        }
        s.chars()
            .map(|c| match alphabets::unstyled(c) {
                None if c == 'ℓ' && self.outer & 1 << Style::Script as u32 != 0 => 'l',
                Some((st, plain)) if self.outer & 1 << st as u32 != 0 => plain,
                _ => c,
            })
            .collect()
    }

    fn multiscripts(&self, e: &Element) -> Res<Exp> {
        let r = self.deeper()?;
        let l: Vec<&Element> = e.elements().collect();
        let split = l
            .iter()
            .position(|e| e.is("mprescripts"))
            .unwrap_or(l.len());
        let (post, pre) = l.split_at(split);
        let base = match post.first() {
            Some(b) => r.exp(b)?,
            None => Exp::Group(vec![]),
        };
        // All scripts of one side share a row.
        let attach = |base: Exp, scripts: &[&Element]| -> Res<Exp> {
            let side = |first: usize| -> Res<Option<Box<Exp>>> {
                if scripts.len() <= first {
                    return Ok(None);
                }
                let mut row = Vec::new();
                for e in scripts.iter().skip(first).step_by(2) {
                    if !e.is("none") {
                        row.push(r.exp(e)?);
                    }
                }
                Ok(Some(Box::new(Exp::from_vec(row))))
            };
            Ok(match (side(0)?, side(1)?) {
                (None, None) => base,
                (sub, sup) => Exp::Scripts {
                    base: Box::new(base),
                    sub,
                    sup,
                },
            })
        };
        Ok(Exp::Group(vec![
            attach(Exp::Group(vec![]), pre.get(1..).unwrap_or(&[]))?,
            attach(base, post.get(1..).unwrap_or(&[]))?,
        ]))
    }

    fn table(&self, e: &Element) -> Res<Exp> {
        let r = self.deeper()?;
        let align = |e: &Element| {
            e.attr("columnalign").map(|s| match s {
                "left" => Align::Left,
                "right" => Align::Right,
                _ => Align::Center,
            })
        };
        let table_align = align(e);
        let mut rows = Vec::new();
        let mut aligns: Vec<Align> = Vec::new();
        for tr in e.elements() {
            let label = match tr.name.as_str() {
                "mtr" => 0,
                "mlabeledtr" => 1,
                n => return Err(format!("unexpected <{n}> in <mtable>")),
            };
            let row_align = align(tr);
            let mut row = Vec::new();
            for (i, td) in tr.elements().skip(label).enumerate() {
                if !td.is("mtd") {
                    return Err(format!("unexpected <{}> in <mtr>", td.name));
                }
                let a = align(td)
                    .or(table_align)
                    .or(row_align)
                    .unwrap_or(Align::Center);
                match aligns.get_mut(i) {
                    None => aligns.push(a),
                    // Cells that disagree center the column.
                    Some(b) if *b != a => *b = Align::Center,
                    Some(_) => {}
                }
                row.push(vec![r.row(td)?]);
            }
            rows.push(row);
        }
        for row in &mut rows {
            row.resize(aligns.len(), Vec::new());
        }
        Ok(Exp::Array(aligns, rows))
    }

    /// Shorthand for a row of operators around and between the children.
    fn mfenced(&self, e: &Element) -> Res<Exp> {
        let operator = |s: String| Element {
            name: "mo".into(),
            nodes: vec![Node::Text(s)],
            ..Element::default()
        };
        let fence = |name, default| {
            let s = e.attr(name).unwrap_or(default).trim();
            (!s.is_empty()).then(|| operator(s.to_string()))
        };
        let open = fence("open", "(");
        let close = fence("close", ")");
        let separators: Vec<Element> = e
            .attr("separators")
            .unwrap_or(",")
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| operator(c.to_string()))
            .collect();
        let children: Vec<&Element> = e.elements().collect();
        let mut body = Vec::with_capacity(2 * children.len());
        for (i, c) in children.into_iter().enumerate() {
            if i > 0 {
                body.extend(separators.get(i - 1).or(separators.last()));
            }
            body.push(c);
        }
        let r = self.deeper()?;
        let mut items = Vec::with_capacity(3);
        if let Some(open) = open {
            r.item(&open, Position::First, &mut items)?;
        }
        items.push(Item::Exp(r.row_of(&body)?));
        if let Some(close) = close {
            r.item(&close, Position::Last, &mut items)?;
        }
        let mut l = group(items, self.accent.is_none());
        if l.len() > 1 {
            l.retain(|e| !matches!(e, Exp::Group(g) if g.is_empty()));
        }
        Ok(Exp::from_vec(l))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Position {
    Alone,
    First,
    Inner,
    Last,
}

fn vec_of(e: Exp) -> Vec<Exp> {
    match e {
        Exp::Group(l) => l,
        e => vec![e],
    }
}

/// Contents of a fence being read.
struct Level {
    open: String,
    /// The flag marks what came out of a fence in this row.
    body: Vec<(Fence, bool)>,
    /// Start of what an unmatched closing fence encloses.
    start: usize,
}

impl Level {
    fn new(open: String) -> Level {
        Level {
            open,
            body: Vec::new(),
            start: 0,
        }
    }

    fn push(&mut self, f: Fence) {
        self.body.push((f, false));
    }

    fn push_fenced(&mut self, e: Exp) {
        self.body.push((Fence::Exp(e), true));
        self.start = self.body.len();
    }

    /// The body, where infix fences without neighbours are plain operators.
    fn into_body(self) -> Vec<Fence> {
        let edge = |i: Option<usize>| {
            i.and_then(|i| self.body.get(i))
                .is_none_or(|(_, fenced)| *fenced)
        };
        let alone: Vec<bool> = (0..self.body.len())
            .map(|i| edge(i.checked_sub(1)) && edge(Some(i + 1)))
            .collect();
        self.body
            .into_iter()
            .zip(alone)
            .map(|((f, _), alone)| match f {
                Fence::Middle(s) if alone && !s.is_empty() => Fence::Exp(symbol(s)),
                f => f,
            })
            .collect()
    }

    fn finish(self, close: String, accents: bool) -> Exp {
        let open = self.open.clone();
        let mut body = self.into_body();
        if let [Fence::Exp(Exp::Fenced {
            open,
            close,
            body: inner,
        })] = body.as_mut_slice()
        {
            if open.is_empty() && close.is_empty() {
                body = std::mem::take(inner);
            }
        }
        if let [Fence::Exp(Exp::Sym(class, s))] = body.as_mut_slice() {
            if accents && s.chars().next().is_some_and(symbols::is_fenced_alone) {
                *class = Class::Accent;
            }
        }
        Exp::Fenced { open, close, body }
    }
}

/// A fence that does not stretch.
fn symbol(s: String) -> Exp {
    let class = s.chars().next().map_or(Class::Ord, symbols::operator_class);
    Exp::Sym(class, s)
}

/// Turns matching stretchy fences into [`Exp::Fenced`]. With `accents`, some
/// symbols count as accents by default.
fn group(items: Vec<Item>, accents: bool) -> Vec<Exp> {
    /// Contents of the fence that ends here.
    fn close(stack: &mut Vec<Level>, bottom: &mut Level) -> Level {
        stack.pop().unwrap_or_else(|| Level {
            open: String::new(),
            body: bottom.body.split_off(bottom.start),
            start: 0,
        })
    }
    let mut bottom = Level::new(String::new());
    let mut stack: Vec<Level> = Vec::new();
    for item in items {
        match item {
            Item::Exp(e) => stack.last_mut().unwrap_or(&mut bottom).push(Fence::Exp(e)),
            Item::Middle(s) => stack
                .last_mut()
                .unwrap_or(&mut bottom)
                .push(Fence::Middle(s)),
            Item::Open(s) => stack.push(Level::new(s)),
            Item::Close(s) => {
                let e = close(&mut stack, &mut bottom).finish(s, accents);
                stack.last_mut().unwrap_or(&mut bottom).push_fenced(e);
            }
            Item::CloseWith(s, script) => {
                let e = script.on(close(&mut stack, &mut bottom).finish(s, accents));
                stack.last_mut().unwrap_or(&mut bottom).push_fenced(e);
            }
        }
    }
    while let Some(top) = stack.pop() {
        let e = top.finish(String::new(), accents);
        stack.last_mut().unwrap_or(&mut bottom).push_fenced(e);
    }
    let body = bottom.into_body();
    if body.iter().any(|f| matches!(f, Fence::Middle(_))) {
        return vec![Exp::Fenced {
            open: String::new(),
            close: String::new(),
            body,
        }];
    }
    body.into_iter()
        .filter_map(|f| match f {
            Fence::Exp(e) => Some(e),
            Fence::Middle(_) => None,
        })
        .collect()
}
