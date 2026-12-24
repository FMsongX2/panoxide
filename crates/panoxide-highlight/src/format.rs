//! Highlighted markup for the output formats.

use crate::tokenizer::blank;
use crate::{SourceLine, TokenType};
use panoxide_core::ast::Attr;
use std::fmt::Write;

/// A highlighted code block in HTML, in the pieces a writer needs to lay out
/// and attribute-filter the surrounding tags itself.
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlBlock {
    /// Attributes of the enclosing `div`: the block's id (prefixed) and
    /// key-value pairs, with the class `sourceCode`.
    pub container: Attr,
    /// `class` of the `pre` element.
    pub pre_classes: String,
    /// `class` of the `code` element.
    pub code_classes: String,
    /// `style` of the `code` element.
    pub code_style: Option<String>,
    /// Content of the `code` element.
    pub body: String,
}

/// Highlighted inline code in HTML; attributes appear in this order:
/// `class`, `style`, `id`, others.
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlInline {
    pub classes: String,
    pub style: Option<String>,
    pub id: String,
    pub attributes: Vec<(String, String)>,
    pub body: String,
}

impl TokenType {
    /// The two-letter CSS class; empty for `Normal`.
    pub fn css_class(self) -> &'static str {
        use TokenType::*;
        match self {
            Keyword => "kw",
            DataType => "dt",
            DecVal => "dv",
            BaseN => "bn",
            Float => "fl",
            Constant => "cn",
            Char => "ch",
            SpecialChar => "sc",
            String => "st",
            VerbatimString => "vs",
            SpecialString => "ss",
            Import => "im",
            Comment => "co",
            Documentation => "do",
            Annotation => "an",
            CommentVar => "cv",
            Other => "ot",
            Function => "fu",
            Variable => "va",
            ControlFlow => "cf",
            Operator => "op",
            BuiltIn => "bu",
            Extension => "ex",
            Preprocessor => "pp",
            Attribute => "at",
            RegionMarker => "re",
            Information => "in",
            Warning => "wa",
            Alert => "al",
            Error => "er",
            Normal => "",
        }
    }
}

/// How a code element asks to be numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numbering {
    pub enabled: bool,
    pub start: i64,
}

pub fn numbering(attr: &Attr) -> Numbering {
    let enabled = attr.1.iter().any(|c| is_number_class(c));
    let start = attr.2.iter().find(|(k, _)| k == "startFrom").and_then(|(_, v)| read_int(v)).unwrap_or(1);
    Numbering { enabled, start }
}

pub fn is_number_class(c: &str) -> bool {
    matches!(c, "numberLines" | "number-lines")
}

/// An integer as Haskell's `read` accepts it: spaces, balanced parentheses,
/// one minus sign, and `0x`, `0o`, `0b` or a non-negative exponent.
fn read_int(s: &str) -> Option<i64> {
    let mut s = s.trim();
    while let Some(inner) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        s = inner.trim();
    }
    let (negative, digits) = match s.strip_prefix('-') {
        Some(r) => (true, r.trim_start()),
        None => (false, s),
    };
    let radix = |d: &str, radix: u32| -> Option<i64> {
        let mut n: i64 = 0;
        for c in d.chars() {
            n = n.wrapping_mul(radix.into()).wrapping_add(c.to_digit(radix)?.into());
        }
        (!d.is_empty()).then_some(n)
    };
    let n = match digits.get(..2) {
        Some("0x" | "0X") => radix(&digits[2..], 16),
        Some("0o" | "0O") => radix(&digits[2..], 8),
        Some("0b" | "0B") => radix(&digits[2..], 2),
        _ => radix(digits, 10),
    }?;
    Some(if negative { n.wrapping_neg() } else { n })
}

pub fn escape_html(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

fn html_line(out: &mut String, line: &SourceLine) {
    for (t, s) in line {
        if *t == TokenType::Normal {
            escape_html(out, s);
        } else {
            let _ = write!(out, "<span class=\"{}\">", t.css_class());
            escape_html(out, s);
            out.push_str("</span>");
        }
    }
}

fn counter_style(n: Numbering) -> Option<String> {
    (n.start != 1).then(|| format!("counter-reset: source-line {};", n.start.wrapping_sub(1)))
}

fn join_classes(first: &[&str], rest: &[String]) -> String {
    let mut all: Vec<&str> = first.to_vec();
    all.extend(rest.iter().map(String::as_str).filter(|c| *c != "sourceCode"));
    all.join(" ")
}

/// `language` is the short name of the syntax, empty if there is none.
/// `html4` leaves out the ARIA attributes.
pub fn html_block(attr: &Attr, language: &str, lines: &[SourceLine], id_prefix: &str, html4: bool) -> HtmlBlock {
    let n = numbering(attr);
    let mut id = String::new();
    escape_html(&mut id, id_prefix);
    escape_html(&mut id, &attr.0);
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            body.push('\n');
        }
        let k = n.start.wrapping_add(i as i64);
        let _ = write!(body, "<span id=\"{id}-{k}\"><a href=\"#{id}-{k}\"");
        let _ = match (n.enabled, html4) {
            (true, false) => write!(body, " aria-label=\"{k}\""),
            (true, true) => Ok(()),
            (false, false) => write!(body, " aria-hidden=\"true\" tabindex=\"-1\""),
            (false, true) => write!(body, " tabindex=\"-1\""),
        };
        body.push_str("></a>");
        html_line(&mut body, line);
        body.push_str("</span>");
    }
    let pre: &[&str] = if n.enabled { &["sourceCode", "numberSource"] } else { &["sourceCode"] };
    HtmlBlock {
        container: Attr(format!("{id_prefix}{}", attr.0), vec!["sourceCode".into()], attr.2.clone()),
        pre_classes: join_classes(pre, &attr.1),
        code_classes: if language.is_empty() { "sourceCode".into() } else { format!("sourceCode {language}") },
        code_style: counter_style(n),
        body,
    }
}

pub fn html_inline(attr: &Attr, language: &str, lines: &[SourceLine], id_prefix: &str) -> HtmlInline {
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            body.push('\n');
        }
        html_line(&mut body, line);
    }
    HtmlInline {
        classes: if language.is_empty() {
            join_classes(&["sourceCode"], &attr.1)
        } else {
            let rest: Vec<String> = attr.1.iter().filter(|c| *c != language).cloned().collect();
            join_classes(&["sourceCode", language], &rest)
        },
        style: counter_style(numbering(attr)),
        id: if attr.0.is_empty() { String::new() } else { format!("{id_prefix}{}", attr.0) },
        attributes: attr.2.clone(),
        body,
    }
}

fn push_attr(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, " {name}=\"");
    escape_html(out, value);
    out.push('"');
}

/// HTML5 names for attributes that are not part of HTML.
fn data_name(name: &str) -> String {
    if name.starts_with("data-")
        || name.contains(':')
        || matches!(name, "style" | "title" | "lang" | "dir" | "width" | "height")
    {
        name.to_owned()
    } else {
        format!("data-{name}")
    }
}

impl HtmlBlock {
    /// The whole element on unwrapped HTML5 lines.
    pub fn render(&self) -> String {
        let mut o = String::from("<div class=\"sourceCode\"");
        push_attr(&mut o, "id", &self.container.0);
        for (k, v) in &self.container.2 {
            push_attr(&mut o, &data_name(k), v);
        }
        o.push_str("><pre");
        push_attr(&mut o, "class", &self.pre_classes);
        o.push_str("><code");
        push_attr(&mut o, "class", &self.code_classes);
        if let Some(s) = &self.code_style {
            push_attr(&mut o, "style", s);
        }
        o.push('>');
        o.push_str(&self.body);
        o.push_str("</code></pre></div>");
        o
    }
}

impl HtmlInline {
    /// The whole element as unwrapped HTML5.
    pub fn render(&self) -> String {
        let mut o = String::from("<code");
        push_attr(&mut o, "class", &self.classes);
        if let Some(s) = &self.style {
            push_attr(&mut o, "style", s);
        }
        if !self.id.is_empty() {
            push_attr(&mut o, "id", &self.id);
        }
        for (k, v) in &self.attributes {
            push_attr(&mut o, &data_name(k), v);
        }
        o.push('>');
        o.push_str(&self.body);
        o.push_str("</code>");
        o
    }
}

fn escape_latex(out: &mut String, text: &str, inline: bool) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\^{}"),
            '`' => out.push_str("\\textasciigrave{}"),
            '\'' => out.push_str("\\textquotesingle{}"),
            '<' => out.push_str("\\textless{}"),
            '>' => out.push_str("\\textgreater{}"),
            '-' => out.push_str("{-}"),
            '|' if inline => out.push_str("\\VerbBar{}"),
            '#' | '%' | '&' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
}

fn latex_line(out: &mut String, line: &SourceLine, inline: bool) {
    for (t, s) in line {
        if *t == TokenType::Normal && blank(s) {
            out.push_str(s);
        } else {
            let _ = write!(out, "\\{}Tok{{", t.name());
            escape_latex(out, s, inline);
            out.push('}');
        }
    }
}

fn each_line(out: &mut String, lines: &[SourceLine], mut f: impl FnMut(&mut String, &SourceLine)) {
    for l in lines {
        f(out, l);
        out.push('\n');
    }
}

pub fn latex_block(attr: &Attr, lines: &[SourceLine]) -> String {
    let n = numbering(attr);
    let mut o = String::from("\\begin{Shaded}\n\\begin{Highlighting}[");
    if n.enabled {
        o.push_str("numbers=left,,");
        if n.start != 1 {
            let _ = write!(o, "firstnumber={},", n.start);
        }
    }
    o.push_str("]\n");
    if lines.is_empty() {
        o.push('\n');
    }
    each_line(&mut o, lines, |o, l| latex_line(o, l, false));
    o.push_str("\\end{Highlighting}\n\\end{Shaded}");
    o
}

pub fn latex_inline(lines: &[SourceLine]) -> String {
    let mut o = String::from("\\VERB|");
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            o.push('\n');
        }
        latex_line(&mut o, l, true);
    }
    o.push('|');
    o
}

fn escape_context(out: &mut String, text: &str) {
    let mut space = false;
    for c in text.chars() {
        let name = match c {
            '#' => "hash",
            '$' => "dollar",
            '%' => "percent",
            '/' => "slash",
            '\\' => "backslash",
            '_' => "underscore",
            '{' => "openbrace",
            '|' => "bar",
            '}' => "closebrace",
            '~' => "tilde",
            ' ' if space => {
                out.push_str("{ }");
                space = false;
                continue;
            }
            c => {
                space = c == ' ';
                out.push(c);
                continue;
            }
        };
        space = false;
        let _ = write!(out, "\\letter{name}{{}}");
    }
}

/// Tokens go between `/BTEX` and `/ETEX`; plain white space stays outside,
/// except for a single space between two tokens.
fn context_line(out: &mut String, line: &SourceLine) {
    let is_blank = |t: &(TokenType, String)| t.0 == TokenType::Normal && blank(&t.1);
    let mut open = false;
    for (i, tok) in line.iter().enumerate() {
        if is_blank(tok) {
            if open && !(tok.1 == " " && line.get(i + 1).is_some_and(|t| !is_blank(t))) {
                out.push_str("/ETEX");
                open = false;
            }
            out.push_str(&tok.1);
            continue;
        }
        if !open {
            out.push_str("/BTEX");
            open = true;
        }
        let _ = write!(out, "\\{}Tok{{", tok.0.name());
        escape_context(out, &tok.1);
        out.push('}');
    }
    if open {
        out.push_str("/ETEX");
    }
}

pub fn context_block(attr: &Attr, lines: &[SourceLine]) -> String {
    let n = numbering(attr);
    let mut o = String::from("\\starthighlighting");
    if n.enabled {
        o.push_str("[numbering=line]");
    }
    o.push('\n');
    if lines.is_empty() {
        o.push('\n');
    }
    each_line(&mut o, lines, context_line);
    o.push_str("\\stophighlighting");
    o
}

pub fn context_inline(lines: &[SourceLine]) -> String {
    let mut o = String::from("\\highlight{");
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            o.push('\n');
        }
        context_line(&mut o, l);
    }
    o.push('}');
    o
}

/// Token strings for groff `ms`, one output line per source line. `escape`
/// is the writer's escaping of literal text.
pub fn ms_tokens(lines: &[SourceLine], escape: &dyn Fn(&str) -> String) -> String {
    let mut o = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            o.push('\n');
        }
        for (t, s) in l {
            let _ = write!(o, "\\*[{}Tok \"{}\"]", t.name(), escape(s));
        }
    }
    o
}

fn typst_line(out: &mut String, line: &SourceLine) {
    for (t, s) in line {
        let _ = write!(out, "#{}Tok(\"", t.name());
        for c in s.chars() {
            if matches!(c, '"' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push_str("\");");
    }
}

pub fn typst_block(attr: &Attr, lines: &[SourceLine]) -> String {
    let n = numbering(attr);
    let mut o = String::from("#Skylighting(");
    if n.enabled {
        let _ = write!(o, "number: true, start: {}, ", n.start);
    }
    o.push('(');
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            o.push('\n');
        }
        o.push('[');
        typst_line(&mut o, l);
        o.push_str("],");
    }
    o.push_str("));");
    o
}

pub fn typst_inline(lines: &[SourceLine]) -> String {
    let mut o = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            o.push_str("#EndLine()\n");
        }
        typst_line(&mut o, l);
    }
    o
}
