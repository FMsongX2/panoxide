//! Expression tree to presentation MathML.

use crate::alphabets::styled_str;
use crate::ast::{alternates, Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::symbols;
use crate::xml::Element;

/// `<math>` element for a formula, without annotation.
pub fn write(display: bool, exps: &[Exp]) -> Element {
    let w = Writer {
        display,
        style: None,
    };
    Element::new("math")
        .attr("display", if display { "block" } else { "inline" })
        .attr("xmlns", "http://www.w3.org/1998/Math/MathML")
        .child(row(w.list(exps)))
}

fn row(mut l: Vec<Element>) -> Element {
    if l.len() == 1 {
        l.pop().unwrap()
    } else {
        Element::new("mrow").children(l)
    }
}

fn variant(style: Style) -> &'static str {
    match style {
        Style::Normal => "normal",
        Style::Bold | Style::BoldRoman => "bold",
        Style::Italic => "italic",
        Style::BoldItalic => "bold-italic",
        Style::Mono => "monospace",
        Style::Sans => "sans-serif",
        Style::SansBold => "bold-sans-serif",
        Style::SansItalic => "sans-serif-italic",
        Style::SansBoldItalic => "sans-serif-bold-italic",
        Style::DoubleStruck => "double-struck",
        Style::Script => "script",
        Style::BoldScript => "bold-script",
        Style::Fraktur => "fraktur",
        Style::BoldFraktur => "bold-fraktur",
    }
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
        for (i, e) in l.iter().enumerate() {
            out.push(match e {
                Exp::Func(s) if i + 1 < l.len() => self.function(s, true),
                _ => self.exp(e),
            });
        }
        out
    }

    /// Token element with the current style applied.
    fn token(&self, name: &'static str, s: &str, style: Option<Style>) -> Element {
        match style {
            Some(st) => Element::new(name)
                .attr("mathvariant", variant(st))
                .text(styled_str(st, s)),
            None => Element::new(name).text(s),
        }
    }

    /// Style of variables: bold ones are bold italic.
    fn variable_style(&self) -> Option<Style> {
        match self.style {
            Some(Style::Bold | Style::BoldRoman) => Some(Style::BoldItalic),
            s => s,
        }
    }

    fn function(&self, s: &str, apply: bool) -> Element {
        let mi = self.token(
            "mi",
            s,
            Some(self.variable_style().unwrap_or(Style::Normal)),
        );
        if apply {
            let op = self.token("mo", "\u{2061}", self.style);
            Element::new("mrow").child(mi).child(op)
        } else {
            mi
        }
    }

    fn symbol(&self, class: Class, s: &str) -> Element {
        let e = match class {
            Class::Ord => return self.token("mi", s, self.variable_style()),
            Class::Open => Element::new("mo")
                .attr("stretchy", "false")
                .attr("form", "prefix"),
            Class::Close => Element::new("mo")
                .attr("stretchy", "false")
                .attr("form", "postfix"),
            _ => Element::new("mo"),
        };
        self.styled(e, s)
    }

    fn styled(&self, e: Element, s: &str) -> Element {
        match self.style {
            Some(st) => e.attr("mathvariant", variant(st)).text(styled_str(st, s)),
            None => e.text(s),
        }
    }

    fn delimiter(&self, form: &str, s: &str) -> Element {
        let e = Element::new("mo")
            .attr("stretchy", "true")
            .attr("form", form);
        self.styled(e, s)
    }

    /// Material above or below a base.
    fn mark(&self, e: &Exp) -> Element {
        let Exp::Sym(_, s) = e else {
            return self.exp(e);
        };
        let mut c = s.chars();
        let accent = match (c.next(), c.next()) {
            (Some('\u{331}'), None) => false,
            (Some('_'), None) => true,
            (Some(c), None) => symbols::is_accent_char(c),
            _ => false,
        };
        let s = if s == "\u{20d7}" { "→" } else { s };
        Element::new("mo")
            .attr("accent", if accent { "true" } else { "false" })
            .text(s)
    }

    fn text(&self, style: Style, s: &str) -> Element {
        let style = match (style, self.style) {
            (Style::Normal, Some(st)) => st,
            _ => style,
        };
        let gap = || Element::new("mspace").attr("width", "0.333em");
        let t = self.token("mtext", s, Some(style));
        let (start, end) = (s.starts_with(' '), s.ends_with(' '));
        if !start && !end {
            return t;
        }
        let mut out = Element::new("mrow");
        if start {
            out = out.child(gap());
        }
        out = out.child(t);
        if end {
            out = out.child(gap());
        }
        out
    }

    fn exp(&self, e: &Exp) -> Element {
        match e {
            Exp::Num(s) => self.token("mn", s, self.style),
            Exp::Ident(s) => {
                let style = match self.style {
                    None if is_greek_capital(s) => Some(Style::Normal),
                    Some(Style::Bold | Style::BoldRoman) if !is_greek_capital(s) => {
                        Some(Style::BoldItalic)
                    }
                    st => st,
                };
                self.token("mi", s, style)
            }
            Exp::Func(s) => self.function(s, false),
            Exp::Sym(c, s) => self.symbol(*c, s),
            Exp::Space(w) => Element::new("mspace").attr("width", crate::space::em(*w)),
            Exp::Text(style, s) => self.text(*style, s),
            Exp::Styled(style, l) => row(Writer {
                style: Some(*style),
                ..*self
            }
            .list(l)),
            Exp::Group(l) => row(self.list(l)),
            Exp::Fenced { open, close, body } => {
                let mut out = Vec::with_capacity(body.len() + 2);
                if !open.is_empty() {
                    out.push(self.delimiter("prefix", open));
                }
                for f in body {
                    match f {
                        Fence::Exp(e) => out.push(self.exp(e)),
                        Fence::Middle(s) => out.push(self.delimiter("infix", s)),
                    }
                }
                if !close.is_empty() {
                    out.push(self.delimiter("postfix", close));
                }
                Element::new("mrow").children(out)
            }
            Exp::Frac(kind, a, b) => {
                let mut f = Element::new("mfrac");
                if *kind == FracKind::NoBar {
                    f = f.attr("linethickness", "0");
                }
                let f = f.child(self.exp(a)).child(self.exp(b));
                let display = match kind {
                    FracKind::Display => "true",
                    FracKind::Text => "false",
                    _ => return f,
                };
                Element::new("mstyle")
                    .attr("displaystyle", display)
                    .child(f)
            }
            Exp::Sqrt(a) => Element::new("msqrt").child(self.exp(a)),
            Exp::Root(i, a) => Element::new("mroot").child(self.exp(a)).child(self.exp(i)),
            Exp::Scripts { base, sub, sup } => self.scripts(base, sub.as_deref(), sup.as_deref()),
            Exp::Limits {
                movable: true,
                base,
                under,
                over,
            } if !self.display => self.scripts(base, under.as_deref(), over.as_deref()),
            Exp::Limits {
                base, under, over, ..
            } => scripted(
                ["munder", "mover", "munderover"],
                self.exp(base),
                under.as_ref().map(|e| self.mark(e)),
                over.as_ref().map(|e| self.mark(e)),
            ),
            Exp::Phantom(a) => Element::new("mphantom").child(self.exp(a)),
            Exp::Boxed(a) => Element::new("menclose")
                .attr("notation", "box")
                .child(self.exp(a)),
            Exp::Cancel(k, a) => Element::new("menclose")
                .attr(
                    "notation",
                    match k {
                        Strike::Forward => "updiagonalstrike",
                        Strike::Back => "downdiagonalstrike",
                        Strike::Cross => "updiagonalstrike downdiagonalstrike",
                    },
                )
                .child(self.exp(a)),
            Exp::Scaled(size, a) => {
                let mut e = self.exp(a);
                let size = format!("{}%", (size * 100.0).round());
                let mut attrs = vec![("minsize".into(), size.clone()), ("maxsize".into(), size)];
                let stretchy = ("stretchy".into(), "true".to_string());
                match e.attrs.iter().position(|(k, _)| k == "stretchy") {
                    Some(i) => {
                        e.attrs.remove(i);
                        attrs.push(stretchy);
                        attrs.append(&mut e.attrs);
                    }
                    None => {
                        attrs.append(&mut e.attrs);
                        attrs.push(stretchy);
                    }
                }
                e.attrs = attrs;
                e
            }
            Exp::Array(aligns, rows) => Element::new("mtable").children(rows.iter().map(|r| {
                Element::new("mtr").children(
                    r.iter()
                        .enumerate()
                        .map(|(i, cell)| self.cell(aligns, i).children(self.list(cell))),
                )
            })),
        }
    }

    fn scripts(&self, base: &Exp, sub: Option<&Exp>, sup: Option<&Exp>) -> Element {
        let low = sub.map(|e| match sup {
            Some(_) => self.applied(e),
            None => self.exp(e),
        });
        scripted(
            ["msub", "msup", "msubsup"],
            self.applied(base),
            low,
            sup.map(|e| self.exp(e)),
        )
    }

    /// A function that has something after it.
    fn applied(&self, base: &Exp) -> Element {
        match base {
            Exp::Func(s) => self.function(s, true),
            _ => self.exp(base),
        }
    }

    fn cell(&self, aligns: &[Align], i: usize) -> Element {
        let align = aligns.get(i).copied().unwrap_or(Align::Center);
        // Columns that meet at an alignment point touch each other.
        let meets = alternates(aligns);
        let (name, css) = match align {
            Align::Left if meets => ("left", "text-align: left; padding-left: 0"),
            Align::Left => ("left", "text-align: left"),
            Align::Center => ("center", "text-align: center"),
            Align::Right if meets => ("right", "text-align: right; padding-right: 0"),
            Align::Right => ("right", "text-align: right"),
        };
        Element::new("mtd")
            .attr("columnalign", name)
            .attr("style", css)
    }
}

fn scripted(
    names: [&'static str; 3],
    base: Element,
    low: Option<Element>,
    high: Option<Element>,
) -> Element {
    let name = match (&low, &high) {
        (Some(_), Some(_)) => names[2],
        (Some(_), None) => names[0],
        (None, Some(_)) => names[1],
        (None, None) => return base,
    };
    Element::new(name)
        .child(base)
        .children(low.into_iter().chain(high))
}
