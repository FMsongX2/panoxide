//! Citations with natbib and biblatex commands.

use super::*;
use panoxide_core::ast::*;
use panoxide_core::lang::Lang;
use panoxide_core::util::stringify;
use panoxide_layout::{braces, brackets, literal, space};

impl Writer<'_> {
    pub(super) fn natbib(&mut self, cs: &[Citation]) -> Doc {
        use CitationMode::*;
        let ids = |cs: &[Citation]| cs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", ");
        let simple = cs.iter().all(|c| c.mode == NormalCitation)
            && cs.iter().skip(1).all(|c| c.prefix.is_empty())
            && cs.iter().rev().skip(1).all(|c| c.suffix.is_empty());
        match cs {
            [c] => {
                let command = match c.mode {
                    AuthorInText => "\\citet",
                    SuppressAuthor => "\\citeyearpar",
                    NormalCitation => "\\citep",
                };
                self.cite_command(command, &c.prefix, &clean_suffix(&c.suffix), &c.id)
            }
            _ if simple => {
                let prefix = cs.first().map_or(&[][..], |c| &c.prefix);
                let suffix = cs.last().map_or(&[][..], |c| &c.suffix);
                self.cite_command("\\citep", prefix, &clean_suffix(suffix), &ids(cs))
            }
            [first, rest @ ..] if first.mode == AuthorInText => {
                let year = Citation { mode: SuppressAuthor, ..first.clone() };
                let all: Vec<Citation> = std::iter::once(year).chain(rest.iter().cloned()).collect();
                literal(&format!("\\citeauthor{{{}}}", first.id)) + space() + self.citetext(&all)
            }
            _ => self.citetext(cs),
        }
    }

    fn citetext(&mut self, cs: &[Citation]) -> Doc {
        let mut parts = Doc::Empty;
        for (i, c) in cs.iter().enumerate() {
            if i > 0 {
                parts += "; ";
            }
            let command = match c.mode {
                CitationMode::AuthorInText => "\\citealt",
                CitationMode::SuppressAuthor => "\\citeyear",
                CitationMode::NormalCitation => "\\citealp",
            };
            parts += self.cite_command(command, &c.prefix, &clean_suffix(&c.suffix), &c.id);
        }
        literal("\\citetext") + braces(parts)
    }

    pub(super) fn biblatex(&mut self, cs: &[Citation]) -> Doc {
        let Some(first) = cs.first() else { return Doc::Empty };
        // Keys without notes of their own are added to the citation before them.
        let mut groups: Vec<(&Citation, String)> = Vec::new();
        for c in cs {
            match groups.last_mut() {
                Some((g, ids)) if g.suffix.is_empty() && c.prefix.is_empty() && c.suffix.is_empty() => {
                    ids.push(',');
                    ids.push_str(&c.id);
                }
                _ => groups.push((c, c.id.clone())),
            }
        }
        let plural = if groups.len() > 1 || cs.len() > 1 && !first.prefix.is_empty() { "s" } else { "" };
        let command = match first.mode {
            CitationMode::AuthorInText => format!("\\textcite{plural}"),
            CitationMode::SuppressAuthor => format!("\\autocite{plural}*"),
            CitationMode::NormalCitation => format!("\\autocite{plural}"),
        };
        let mut doc = literal(&command);
        for (c, ids) in groups {
            let suffix = self.without_page_label(clean_suffix(&c.suffix));
            doc += self.cite_command("", &c.prefix, &suffix, &ids);
        }
        doc
    }

    fn cite_command(&mut self, command: &str, prefix: &[Inline], suffix: &[Inline], ids: &str) -> Doc {
        let mut doc = literal(command);
        let (prefix, suffix) = (self.inlines(prefix), self.inlines(suffix));
        let has_prefix = !prefix.is_empty();
        if has_prefix {
            doc += brackets(prefix);
        }
        if has_prefix || !suffix.is_empty() {
            doc += brackets(suffix);
        }
        doc + literal(&format!("{{{ids}}}"))
    }

    /// Removes `p.` and the like, which biblatex prints itself.
    fn without_page_label(&self, original: Vec<Inline>) -> Vec<Inline> {
        let is_space = |i: &Inline| matches!(i, Inline::Space | Inline::SoftBreak);
        let start = original.iter().take_while(|i| is_space(i)).count();
        // Markup of labels and locators is lost.
        let mut v = original.clone();
        for i in v.iter_mut().skip(start).take(3) {
            if !matches!(
                i,
                Inline::Str(_)
                    | Inline::Space
                    | Inline::SoftBreak
                    | Inline::LineBreak
                    | Inline::Math(..)
                    | Inline::RawInline(..)
            ) {
                *i = Inline::Str(stringify(std::slice::from_ref(i)));
            }
        }
        let Some(Inline::Str(s)) = v.get(start) else { return original };
        let word = s.trim_start_matches('\u{A0}');
        let label =
            page_labels(self.lang.as_ref()).iter().rev().find_map(|l| Some((l, prefix_ignoring_case(word, l)?)));
        let (at, rest) = match label {
            // Only a non-breaking space is left out if there is one.
            None if word.chars().take_while(|c| *c != '\u{A0}').any(|c| c.is_ascii_digit()) => {
                (if word.len() < s.len() { 0 } else { start }, word.to_string())
            }
            None => return original,
            Some((label, n)) => {
                let rest = word[n..].trim_start_matches('\u{A0}');
                if rest.is_empty() {
                    match (v.get(start + 1), v.get(start + 2)) {
                        (Some(i), Some(Inline::Str(next))) if is_space(i) && is_locator(next) => {
                            (start + 2, next.clone())
                        }
                        (Some(Inline::Str(next)), _) if is_locator(next) => (start + 1, next.clone()),
                        _ => return original,
                    }
                } else if is_locator(rest) && (label.ends_with('.') || rest.len() < word.len() - n) {
                    (start, rest.to_string())
                } else {
                    return original;
                }
            }
        };
        if at < start {
            v[start] = Inline::Str(rest);
        } else {
            v.drain(..at);
            v[0] = Inline::Str(rest);
        }
        v
    }
}

/// Whether a word is a number, possibly a roman one.
fn is_locator(s: &str) -> bool {
    s.contains(|c: char| c.is_ascii_digit())
        || s.chars().all(|c| {
            matches!(c.to_ascii_lowercase(), 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm' | '-' | '\u{2013}' | ',' | '.')
        }) && s.starts_with(|c: char| c.is_ascii_alphabetic())
}

fn prefix_ignoring_case(s: &str, prefix: &str) -> Option<usize> {
    let mut chars = s.char_indices();
    for p in prefix.chars() {
        let (_, c) = chars.next()?;
        if !c.to_lowercase().eq(p.to_lowercase()) {
            return None;
        }
    }
    Some(s.len() - chars.as_str().len())
}

/// Removes the punctuation between a citation and its suffix, which the
/// citation commands print themselves, and braces marking a locator.
fn clean_suffix(v: &[Inline]) -> Vec<Inline> {
    let mut v: Vec<Inline> = v
        .iter()
        .map(|i| match i {
            Inline::Str(s) => Inline::Str(s.replace(['{', '}'], "")),
            i => i.clone(),
        })
        .collect();
    if let Some(Inline::Str(s)) = v.first_mut() {
        if s.starts_with(is_punctuation) {
            s.remove(0);
            if s.is_empty() {
                v.remove(0);
                if v.first() == Some(&Inline::Space) {
                    v.remove(0);
                }
            }
        }
    }
    v
}

/// Punctuation in the sense of Unicode, which excludes symbols.
fn is_punctuation(c: char) -> bool {
    match c {
        '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~' => false,
        '\u{A1}' | '\u{A7}' | '\u{AB}' | '\u{B6}' | '\u{B7}' | '\u{BB}' | '\u{BF}' | '\u{37E}' | '\u{387}' => true,
        '\u{2044}' | '\u{2052}' => false,
        '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' => true,
        '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301F}' => true,
        c => c.is_ascii_punctuation(),
    }
}

/// Words for "page" and "pages" in citations, shorter ones first.
fn page_labels(lang: Option<&Lang>) -> &'static [&'static str] {
    match lang.map_or("en", |l| l.language.as_str()) {
        "en" => &["p.", "pp.", "page", "pages"],
        "de" => &["S.", "Seite", "Seiten"],
        "fr" => &["p.", "page", "pages"],
        "es" | "pt" if lang.is_some_and(|l| l.region.as_deref() == Some("BR")) => &["p.", "página", "páginas"],
        "es" | "pt" => &["p.", "pp.", "página", "páginas"],
        "it" => &["p.", "pp.", "pagina", "pagine"],
        "nl" | "ro" | "la" => &["p.", "pp.", "pagina"],
        "sv" => &["s."],
        "da" => &["s.", "side", "sider"],
        "nb" | "nn" => &["s.", "side"],
        "fi" => &["s.", "sivu", "sivut"],
        "pl" => &["s."],
        "cs" | "sk" => &["s.", "strana", "strany"],
        "ru" | "uk" => &["с."],
        "bg" | "sr" => &["стр."],
        "hr" | "sl" => &["str."],
        "el" => &["σελ."],
        "hu" => &["o.", "oldal"],
        "tr" => &["s.", "sayfa"],
        "ja" => &["p.", "pp.", "ページ"],
        "zh" if lang.is_some_and(|l| l.region.as_deref() == Some("TW")) => &["頁"],
        "zh" => &["页"],
        "ko" | "mn" => &["p", "pp"],
        "ca" | "km" => &["p.", "pp."],
        "lv" => &["lpp."],
        "lt" => &["p."],
        "is" => &["bls."],
        "vi" => &["trang"],
        "af" => &["bl."],
        "cy" => &["t."],
        _ => &[],
    }
}
