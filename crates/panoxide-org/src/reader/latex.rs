//! LaTeX fragments and entities.

use super::inline::raw_tex;
use super::source::Source;
use super::Reader;
use panoxide_core::ast::*;
use panoxide_core::uri::named_entity;

/// Environments that contain formulas; they are part of paragraphs.
const MATH_ENVIRONMENTS: &[&str] = &[
    "align",
    "align*",
    "alignat",
    "alignat*",
    "darray",
    "dgroup",
    "displaymath",
    "dmath",
    "dmath*",
    "eqnarray",
    "eqnarray*",
    "equation",
    "equation*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "math",
    "multline",
    "multline*",
    "subequations",
];

pub(super) fn is_math_environment(name: &str) -> bool {
    MATH_ENVIRONMENTS.binary_search(&name).is_ok()
}

/// The name of the environment that starts at the beginning of `line`.
pub(super) fn environment_name(line: &str) -> Option<&str> {
    let name = line.strip_prefix("\\begin{")?;
    let name = &name[..name.find('}')?];
    let letters = name.strip_suffix('*').unwrap_or(name);
    (!letters.is_empty() && letters.chars().all(char::is_alphanumeric)).then_some(name)
}

/// The name of the environment that starts in line `i`, and the line at the
/// end of which it ends.
pub(super) fn environment<'t>(src: &Source<'t>, i: usize, end: usize) -> Option<(&'t str, usize)> {
    let name = environment_name(src.lines[i].trim_start())?;
    let close = format!("\\end{{{name}}}");
    let is_end = |l: &str| l.trim_end().ends_with(&close).then_some(());
    Some((name, src.find_end(i, end, close.clone(), is_end)?.0))
}

/// Entities that are also names of LaTeX commands outside of paragraphs.
const BLOCK_ENTITIES: &[&str] = &["par", "part"];

/// The text for an entity in Org's list: HTML names and a few others.
fn entity(name: &str) -> Option<&'static str> {
    match name {
        // A font switch, whose text belongs to it.
        "it" => None,
        "slash" => Some("/"),
        "smiley" => Some("\u{263a}"),
        _ => named_entity(name),
    }
}

/// An entity such as `\alpha` or a LaTeX command or formula at the start of `s`.
pub(super) fn inline(r: &Reader, s: &str) -> Option<(usize, Vec<Inline>)> {
    if let Some(name) = s.strip_prefix("\\begin{") {
        let name = &name[..name.find('}')?];
        if !is_math_environment(name) {
            return None;
        }
        let close = format!("\\end{{{name}}}");
        let n = s.find(&close)? + close.len();
        return Some((n, raw_tex(r.settings.tex, &s[..n])?));
    }
    if !s[1..].starts_with(char::is_alphabetic) {
        return None;
    }
    let len = 1 + s[1..]
        .find(|c: char| !c.is_alphabetic())
        .unwrap_or(s.len() - 1);
    if BLOCK_ENTITIES.contains(&&s[1..len]) {
        return None;
    }
    if let Some(text) = entity(&s[1..len]) {
        let groups = s[len..].len() - s[len..].trim_start_matches("{}").len();
        let after = &s[len + groups..];
        // Not an overlay specification as in Beamer.
        if after.starts_with('<') {
            // Commands of the same name may lack an argument.
            panoxide_latex_reader::raw_latex_inline(s)?;
            return r
                .settings
                .entities
                .then(|| (len + groups, vec![Inline::Str(text.into())]));
        }
    }
    let raw = match &s[1..len] {
        "xspace" => return None,
        "Cref" | "autoref" | "cref" | "eqref" | "label" | "ref" | "vref" | "mbox" => {
            &s[..with_argument(s, len)?]
        }
        _ => s[..panoxide_latex_reader::raw_latex_inline(s)?].trim_end(),
    };
    let n = raw.len();
    let name = raw[1..].trim_end_matches("{}");
    if let Some(text) = entity(name) {
        return r
            .settings
            .entities
            .then(|| (n, vec![Inline::Str(text.into())]));
    }
    if let Ok(content) = panoxide_math::tex_to_inlines(MathType::InlineMath, raw) {
        return Some((n, content));
    }
    // Empty braces that only end the name of a command are left out.
    let takes_argument = || {
        panoxide_latex_reader::raw_latex_inline(&format!("\\{name}{{a}}"))
            .is_none_or(|n| n > 1 + name.len())
    };
    let raw = if raw.len() == name.len() + 3 && !takes_argument() {
        &raw[..1 + name.len()]
    } else {
        raw
    };
    Some((n, raw_tex(r.settings.tex, raw)?))
}

/// Length of a command of `len` bytes with its only argument. A single letter
/// can be the argument of `\mbox`.
fn with_argument(s: &str, len: usize) -> Option<usize> {
    let at = len + usize::from(s[len..].starts_with('*') && !s.starts_with("\\mbox"));
    let after = s[at..].trim_start_matches([' ', '\t']);
    let start = s.len() - after.len();
    let first = after.chars().next().filter(|c| !c.is_whitespace())?;
    if first != '{' {
        return s.starts_with("\\mbox").then_some(start + first.len_utf8());
    }
    let mut depth = 0;
    let mut escaped = false;
    let n = after.find(|c| {
        match c {
            '{' if !escaped => depth += 1,
            '}' if !escaped => depth -= 1,
            _ => {}
        }
        escaped = c == '\\' && !escaped;
        depth == 0
    })?;
    Some(start + n + 1)
}
