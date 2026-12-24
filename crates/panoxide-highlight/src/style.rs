//! Styles: built-in ones, KDE theme files, and what each format needs from
//! them (style sheets, macros, definitions).

use crate::style_data::STYLES;
use crate::{Style, TokenStyle, TokenType};
use serde_json::{Map, Value};
use std::fmt::Write;
use std::sync::{Mutex, PoisonError};

impl TokenType {
    /// All classes in declaration order.
    pub const ALL: [TokenType; 31] = {
        use TokenType::*;
        [
            Keyword,
            DataType,
            DecVal,
            BaseN,
            Float,
            Constant,
            Char,
            SpecialChar,
            String,
            VerbatimString,
            SpecialString,
            Import,
            Comment,
            Documentation,
            Annotation,
            CommentVar,
            Other,
            Function,
            Variable,
            ControlFlow,
            Operator,
            BuiltIn,
            Extension,
            Preprocessor,
            Attribute,
            RegionMarker,
            Information,
            Warning,
            Alert,
            Error,
            Normal,
        ]
    };

    /// The name used in themes and, followed by `Tok`, for macros.
    pub fn name(self) -> &'static str {
        use TokenType::*;
        match self {
            Keyword => "Keyword",
            DataType => "DataType",
            DecVal => "DecVal",
            BaseN => "BaseN",
            Float => "Float",
            Constant => "Constant",
            Char => "Char",
            SpecialChar => "SpecialChar",
            String => "String",
            VerbatimString => "VerbatimString",
            SpecialString => "SpecialString",
            Import => "Import",
            Comment => "Comment",
            Documentation => "Documentation",
            Annotation => "Annotation",
            CommentVar => "CommentVar",
            Other => "Other",
            Function => "Function",
            Variable => "Variable",
            ControlFlow => "ControlFlow",
            Operator => "Operator",
            BuiltIn => "BuiltIn",
            Extension => "Extension",
            Preprocessor => "Preprocessor",
            Attribute => "Attribute",
            RegionMarker => "RegionMarker",
            Information => "Information",
            Warning => "Warning",
            Alert => "Alert",
            Error => "Error",
            Normal => "Normal",
        }
    }

    fn by_name(name: &str) -> Option<TokenType> {
        TokenType::ALL.into_iter().find(|t| t.name() == name)
    }

    /// All classes sorted by name.
    fn sorted() -> [TokenType; 31] {
        let mut all = TokenType::ALL;
        all.sort_by_key(|t| t.name());
        all
    }
}

fn builtin(name: &str) -> Option<Style> {
    let (_, [fg, bg, ln, ln_bg], tokens) = STYLES.iter().find(|s| s.0.eq_ignore_ascii_case(name))?;
    let color = |c: &str| (c != "-").then(|| format!("#{c}"));
    let tokens = tokens
        .split(';')
        .filter_map(|t| {
            let mut f = t.split_whitespace();
            let kind = TokenType::by_name(f.next()?)?;
            let (text, background, flags) = (f.next()?, f.next()?, f.next()?);
            Some((
                kind,
                TokenStyle {
                    color: color(text),
                    background: color(background),
                    bold: flags.contains('b'),
                    italic: flags.contains('i'),
                    underline: flags.contains('u'),
                },
            ))
        })
        .collect();
    Some(Style {
        tokens,
        default_color: color(fg),
        background: color(bg),
        line_number_color: color(ln),
        line_number_background: color(ln_bg),
    })
}

/// Themes given by their contents, by name.
static ADDED: Mutex<Vec<(String, Style)>> = Mutex::new(Vec::new());

/// Makes [`load`] return the theme `json` for `name`, without reading a file.
pub fn add(name: &str, json: &str) -> Result<(), String> {
    let style = from_json(json).ok_or_else(|| format!("Could not read highlighting theme {name}"))?;
    ADDED.lock().unwrap_or_else(PoisonError::into_inner).insert(0, (name.into(), style));
    Ok(())
}

/// A built-in style (case-insensitive), or the theme in a `.theme` file.
pub fn load(name: &str) -> Result<Style, String> {
    let added = ADDED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, style)) = added.iter().find(|(n, _)| n == name) {
        return Ok(style.clone());
    }
    drop(added);
    if name.ends_with(".theme") {
        let text = std::fs::read_to_string(name).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("{name}: openBinaryFile: does not exist (No such file or directory)")
            }
            _ => format!("{name}: {e}"),
        })?;
        return from_json(&text).ok_or_else(|| format!("Could not read highlighting theme {name}"));
    }
    builtin(name).ok_or_else(|| format!("Unknown highlight-style {name}"))
}

/// A color, or `Some(None)` if absent; `None` if invalid.
fn color(m: &Map<String, Value>, key: &str) -> Option<Option<String>> {
    match m.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => {
            let hex =
                s.strip_prefix('#').filter(|h| matches!(h.len(), 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            // Of `#AARRGGBB` the alpha channel is ignored.
            Some(Some(format!("#{}", hex[hex.len() - 6..].to_ascii_lowercase())))
        }
        _ => None,
    }
}

fn from_json(text: &str) -> Option<Style> {
    let v: Value = serde_json::from_str(text).ok()?;
    let m = v.as_object()?;
    let mut tokens: Vec<(TokenType, TokenStyle)> = Vec::new();
    for (name, s) in m.get("text-styles")?.as_object()? {
        let s = s.as_object()?;
        let flag = |k: &str| match s.get(k) {
            None | Some(Value::Null) => Some(false),
            Some(v) => v.as_bool(),
        };
        let style = TokenStyle {
            color: color(s, "text-color")?,
            background: color(s, "background-color")?,
            bold: flag("bold")?,
            italic: flag("italic")?,
            underline: flag("underline")?,
        };
        let kind = TokenType::by_name(name).unwrap_or(TokenType::Other);
        match tokens.iter_mut().find(|t| t.0 == kind) {
            Some(t) => t.1 = style,
            None => tokens.push((kind, style)),
        }
    }
    tokens.sort_by_key(|t| t.0);
    let normal = || tokens.iter().find(|t| t.0 == TokenType::Normal).and_then(|t| t.1.color.clone());
    Some(Style {
        default_color: color(m, "text-color")?.or_else(normal),
        background: color(m, "background-color")?,
        line_number_color: color(m, "line-number-color")?,
        line_number_background: color(m, "line-number-background-color")?,
        tokens,
    })
}

impl Style {
    /// The appearance of `t`, if the style defines it.
    pub fn token(&self, t: TokenType) -> Option<&TokenStyle> {
        self.tokens.iter().find(|x| x.0 == t).map(|x| &x.1)
    }

    /// The text color of `t`, falling back to the default color.
    pub fn token_color(&self, t: TokenType) -> Option<&str> {
        self.token(t).and_then(|s| s.color.as_deref()).or(self.default_color.as_deref())
    }
}

/// The KDE theme printed by `--print-highlight-style`, without a final newline.
pub fn to_json(style: &Style) -> String {
    let color = |c: &Option<String>| c.as_ref().map_or("null".to_owned(), |c| format!("\"{c}\""));
    let mut o = format!(
        "{{\n    \"text-color\": {},\n    \"background-color\": {},\n    \"line-number-color\": {},\n    \
         \"line-number-background-color\": {},\n    \"text-styles\": {{",
        color(&style.default_color),
        color(&style.background),
        color(&style.line_number_color),
        color(&style.line_number_background)
    );
    let mut first = true;
    for t in TokenType::sorted() {
        let Some(s) = style.token(t) else { continue };
        let _ = write!(
            o,
            "{}\n        \"{}\": {{\n            \"text-color\": {},\n            \"background-color\": {},\n            \
             \"bold\": {},\n            \"italic\": {},\n            \"underline\": {}\n        }}",
            if first { "" } else { "," },
            t.name(),
            color(&s.color),
            color(&s.background),
            s.bold,
            s.italic,
            s.underline
        );
        first = false;
    }
    o.push_str(if first { "}\n}" } else { "\n    }\n}" });
    o
}

const CSS_HEAD: &str = "\
html { -webkit-text-size-adjust: 100%; }
pre > code.sourceCode { white-space: pre; position: relative; }
pre > code.sourceCode > span { display: inline-block; line-height: 1.25; }
pre > code.sourceCode > span:empty { height: 1.2em; }
.sourceCode { overflow: visible; }
code.sourceCode > span { color: inherit; text-decoration: inherit; }
div.sourceCode { margin: 1em 0; }
pre.sourceCode { margin: 0; }
@media screen {
div.sourceCode { overflow: auto; }
}
@media print {
pre > code.sourceCode { white-space: pre-wrap; }
pre > code.sourceCode > span { text-indent: -5em; padding-left: 5em; }
}
pre.numberSource code
  { counter-reset: source-line 0; }
pre.numberSource code > span
  { position: relative; left: -4em; counter-increment: source-line; }
pre.numberSource code > span > a:first-child::before
  { content: counter(source-line);
    position: relative; left: -1em; text-align: right; vertical-align: baseline;
    border: none; display: inline-block;
    -webkit-touch-callout: none; -webkit-user-select: none;
    -khtml-user-select: none; -moz-user-select: none;
    -ms-user-select: none; user-select: none;
    padding: 0 4px; width: 4em;
";

/// The `highlighting-css` template variable.
pub fn to_css(style: &Style) -> String {
    let mut o = String::from(CSS_HEAD);
    if let Some(c) = &style.line_number_background {
        let _ = writeln!(o, "    background-color: {c};");
    }
    if let Some(c) = &style.line_number_color {
        let _ = writeln!(o, "    color: {c};");
    }
    let border = style.line_number_color.as_ref().map_or(String::new(), |c| format!("border-left: 1px solid {c}; "));
    let declaration = |name: &str, c: &Option<String>| c.as_ref().map_or(String::new(), |c| format!("{name}: {c};"));
    let _ = write!(
        o,
        "  }}\npre.numberSource {{ margin-left: 3em; {border} padding-left: 4px; }}\ndiv.sourceCode\n  {{ {} {} }}\n\
         @media screen {{\n\
         pre > code.sourceCode > span > a:first-child::before {{ text-decoration: underline; }}\n}}",
        declaration("color", &style.default_color),
        declaration("background-color", &style.background)
    );
    let mut tokens: Vec<_> = style.tokens.iter().collect();
    tokens.sort_by_key(|t| t.0.css_class());
    for (t, s) in tokens {
        o.push_str("\ncode span");
        if *t != TokenType::Normal {
            let _ = write!(o, ".{}", t.css_class());
        }
        o.push_str(" { ");
        for d in [declaration("color", &s.color), declaration("background-color", &s.background)] {
            if !d.is_empty() {
                let _ = write!(o, "{d} ");
            }
        }
        for (set, d) in [
            (s.bold, "font-weight: bold; "),
            (s.italic, "font-style: italic; "),
            (s.underline, "text-decoration: underline; "),
        ] {
            if set {
                o.push_str(d);
            }
        }
        let _ = write!(o, "}} /* {} */", t.name());
    }
    o
}

/// Red, green and blue as fractions with two decimals.
fn rgb(color: &str) -> [String; 3] {
    channels(color).map(|c| format!("{:.2}", f64::from(c) / 255.0))
}

fn channels(color: &str) -> [u8; 3] {
    let part = |i: usize| color.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    [part(1), part(3), part(5)]
}

/// The `highlighting-macros` template variable of LaTeX.
pub fn to_latex(style: &Style) -> String {
    let mut o = String::from(
        "\\usepackage{color}\n\\usepackage{fancyvrb}\n\\newcommand{\\VerbBar}{|}\n\
         \\newcommand{\\VERB}{\\Verb[commandchars=\\\\\\{\\}]}\n\
         \\DefineVerbatimEnvironment{Highlighting}{Verbatim}{commandchars=\\\\\\{\\}}\n\
         % Add ',fontsize=\\small' for more characters per line\n",
    );
    match &style.background {
        None => o.push_str("\\newenvironment{Shaded}{}{}"),
        Some(c) => {
            let [r, g, b] = channels(c);
            let _ = write!(
                o,
                "\\usepackage{{framed}}\n\\definecolor{{shadecolor}}{{RGB}}{{{r},{g},{b}}}\n\
                 \\newenvironment{{Shaded}}{{\\begin{{snugshade}}}}{{\\end{{snugshade}}}}"
            );
        }
    }
    for t in TokenType::sorted() {
        let s = style.token(t).cloned().unwrap_or_default();
        let mut body = String::from("#1");
        if let Some(c) = &s.background {
            body = format!("\\colorbox[rgb]{{{}}}{{{body}}}", rgb(c).join(","));
        }
        for (set, command) in [(s.italic, "textit"), (s.bold, "textbf"), (s.underline, "underline")] {
            if set {
                body = format!("\\{command}{{{body}}}");
            }
        }
        if let Some(c) = style.token_color(t) {
            body = format!("\\textcolor[rgb]{{{}}}{{{body}}}", rgb(c).join(","));
        }
        let _ = write!(o, "\n\\newcommand{{\\{}Tok}}[1]{{{body}}}", t.name());
    }
    o
}

/// The `highlighting-commands` template variable of ConTeXt.
pub fn to_context(style: &Style) -> String {
    let mut o = String::new();
    if let Some(c) = &style.background {
        let _ = writeln!(o, "\\definecolor[shadecolor][x={}]", &c[1..]);
    }
    o.push_str(
        "\\defineframedtext [shaded]\n  [backgroundcolor=shadecolor,\n   background=color,\n   frame=off,\n   \
         offset=0pt,\n   width=local]\n\\definetyping [highlighting]\n  [escape=yes,\n   before={\\startshaded},\n   \
         after={\\stopshaded}]\n\\definetype [highlight]\n  [escape=yes]",
    );
    for t in TokenType::sorted() {
        let s = style.token(t).cloned().unwrap_or_default();
        let mut body = String::new();
        if s.bold {
            body.push_str("\\bf ");
        }
        if s.italic {
            body.push_str("\\em ");
        }
        body.push_str("#1");
        if s.underline {
            body = format!("\\underbar{{{body}}}");
        }
        if let Some(c) = style.token_color(t) {
            let [r, g, b] = rgb(c);
            body = format!("\\colored[r={r},g={g},b={b}]{{{body}}}");
        }
        let _ = write!(o, "\n\\define[1]\\{}Tok{{{body}}}", t.name());
    }
    o
}

/// The `highlighting-macros` template variable of ms.
pub fn to_ms(style: &Style) -> String {
    let mut colors: Vec<&str> = Vec::new();
    let globals = [&style.default_color, &style.background, &style.line_number_color, &style.line_number_background];
    let mut tokens: Vec<_> = style.tokens.iter().collect();
    tokens.sort_by_key(|t| t.0);
    for c in globals.into_iter().chain(tokens.iter().flat_map(|t| [&t.1.color, &t.1.background])).flatten() {
        if !colors.contains(&&c[1..]) {
            colors.push(&c[1..]);
        }
    }
    let mut lines: Vec<String> = colors.iter().map(|c| format!(".defcolor {c} rgb #{c}")).collect();
    for t in TokenType::ALL {
        let s = style.token(t).cloned().unwrap_or_default();
        let mut body = String::from("\\\\$1");
        let font = match (s.bold, s.italic) {
            (true, true) => "CBI",
            (true, false) => "CB",
            (false, true) => "CI",
            (false, false) => "",
        };
        if !font.is_empty() {
            body = format!("\\\\f[{font}]{body}\\\\f[C]");
        }
        if let Some(c) = style.token_color(t) {
            body = format!("\\\\m[{}]{body}\\\\m[]", &c[1..]);
        }
        lines.push(format!(".ds {}Tok \\&{body}", t.name()));
    }
    lines.join("\n")
}

/// The `highlighting-definitions` template variable of Typst.
pub fn to_typst(style: &Style) -> String {
    let fill = |c: Option<&str>| c.map_or(String::new(), |c| format!("fill: rgb(\"{c}\")"));
    let number = match &style.line_number_color {
        Some(c) => format!("{}, [ #lnum ]", fill(Some(c))),
        None => "[ #lnum ]".to_owned(),
    };
    let background = style.background.as_ref().map_or("none".to_owned(), |c| format!("rgb(\"{c}\")"));
    let mut o = format!(
        "/* Function definitions for syntax highlighting generated by skylighting: */\n\
         #let EndLine() = raw(\"\\n\")\n\
         #let Skylighting(fill: none, number: false, start: 1, sourcelines) = {{\n   \
         let blocks = []\n   let lnum = start - 1\n   let bgcolor = {background}\n   \
         for ln in sourcelines {{\n     if number {{\n       lnum = lnum + 1\n       \
         blocks = blocks + box(width: if start + sourcelines.len() > 999 {{ 30pt }} else {{ 24pt }}, text({number}))\n     \
         }}\n     blocks = blocks + ln + EndLine()\n   }}\n   block(fill: bgcolor, blocks)\n}}"
    );
    for t in TokenType::sorted() {
        let s = style.token(t).cloned().unwrap_or_default();
        let mut args = Vec::new();
        if s.bold {
            args.push("weight: \"bold\"".to_owned());
        }
        if s.italic {
            args.push("style: \"italic\"".to_owned());
        }
        if let Some(c) = style.token_color(t) {
            args.push(fill(Some(c)));
        }
        args.push("raw(s)".into());
        let mut body = format!("text({})", args.join(","));
        if s.underline {
            body = format!("underline({body})");
        }
        let _ = write!(o, "\n#let {}Tok(s) = {body}", t.name());
    }
    o
}
