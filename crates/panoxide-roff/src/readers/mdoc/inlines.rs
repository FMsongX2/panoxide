//! Inline macros of mdoc.

use super::{Item, Parser};
use crate::readers::lexer::Mdoc;
use panoxide_core::ast::*;
use panoxide_core::builder::{self, append_inlines, push_inline};
use panoxide_core::util::stringify;
use panoxide_core::Result;

/// How a macro shows its arguments.
#[derive(Clone, Copy)]
enum Style {
    Code(&'static str),
    Span(&'static str),
    Emph,
    Strong,
    Mail,
}

/// Macros that style their arguments, leaving delimiters alone.
fn style(name: &str) -> Option<Style> {
    Some(match name {
        "Ar" | "Fa" | "Ft" | "Va" | "Vt" => Style::Code("variable"),
        "Cd" => Style::Code("Cd"),
        "Cm" => Style::Code("Cm"),
        "Dv" => Style::Code("Dv"),
        "Er" => Style::Code("Er"),
        "Ev" => Style::Code("Ev"),
        "Fd" => Style::Code("Fd"),
        "Ic" => Style::Code("Ic"),
        "Li" => Style::Code("Li"),
        "Ad" => Style::Span("Ad"),
        "An" => Style::Span("An"),
        "Ms" => Style::Span("Ms"),
        "Pa" => Style::Span("Pa"),
        "Sx" => Style::Span("Sx"),
        "Em" => Style::Emph,
        "Sy" => Style::Strong,
        "Mt" => Style::Mail,
        _ => return None,
    })
}

/// Marks around the arguments of an enclosing macro and, for the forms that
/// span lines, the macro ending it.
fn enclosure(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match name {
        "Aq" => ("⟨", "⟩", ""),
        "Bq" | "Op" => ("[", "]", ""),
        "Brq" => ("{", "}", ""),
        "Dq" => ("“", "”", ""),
        "Pq" => ("(", ")", ""),
        "Qq" => ("\"", "\"", ""),
        "Sq" => ("‘", "’", ""),
        "Ao" => ("⟨", "⟩", "Ac"),
        "Bo" => ("[", "]", "Bc"),
        "Oo" => ("[", "]", "Oc"),
        "Bro" => ("{", "}", "Brc"),
        "Do" => ("“", "”", "Dc"),
        "Po" => ("(", ")", "Pc"),
        "Qo" => ("\"", "\"", "Qc"),
        "So" => ("‘", "’", "Sc"),
        _ => return None,
    })
}

fn enclose(open: &str, body: Vec<Inline>, close: &str) -> Vec<Inline> {
    match open {
        "“" => vec![Inline::Quoted(QuoteType::DoubleQuote, body)],
        "‘" => vec![Inline::Quoted(QuoteType::SingleQuote, body)],
        _ => {
            let mut out = vec![Inline::Str(open.into())];
            append_inlines(&mut out, body);
            push_inline(&mut out, Inline::Str(close.into()));
            out
        }
    }
}

pub fn class(name: &str) -> Attr {
    Attr(String::new(), vec![name.into()], vec![])
}

pub fn code(name: &str, text: &str) -> Inline {
    Inline::Code(class(name), text.into())
}

fn standard(name: &str) -> Option<&'static str> {
    let name = name.strip_prefix('-')?;
    let lines = include_str!("../data/mdoc-standards.tsv").lines();
    lines.filter_map(|l| l.split_once('\t')).find(|(n, _)| *n == name).map(|(_, s)| s)
}

fn att_release(version: &str) -> Option<&'static str> {
    Some(match version {
        "v1" => "Version 1 AT&T UNIX",
        "v2" => "Version 2 AT&T UNIX",
        "v3" => "Version 3 AT&T UNIX",
        "v4" => "Version 4 AT&T UNIX",
        "v5" => "Version 5 AT&T UNIX",
        "v6" => "Version 6 AT&T UNIX",
        "v7" => "Version 7 AT&T UNIX",
        "32v" => "Version 7 AT&T UNIX/32V",
        "III" => "AT&T System III UNIX",
        "V" => "AT&T System V UNIX",
        "V.1" => "AT&T System V Release 1 UNIX",
        "V.2" => "AT&T System V Release 2 UNIX",
        "V.3" => "AT&T System V Release 3 UNIX",
        "V.4" => "AT&T System V Release 4 UNIX",
        _ => return None,
    })
}

/// Macros that can start a line within a paragraph.
pub fn is_inline(name: &str) -> bool {
    style(name).is_some()
        || enclosure(name).is_some()
        || matches!(
            name,
            "Ap" | "At"
                | "Bf"
                | "Bk"
                | "Bsx"
                | "Bx"
                | "Dx"
                | "Ek"
                | "Eo"
                | "Ex"
                | "Fl"
                | "Fn"
                | "Fo"
                | "Fx"
                | "In"
                | "Lb"
                | "Lk"
                | "Nm"
                | "No"
                | "Ns"
                | "Nx"
                | "Ox"
                | "Pf"
                | "Ql"
                | "Rs"
                | "Rv"
                | "St"
                | "Tg"
                | "Tn"
                | "Ux"
                | "Xr"
                | "br"
        )
}

/// Whether an argument of a macro line is a macro itself.
pub fn is_callable(line: &str, arg: &str) -> bool {
    let known = |s: &str| {
        style(s).is_some() && s != "Fd"
            || enclosure(s).is_some()
            || matches!(
                s,
                "Ap" | "At" | "Bsx" | "Bx" | "Dx" | "Eo" | "Fl" | "Fn" | "Fo" | "Fx" | "In" | "Lk" | "Nm" | "No" | "Ns"
            )
            || matches!(s, "Nx" | "Ox" | "Pf" | "Ql" | "St" | "Tn" | "Ux" | "Xo" | "Xr" | "Ta" | "En" | "Es" | "Fr" | "Ot")
            || matches!(s, "Ac" | "Bc" | "Brc" | "Dc" | "Ec" | "Fc" | "Oc" | "Pc" | "Qc" | "Sc" | "Xc")
    };
    known(arg) && (known(line) && !matches!(line, "Fo" | "Fd") || matches!(line, "Sh" | "Ss" | "D1" | "Dl" | "It"))
}

impl Parser<'_> {
    /// Joins the parts of a line with spaces, except next to delimiters.
    pub fn join(&self, items: Vec<Item>) -> Vec<Inline> {
        join(items, self.spacing)
    }

    /// Whether only closing delimiters are left on the line.
    fn at_trailing(&mut self) -> bool {
        if self.pos < self.not_trailing || !matches!(self.peek(), Some(Mdoc::Close(_))) {
            return false;
        }
        let rest = &self.toks[self.pos..];
        let n = rest.iter().position(|t| !matches!(t, Mdoc::Close(_))).unwrap_or(rest.len());
        let trailing = matches!(rest.get(n), None | Some(Mdoc::Eol));
        if !trailing {
            self.not_trailing = self.pos + n;
        }
        trailing
    }

    /// The rest of a line up to its end or a macro that cannot be used here.
    /// In lines starting with an inline macro (`attach`), closing delimiters
    /// stick to any macro before them.
    pub fn rest(&mut self, out: &mut Vec<Item>, attach: bool) -> Result<()> {
        loop {
            match self.peek() {
                Some(Mdoc::Macro(name)) if is_inline(name) => {
                    self.inline_macro(out)?;
                    if !attach && matches!(self.peek(), Some(Mdoc::Close(_))) {
                        self.detached(out);
                    }
                }
                _ => match self.word() {
                    Some(i) => out.push(i),
                    None => return Ok(()),
                },
            }
        }
    }

    /// One argument that is not a macro.
    fn word(&mut self) -> Option<Item> {
        let item = match self.peek()? {
            Mdoc::Lit(s) => Item::new(vec![Inline::Str(s.clone())]),
            Mdoc::Middle(s) => Item::new(vec![Inline::Str(s.clone())]),
            Mdoc::Open(s) => {
                let right = !matches!(self.toks.get(self.pos + 1), Some(Mdoc::Macro(_)));
                Item { right, ..Item::new(vec![Inline::Str(s.clone())]) }
            }
            Mdoc::Close(s) => Item { left: true, ..Item::new(vec![Inline::Str(s.clone())]) },
            _ => return None,
        };
        self.pos += 1;
        Some(item)
    }

    /// Delimiters going in front of what a macro produces.
    pub fn opening(&mut self, out: &mut Vec<Item>) {
        self.open_delimiters(out);
        while matches!(self.peek(), Some(Mdoc::Middle(_))) {
            out.extend(self.word());
        }
    }

    pub fn open_delimiters(&mut self, out: &mut Vec<Item>) {
        while matches!(self.peek(), Some(Mdoc::Open(_))) {
            out.extend(self.word().map(|i| Item { right: true, ..i }));
        }
    }

    /// The same for macros that do not set `|` apart.
    fn tight_opening(&mut self, out: &mut Vec<Item>) {
        let start = out.len();
        self.opening(out);
        out[start..].iter_mut().for_each(|i| i.right = true);
    }

    /// Delimiters right after a macro: closing ones, with `|` before them if
    /// there is one.
    fn attached(&mut self, out: &mut Vec<Item>) {
        if matches!(self.peek(), Some(Mdoc::Middle(_))) {
            out.extend(self.word());
        }
        while matches!(self.peek(), Some(Mdoc::Close(_))) {
            out.extend(self.word());
        }
    }

    /// Consecutive ordinary arguments.
    fn literals(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(Mdoc::Lit(s)) = self.peek() {
            out.push(s.clone());
            self.pos += 1;
        }
        out
    }

    fn literal(&mut self) -> Result<String> {
        match self.peek() {
            Some(Mdoc::Lit(s)) => {
                self.pos += 1;
                Ok(s.clone())
            }
            _ => self.unexpected(),
        }
    }

    /// Any argument, taken as text.
    fn raw(&mut self) -> Option<String> {
        let (Mdoc::Lit(s) | Mdoc::Open(s) | Mdoc::Middle(s) | Mdoc::Close(s) | Mdoc::Macro(s)) = self.peek()? else {
            return None;
        };
        self.pos += 1;
        Some(s.clone())
    }

    /// A delimiter that stands apart from the macro before it.
    fn detached(&mut self, out: &mut Vec<Item>) {
        if self.enclosing && self.at_trailing() {
            return;
        }
        match self.peek() {
            Some(Mdoc::Close(_)) => out.extend(self.word().map(|i| Item { left: false, ..i })),
            Some(Mdoc::Middle(_)) => self.middle(out),
            _ => {}
        }
    }

    /// `|` with a space after it, even at the end.
    fn middle(&mut self, out: &mut Vec<Item>) {
        out.extend(self.word());
        out.push(Item::glue(if self.spacing { vec![Inline::Space] } else { vec![] }));
    }

    fn words(&self, words: &[String]) -> Vec<Inline> {
        self.join(words.iter().map(|s| Item::new(vec![Inline::Str(s.clone())])).collect())
    }

    /// Applies a style to every run of arguments between delimiters.
    fn styled(&mut self, name: &str, style: Style, out: &mut Vec<Item>) {
        let default = match name {
            "Ar" => Some("file ..."),
            "Mt" | "Pa" => Some("~"),
            _ => None,
        };
        let show = |p: &Self, words: &[String]| match style {
            Style::Code(c) => code(c, &words.join(if p.spacing { " " } else { "" })),
            Style::Span(c) => Inline::Span(class(c), p.words(words)),
            Style::Emph => Inline::Emph(p.words(words)),
            Style::Strong => Inline::Strong(p.words(words)),
            Style::Mail => {
                let url = format!("mailto:{}", words.join(if p.spacing { " " } else { "" }));
                Inline::Link(Attr::empty(), p.words(words), Target(url, String::new()))
            }
        };
        let first = out.len();
        self.opening(out);
        let mut group = first;
        loop {
            let words = self.literals();
            if !words.is_empty() {
                out.push(Item::new(vec![show(self, &words)]));
            } else {
                // Only delimiters bring out the default.
                let close = out.len() == first && matches!(self.peek(), Some(Mdoc::Close(_)));
                if out.len() == group && !close {
                    break;
                }
                out.push(Item::new(default.map(|d| show(self, &[d.into()])).into_iter().collect()));
            }
            self.after_group(out);
            group = out.len();
            self.opening(out);
        }
        if out.len() == first {
            out.push(Item::new(vec![]));
        }
    }

    /// Delimiters between runs of arguments.
    fn after_group(&mut self, out: &mut Vec<Item>) {
        let empty = matches!(out.as_slice(), [i] if i.inlines.is_empty());
        let start = out.len();
        self.attached(out);
        // Without arguments before it, a delimiter stands apart.
        if let Some(i) = out.get_mut(start).filter(|_| empty) {
            i.left = false;
        }
    }

    fn flags(&mut self, out: &mut Vec<Item>) -> Result<()> {
        let opened = matches!(self.peek(), Some(Mdoc::Open(_)));
        if opened {
            self.opening(out);
        }
        let mut dashes = String::from("-");
        while matches!(self.peek(), Some(Mdoc::Macro(m)) if m == "Fl") {
            dashes.push('-');
            self.pos += 1;
        }
        match self.peek() {
            Some(Mdoc::Lit(_)) | None => {}
            Some(Mdoc::Macro(m)) if !is_inline(m) => out.push(Item::new(vec![])),
            Some(Mdoc::Macro(_)) => {
                let right = !opened;
                out.push(Item { right, ..Item::new(vec![code("Fl", &dashes)]) });
                // The dash sticks to the first macro that produces anything.
                while right && matches!(self.peek(), Some(Mdoc::Macro(m)) if is_inline(m)) {
                    let start = out.len();
                    self.inline_macro(out)?;
                    if out[start..].iter().any(|i| !i.inlines.is_empty()) {
                        if let Some(i) = out.get_mut(start) {
                            i.left = true;
                        }
                        break;
                    }
                    out.truncate(start);
                }
                return Ok(());
            }
            Some(_) => out.push(Item::new(vec![code("Fl", &dashes)])),
        }
        loop {
            while let Some(Mdoc::Lit(s)) = self.peek() {
                self.pos += 1;
                out.push(Item::new(vec![code("Fl", &format!("{dashes}{s}"))]));
                dashes.truncate(1);
            }
            self.after_group(out);
            let start = out.len();
            self.opening(out);
            if matches!(self.peek(), Some(Mdoc::Lit(_))) {
                continue;
            }
            if out.len() == start {
                return Ok(());
            }
            out.push(Item::new(vec![code("Fl", "-")]));
        }
    }

    /// Lines up to a closing macro, which is consumed.
    pub fn until(&mut self, close: &str, out: &mut Vec<Inline>) -> Result<()> {
        let enclosing = std::mem::replace(&mut self.enclosing, false);
        // The rest of the line with the opening macro.
        let mut line = Vec::new();
        if matches!(self.peek(), Some(Mdoc::Middle(_))) {
            self.middle(&mut line);
        }
        self.rest(&mut line, true)?;
        if line.is_empty() {
            let next = self.toks.get(self.pos + usize::from(self.peek() == Some(&Mdoc::Eol)));
            if matches!(next, Some(Mdoc::Macro(m)) if m == close) {
                self.pos += 1;
                return self.unexpected();
            }
        }
        let nothing = line.is_empty();
        let mut parts = vec![self.inline_lines(line)?];
        // Nothing and what follows `.Sm off` are still two parts.
        let blank = nothing && parts[0].inlines.is_empty() && self.at_spacing_off();
        while self.macro_name() != Some(close) {
            let Some(i) = self.lines(false)? else { return self.unexpected() };
            parts.push(i);
        }
        self.pos += 1;
        self.enclosing = enclosing;
        *out = self.join(parts);
        if blank && self.spacing && !out.is_empty() {
            out.insert(0, Inline::Space);
        }
        Ok(())
    }

    /// Whether one of the `.Sm` lines here turns spacing off.
    fn at_spacing_off(&self) -> bool {
        let mut toks = &self.toks[self.pos..];
        let mut spacing = self.spacing;
        while let [Mdoc::Macro(m), rest @ ..] = toks {
            if m != "Sm" {
                return false;
            }
            (spacing, toks) = match rest {
                [Mdoc::Lit(s), Mdoc::Eol, rest @ ..] => (s == "on", rest),
                [Mdoc::Eol, rest @ ..] => (!spacing, rest),
                _ => return false,
            };
            if !spacing {
                return true;
            }
        }
        false
    }

    /// An inline macro and its arguments.
    pub fn inline_macro(&mut self, out: &mut Vec<Item>) -> Result<()> {
        let Some(Mdoc::Macro(name)) = self.peek() else { return Ok(()) };
        self.enter()?;
        self.pos += 1;
        if let Some(style) = style(name) {
            if name == "An" {
                if let Some(Mdoc::Lit(s)) = self.peek() {
                    if s == "-split" || s == "-nosplit" {
                        self.split_authors = s == "-split";
                        self.pos += 1;
                        self.depth -= 1;
                        return Ok(());
                    }
                }
                if self.split_authors {
                    out.push(Item::glue(vec![Inline::LineBreak]));
                }
            }
            self.styled(name, style, out);
        } else if let Some((open, close, end)) = enclosure(name) {
            if end.is_empty() {
                self.opening(out);
                let body = self.enclosed()?;
                out.push(Item::new(enclose(open, body, close)));
            } else {
                self.open_delimiters(out);
                let mut body = Vec::new();
                self.until(end, &mut body)?;
                out.push(Item::new(enclose(open, body, close)));
            }
        } else {
            self.other_macro(name, out)?;
        }
        self.depth -= 1;
        Ok(())
    }

    /// Arguments of a macro enclosing the rest of its line. Closing delimiters
    /// at the end of the line are left over.
    pub fn enclosed(&mut self) -> Result<Vec<Inline>> {
        let enclosing = std::mem::replace(&mut self.enclosing, true);
        let mut items = Vec::new();
        while !self.at_trailing() {
            match self.peek() {
                Some(Mdoc::Macro(m)) if is_inline(m) => {
                    self.inline_macro(&mut items)?;
                    if matches!(self.peek(), Some(Mdoc::Close(_))) {
                        self.detached(&mut items);
                    }
                }
                Some(Mdoc::Middle(_)) => self.middle(&mut items),
                Some(Mdoc::Macro(m)) if m == "Ta" => break,
                Some(Mdoc::Macro(_)) => return self.unexpected(),
                Some(Mdoc::Open(_)) => {
                    // The last run of arguments stays apart.
                    let right = match self.toks.get(self.pos + 1) {
                        Some(Mdoc::Lit(_)) => {
                            let rest = self.toks[self.pos + 2..].iter();
                            let rest = rest.skip_while(|t| matches!(t, Mdoc::Lit(_)));
                            let mut rest = rest.skip_while(|t| matches!(t, Mdoc::Close(_)));
                            !matches!(rest.next(), None | Some(Mdoc::Eol))
                        }
                        Some(Mdoc::Macro(_)) => false,
                        _ => true,
                    };
                    items.extend(self.word().map(|i| Item { right, ..i }));
                }
                _ => match self.word() {
                    Some(i) => items.push(i),
                    None => break,
                },
            }
        }
        self.enclosing = enclosing;
        Ok(self.join(items))
    }

    fn system(&mut self, name: &str, out: &mut Vec<Item>) {
        self.opening(out);
        let mut text = vec![Inline::Str(name.into())];
        if let Some(Mdoc::Lit(version)) = self.peek() {
            text.extend([Inline::Space, Inline::Str(version.clone())]);
            self.pos += 1;
        }
        out.push(Item::new(text));
        self.attached(out);
    }

    fn other_macro(&mut self, name: &str, out: &mut Vec<Item>) -> Result<()> {
        match name {
            "Ap" => out.push(Item { reach: true, ..Item::glue(vec![Inline::Str("'".into())]) }),
            "At" => {
                self.opening(out);
                let release = match self.peek() {
                    Some(Mdoc::Lit(v)) => att_release(v),
                    _ => None,
                };
                self.pos += usize::from(release.is_some());
                out.push(Item::new(builder::text(release.unwrap_or("AT&T UNIX"))));
                self.attached(out);
            }
            "Bsx" => self.system("BSD/OS", out),
            "Dx" => self.system("DragonFly", out),
            "Fx" => self.system("FreeBSD", out),
            "Nx" => self.system("NetBSD", out),
            "Ox" => self.system("OpenBSD", out),
            "Bx" => {
                self.opening(out);
                let mut text = String::from("BSD");
                if let Some(Mdoc::Lit(v)) = self.peek() {
                    text.insert_str(0, v);
                    self.pos += 1;
                    if let Some(Mdoc::Lit(v)) = self.peek() {
                        text.push('-');
                        title_case(v, &mut text);
                        self.pos += 1;
                    }
                }
                out.push(Item::new(vec![Inline::Str(text)]));
                self.attached(out);
            }
            "Ux" => {
                out.push(Item::new(vec![Inline::Str("UNIX".into())]));
                self.detached(out);
            }
            "Lb" => {
                let lib = self.literal()?;
                let quoted = Inline::Quoted(QuoteType::DoubleQuote, vec![Inline::Str(lib)]);
                out.push(Item::new(vec![Inline::Str("library".into()), Inline::Space, quoted]));
                self.detached(out);
            }
            "St" => {
                let text = standard(&self.literal()?).map(builder::text);
                out.extend(text.map(Item::new));
                self.detached(out);
            }
            "Bk" | "Ek" | "Tg" => {
                self.skip_arguments();
                out.push(Item::new(vec![]));
            }
            "br" => {
                self.end_of_line()?;
                out.push(Item::glue(vec![Inline::LineBreak]));
            }
            "Eo" => {
                let Some(open) = self.raw() else { return self.unexpected() };
                let mut body = Vec::new();
                self.until("Ec", &mut body)?;
                let Some(close) = self.raw() else { return self.unexpected() };
                out.push(Item::new(enclose(&open, body, &close)));
                self.detached(out);
            }
            "Bf" => {
                let kind = self.literal()?;
                if !matches!(kind.as_str(), "-emphasis" | "Em" | "-literal" | "Li" | "-symbolic" | "Sy") {
                    self.pos -= 1;
                    return self.unexpected();
                }
                self.end_of_line()?;
                let mut body = Vec::new();
                if matches!(self.peek(), Some(Mdoc::Macro(m)) if m == "Ef") {
                    return self.unexpected();
                }
                self.until("Ef", &mut body)?;
                out.push(Item::new(vec![match kind.as_str() {
                    "-emphasis" | "Em" => Inline::Emph(body),
                    "-symbolic" | "Sy" => Inline::Strong(body),
                    _ => Inline::Code(Attr::empty(), stringify(&body)),
                }]));
            }
            "Fl" => self.flags(out)?,
            "Nm" => {
                self.opening(out);
                let words = self.literals();
                let text = if words.is_empty() {
                    self.name.clone().unwrap_or_default()
                } else {
                    words.join(if self.spacing { " " } else { "" })
                };
                out.push(Item::new(vec![code("Nm", &text)]));
                self.attached(out);
            }
            "No" | "Tn" => {
                let start = out.len();
                while let Some(i) = self.word() {
                    out.push(if out.len() == start { Item { left: false, ..i } } else { i });
                }
                if out.len() == start {
                    out.push(Item::new(vec![]));
                }
            }
            "Ns" => {
                if matches!(self.peek(), None | Some(Mdoc::Eol)) {
                    if matches!(
                        self.toks.get(self.pos.wrapping_sub(2)),
                        None | Some(Mdoc::Eol | Mdoc::Text(_) | Mdoc::Blank)
                    ) {
                        return self.unexpected();
                    }
                } else {
                    out.push(Item::glue(vec![]));
                    if matches!(self.peek(), Some(Mdoc::Middle(_))) {
                        self.middle(out);
                    }
                }
            }
            "Pf" => {
                let text = self.raw().unwrap_or_default();
                out.push(Item { right: true, reach: true, ..Item::new(vec![Inline::Str(text)]) });
            }
            "In" => {
                self.tight_opening(out);
                let file = self.literal()?;
                out.push(Item::new(vec![code("In", &format!("<{file}>"))]));
                self.attached(out);
            }
            "Lk" => {
                self.tight_opening(out);
                let url = self.literal()?;
                let mut label = Vec::new();
                loop {
                    // Delimiters before the end or a macro come after the link.
                    let rest = self.toks[self.pos..].iter();
                    let mut rest = rest.skip_while(|t| matches!(t, Mdoc::Close(_)));
                    if matches!(rest.next(), None | Some(Mdoc::Eol | Mdoc::Macro(_))) {
                        break;
                    }
                    let left = match self.peek() {
                        Some(Mdoc::Middle(_)) => self.toks.get(self.pos + 1) == Some(&Mdoc::Eol),
                        t => matches!(t, Some(Mdoc::Close(_))),
                    };
                    match self.word() {
                        Some(i) => label.push(Item { left, ..i }),
                        None => break,
                    }
                }
                let mut text = self.join(label);
                if text.is_empty() {
                    text.push(Inline::Str(url.clone()));
                }
                out.push(Item::new(vec![Inline::Link(Attr::empty(), text, Target(url, String::new()))]));
                self.attached(out);
            }
            "Xr" => {
                self.opening(out);
                let page = self.literal()?;
                let section = self.literal()?;
                let text = vec![Inline::Str(format!("{page}({section})"))];
                out.push(Item::new(vec![Inline::Span(class("Xr"), text)]));
                self.attached(out);
            }
            "Ql" => {
                self.opening(out);
                let body = self.enclosed()?;
                out.push(Item::new(vec![code("Ql", &stringify(&body))]));
            }
            "Fn" => {
                self.opening(out);
                let name = self.literal()?;
                let args = self.literals().iter().map(|a| vec![code("variable", a)]).collect();
                out.push(Item::new(function(&name, args)));
                self.attached(out);
            }
            "Fo" => {
                let name = self.literal()?;
                self.end_of_line()?;
                let mut args = Vec::new();
                loop {
                    match self.peek() {
                        Some(Mdoc::Macro(m)) if m == "Fa" => {
                            let mut items = Vec::new();
                            self.inline_macro(&mut items)?;
                            args.push(self.join(items));
                            self.end_of_line()?;
                        }
                        Some(Mdoc::Macro(m)) if m == "Fc" => {
                            self.pos += 1;
                            break;
                        }
                        _ => return self.unexpected(),
                    }
                }
                out.push(Item::new(function(&name, args)));
                self.detached(out);
            }
            "Ex" => {
                let names = self.standard_names()?;
                let shown = names.iter().map(|n| vec![code("Nm", n)]).collect();
                let mut text = vec![Inline::Str("The".into()), Inline::Space];
                match names.len() {
                    0 => {
                        if let Some(n) = &self.name {
                            text.extend([code("Nm", n), Inline::Space]);
                        }
                    }
                    _ => {
                        text.extend(enumeration(shown));
                        text.push(Inline::Space);
                    }
                }
                append_inlines(
                    &mut text,
                    builder::text(if names.len() > 1 { "utilities exit" } else { "utility exits" }),
                );
                append_inlines(&mut text, builder::text(" 0 on success, and >0 if an error occurs."));
                out.push(Item::new(text));
            }
            "Rv" => {
                let names = self.standard_names()?;
                let shown = names.iter().map(|n| vec![code("Fn", n), Inline::Str("()".into())]).collect();
                let mut text = Vec::new();
                if names.is_empty() {
                    text = builder::text("Upon successful completion, the value 0 is returned;");
                } else {
                    text.extend([Inline::Str("The".into()), Inline::Space]);
                    text.extend(enumeration(shown));
                    append_inlines(
                        &mut text,
                        builder::text(if names.len() > 1 { " functions return" } else { " function returns" }),
                    );
                    append_inlines(&mut text, builder::text(" the value 0 if successful;"));
                }
                append_inlines(
                    &mut text,
                    builder::text(" otherwise the value -1 is returned and the global variable"),
                );
                text.push(code("variable", "errno"));
                append_inlines(&mut text, builder::text("is set to indicate the error."));
                out.push(Item::new(text));
            }
            "Rs" => self.reference(out)?,
            _ => return self.unexpected(),
        }
        Ok(())
    }

    /// The names after `-std`, which take up the whole line.
    fn standard_names(&mut self) -> Result<Vec<String>> {
        if self.literal()? != "-std" {
            self.pos -= 1;
            return self.unexpected();
        }
        let names = self.literals();
        if self.peek() != Some(&Mdoc::Eol) {
            return self.unexpected();
        }
        Ok(names)
    }

    /// A bibliographic reference, whose fields are put in a fixed order.
    fn reference(&mut self, out: &mut Vec<Item>) -> Result<()> {
        const ORDER: &str = "ATBIJRNVUPQCDO";
        self.end_of_line()?;
        let mut fields: Vec<(usize, Vec<Inline>)> = Vec::new();
        loop {
            let Some(Mdoc::Macro(m)) = self.peek() else { return self.unexpected() };
            if m == "Re" && !fields.is_empty() {
                self.pos += 1;
                if self.peek() != Some(&Mdoc::Eol) {
                    return self.unexpected();
                }
                break;
            }
            let Some(rank) = m.strip_prefix('%').and_then(|f| ORDER.find(f)) else { return self.unexpected() };
            self.pos += 1;
            let words = self.literals();
            self.end_of_line()?;
            fields.push((rank, builder::text(&words.join(" "))));
        }
        // Later fields of a kind come first.
        fields.reverse();
        fields.sort_by_key(|(rank, _)| *rank);
        let mut text = Vec::new();
        let last = fields.len() - 1;
        for (i, (_, field)) in fields.into_iter().enumerate() {
            append_inlines(&mut text, field);
            push_inline(&mut text, Inline::Str(if i == last { "." } else { "," }.into()));
            if i < last {
                text.push(Inline::Space);
            }
        }
        out.push(Item::new(text));
        Ok(())
    }
}

/// Capitalizes the first letter of every word.
fn title_case(s: &str, out: &mut String) {
    let mut start = true;
    for c in s.chars() {
        if start && c.is_alphabetic() {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        start = !c.is_alphabetic() && (start || c.is_whitespace());
    }
}

/// `a`, `a and b` or `a, b, and c`.
fn enumeration(items: Vec<Vec<Inline>>) -> Vec<Inline> {
    let n = items.len();
    let mut out = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            if n > 2 {
                push_inline(&mut out, Inline::Str(",".into()));
            }
            out.push(Inline::Space);
            if i == n - 1 {
                out.extend([Inline::Str("and".into()), Inline::Space]);
            }
        }
        out.extend(item);
    }
    out
}

fn function(name: &str, args: Vec<Vec<Inline>>) -> Vec<Inline> {
    let mut out = vec![code("Fn", name), Inline::Str("(".into())];
    for (i, a) in args.into_iter().enumerate() {
        if i > 0 {
            out.extend([Inline::Str(",".into()), Inline::Space]);
        }
        append_inlines(&mut out, a);
    }
    push_inline(&mut out, Inline::Str(")".into()));
    out
}

/// Adds a line of a run of lines. Only what `.Pf` and `.Ap` produce sticks to
/// what is on the next line, and only `.Ap` to what is on the line before.
pub fn add_line(group: &mut Vec<Item>, line: Vec<Item>) {
    if !group.is_empty() {
        let last = group.iter().rev().find(|i| !i.is_no_space());
        if !last.is_some_and(|i| i.reach) {
            group.push(Item { line_break: true, ..Item::new(vec![]) });
        }
    }
    let skip = line.iter().take_while(|i| i.is_no_space()).count();
    group.extend(line.into_iter().skip(skip));
}

pub fn join(items: Vec<Item>, spacing: bool) -> Vec<Inline> {
    let mut out = Vec::new();
    // Whether a space comes before the next item, and whether it is there to
    // stay because something empty came after it.
    let (mut space, mut fixed) = (false, false);
    for item in items {
        if item.line_break {
            fixed &= space;
            space = true;
            continue;
        }
        if item.left && !fixed {
            space = false;
        }
        if item.inlines.is_empty() {
            fixed = space && !item.right;
            space |= !item.right;
            continue;
        }
        if spacing && space && !out.is_empty() {
            push_inline(&mut out, Inline::Space);
        }
        (space, fixed) = (!item.right, false);
        append_inlines(&mut out, item.inlines);
    }
    out
}
