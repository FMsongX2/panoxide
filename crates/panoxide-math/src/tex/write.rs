//! Expression tree to TeX.

use crate::ast::{alternates, Align, Class, Exp, Fence, FracKind, Strike, Style};
use crate::symbols;
use crate::tex_tables::{TEX_ACCENTS, TEX_COMPOUND, TEX_NAMES};

pub fn write(exps: &[Exp]) -> String {
    match exps {
        [Exp::Group(l)] => contents(l),
        _ => contents(exps),
    }
}

/// A list without the blanks around it.
fn contents(l: &[Exp]) -> String {
    let out = list(l);
    // An invisible space at the start keeps the blank after it.
    if matches!(l.first(), Some(e @ Exp::Space(_)) if exp(e).is_empty()) {
        return out[..trim_end(&out)].to_string();
    }
    trimmed(out)
}

/// TeX for one character of a formula.
pub(crate) fn char_name(c: char) -> Option<&'static str> {
    TEX_NAMES
        .binary_search_by(|e| e.0.cmp(&c))
        .ok()
        .map(|i| TEX_NAMES[i].1)
}

/// Whether an identifier needs braces to act as a unit.
fn is_compound(s: &str) -> bool {
    let mut c = s.chars();
    match (c.next(), c.next()) {
        (Some(c), None) => TEX_COMPOUND
            .binary_search_by(|r| {
                if r.1 < c {
                    std::cmp::Ordering::Less
                } else if r.0 > c {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok(),
        (None, _) => false,
        _ => true,
    }
}

fn accent_command(s: &str, below: bool) -> Option<&'static str> {
    let mut chars = s.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    TEX_ACCENTS
        .iter()
        .find(|e| e.0 == c && e.2 == below)
        .map(|e| e.1)
}

/// Whether a letter or digit right after `s` would be read as part of it.
fn needs_gap(s: &str) -> bool {
    let t = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if t.len() < s.len() {
        return t.ends_with('\\') && !t.ends_with("\\\\");
    }
    let mut c = s.chars().rev();
    matches!((c.next(), c.next()), (Some(a), Some('\\')) if a.is_ascii_punctuation() && a != '\\')
}

/// Length without the blanks at the end, except that of a control space.
fn trim_end(s: &str) -> usize {
    let t = s.trim_end_matches(' ');
    let slashes = t.bytes().rev().take_while(|b| *b == b'\\').count();
    t.len() + usize::from(t.len() < s.len() && slashes % 2 == 1)
}

/// Drops surrounding blanks, but not the one of a final control space.
fn trim(s: &str) -> &str {
    s[..trim_end(s)].trim_start_matches(' ')
}

fn trimmed(s: String) -> String {
    trim(&s).to_string()
}

struct Output {
    s: String,
    /// The last piece was a horizontal space.
    after_space: bool,
}

impl Output {
    fn push(&mut self, piece: &str) {
        // Scripts without a base stick to what precedes them.
        if piece.starts_with(['_', '^']) && piece.contains('{') {
            self.s.truncate(trim_end(&self.s));
            self.s.push_str(piece);
            self.after_space = false;
            return;
        }
        let mut piece = piece;
        if self.s.ends_with(' ') && !self.s.ends_with("\\ ") {
            piece = piece.trim_start_matches(' ');
        }
        if piece.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '\'' || !c.is_ascii())
            && !self.s.ends_with(' ')
            && (self.after_space || needs_gap(&self.s))
        {
            self.s.push(' ');
        }
        self.s.push_str(piece);
        self.after_space = false;
    }
}

/// Apostrophes follow a command without a blank.
fn is_apostrophe(e: &Exp) -> bool {
    match e {
        Exp::Sym(c, s) => s == "'" || s == "′" && *c != Class::Accent,
        Exp::Scripts { base, .. } => is_apostrophe(base),
        _ => false,
    }
}

fn list(l: &[Exp]) -> String {
    let empty = |e: &&Exp| matches!(e, Exp::Sym(_, s) if s.is_empty());
    sequence(l, l.len() - l.iter().filter(empty).count() == 1)
}

/// `alone`: a word needs no braces to stay apart from its neighbours.
fn sequence(l: &[Exp], alone: bool) -> String {
    let mut out = Output {
        s: String::new(),
        after_space: false,
    };
    for e in l {
        if is_apostrophe(e) {
            out.s.push_str(&exp(e));
            continue;
        }
        match e {
            Exp::Group(g) => out.push(&format!("{{{}}}", contents(g))),
            Exp::Ident(s) if !alone && is_compound(s) => out.push(&format!("{{{}}}", exp(e))),
            Exp::Space(_) => {
                out.push(&exp(e));
                out.after_space = true;
            }
            Exp::Fenced { open, close, body }
                if !alone && body.is_empty() && !open.is_empty() && !close.is_empty() =>
            {
                out.push(&format!("{{{}}}", exp(e)))
            }
            _ => out.push(&exp(e)),
        }
    }
    out.s
}

/// Contents of a braced argument.
fn arg(e: &Exp) -> String {
    match e {
        Exp::Group(l) => contents(l),
        _ => trimmed(exp(e)),
    }
}

/// Argument of a script or limit, where invisible fences are dropped.
fn script_arg(e: &Exp) -> String {
    match e {
        Exp::Fenced { open, close, body } if open.is_empty() && close.is_empty() => {
            trimmed(fence_body(body, false))
        }
        _ => arg(e),
    }
}

fn characters(s: &str) -> String {
    let mut out = Output {
        s: String::new(),
        after_space: false,
    };
    let mut buf = [0; 4];
    // These blanks need no space after their command.
    let mut thin = false;
    for c in s.chars() {
        let piece = match c {
            ' ' => "\\ ",
            _ => char_name(c).unwrap_or(c.encode_utf8(&mut buf)),
        };
        if thin {
            out.s.push_str(piece);
        } else {
            out.push(piece);
        }
        thin = matches!(c, '\u{2004}'..='\u{2006}' | '\u{200a}');
    }
    out.s
}

fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let command = match c {
            '#' | '$' | '%' | '&' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(c);
                continue;
            }
            '\\' => "\\textbackslash",
            '^' => "\\textasciicircum",
            '~' => "\\textasciitilde",
            '\u{a0}' => "~",
            '\u{2001}' | '\u{2003}' => "\\quad",
            '\u{2004}' => "\\;",
            '\u{2005}' => "\\:",
            '\u{2006}' | '\u{200a}' => "\\,",
            '\u{200b}' => "\\!",
            '′' => "'",
            '″' => "''",
            '‴' => "'''",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(command);
        if command.len() > 3 && chars.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
            out.push(' ');
        }
    }
    out
}

fn text_commands(style: Style) -> &'static [&'static str] {
    match style {
        Style::Bold | Style::BoldRoman => &["textbf"],
        Style::Italic => &["textit"],
        Style::BoldItalic => &["textit", "textbf"],
        Style::Mono => &["texttt"],
        Style::Sans => &["textsf"],
        Style::SansBold => &["textbf", "textsf"],
        Style::SansItalic => &["textit", "textsf"],
        Style::SansBoldItalic => &["textbf", "textit", "textsf"],
        _ => &["text"],
    }
}

fn math_command(style: Style) -> Option<&'static str> {
    Some(match style {
        Style::Normal => "mathrm",
        Style::Bold
        | Style::BoldRoman
        | Style::BoldItalic
        | Style::SansBold
        | Style::SansBoldItalic => "mathbf",
        Style::Italic => "mathit",
        Style::Mono => "mathtt",
        Style::Sans | Style::SansItalic => "mathsf",
        Style::DoubleStruck => "mathbb",
        Style::Script | Style::BoldScript => "mathcal",
        Style::Fraktur | Style::BoldFraktur => "mathfrak",
    })
}

fn space(width: f64) -> String {
    let mu = (width * 18.0 + 1e-6).floor() as i64;
    match mu {
        0 => String::new(),
        3 => "\\,".into(),
        4 => "\\ ".into(),
        5 => "\\;".into(),
        -3 => "\\!".into(),
        18 => "\\quad".into(),
        36 => "\\qquad".into(),
        _ => format!("\\mspace{{{mu}mu}}"),
    }
}

/// Delimiters TeX accepts after `\left`.
fn delimiter(s: &str) -> Option<&'static str> {
    Some(match s {
        "(" => "(",
        ")" => ")",
        "[" => "\\lbrack",
        "]" => "\\rbrack",
        "{" => "\\{",
        "}" => "\\}",
        "|" => "|",
        "." => ".",
        "⌜" => " ⌜",
        "⌝" => " ⌝",
        "‖" => "\\|",
        "⌈" => "\\lceil",
        "⌉" => "\\rceil",
        "⌊" => "\\lfloor",
        "⌋" => "\\rfloor",
        "⟨" | "\u{2329}" | "\u{3008}" => "\\langle",
        "⟩" | "\u{232a}" | "\u{3009}" => "\\rangle",
        _ => return None,
    })
}

fn is_simple(e: &Exp) -> bool {
    match e {
        Exp::Num(_) | Exp::Ident(_) | Exp::Space(_) => true,
        Exp::Sym(c, s) => {
            !matches!(c, Class::Open | Class::Close | Class::Accent) && !matches!(s.as_str(), "|" | "‖" | "√" | "∛" | "∜")
        }
        _ => false,
    }
}

fn matrix_name(open: &str, close: &str) -> Option<&'static str> {
    Some(match (open, close) {
        ("(", ")") => "pmatrix",
        ("[", "]") => "bmatrix",
        ("{", "}") => "Bmatrix",
        ("∣", "∣") => "vmatrix",
        ("∥", "∥") => "Vmatrix",
        _ => return None,
    })
}

fn fence_body(body: &[Fence], alone: bool) -> String {
    let mut out = Output {
        s: String::new(),
        after_space: false,
    };
    let alone = body.len() == 1 && alone;
    for f in body {
        match f {
            Fence::Exp(e) if is_apostrophe(e) => out.s.push_str(&exp(e)),
            Fence::Exp(e) => {
                let space = matches!(e, Exp::Space(_));
                out.push(&sequence(std::slice::from_ref(e), alone));
                out.after_space = space;
            }
            Fence::Middle(s) => match delimiter(s) {
                Some(d) => out.push(&format!(" \\middle{d} ")),
                None => out.push(&characters(s)),
            },
        }
    }
    out.s
}

fn fenced(open: &str, close: &str, body: &[Fence]) -> String {
    if let [Fence::Exp(e @ Exp::Frac(FracKind::NoBar, a, b))] = body {
        let row = |e: &Exp| {
            vec![match e {
                Exp::Group(l) => l.clone(),
                e => vec![e.clone()],
            }]
        };
        return match (open, close) {
            ("(", ")") => exp(e),
            ("[", "]") => format!("\\genfrac{{[}}{{]}}{{0pt}}{{}}{{{}}}{{{}}}", arg(a), arg(b)),
            ("{", "}") | ("⟨", "⟩") => format!(
                "\\genfrac{{{}}}{{{}}}{{0pt}}{{}}{{{}}}{{{}}}",
                characters(open),
                characters(close),
                arg(a),
                arg(b)
            ),
            _ => {
                let lines = Exp::Array(vec![Align::Center], vec![row(a), row(b)]);
                fenced(open, close, &[Fence::Exp(lines)])
            }
        };
    }
    if body.is_empty() {
        return characters(open) + &characters(close);
    }
    if let [Fence::Exp(Exp::Array(aligns, rows))] = body {
        if aligns.iter().all(|a| *a == Align::Center) {
            if let Some(name) = matrix_name(open, close) {
                return environment(name, "", rows);
            }
        }
        if open == "{" && close.is_empty() && aligns == &[Align::Left, Align::Left] {
            return environment("cases", "", rows);
        }
    }
    let simple = (matches!(open, "(" | "[") && matches!(close, ")" | "]")
        || (open, close) == ("|", "|")
        || matches!((open, close), ("(" | "[", "|") | ("|", ")" | "]")))
        && body
            .iter()
            .all(|f| matches!(f, Fence::Exp(e) if is_simple(e)));
    let inner = fence_body(body, open.is_empty() && close.is_empty());
    if simple {
        let mut out = Output {
            s: characters(open),
            after_space: false,
        };
        out.push(&inner);
        out.push(&characters(close));
        return out.s;
    }
    let mut out = Output {
        s: String::new(),
        after_space: false,
    };
    match delimiter(open) {
        Some(d) => out.push(&format!("\\left{d} ")),
        None => {
            out.push("\\left. ");
            out.push(&characters(open));
        }
    }
    out.push(&inner);
    match delimiter(close) {
        Some(d) => out.push(&format!(" \\right{d}")),
        None => {
            out.push(" \\right.");
            out.push(&characters(close));
        }
    }
    out.s
}

fn is_blank(cell: &[Exp]) -> bool {
    match cell {
        [] => true,
        [Exp::Group(l)] => l.is_empty(),
        _ => false,
    }
}

fn environment(name: &str, spec: &str, rows: &[Vec<Vec<Exp>>]) -> String {
    let mut out = Output {
        s: format!("\\begin{{{name}}}{spec}\n"),
        after_space: false,
    };
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            if out.s.ends_with('\n') {
                out.s.push(' ');
            }
            out.push(" \\\\\n");
        }
        for (j, cell) in row.iter().enumerate() {
            if j == 1 && is_blank(&row[0]) {
                out.s.push_str(" & ");
            } else if j > 0 {
                out.push(" & ");
            }
            if !is_blank(cell) {
                out.push(&sequence(cell, false));
            }
        }
    }
    let end = if rows.is_empty() { "" } else { "\n" };
    format!("{}{end}\\end{{{name}}}", out.s)
}

fn array(aligns: &[Align], rows: &[Vec<Vec<Exp>>]) -> String {
    if aligns.iter().all(|a| *a == Align::Center) {
        return environment("matrix", "", rows);
    }
    if alternates(aligns) {
        return environment("aligned", "", rows);
    }
    let spec: String = aligns
        .iter()
        .map(|a| match a {
            Align::Left => 'l',
            Align::Center => 'c',
            Align::Right => 'r',
        })
        .collect();
    environment("array", &format!("{{{spec}}}"), rows)
}

/// Limits made of one centered column are stacked lines.
fn limit_arg(e: &Exp) -> String {
    if let Exp::Array(aligns, rows) = e {
        if aligns.iter().all(|a| *a == Align::Center) {
            let lines: Vec<String> = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|c| match c.as_slice() {
                            [e] => script_arg(e),
                            l => contents(l),
                        })
                        .collect()
                })
                .collect();
            return format!("\\substack{{{}}}", lines.join(" \\\\ "));
        }
    }
    script_arg(e)
}

/// Base of scripts, in braces when TeX needs them or would misread it.
fn base(e: &Exp) -> String {
    let bare = match e {
        Exp::Sym(Class::Bin | Class::Rel, _) => return exp(e).trim_end().to_string(),
        Exp::Num(_) | Exp::Sym(..) | Exp::Text(..) | Exp::Frac(..) | Exp::Array(..) => true,
        Exp::Space(_) | Exp::Func(_) => true,
        Exp::Fenced { open, close, body } => {
            !body.is_empty() || open.is_empty() || close.is_empty()
        }
        Exp::Boxed(_) | Exp::Cancel(..) => true,
        Exp::Ident(s) => !is_compound(s),
        Exp::Styled(..) => true,
        _ => false,
    };
    if bare {
        trimmed(exp(e))
    } else {
        format!("{{{}}}", arg(e))
    }
}

/// Apostrophes for a superscript made of one prime symbol.
fn prime(e: &Exp) -> Option<&'static str> {
    match e {
        Exp::Sym(_, s) => match s.as_str() {
            "′" => Some("'"),
            "″" => Some("''"),
            "‴" => Some("'''"),
            "⁗" => Some("''''"),
            _ => None,
        },
        _ => None,
    }
}

fn attach(out: &mut String, sub: Option<&Exp>, sup: Option<&Exp>, convert: fn(&Exp) -> String) {
    if let Some(e) = sub {
        out.push_str(&format!("_{{{}}}", convert(e)));
    }
    if let Some(e) = sup {
        out.push_str(&format!("^{{{}}}", convert(e)));
    }
}

/// Operators that accept `\limits`.
fn takes_limits(e: &Exp) -> bool {
    matches!(e, Exp::Sym(Class::Op, _) | Exp::Func(_))
}

fn limits(b: &Exp, under: Option<&Exp>, over: Option<&Exp>) -> String {
    let mark = |e: Option<&Exp>, below: bool| match e {
        Some(Exp::Sym(Class::Accent | Class::Over, s)) if s == "°" => Some("mathring"),
        Some(Exp::Sym(_, s)) => accent_command(s, below),
        _ => None,
    };
    if let (None, Some(Exp::Sym(Class::Accent, s))) = (under, over) {
        if s == "\u{33f}" {
            return format!("\\overline{{\\overline{{{}}}}}", arg(b));
        }
    }
    if let (None, Some(c)) = (under, mark(over, false)) {
        let hat = matches!(over, Some(Exp::Sym(_, s)) if s == "^");
        let wide = match b {
            Exp::Styled(_, l) => match l.as_slice() {
                [Exp::Ident(s) | Exp::Num(s) | Exp::Sym(_, s)] => s.chars().nth(1).is_some(),
                _ => true,
            },
            Exp::Num(s) | Exp::Ident(s) | Exp::Sym(_, s) => s.chars().nth(1).is_some(),
            _ => true,
        };
        let c = match c {
            "hat" if wide && !hat => "widehat",
            "tilde" if wide => "widetilde",
            "vec" if wide => "overrightarrow",
            _ => c,
        };
        return format!("\\{c}{{{}}}", arg(b));
    }
    if let (Some(c), None) = (mark(under, true), over) {
        return format!("\\{c}{{{}}}", arg(b));
    }
    if takes_limits(b) {
        let mut out = trimmed(exp(b));
        out.push_str("\\limits");
        attach(&mut out, under, over, limit_arg);
        return out;
    }
    let mut out = arg(b);
    if let (Some(e), None, Some(c)) = (under, mark(under, true), mark(over, false)) {
        return format!("\\{c}{{\\underset{{{}}}{{{out}}}}}", script_arg(e));
    }
    if let Some(e) = over {
        out = match mark(over, false) {
            Some(c) => format!("\\{c}{{{out}}}"),
            None => format!("\\overset{{{}}}{{{out}}}", script_arg(e)),
        };
    }
    if let Some(e) = under {
        out = match mark(under, true) {
            Some(c) => format!("\\{c}{{{out}}}"),
            None => format!("\\underset{{{}}}{{{out}}}", script_arg(e)),
        };
    }
    out
}

fn exp(e: &Exp) -> String {
    match e {
        Exp::Num(s) => characters(s),
        Exp::Ident(s) => characters(s),
        Exp::Func(s) => {
            if symbols::is_function(s) {
                format!("\\{s}")
            } else {
                format!("\\operatorname{{{}}}", characters(s))
            }
        }
        Exp::Sym(c, s) => {
            let is_mark = matches!(c, Class::Accent | Class::Over | Class::Under | Class::Op);
            let name = if s == "′" && !is_mark {
                "'".into()
            } else {
                characters(s)
            };
            match c {
                Class::Bin | Class::Rel => format!(" {name} "),
                _ => name,
            }
        }
        Exp::Space(w) => space(*w),
        Exp::Text(_, s) if s.is_empty() => String::new(),
        Exp::Text(style, s) => text_commands(*style)
            .iter()
            .rev()
            .fold(text(s), |s, c| format!("\\{c}{{{s}}}")),
        Exp::Styled(style, l) => {
            let inner = contents(l);
            match math_command(*style) {
                Some(c) => format!("\\{c}{{{inner}}}"),
                None => inner,
            }
        }
        Exp::Group(l) => format!("{{{}}}", contents(l)),
        Exp::Fenced { open, close, body } => fenced(open, close, body),
        Exp::Frac(kind, a, b) => {
            let c = match kind {
                FracKind::NoBar => "binom",
                FracKind::Display => "dfrac",
                FracKind::Text => "tfrac",
                _ => "frac",
            };
            format!("\\{c}{{{}}}{{{}}}", arg(a), arg(b))
        }
        Exp::Sqrt(a) => format!("\\sqrt{{{}}}", arg(a)),
        Exp::Root(i, a) => {
            let i = match &**i {
                Exp::Group(l) => format!("{{{}}}", contents(l)),
                i => trimmed(exp(i)),
            };
            format!("\\sqrt[{i}]{{{}}}", arg(a))
        }
        Exp::Scripts { base: b, sub, sup } => {
            let mut out = base(b);
            if let Some(marks) = sup.as_deref().and_then(prime) {
                attach(&mut out, sub.as_deref(), None, script_arg);
                if sub.is_none() && matches!(**b, Exp::Sym(Class::Bin | Class::Rel, _)) {
                    out.push(' ');
                }
                out.push_str(marks);
            } else {
                attach(&mut out, sub.as_deref(), sup.as_deref(), script_arg);
            }
            out
        }
        Exp::Limits {
            movable: true,
            base: b,
            under: Some(under),
            over: Some(over),
        } if matches!(&**b, Exp::Sym(_, s) if s == "→" || s == "←") => {
            let name = characters(match &**b {
                Exp::Sym(_, s) => s,
                _ => "",
            });
            let name = name.trim_start_matches('\\');
            format!("\\x{name}[{{{}}}]{{{}}}", arg(under), arg(over))
        }
        Exp::Limits {
            movable: true,
            base: b,
            under,
            over,
        } if takes_limits(b) => {
            let mut out = base(b);
            attach(&mut out, under.as_deref(), over.as_deref(), limit_arg);
            out
        }
        Exp::Limits {
            base: b,
            under,
            over,
            ..
        } => limits(b, under.as_deref(), over.as_deref()),
        Exp::Phantom(a) => format!("\\phantom{{{}}}", arg(a)),
        Exp::Boxed(a) => format!("\\boxed{{{}}}", arg(a)),
        Exp::Cancel(k, a) => {
            let c = match k {
                Strike::Forward => "cancel",
                Strike::Back => "bcancel",
                Strike::Cross => "xcancel",
            };
            format!("\\{c}{{{}}}", arg(a))
        }
        Exp::Scaled(size, a) => {
            let c = match (size * 10.0).round() as i64 {
                ..=12 => "big",
                13..=18 => "Big",
                19..=24 => "bigg",
                _ => "Bigg",
            };
            let inner = exp(a);
            format!("\\{c}{}", trim(&inner))
        }
        Exp::Array(aligns, rows) => array(aligns, rows),
    }
}
