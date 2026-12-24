//! Expression tree to StarMath 5.0, the language of LibreOffice formulas.

use crate::alphabets;
use crate::ast::{Align, Class, Exp, Fence, FracKind, Style};
use crate::tex;

/// `None` when a delimiter has no StarMath name.
pub fn write(display: bool, exps: &[Exp]) -> Option<String> {
    let w = Writer {
        display,
        aligned: None,
        stacked: false,
    };
    let l = match exps {
        [Exp::Group(l)] => l,
        _ => exps,
    };
    match w.row(l) {
        Ok(p) => Some(p.trim().to_string()),
        // Constructions unknown to StarMath are left as TeX.
        Err(Stop::Unsupported) => Some(tex::write(exps)),
        Err(Stop::Delimiter) => None,
    }
}

enum Stop {
    /// The whole formula is written as TeX.
    Unsupported,
    Delimiter,
}

type Res<T> = Result<T, Stop>;

/// What a piece starts or ends with; decides whether neighbours need a blank.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Edge {
    /// Letters and digits.
    Word,
    /// `%alpha`
    Greek,
    /// Keywords such as `partial` and `forall`.
    Prefix,
    /// Carries its own blanks.
    Spaced,
    Minus,
    Open,
    Close,
    Comma,
    Func,
    Script,
    /// Scripts of a large operator.
    LargeScript,
    Bold,
    Accent,
    Left,
    /// `{left ... right}` carrying scripts.
    Braced,
    Right,
    Root,
    Frac,
    Matrix,
    Arrow,
    BoldText,
    ItalicText,
    Other,
}

fn needs_blank(left: Edge, right: Edge) -> bool {
    use Edge::*;
    let named = matches!(
        right,
        Prefix | Accent | Func | Bold | Left | Root | BoldText | ItalicText | Arrow
    );
    match left {
        Word => named,
        Greek => named || matches!(right, Word | Greek | Comma | Braced),
        Func | Script | Bold => named || matches!(right, Word | Greek | Braced),
        LargeScript => named || matches!(right, Word | Greek | Braced | Frac),
        Prefix => matches!(right, Word | Greek | Open | Func | Bold),
        Minus | Arrow => matches!(right, Word | Greek | Func | Bold),
        Close | Right => {
            matches!(right, Word | Greek | Prefix | Accent | Func | Bold | Matrix)
                || left == Right && right == Left
        }
        Accent => matches!(right, Word | Greek | Open | Func | Bold | Frac | Root),
        _ => false,
    }
}

struct Piece {
    s: String,
    start: Edge,
    end: Edge,
}

impl Piece {
    fn new(s: impl Into<String>, start: Edge, end: Edge) -> Piece {
        Piece {
            s: s.into(),
            start,
            end,
        }
    }

    fn same(s: impl Into<String>, edge: Edge) -> Piece {
        Piece::new(s, edge, edge)
    }
}

#[derive(Clone, Copy)]
struct Writer {
    display: bool,
    /// Alignment keyword of the matrix cell being written.
    aligned: Option<&'static str>,
    /// Writing the stacked lines of a limit, which are braced.
    stacked: bool,
}

/// Keyword or character for a symbol.
fn symbol_name(s: &str) -> &str {
    match s {
        "`" => "\"‘\"",
        "¬" => "neg",
        "±" => "plusminus",
        "∓" => "minusplus",
        "·" | "⋅" => "cdot",
        "×" => "times",
        "′" => "'",
        "″" => "''",
        "‴" => "'''",
        "…" => "dotslow",
        "⋯" => "dotsaxis",
        "⋮" => "dotsvert",
        "⋰" => "dotsup",
        "⋱" => "dotsdown",
        "∀" => "forall",
        "∂" => "partial",
        "∃" => "exists",
        "∇" => "nabla",
        "∅" => "emptyset",
        "∞" => "infinity",
        "−" => "-",
        "∧" => "and",
        "∨" => "or",
        "←" => "leftarrow",
        "↑" => "uparrow",
        "→" => "toward",
        "↓" => "downarrow",
        "↔" => "leftrightarrow",
        "↦" => "mapsto",
        "⇐" => "dlarrow",
        "⇒" => "drarrow",
        "⇔" => "dlrarrow",
        "∈" => "in",
        "∉" => "notin",
        "∋" => "owns",
        "∘" => "circ",
        "∝" => "prop",
        "∥" => "parallel",
        "∩" => "intersection",
        "∪" => "union",
        "≈" => "approx",
        "≠" => "<>",
        "≡" => "equiv",
        "≤" => "<=",
        "≥" => ">=",
        "≪" => "ll",
        "≫" => "gg",
        "⊂" => "subset",
        "⊃" => "supset",
        "⊆" => "subseteq",
        "⊇" => "supseteq",
        "⊥" => "ortho",
        "∑" => "sum",
        "∫" => "int",
        s => s,
    }
}

fn greek(c: char) -> Option<&'static str> {
    Some(match c {
        'Γ' => "GAMMA",
        'Δ' => "DELTA",
        'Θ' => "THETA",
        'Λ' => "LAMBDA",
        'Ξ' => "XI",
        'Π' => "PI",
        'Σ' => "SIGMA",
        'Υ' => "UPSILON",
        'Φ' => "PHI",
        'Ψ' => "PSI",
        'Ω' => "OMEGA",
        'α' => "ialpha",
        'β' => "ibeta",
        'γ' => "igamma",
        'δ' => "idelta",
        'ε' => "ivarepsilon",
        'ζ' => "izeta",
        'η' => "ieta",
        'θ' => "itheta",
        'ι' => "iiota",
        'κ' => "ikappa",
        'λ' => "ilambda",
        'μ' => "imu",
        'ν' => "inu",
        'ξ' => "ixi",
        'ο' => "iomicron",
        'π' => "ipi",
        'ρ' => "irho",
        'ς' | '𝜍' => "ivarsigma",
        'σ' => "isigma",
        'τ' => "itau",
        'υ' => "iupsilon",
        'φ' => "ivarphi",
        'χ' => "ichi",
        'ψ' => "ipsi",
        'ω' => "iomega",
        'ϑ' => "ivartheta",
        'ϕ' => "iphi",
        'ϖ' => "ivarpi",
        'ϱ' | '𝜚' => "ivarrho",
        'ϵ' => "iepsilon",
        _ => return None,
    })
}

fn delimiter(s: &str, close: bool) -> Res<&str> {
    Ok(match s {
        "" | "." => "none",
        "⟦" => "ldbracket",
        "⟧" => "rdbracket",
        "(" | ")" | "[" | "]" | "‖" | "<" | ">" => s,
        "{" => "lbrace",
        "}" => "rbrace",
        "|" | "∣" if close => "rline",
        "|" | "∣" => "lline",
        "∥" if close => "rdline",
        "∥" => "ldline",
        "⟨" => "langle",
        "⟩" => "rangle",
        "⌈" => "lceil",
        "⌉" => "rceil",
        "⌊" => "lfloor",
        "⌋" => "rfloor",
        _ => return Err(Stop::Delimiter),
    })
}

fn accent(s: &str) -> Option<&'static str> {
    Some(match s {
        "^" | "ˆ" | "\u{302}" => "hat",
        "~" | "˜" | "\u{303}" => "tilde",
        "\u{304}" | "‾" => "bar",
        "¯" | "\u{305}" => "overline",
        "\u{306}" | "˘" => "breve",
        "\u{307}" | "˙" => "dot",
        "\u{308}" | "¨" => "ddot",
        "\u{30c}" | "ˇ" => "check",
        "\u{20d7}" => "vec",
        _ => return None,
    })
}

/// Operators whose keyword always needs both operands.
fn is_named_operator(s: &str) -> bool {
    matches!(s, "±" | "∓" | "⋅" | "·" | "×" | "∘" | "∩" | "∪")
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// Font attributes and the text of a letter for a mathematical style.
fn attributes(style: Style) -> &'static str {
    match style {
        Style::Normal => "nitalic",
        Style::Bold => "bold",
        Style::BoldRoman => "bold nitalic",
        Style::Italic => "ital",
        Style::BoldItalic => "bold ital",
        Style::Mono => "font fixed nitalic",
        Style::Sans => "font sans nitalic",
        Style::SansBold => "bold font sans nitalic",
        Style::SansItalic => "font sans ital",
        Style::SansBoldItalic => "bold font sans ital",
        Style::DoubleStruck
        | Style::Script
        | Style::BoldScript
        | Style::Fraktur
        | Style::BoldFraktur => "nitalic",
    }
}

fn is_prime(e: &Exp) -> bool {
    matches!(e, Exp::Sym(Class::Punct, s) if matches!(s.as_str(), "′" | "″" | "‴"))
}

/// Operators with `from` and `to` in displayed formulas.
fn limits_operator(e: &Exp) -> Option<&'static str> {
    Some(match e {
        Exp::Sym(_, s) => match s.as_str() {
            "∑" => "sum",
            "∏" => "prod",
            "∫" => "int",
            "⋃" => "oper ∪",
            "⋂" => "oper ∩",
            _ => return None,
        },
        Exp::Func(s) => match s.as_str() {
            "lim" => "lim",
            "liminf" => "liminf",
            "limsup" => "limsup",
            _ => return None,
        },
        _ => return None,
    })
}

impl Writer {
    /// A list with operators completed by empty operands at its ends.
    fn row(&self, l: &[Exp]) -> Res<String> {
        self.list(l, true)
    }

    fn list(&self, l: &[Exp], complete: bool) -> Res<String> {
        let mut out = String::new();
        let mut end = Edge::Other;
        let mut i = 0;
        let mut started = false;
        while i < l.len() {
            let mut next = i + 1;
            let pair = if complete { matching(l, i) } else { None };
            let piece = if let Some((j, open, close)) = pair {
                next = j + 1;
                let body = self.list(&l[i + 1..j], false)?;
                let mut p = Piece::new(
                    format!("left {open} {} right {close}", body.trim()),
                    Edge::Left,
                    Edge::Right,
                );
                if let Exp::Scripts { sub, sup, .. } = &l[j] {
                    let base = Piece::same(format!("{{{}}}", p.s), Edge::Braced);
                    p = self.attach(base, sub.as_deref(), sup.as_deref())?;
                }
                Some(p)
            } else {
                self.piece(&l[i])?
            };
            if let Some(p) = piece {
                let operator = |e: &Exp| match e {
                    Exp::Sym(Class::Rel, _) => (true, true),
                    Exp::Sym(Class::Bin, _) => (false, true),
                    Exp::Sym(_, s) if s == "/" => (true, true),
                    _ => (false, false),
                };
                let (before, after) = operator(&l[i]);
                let before = before || matches!(&l[i], Exp::Sym(_, s) if is_named_operator(s));
                if complete && before && !started {
                    out.push_str("{} ");
                    end = Edge::Spaced;
                }
                append(&mut out, &p, end);
                end = p.end;
                started = true;
                let after = after || matches!(&l[i], Exp::Sym(_, s) if is_named_operator(s));
                let last = l[next..]
                    .iter()
                    .all(|e| matches!(e, Exp::Space(w) if *w < 0.99));
                if complete && after && last {
                    if !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push_str("{}");
                    end = Edge::Other;
                }
            }
            i = next;
        }
        Ok(out)
    }

    /// Contents for places that delimit them themselves.
    fn contents(&self, e: &Exp) -> Res<String> {
        match e {
            Exp::Group(l) => self.row(l),
            e => Ok(self.piece(e)?.map_or(String::new(), |p| p.s)),
        }
    }

    /// An operand: several expressions are put in braces.
    fn operand(&self, e: &Exp) -> Res<String> {
        match e {
            Exp::Group(l) => Ok(format!("{{{}}}", self.row(l)?)),
            e => self.contents(e),
        }
    }

    /// Operand of a script, atomic or in braces.
    fn script(&self, e: &Exp) -> Res<String> {
        let atomic = match e {
            Exp::Num(_) | Exp::Ident(_) | Exp::Func(_) | Exp::Text(..) => true,
            Exp::Sym(c, s) => {
                if s != "∘" && matches!(c, Class::Bin | Class::Rel) {
                    return Ok(format!("{{{{}} {} {{}}}}", symbol_name(s)));
                }
                if s == "⊥" {
                    return Ok("{{} ortho {}}".into());
                }
                true
            }
            Exp::Space(_) => return Ok(format!("{{{}}}", self.contents(e)?.trim())),
            Exp::Styled(Style::Normal, _) => {
                let s = self.contents(e)?;
                return Ok(if s.starts_with('"') {
                    s
                } else {
                    format!("{{{s}}}")
                });
            }
            _ => false,
        };
        let s = self.operand(e)?;
        Ok(if atomic {
            s.trim().to_string()
        } else {
            format!("{{{s}}}")
        })
    }

    fn base(&self, e: &Exp) -> Res<Piece> {
        let p = match e {
            Exp::Ident(s) if s.is_empty() => Piece::same("{}", Edge::Word),
            Exp::Space(_) => return Ok(Piece::same("{}", Edge::Other)),
            Exp::Group(l) if l.is_empty() => return Ok(Piece::same("{}", Edge::Word)),
            Exp::Group(l) if l.len() != 1 => {
                return Ok(Piece::same(self.operand(e)?, Edge::Other));
            }
            Exp::Group(l) => return self.base(&l[0]),
            e => self.piece(e)?.unwrap_or(Piece::same("{}", Edge::Other)),
        };
        Ok(match e {
            Exp::Num(_) | Exp::Ident(_) | Exp::Func(_) | Exp::Text(..) => p,
            Exp::Sym(Class::Open, s) if s != "|" => Piece::new(p.s.trim(), p.start, p.end),
            Exp::Sym(..) => Piece::new(p.s.trim(), Edge::Word, p.end),
            Exp::Fenced { .. } => Piece::same(format!("{{{}}}", p.s), Edge::Braced),
            _ => Piece::same(format!("{{{}}}", p.s), Edge::Other),
        })
    }

    fn piece(&self, e: &Exp) -> Res<Option<Piece>> {
        Ok(Some(match e {
            Exp::Num(s) => Piece::same(s.as_str(), Edge::Word),
            Exp::Ident(s) => {
                let mut c = s.chars();
                match (c.next().and_then(greek), c.next()) {
                    (Some(g), None) => Piece::same(format!("%{g}"), Edge::Greek),
                    _ => Piece::same(s.as_str(), Edge::Word),
                }
            }
            Exp::Func(s) => {
                let known = matches!(
                    s.as_str(),
                    "sin" | "cos" | "cot" | "sinh" | "cosh" | "exp" | "ln" | "log"
                );
                let name = if known {
                    s.clone()
                } else if s.chars().all(char::is_alphabetic) {
                    format!("func {s}")
                } else {
                    format!("func {}", quoted(s))
                };
                Piece::same(name, Edge::Func)
            }
            Exp::Sym(c, s) => symbol(*c, s),
            Exp::Space(w) => {
                let ems = (w + 1e-6).floor();
                if ems >= 1.0 {
                    let blanks = "~".repeat(ems as usize);
                    Piece::same(format!("{blanks} "), Edge::Spaced)
                } else if *w > 1e-6 {
                    Piece::same(" ", Edge::Spaced)
                } else {
                    return Ok(None);
                }
            }
            Exp::Text(style, s) => {
                let q = quoted(s);
                match style {
                    Style::Normal => Piece::same(q, Edge::Other),
                    Style::Bold | Style::BoldRoman => {
                        Piece::new(format!("bold {{{q}}}"), Edge::BoldText, Edge::Other)
                    }
                    Style::Italic => {
                        let body = if s.chars().nth(1).is_some() {
                            format!("{{{s}}}")
                        } else {
                            s.clone()
                        };
                        Piece::new(format!("ital {body}"), Edge::ItalicText, Edge::Other)
                    }
                    Style::Mono => Piece::same(format!("font fixed {q}"), Edge::Other),
                    Style::Sans => Piece::same(format!("font sans {q}"), Edge::Other),
                    st => Piece::new(
                        format!("{} {{{q}}}", attributes(*st)),
                        Edge::BoldText,
                        Edge::Other,
                    ),
                }
            }
            Exp::Styled(style, l) => self.styled(*style, l)?,
            Exp::Group(l) => match l.as_slice() {
                [e] => return self.piece(e),
                l => Piece::same(format!("{{{}}}", self.row(l)?), Edge::Other),
            },
            Exp::Fenced { open, close, body } => {
                let (open, close) = (delimiter(open, false)?, delimiter(close, true)?);
                let mut s = String::new();
                if let [Fence::Exp(Exp::Frac(FracKind::NoBar, a, b))] = body.as_slice() {
                    s = format!(
                        "binom{{{}}}{{{}}}",
                        self.contents(a)?.trim(),
                        self.contents(b)?.trim()
                    );
                } else {
                    let mut run = Vec::new();
                    for f in body {
                        match f {
                            Fence::Exp(e) => run.push(e.clone()),
                            Fence::Middle(m) => {
                                let m = match m.as_str() {
                                    "|" | "∣" | "∥" => "mline",
                                    m => delimiter(m, false)?,
                                };
                                s.push_str(self.list(&run, false)?.trim());
                                run.clear();
                                s.push_str(&format!(" {m} "));
                            }
                        }
                    }
                    s.push_str(self.list(&run, false)?.trim());
                }
                Piece::new(
                    format!("left {open} {} right {close}", s.trim()),
                    Edge::Left,
                    Edge::Right,
                )
            }
            Exp::Frac(kind, a, b) => self.fraction(*kind, a, b)?,
            Exp::Sqrt(a) => Piece::new(
                format!("sqrt {{{}}}", self.operand(a)?),
                Edge::Root,
                Edge::Other,
            ),
            Exp::Root(i, a) => Piece::new(
                format!("nroot {{{}}} {{{}}}", self.operand(i)?, self.operand(a)?),
                Edge::Root,
                Edge::Other,
            ),
            Exp::Scripts { base, sub, sup } => {
                self.scripts(base, sub.as_deref(), sup.as_deref())?
            }
            Exp::Limits {
                movable,
                base,
                under,
                over,
            } => {
                if *movable && !self.display {
                    self.scripts(base, under.as_deref(), over.as_deref())?
                } else {
                    self.limits(base, under.as_deref(), over.as_deref())?
                }
            }
            Exp::Phantom(a) => Piece::same(format!("phantom {}", self.operand(a)?), Edge::Other),
            Exp::Scaled(_, a) => {
                if matches!(&**a, Exp::Sym(_, s) if s == "|") {
                    return Ok(Some(Piece::same("mline", Edge::Other)));
                }
                let mut p = match self.piece(a)? {
                    Some(p) => p,
                    None => return Ok(None),
                };
                p.end = Edge::Other;
                p
            }
            Exp::Boxed(_) | Exp::Cancel(..) => return Err(Stop::Unsupported),
            Exp::Array(aligns, rows) => self.matrix(aligns, rows)?,
        }))
    }

    fn fraction(&self, kind: FracKind, a: &Exp, b: &Exp) -> Res<Piece> {
        let small = match kind {
            FracKind::Text => true,
            FracKind::Display => false,
            FracKind::Normal => !self.display,
            FracKind::NoBar => {
                let s = format!(
                    "binom{{{}}}{{{}}}",
                    self.contents(a)?.trim(),
                    self.contents(b)?.trim()
                );
                return Ok(Piece::same(s, Edge::Other));
            }
        };
        let s = if self.aligned.is_some() {
            let side = |e: &Exp| -> Res<String> {
                Ok(match e {
                    Exp::Group(_) => self.operand(e)?,
                    e => self.script(e)?,
                })
            };
            format!("{{{{alignc {}}} over {{alignc {}}}}}", side(a)?, side(b)?)
        } else {
            format!("{{{} over {}}}", self.operand(a)?, self.operand(b)?)
        };
        let s = if small { format!("size*0.7 {s}") } else { s };
        Ok(Piece::new(s, Edge::Frac, Edge::Other))
    }

    fn scripts(&self, base: &Exp, sub: Option<&Exp>, sup: Option<&Exp>) -> Res<Piece> {
        let large = limits_operator(base).is_some() && matches!(base, Exp::Sym(..));
        // A prime closes the scripts; further ones need another base.
        if let Exp::Scripts {
            base: b,
            sub: inner,
            sup: Some(p),
        } = base
        {
            let ticks = sup.is_some_and(is_prime);
            if is_prime(p) && !ticks && (sup.is_some() || inner.is_none()) {
                let first = if inner.is_some() {
                    inner.as_deref()
                } else {
                    sub
                };
                let mut out = self.scripts(b, first, Some(p))?;
                if let Some(e) = sup {
                    out.s.push_str(&format!(" {{}}^{}", self.script(e)?));
                }
                return Ok(out);
            }
        }
        let mut p = self.attach(self.base(base)?, sub, sup)?;
        if large {
            p.start = Edge::Word;
            p.end = Edge::LargeScript;
        }
        Ok(p)
    }

    fn attach(&self, base: Piece, sub: Option<&Exp>, sup: Option<&Exp>) -> Res<Piece> {
        let stacked = Writer {
            stacked: true,
            ..*self
        };
        let mut s = base.s;
        if let Some(e) = sub {
            s.push_str(&format!("_{}", stacked.script(e)?));
        }
        match sup {
            Some(e) if is_prime(e) => s.push_str(&self.contents(e)?),
            Some(e) => s.push_str(&format!("^{}", stacked.script(e)?)),
            None => {}
        }
        Ok(Piece::new(s, base.start, Edge::Script))
    }

    fn limits(&self, base: &Exp, under: Option<&Exp>, over: Option<&Exp>) -> Res<Piece> {
        let stacked = Writer {
            stacked: true,
            ..*self
        };
        let limit = |e: &Exp| -> Res<String> {
            let s = stacked.contents(e)?;
            let s = s.trim();
            let signed = matches!(e, Exp::Group(l) if matches!(l.first(), Some(Exp::Sym(_, s)) if s == "+" || s == "−"));
            Ok(
                if s.is_empty()
                    || signed
                    || s.contains([',', ';'])
                    || matches!(e, Exp::Group(l) if l.iter().any(|e| matches!(e, Exp::Space(_))))
                {
                    format!("{{{s}}}")
                } else {
                    s.to_string()
                },
            )
        };
        if let Some(op) = limits_operator(base) {
            let mut s = op.to_string();
            if let Some(e) = under {
                s.push_str(&format!(" from {}", limit(e)?));
            }
            if let Some(e) = over {
                s.push_str(&format!(" to {}", limit(e)?));
            }
            let start = match base {
                Exp::Func(_) => Edge::Left,
                _ => Edge::Other,
            };
            return Ok(Piece::new(s, start, Edge::Spaced));
        }
        let mark = |e: Option<&Exp>| match e {
            Some(Exp::Sym(Class::Accent | Class::Over | Class::Under, s)) => Some(s.clone()),
            _ => None,
        };
        if let (None, Some(Exp::Sym(Class::Rel, s))) = (under, over) {
            if s == "→" {
                return Ok(Piece::same(
                    format!("vec {}", self.script(base)?),
                    Edge::Accent,
                ));
            }
        }
        match (mark(under), mark(over)) {
            (None, Some(m)) if under.is_none() => {
                if m == "⏞" || m == "⎴" {
                    return self.brace(base, "overbrace", None);
                }
                let Some(name) = accent(&m) else {
                    return Err(Stop::Unsupported);
                };
                let body = match base {
                    Exp::Sym(_, s) => symbol_name(s).to_string(),
                    b => self.script(b)?,
                };
                return Ok(Piece::same(format!("{name} {body}"), Edge::Accent));
            }
            (Some(m), None) if over.is_none() => match m.as_str() {
                "⏟" | "⎵" => return self.brace(base, "underbrace", None),
                "_" | "\u{332}" => {
                    return Ok(Piece::same(
                        format!("underline {}", self.script(base)?),
                        Edge::Other,
                    ))
                }
                _ => {}
            },
            _ => {}
        }
        if let Exp::Limits {
            movable: false,
            base: inner,
            under: u,
            over: o,
        } = base
        {
            let script = under.or(over);
            if under.is_none() || over.is_none() {
                match (mark(u.as_deref()), mark(o.as_deref())) {
                    (Some(m), None) if m == "⏟" || m == "⎵" => {
                        return self.brace(inner, "underbrace", script)
                    }
                    (None, Some(m)) if m == "⏞" || m == "⎴" => {
                        return self.brace(inner, "overbrace", script)
                    }
                    _ => {}
                }
            } else {
                let name = match (mark(u.as_deref()), mark(o.as_deref())) {
                    (Some(m), None) if m == "⏟" || m == "⎵" => Some("underbrace"),
                    (None, Some(m)) if m == "⏞" || m == "⎴" => Some("overbrace"),
                    _ => None,
                };
                if let Some(name) = name {
                    let p = self.brace(inner, name, None)?;
                    let p = Piece::same(format!("{{{}}}", p.s), Edge::Other);
                    return self.attach(p, under, over);
                }
            }
        }
        let arrow = matches!(base, Exp::Sym(_, s) if matches!(s.as_str(), "→" | "←"));
        if arrow || matches!(base, Exp::Func(_)) {
            let shown =
                |e: Option<&'_ Exp>| !e.is_some_and(|e| matches!(e, Exp::Group(l) if l.is_empty()));
            let (under, over) = (under.filter(|_| shown(under)), over.filter(|_| shown(over)));
            let mut s = match base {
                Exp::Sym(_, s) => symbol_name(s).to_string(),
                b => format!("{{{}}}", self.contents(b)?),
            };
            if let Some(e) = under {
                s.push_str(&format!(" csub {{{}}}", stacked.operand(e)?));
            }
            if let Some(e) = over {
                s.push_str(&format!(" csup {{{}}}", stacked.operand(e)?));
            }
            let start = if arrow { Edge::Arrow } else { Edge::Left };
            return Ok(Piece::new(s, start, Edge::Arrow));
        }
        let raw = matches!(base, Exp::Limits { over: Some(o), .. } if !matches!(**o, Exp::Sym(Class::Accent | Class::Over, _)));
        if under.is_none() || raw {
            return Err(Stop::Unsupported);
        }
        let mut p = self.scripts(base, under, over)?;
        p.end = Edge::Other;
        Ok(p)
    }

    fn brace(&self, base: &Exp, name: &str, script: Option<&Exp>) -> Res<Piece> {
        let mut s = format!("{} {name}", self.operand(base)?.trim());
        if let Some(e) = script {
            s.push(' ');
            s.push_str(&match e {
                Exp::Sym(..) => self.contents(e)?.trim().to_string(),
                e => self.script(e)?,
            });
        }
        Ok(Piece::same(s, Edge::Other))
    }

    fn styled(&self, style: Style, l: &[Exp]) -> Res<Piece> {
        if let (Style::Normal, [e @ (Exp::Styled(..) | Exp::Func(_))]) = (style, l) {
            return Ok(self.piece(e)?.unwrap_or(Piece::same("", Edge::Other)));
        }
        let plain = |l: &[Exp]| -> Option<String> {
            l.iter()
                .map(|e| match e {
                    Exp::Num(s) | Exp::Ident(s) | Exp::Sym(_, s) => Some(s.as_str()),
                    Exp::Space(w) if *w > 0.0 && *w < 0.99 => Some(" "),
                    _ => None,
                })
                .collect()
        };
        let letter = match l {
            [Exp::Ident(s)] => s.chars().nth(1).is_none(),
            _ => false,
        };
        let mut start = Edge::Bold;
        let mut end = Edge::Bold;
        let mut body = String::new();
        match style {
            Style::Normal if !letter => {
                if let Some(s) = plain(l) {
                    return Ok(Piece::same(quoted(&s), Edge::Word));
                }
                end = Edge::Word;
            }
            Style::Normal => end = Edge::Word,
            Style::Sans | Style::Mono => (start, end) = (Edge::Word, Edge::Word),
            Style::DoubleStruck
            | Style::Script
            | Style::BoldScript
            | Style::Fraktur
            | Style::BoldFraktur => {
                body = plain(l).map_or(String::new(), |s| alphabets::styled_str(style, &s));
            }
            _ => {}
        }
        if body.is_empty() {
            body = self.row(l)?;
        }
        let is_foreign = |e: &Exp| matches!(e, Exp::Ident(s) if !s.is_ascii());
        let single = body.chars().count() == 1 || style == Style::Normal && letter;
        let body = if single { body } else { format!("{{{body}}}") };
        let s = match style {
            Style::Bold if !l.iter().any(is_foreign) => format!("bold nitalic {body}"),
            Style::BoldItalic => format!("bold {{ital {body}}}"),
            Style::SansBold => format!("bold {{font sans nitalic {body}}}"),
            Style::SansBoldItalic => format!("bold {{font sans ital {body}}}"),
            st => format!("{} {body}", attributes(st)),
        };
        Ok(Piece::new(s, start, end))
    }

    fn matrix(&self, aligns: &[Align], rows: &[Vec<Vec<Exp>>]) -> Res<Piece> {
        let mixed = aligns.iter().any(|a| *a != Align::Center);
        let mut lines = Vec::with_capacity(rows.len());
        for row in rows {
            // Declared columns always appear, others only where they are used.
            let columns = aligns.len().max(row.len());
            let mut cells = Vec::with_capacity(columns);
            for j in 0..columns {
                let align = match aligns.get(j) {
                    Some(Align::Left) => Some("alignl"),
                    Some(Align::Right) => Some("alignr"),
                    _ if mixed => Some("alignc"),
                    _ => None,
                };
                let w = Writer {
                    stacked: false,
                    aligned: align,
                    ..*self
                };
                let cell = row.get(j).map_or(&[][..], Vec::as_slice);
                let s = match cell {
                    [e @ Exp::Group(_)] if self.stacked => w.operand(e)?,
                    [Exp::Group(l)] => w.row(l)?,
                    l => w.row(l)?,
                };
                let s = match s.trim() {
                    "" => "{}",
                    s => s,
                };
                cells.push(match align {
                    Some(a) => format!("{a} {s}"),
                    None => s.to_string(),
                });
            }
            lines.push(cells.join(" # "));
        }
        Ok(Piece::new(
            match lines.iter().all(String::is_empty) {
                true => "matrix { {} }".to_string(),
                false => format!("matrix {{ {} }}", lines.join(" ## ")),
            },
            Edge::Matrix,
            Edge::Other,
        ))
    }
}

fn append(out: &mut String, p: &Piece, end: Edge) {
    if out.ends_with(' ') {
        out.push_str(p.s.trim_start());
        return;
    }
    let spaced = p.start == Edge::Spaced || end == Edge::Spaced;
    if !out.is_empty() && (spaced || needs_blank(end, p.start)) && !p.s.starts_with(' ') {
        out.push(' ');
    }
    out.push_str(&p.s);
}

fn symbol(class: Class, s: &str) -> Piece {
    let name = symbol_name(s);
    let spaced = |name: &str| Piece::same(format!(" {name} "), Edge::Spaced);
    match s {
        "," | ";" => return Piece::new(format!("{name} "), Edge::Comma, Edge::Spaced),
        "." => return Piece::new(name, Edge::Comma, Edge::Other),
        "\\" => return Piece::same(name, Edge::Other),
        ":=" => return Piece::same(name, Edge::Other),
        ":" => return spaced(name),
        "∧" | "∨" => return Piece::new(format!(" {name}"), Edge::Spaced, Edge::Prefix),
        "!" | "+" | "/" | "∥" | "…" | "⋯" | "⋮" | "⋰" | "⋱" => return spaced(name),
        "∑" | "∫" => return Piece::new(format!("{name} "), Edge::Other, Edge::Spaced),
        "*" => return Piece::same(name, Edge::Other),
        "¬" | "∀" | "∂" | "∃" | "∇" => return Piece::same(name, Edge::Prefix),
        "−" | "-" if !matches!(class, Class::Bin | Class::Rel) => {
            return Piece::new(name, Edge::Other, Edge::Minus)
        }
        _ => {}
    }
    // Letters and digits that were given another class.
    if s.chars().any(|c| c.is_ascii_alphanumeric()) && name == s {
        return Piece::same(quoted(s), Edge::Other);
    }
    match class {
        _ if is_named_operator(s) => spaced(name),
        Class::Op if name.is_ascii() => spaced(name),
        Class::Bin | Class::Rel if name.is_ascii() => spaced(name),
        Class::Open => Piece::new(name, Edge::Open, Edge::Other),
        Class::Close => Piece::new(name, Edge::Other, Edge::Close),
        _ => Piece::same(name, Edge::Other),
    }
}

/// Partner of an opening delimiter that StarMath cannot take literally.
fn matching(l: &[Exp], i: usize) -> Option<(usize, &'static str, &'static str)> {
    let Exp::Sym(class, s) = &l[i] else {
        return None;
    };
    let (partner, open, close) = match s.as_str() {
        "{" => ("}", "lbrace", "rbrace"),
        "|" => ("|", "lline", "rline"),
        "∥" if *class == Class::Open => ("∥", "‖", "‖"),
        "∥" => ("∥", "ldline", "rdline"),
        _ => return None,
    };
    let j = l[i + 1..].iter().position(|e| {
        let e = match e {
            Exp::Scripts { base, .. } if s != "{" => base,
            e => e,
        };
        matches!(e, Exp::Sym(_, s) if s == partner)
    })?;
    Some((i + 1 + j, open, close))
}
