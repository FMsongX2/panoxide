//! Paragraph and character styles with inheritance.

use crate::dom::{Elem, Ns};
use crate::package::for_each_child;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertAlign {
    Super,
    Sub,
    Baseline,
}

/// Character formatting; `None` means "not specified here".
#[derive(Debug, Clone, Default)]
pub struct RunProps {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    /// Bold and italic for complex scripts, used by right-to-left and complex script runs.
    pub bold_cs: Option<bool>,
    pub italic_cs: Option<bool>,
    pub small_caps: Option<bool>,
    pub strike: Option<bool>,
    pub double_strike: Option<bool>,
    pub rtl: Option<bool>,
    pub complex_script: Option<bool>,
    pub vert_align: Option<VertAlign>,
    pub underline: Option<bool>,
    pub highlight: Option<bool>,
}

impl RunProps {
    pub fn parse(rpr: &Elem) -> Self {
        let flag = |name| rpr.child(Ns::W, name).and_then(on_off);
        RunProps {
            bold: flag("b"),
            italic: flag("i"),
            bold_cs: flag("bCs"),
            italic_cs: flag("iCs"),
            small_caps: flag("smallCaps"),
            strike: flag("strike"),
            double_strike: flag("dstrike"),
            rtl: flag("rtl"),
            complex_script: flag("cs"),
            vert_align: rpr.child(Ns::W, "vertAlign").and_then(|e| match e.val()? {
                "superscript" => Some(VertAlign::Super),
                "subscript" => Some(VertAlign::Sub),
                _ => Some(VertAlign::Baseline),
            }),
            underline: rpr.child(Ns::W, "u").and_then(|e| e.val()).map(|v| v == "single"),
            highlight: rpr.child(Ns::W, "highlight").and_then(|e| e.val()).map(|v| v != "none"),
        }
    }

    pub fn inherit(&mut self, base: &RunProps) {
        fn fill<T: Copy>(a: &mut Option<T>, b: Option<T>) {
            *a = a.or(b);
        }
        fill(&mut self.bold, base.bold);
        fill(&mut self.italic, base.italic);
        fill(&mut self.bold_cs, base.bold_cs);
        fill(&mut self.italic_cs, base.italic_cs);
        fill(&mut self.small_caps, base.small_caps);
        fill(&mut self.strike, base.strike);
        fill(&mut self.double_strike, base.double_strike);
        fill(&mut self.rtl, base.rtl);
        fill(&mut self.complex_script, base.complex_script);
        fill(&mut self.vert_align, base.vert_align);
        fill(&mut self.underline, base.underline);
        fill(&mut self.highlight, base.highlight);
    }
}

/// An on/off property: present without a value means on.
pub fn on_off(e: &Elem) -> Option<bool> {
    match e.val() {
        None | Some("1" | "true" | "on") => Some(true),
        Some("0" | "false" | "off") => Some(false),
        Some(_) => None,
    }
}

/// Character style with everything inherited from its ancestors.
#[derive(Debug, Clone)]
pub struct CharStyle {
    pub name: String,
    pub props: RunProps,
    /// The style is, or is based on, "Verbatim Char".
    pub verbatim: bool,
}

/// Indentation in twips; `left` minus `hanging` is where the first line starts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Indent {
    pub left: Option<i64>,
    pub hanging: Option<i64>,
}

impl Indent {
    pub fn parse(ppr: &Elem) -> Option<Self> {
        let ind = ppr.child(Ns::W, "ind")?;
        let get = |n| ind.attr(Ns::W, n).and_then(|v| v.parse().ok()).filter(|&v: &i64| v >= 0);
        Some(Indent { left: get("left").or_else(|| get("start")), hanging: get("hanging") })
    }

    /// Takes what is missing from the indentation of the style.
    pub fn or(self, style: Self) -> Self {
        Indent { left: self.left.or(style.left), hanging: self.hanging.or(style.hanging) }
    }

    pub fn first_line(&self) -> i64 {
        self.left.unwrap_or(0).saturating_sub(self.hanging.unwrap_or(0))
    }
}

/// Reference to a list level: `w:numId` and `w:ilvl`.
#[derive(Debug, Clone, PartialEq)]
pub struct NumRef {
    pub num: String,
    pub level: String,
}

impl NumRef {
    pub fn parse(ppr: &Elem) -> Option<Self> {
        let num_pr = ppr.child(Ns::W, "numPr")?;
        let num = num_pr.child(Ns::W, "numId")?.val()?.to_string();
        let level = num_pr.child(Ns::W, "ilvl").and_then(|e| e.val()).unwrap_or("0").to_string();
        Some(NumRef { num, level })
    }
}

/// Paragraph style with everything inherited from its ancestors.
#[derive(Debug, Clone, Default)]
pub struct ParStyle {
    pub name: String,
    /// Heading level; the flag tells whether it was inherited.
    pub heading: Option<(i64, bool)>,
    pub quote: bool,
    pub code: bool,
    pub compact: bool,
    pub caption: bool,
    pub indent: Option<Indent>,
    pub num: Option<NumRef>,
}

/// `heading 3` in any case.
fn heading_level(name: &str) -> Option<i64> {
    let digits = name.get(..8).filter(|p| p.eq_ignore_ascii_case("heading ")).map(|_| &name[8..])?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&n| n > 0)
}

fn is_any(name: &str, names: &[&str]) -> bool {
    names.iter().any(|n| name.eq_ignore_ascii_case(n))
}

#[derive(Debug, Default)]
pub struct Styles {
    pub paragraph: HashMap<String, ParStyle>,
    pub character: HashMap<String, CharStyle>,
}

struct Raw<S> {
    id: String,
    base: Option<String>,
    style: S,
}

impl Styles {
    pub fn parse(src: Option<&str>) -> Self {
        let (mut pars, mut chars) = (Vec::new(), Vec::new());
        for_each_child(src, |e| {
            if !e.is(Ns::W, "style") {
                return;
            }
            let val = |n| e.child(Ns::W, n).and_then(|c| c.val());
            let Some(id) = e.attr(Ns::W, "styleId") else { return };
            let name = val("name").unwrap_or(id).to_string();
            let (id, base) = (id.to_string(), val("basedOn").map(String::from));
            match e.attr(Ns::W, "type") {
                Some("paragraph") => {
                    let ppr = e.child(Ns::W, "pPr");
                    let style = ParStyle {
                        heading: heading_level(&name).map(|n| (n, false)),
                        quote: is_any(&name, &["quote", "intense quote", "block text", "block quote"]),
                        code: is_any(&name, &["source code"]),
                        compact: is_any(&name, &["compact"]),
                        caption: is_any(&name, &["caption", "table caption", "image caption"]),
                        indent: ppr.and_then(Indent::parse),
                        num: ppr.and_then(NumRef::parse),
                        name,
                    };
                    pars.push(Raw { id, base, style });
                }
                Some("character") => {
                    let rpr = e.child(Ns::W, "rPr");
                    // Links are not formatted beyond being links.
                    let is_link = is_any(&name, &["hyperlink"]);
                    let style = CharStyle {
                        props: rpr.filter(|_| !is_link).map(RunProps::parse).unwrap_or_default(),
                        verbatim: is_any(&name, &["verbatim char"]),
                        name,
                    };
                    // Without run properties of its own a style inherits nothing.
                    chars.push((rpr.is_some(), Raw { id, base, style }));
                }
                _ => {}
            }
        });
        let inherits: HashSet<String> = chars.iter().filter(|(i, _)| *i).map(|(_, r)| r.id.clone()).collect();
        Styles {
            paragraph: resolve(pars, |_, s, base: &ParStyle| {
                s.heading = s.heading.or(base.heading.map(|(n, _)| (n, true)));
                s.quote |= base.quote;
                s.code |= base.code;
                s.compact |= base.compact;
                s.caption |= base.caption;
                s.indent = s.indent.or(base.indent);
                s.num = s.num.take().or_else(|| base.num.clone());
            }),
            character: resolve(chars.into_iter().map(|(_, r)| r).collect(), |id, s, base: &CharStyle| {
                if inherits.contains(id) {
                    s.props.inherit(&base.props);
                    s.verbatim |= base.verbatim;
                }
            }),
        }
    }
}

/// Resolves styles from the roots of the inheritance tree downwards; styles
/// based on a missing style or on themselves are dropped.
fn resolve<S>(raw: Vec<Raw<S>>, merge: impl Fn(&str, &mut S, &S)) -> HashMap<String, S> {
    let mut children: HashMap<String, Vec<(String, S)>> = HashMap::new();
    // Of styles with the same id, the last one counts.
    let mut queue = VecDeque::new();
    for r in raw {
        match r.base {
            None => queue.push_back((r.id, r.style)),
            Some(base) => children.entry(base).or_default().push((r.id, r.style)),
        }
    }
    let mut done = HashMap::new();
    while let Some((id, style)) = queue.pop_front() {
        for (child, mut s) in children.remove(&id).unwrap_or_default() {
            merge(&child, &mut s, &style);
            queue.push_back((child, s));
        }
        done.insert(id, style);
    }
    done
}
