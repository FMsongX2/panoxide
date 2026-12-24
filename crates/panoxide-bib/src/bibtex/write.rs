//! Writes references as BibTeX or BibLaTeX entries.

use super::Variant;
use crate::case::TextCase;
use crate::unicode::{is_letter, is_lower, is_space};
use crate::inlines::{children_mut, Inlines};
use crate::lang::Lang;
use crate::model::{Date, Name, Reference, Val};
use crate::output::CiteprocOutput;
use panoxide_core::ast::{Attr, Block, Inline, Pandoc};
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{hang, hsep, literal};

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

pub fn write(refs: &[Reference<Inlines>], variant: Variant, opts: &WriterOptions, env: &mut Env) -> Result<String> {
    let plain = WriterOptions { wrap: WrapOption::None, template: None, ..opts.clone() };
    let width = (opts.wrap == WrapOption::Auto).then_some(opts.columns);
    let mut w = Writer { opts: plain, env, width, variant };
    let mut out = String::new();
    for r in refs {
        w.entry(r, &mut out)?;
    }
    Ok(out)
}

enum Value {
    /// LaTeX that can be broken at spaces.
    Filled(String),
    Verbatim(String),
}

struct Writer<'a> {
    opts: WriterOptions,
    env: &'a mut Env,
    width: Option<usize>,
    variant: Variant,
}

fn entry_type(csl_type: &str, variant: Variant) -> &'static str {
    let biblatex = variant == Variant::Biblatex;
    match csl_type {
        "article-journal" | "article-magazine" | "article-newspaper" => "article",
        "book" => "book",
        "chapter" => "inbook",
        "entry-encyclopedia" if biblatex => "inreference",
        "entry-encyclopedia" => "inbook",
        "pamphlet" => "booklet",
        "paper-conference" => "inproceedings",
        "report" if biblatex => "report",
        "report" => "techreport",
        "speech" | "manuscript" => "unpublished",
        "thesis" => "phdthesis",
        "dataset" if biblatex => "dataset",
        "graphic" if biblatex => "artwork",
        "legal_case" if biblatex => "jurisdiction",
        "legislation" if biblatex => "legislation",
        "motion_picture" if biblatex => "movie",
        "patent" if biblatex => "patent",
        "personal_communication" if biblatex => "letter",
        "review" if biblatex => "review",
        "software" if biblatex => "software",
        "song" if biblatex => "music",
        "treaty" if biblatex => "legal",
        "webpage" if biblatex => "online",
        _ => "misc",
    }
}

impl Writer<'_> {
    fn entry(&mut self, r: &Reference<Inlines>, out: &mut String) -> Result<()> {
        let biblatex = self.variant == Variant::Biblatex;
        let mut kind = entry_type(&r.type_, self.variant);
        if r.type_ == "chapter" && matches!(r.get("editor"), Some(Val::Names(_))) {
            kind = "incollection";
        }
        out.push_str(&format!("@{kind}{{{},\n", r.id));
        let mut fields = Vec::new();
        for f in ["author", "editor", "translator"] {
            if let Some(Val::Names(names)) = r.get(f) {
                let names = names.iter().map(|n| self.name(n)).collect::<Result<Vec<_>>>()?;
                fields.push((f, Value::Filled(names.join(" and "))));
            }
        }
        let field = |name| r.get(name).and_then(inlines);
        self.push(&mut fields, "publisher", field("publisher"))?;
        let title = field("title").map(|t| self.title(t, r));
        self.push(&mut fields, "title", title)?;
        match kind {
            "article" | "review" => self.push(&mut fields, "journal", field("container-title"))?,
            "inbook" | "incollection" | "inproceedings" | "inreference" => {
                self.push(&mut fields, "booktitle", field("volume-title").or_else(|| field("container-title")))?;
            }
            _ => {}
        }
        self.push(&mut fields, "series", field("collection-title"))?;
        self.push(&mut fields, "edition", field("edition"))?;
        self.push(&mut fields, "volume", field("volume"))?;
        let number = ["number", "collection-number", "issue"].iter().find_map(|n| field(n));
        self.push(&mut fields, "number", number)?;
        self.push(&mut fields, "pages", field("page"))?;
        if biblatex {
            self.push(&mut fields, "pagetotal", field("number-of-pages"))?;
            self.push(&mut fields, "version", field("version"))?;
            for (name, variable) in [("date", "issued"), ("eventdate", "event-date"), ("urldate", "accessed")] {
                if let Some(Val::Date(d)) = r.get(variable) {
                    self.push(&mut fields, name, Some(vec![Inline::Str(edtf(d))]))?;
                }
            }
        } else if let Some(Val::Date(d)) = r.get("issued") {
            let (year, month) = year_and_month(d);
            fields.extend(year.map(|y| ("year", Value::Verbatim(y))));
            fields.extend(month.map(|m| ("month", Value::Verbatim(m))));
        }
        self.push(&mut fields, "address", field("publisher-place"))?;
        if biblatex {
            for (name, variable) in [("url", "url"), ("doi", "doi"), ("isbn", "isbn"), ("issn", "issn")] {
                fields.extend(r.get(variable).and_then(Val::to_text).map(|s| (name, Value::Verbatim(s))));
            }
            let subtype = match r.type_.as_str() {
                "article-magazine" => Some("magazine"),
                "article-newspaper" => Some("newspaper"),
                _ => None,
            };
            fields.extend(subtype.map(|s| ("entrysubtype", Value::Verbatim(s.to_string()))));
        }
        self.push(&mut fields, "note", field("note"))?;
        if biblatex {
            self.push(&mut fields, "langid", field("language"))?;
            self.push(&mut fields, "abstract", field("abstract"))?;
        }
        self.push(&mut fields, "annote", field("annote"))?;
        if !biblatex {
            for (name, variable) in [("url", "url"), ("doi", "doi")] {
                fields.extend(r.get(variable).and_then(Val::to_text).map(|s| (name, Value::Verbatim(s))));
            }
        }

        for (i, (name, value)) in fields.iter().enumerate() {
            let value = match value {
                Value::Verbatim(s) => literal(s),
                Value::Filled(s) => hsep(s.split(is_space).filter(|w| !w.is_empty()).map(literal)),
            };
            let field = hang(4, literal(&format!("  {name} = {{")), value + literal("}"));
            out.push_str(&field.render(self.width));
            out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
        }
        out.push_str("}\n");
        Ok(())
    }

    fn push(&mut self, fields: &mut Vec<(&'static str, Value)>, name: &'static str, x: Option<Inlines>) -> Result<()> {
        if let Some(x) = x {
            fields.push((name, Value::Filled(self.latex(x)?)));
        }
        Ok(())
    }

    fn latex(&mut self, x: Inlines) -> Result<String> {
        let doc = Pandoc::new(Default::default(), vec![Block::Plain(x)]);
        match panoxide_latex::write_latex(&doc, &self.opts, self.env)? {
            Output::Text(s) => Ok(s.trim_end_matches('\n').to_string()),
            Output::Bytes(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        }
    }

    fn name(&mut self, n: &Name) -> Result<String> {
        if let Some(l) = &n.literal {
            // Spaces at the start stay, as after a command that is left out.
            let space = if l.starts_with(' ') { " " } else { "" };
            return Ok(format!("{{{space}{}}}", self.text(l)?));
        }
        let mut s = String::new();
        if let Some(p) = &n.non_dropping_particle {
            s.push_str(p);
            s.push(' ');
        }
        s.push_str(n.family.as_deref().unwrap_or(""));
        if let Some(x) = &n.suffix {
            s.push_str(if n.comma_suffix { " , " } else { " " });
            s.push_str(x);
        }
        if let Some(g) = &n.given {
            s.push_str(", ");
            s.push_str(g);
        }
        if let Some(p) = &n.dropping_particle {
            s.push_str(if n.given.is_some() { " " } else { "" });
            s.push_str(p);
        }
        self.text(&s)
    }

    fn text(&mut self, s: &str) -> Result<String> {
        self.latex(panoxide_core::builder::text(s))
    }

    /// Undoes what readers do to titles: words get capitals, and those that have them get braces.
    fn title(&self, mut t: Inlines, r: &Reference<Inlines>) -> Inlines {
        let language = r.get("language").and_then(Val::to_text);
        let language = language.as_deref().and_then(Lang::parse);
        if language.is_some_and(|l| l.language != "en") {
            return match self.variant {
                Variant::Biblatex => t,
                Variant::Bibtex => vec![Inline::Span(Attr::empty(), t)],
            };
        }
        let start = usize::from(matches!(t.first(), Some(Inline::Str(_))));
        protect_words(&mut t[start..]);
        t.text_case(Some(&Lang::new("en", None)), TextCase::TitleCase)
    }

}

fn protect_words(ils: &mut [Inline]) {
    for i in ils {
        if let Inline::Str(s) = i {
            if s.contains(|c| is_letter(c) && !is_lower(c)) {
                *i = Inline::Span(crate::inlines::class_attr("nocase"), vec![Inline::Str(std::mem::take(s))]);
            }
        } else if let Some(x) = children_mut(i) {
            protect_words(x);
        }
    }
}

fn inlines(v: &Val<Inlines>) -> Option<Inlines> {
    match v {
        Val::Fancy(x) => Some(x.clone()),
        v => v.to_text().map(|t| panoxide_core::builder::text(&t)),
    }
}

/// Date parts with the season as a month from 21.
fn parts_with_season(d: &Date) -> Vec<Vec<i64>> {
    let mut parts = d.parts.clone();
    if let (Some(s), [p]) = (d.season, &mut parts[..]) {
        p.push(20 + s);
    }
    parts
}

fn edtf(d: &Date) -> String {
    if let Some(l) = &d.literal {
        return l.clone();
    }
    let part = |p: &Vec<i64>| p.iter().map(|n| format!("{n:02}")).collect::<Vec<_>>().join("-");
    let mut s = parts_with_season(d).iter().map(part).collect::<Vec<_>>().join("/");
    if d.circa {
        s.push('~');
    }
    s
}

fn year_and_month(d: &Date) -> (Option<String>, Option<String>) {
    if let Some(l) = &d.literal {
        return (Some(l.clone()), None);
    }
    let parts = parts_with_season(d);
    if parts.is_empty() {
        return (None, None);
    }
    let years: Vec<_> = parts.iter().filter_map(|p| p.first()).map(|y| format!("{y:04}")).collect();
    let month = |m: &i64| match usize::try_from(*m) {
        Ok(i @ 1..=12) => MONTHS[i - 1].to_string(),
        _ => m.to_string(),
    };
    let months: Vec<_> = parts.iter().filter_map(|p| p.get(1)).map(month).collect();
    let all_have_months = months.len() == parts.len();
    (Some(years.join("--")), all_have_months.then(|| months.join("--")))
}
