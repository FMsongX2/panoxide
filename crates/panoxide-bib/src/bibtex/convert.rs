//! From database entries to CSL references.

use super::latex::{without_comments, Latex};
use super::names::{parse_names, split_and, NameOptions};
use super::parse::{month_number, Entry};
use super::tables::{csl_type, language_tag};
use super::Variant;
use crate::case::TextCase;
use crate::inlines::Inlines;
use crate::lang::Lang;
use crate::model::{raw_date_edtf, Date, Reference, Val};
use crate::output::CiteprocOutput;
use crate::unicode::{is_lower, is_punctuation};
use panoxide_core::ast::Inline;
use panoxide_core::builder::append_inlines;
use panoxide_core::util::stringify;
use panoxide_core::walk::Visitor;
use panoxide_core::{Error, Result};

struct Converter<'a, 'e> {
    latex: &'a mut Latex<'e>,
    entry: &'a Entry,
    /// The language has title case, which is undone.
    english: bool,
    out: Reference<Inlines>,
}

/// Options of polyglossia for varieties of English other than American.
const BRITISH: &[&str] = &["variant=british", "variant=uk", "variant=australian", "variant=newzealand"];

pub fn reference(latex: &mut Latex, entry: &Entry, variant: Variant, english: bool) -> Result<Reference<Inlines>> {
    let field = |k: &str| entry.fields.get(k).map(String::as_str);
    let langid = field("langid").map(|l| l.trim().to_lowercase());
    let is_british = || field("langidopts").is_some_and(|o| BRITISH.contains(&o.trim().to_lowercase().as_str()));
    let language = match langid {
        Some(l) if l == "english" && is_british() => Some("en-GB".to_string()),
        l => {
            let l = l.or_else(|| field("hyphenation").map(|l| l.trim().to_lowercase()));
            l.map(|l| language_tag(&l).map_or(l, str::to_string))
        }
    };
    let mut out = Reference { id: entry.key.clone(), ..Reference::default() };
    let is_talk =
        entry.kind == "unpublished" && ["eventtitle", "eventdate", "venue"].iter().any(|k| field(k).is_some());
    out.type_ = if is_talk { "speech" } else { csl_type(&entry.kind, field("entrysubtype")) }.to_string();
    let english = english && language.as_ref().is_none_or(|l| l == "en" || l.starts_with("en-"));
    if let Some(l) = language {
        out.insert("language", Val::Text(l));
    }
    let mut c = Converter { latex, entry, english, out };
    c.names()?;
    c.dates()?;
    c.titles()?;
    c.numbers()?;
    c.publication(variant)?;
    c.identifiers();
    Ok(c.out)
}

fn concat(parts: impl IntoIterator<Item = Inlines>) -> Inlines {
    parts
        .into_iter()
        .reduce(|mut a, b| {
            append_inlines(&mut a, b);
            a
        })
        .unwrap_or_default()
}

/// Joins two parts with a mark, unless the first already ends with one.
fn join(mut a: Inlines, mark: &str, b: Inlines) -> Inlines {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let marked = matches!(a.last(), Some(Inline::Str(s)) if s.ends_with(['.', '?', '!', ',', ';', ':']));
    if !marked {
        a = concat([a, vec![Inline::Str(mark.into())]]);
    }
    concat([a, vec![Inline::Space], b])
}

impl Converter<'_, '_> {
    fn field(&self, name: &str) -> Option<&str> {
        self.entry.fields.get(name).map(String::as_str)
    }

    /// The first of some fields that the entry has, or else the last.
    fn first_present<'s>(&self, names: &[&'s str]) -> &'s str {
        names.iter().find(|n| self.field(n).is_some()).or(names.last()).copied().unwrap_or("")
    }

    fn insert(&mut self, name: &str, x: Option<Inlines>) {
        if let Some(x) = x {
            self.out.insert(name, Val::Fancy(x));
        }
    }

    fn inlines(&mut self, name: &str) -> Result<Option<Inlines>> {
        match self.entry.fields.get(name) {
            Some(s) => self.latex.field(s),
            None => Ok(None),
        }
    }

    /// Text in which words that are keys of localization strings are replaced by those.
    fn localized(&mut self, name: &str) -> Result<Option<Inlines>> {
        let mut x = self.inlines(name)?;
        for i in x.iter_mut().flatten() {
            if let Inline::Str(s) = i {
                if let Some(string) = self.latex.strings.get(s) {
                    *s = string.to_string();
                }
            }
        }
        Ok(x)
    }

    // ------------------------------------------------------------ names

    fn names(&mut self) -> Result<()> {
        let opts = NameOptions {
            use_prefix: self.option("useprefix") == Some(true),
            junior_comma: self.option("juniorcomma") == Some(true),
        };
        let editor = match self.field("editortype").map(str::trim) {
            Some("director") => "director",
            _ => "editor",
        };
        for (field, variable) in [
            ("author", "author"),
            ("bookauthor", "container-author"),
            ("translator", "translator"),
            ("director", "director"),
            ("editor", editor),
        ] {
            if field == "director" && editor == "director" {
                continue;
            }
            if let Some(s) = self.entry.fields.get(field) {
                let names = match parse_names(self.latex, opts, s) {
                    Err(Error::Parse(_)) => continue,
                    names => names?,
                };
                if !names.is_empty() {
                    self.out.insert(variable, Val::Names(names));
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ dates

    fn dates(&mut self) -> Result<()> {
        for (prefix, variable) in
            [("", "issued"), ("url", "accessed"), ("event", "event-date"), ("orig", "original-date")]
        {
            let parsed = self.field(&format!("{prefix}date")).and_then(|s| {
                if s.trim().is_empty() {
                    return Some(Date::default());
                }
                raw_date_edtf(&s.trim().replace(['?', '%'], ""))
            });
            let date = match parsed {
                Some(d) => Some(d),
                None => self.date_from_parts(prefix)?,
            };
            if let Some(d) = date {
                self.out.insert(variable, Val::Date(d));
            }
        }
        Ok(())
    }

    /// A date in the fields `year`, `month` and `day`.
    fn date_from_parts(&mut self, prefix: &str) -> Result<Option<Date>> {
        let mut parts: Vec<_> = self.date_parts(prefix, "")?.into_iter().collect();
        parts.extend(self.date_parts(prefix, "end")?);
        if !parts.is_empty() {
            return Ok(Some(Date { parts, ..Date::default() }));
        }
        let literal = self.field(&format!("{prefix}year")).map(|s| s.trim().to_string());
        Ok(literal.map(|l| Date { literal: Some(l), ..Date::default() }))
    }

    fn date_parts(&mut self, prefix: &str, end: &str) -> Result<Option<Vec<i64>>> {
        let mut parts = Vec::new();
        for unit in ["year", "month", "day"] {
            let text = self.inlines(&format!("{prefix}{end}{unit}"))?.map(|x| stringify(&x));
            let number =
                text.and_then(|t| if unit == "month" { month_number(t.trim()) } else { t.trim().parse().ok() });
            match number {
                Some(n) => parts.push(n),
                None => break,
            }
        }
        Ok((!parts.is_empty()).then_some(parts))
    }

    // ------------------------------------------------------------ titles

    /// Text whose words in braces are protected from case changes.
    fn title_text(&mut self, name: &str, sentence_case: bool) -> Result<Option<Inlines>> {
        let text = if name == "series" { self.localized(name)? } else { self.inlines(name)? };
        let Some(mut x) = text else { return Ok(None) };
        if self.english || !sentence_case {
            Protect.inlines(&mut x);
            if sentence_case {
                x = x.text_case(Some(&Lang::new("en", Some("US"))), TextCase::SentenceCase);
            }
            Unprotect.inlines(&mut x);
        }
        Ok(Some(x))
    }

    /// Title, subtitle and addition.
    fn full_title(&mut self, names: [&str; 3], sentence_case: bool) -> Result<Option<Inlines>> {
        // Titles of journals keep their case.
        let mut text = |name: &str| self.title_text(name, sentence_case && !name.starts_with("journal"));
        let Some(title) = text(names[0])? else { return Ok(None) };
        let subtitle = text(names[1])?.unwrap_or_default();
        let addon = text(names[2])?.unwrap_or_default();
        Ok(Some(join(join(title, ":", subtitle), ".", addon)))
    }

    fn titles(&mut self) -> Result<()> {
        const TITLE: [&str; 3] = ["title", "subtitle", "titleaddon"];
        const MAIN: [&str; 3] = ["maintitle", "mainsubtitle", "maintitleaddon"];
        const BOOK: [&str; 3] = ["booktitle", "booksubtitle", "booktitleaddon"];
        let kind = self.entry.kind.as_str();
        let periodical = kind == "periodical";
        let part = matches!(kind, "inbook" | "incollection" | "inproceedings" | "inreference" | "bookinbook");
        let has_main = self.field("maintitle").is_some();

        let own = self.full_title(TITLE, true)?;
        let main = has_main && !part;
        let title = if periodical {
            let issue = self.first_present(&["issuetitle", if main { "maintitle" } else { "title" }]);
            let subtitle = self.first_present(&["issuesubtitle", if main { "mainsubtitle" } else { "subtitle" }]);
            self.full_title([issue, subtitle, if main { "maintitleaddon" } else { "titleaddon" }], true)?
        } else if main {
            self.full_title(MAIN, true)?
        } else {
            own.clone()
        };
        self.insert("title", title);

        let names: [&[&str]; 3] = if periodical {
            [&["title", "journaltitle", "journal"], &["subtitle", "journalsubtitle"], &["titleaddon"]]
        } else if part {
            [
                &["maintitle", "booktitle", "journaltitle", "journal"],
                &["mainsubtitle", "booksubtitle", "journalsubtitle"],
                &["maintitleaddon", "booktitleaddon"],
            ]
        } else {
            [&["journaltitle", "journal"], &["journalsubtitle"], &[""]]
        };
        let container = self.full_title(names.map(|n| self.first_present(n)), part)?;
        self.insert("container-title", container);
        if has_main {
            let volume = if part { self.full_title(BOOK, true)? } else { own };
            self.insert("volume-title", volume);
        }

        let short = if self.field("shorttitle").is_some() && (part || !has_main) {
            self.title_text("shorttitle", true)?
        } else {
            let subtitle = if periodical { self.first_present(&["issuesubtitle", "subtitle"]) } else { "subtitle" };
            let more = [self.inlines(subtitle)?, self.inlines("titleaddon")?];
            let has_more = more.iter().flatten().any(|x| !stringify(x).is_empty());
            let title = self.title_text("title", true)?;
            title.and_then(|t| before_colon(&t).or((has_more && !has_main).then_some(t)))
        };
        self.insert("title-short", short);
        let short = if periodical && !has_main && self.field("shorttitle").is_some() {
            self.inlines("shorttitle")?
        } else {
            self.title_text("shortjournal", false)?
        };
        self.insert("container-title-short", short);

        let event = self.title_text("eventtitle", true)?;
        self.insert("event", event);
        let original = self.title_text("origtitle", true)?;
        self.insert("original-title", original);
        let series = match self.field("series").map(str::trim) {
            Some(s) if s.parse::<i64>().is_ok() => {
                let series = self.latex.strings.resolve("jourser");
                let ordinal = self.latex.strings.ordinal(s);
                Some(vec![Inline::Str(ordinal), Inline::Space, Inline::Str(series.into())])
            }
            _ => self.title_text("series", true)?,
        };
        self.insert("collection-title", series);
        Ok(())
    }

    // ------------------------------------------------------------ everything else

    fn numbers(&mut self) -> Result<()> {
        let volume = match (self.inlines("volume")?, self.inlines("part")?) {
            (Some(v), Some(p)) => Some(concat([v, vec![Inline::Str(".".into())], p])),
            (v, p) => v.or(p),
        };
        self.insert("volume", volume);
        let number = match self.entry.kind.as_str() {
            "article" | "periodical" | "suppperiodical" | "review" => "issue",
            "book" | "mvbook" | "inbook" | "bookinbook" | "suppbook" | "collection" | "mvcollection"
            | "incollection" | "suppcollection" | "proceedings" | "mvproceedings" | "inproceedings" | "reference"
            | "mvreference" | "inreference" => "collection-number",
            _ => "number",
        };
        let mut value = self.inlines("number")?;
        if let ("issue", Some(n)) = (number, &mut value) {
            if let Some(issue) = self.inlines("issue")? {
                let n = std::mem::take(n);
                value = Some(if n.is_empty() {
                    issue
                } else {
                    concat([n, vec![Inline::Str(",".into()), Inline::Space], issue])
                });
            }
        }
        self.insert(number, value);
        for (field, variable) in [
            ("volumes", "number-of-volumes"),
            ("chapter", "chapter-number"),
            ("pagetotal", "number-of-pages"),
            ("edition", "edition"),
            ("version", "version"),
        ] {
            let x = self.inlines(field)?;
            self.insert(variable, x);
        }
        let pages = self.inlines("pages")?.map(|mut x| {
            x.map_text(&|t| t.replace('\u{2013}', "-"));
            x
        });
        self.insert("page", pages);
        Ok(())
    }

    /// Items of a list joined by semicolons. BibTeX has no such lists.
    fn list(&mut self, name: &str, variant: Variant) -> Result<Option<Inlines>> {
        if variant == Variant::Bibtex {
            return self.inlines(name);
        }
        let Some(s) = self.entry.fields.get(name) else { return Ok(None) };
        let mut out = Inlines::new();
        for item in split_and(&without_comments(s)) {
            let Some(x) = self.latex.field(item)? else { return Ok(None) };
            if !out.is_empty() {
                out.extend([Inline::Str(";".into()), Inline::Space]);
            }
            out.extend(x);
        }
        Ok((!out.is_empty()).then_some(out))
    }

    fn publication(&mut self, variant: Variant) -> Result<()> {
        let mut publisher = None;
        for f in ["school", "institution", "organization", "howpublished", "publisher"] {
            let x = if f == "howpublished" { self.inlines(f)? } else { self.list(f, variant)? };
            publisher = match (publisher, x) {
                (Some(p), Some(x)) => Some(join(p, ";", x)),
                (p, x) => p.or(x),
            };
        }
        self.insert("publisher", publisher);

        let patent = self.entry.kind == "patent";
        let biblatex = variant == Variant::Biblatex;
        if let (true, Some(places)) = (patent, self.entry.fields.get("location")) {
            let mut out = Vec::new();
            for p in split_and(&without_comments(places)) {
                out.push(match self.latex.strings.get(p) {
                    Some(s) => vec![Inline::Str(s.into())],
                    None => self.latex.field(p)?.unwrap_or_default(),
                });
            }
            let places = out.into_iter().reduce(|a, b| concat([a, vec![Inline::Str(";".into()), Inline::Space], b]));
            self.insert("jurisdiction", places.filter(|x| !x.is_empty()));
        }
        let place = if self.field("address").is_some() || !biblatex || patent { "address" } else { "location" };
        for (field, variable) in [(place, "publisher-place"), ("origlocation", "original-publisher-place")] {
            let places = self.list(field, variant)?;
            self.insert(variable, places);
        }

        let note = if self.entry.kind == "periodical" { None } else { self.inlines("note")? };
        let addendum = if biblatex { self.inlines("addendum")? } else { None };
        let note = match (note, addendum) {
            (Some(n), Some(a)) => Some(join(n, ".", a)),
            (n, a) => n.or(a),
        };
        self.insert("note", note);
        let annote = self.inlines(self.first_present(&["annotation", "annote"]))?;
        self.insert("annote", annote);
        for (field, variable) in [
            ("abstract", "abstract"),
            ("keywords", "keyword"),
            ("venue", "event-place"),
            ("origpublisher", "original-publisher"),
        ] {
            let x = self.inlines(field)?;
            self.insert(variable, x);
        }

        let status = match self.localized("pubstate")? {
            None if matches!(self.out.get("issued"), Some(Val::Date(d)) if d.literal.as_deref() == Some("forthcoming")) => {
                Some(vec![Inline::Str("forthcoming".into())])
            }
            s => s,
        };
        self.insert("status", status);
        let genre = match self.field("type") {
            Some(t) => Some(self.latex.strings.resolve(t).to_string()),
            None => match self.entry.kind.as_str() {
                "mastersthesis" => Some(self.latex.strings.resolve("mathesis").to_string()),
                "phdthesis" => Some(self.latex.strings.resolve("phdthesis").to_string()),
                _ => None,
            },
        };
        if let Some(g) = genre {
            self.out.insert("genre", Val::Text(g));
        }
        Ok(())
    }

    /// Whether an option is there and not `false`.
    fn option(&self, name: &str) -> Option<bool> {
        let options = self.field("options")?.split(',');
        let mut found = options.filter_map(|o| {
            let (k, v) = o.split_once('=').unwrap_or((o, "true"));
            (k.trim() == name).then(|| v.trim().eq_ignore_ascii_case("true"))
        });
        found.next()
    }

    /// Fields that are taken literally.
    fn identifiers(&mut self) {
        for (field, variable) in [
            ("doi", "doi"),
            ("isbn", "isbn"),
            ("issn", "issn"),
            ("pmid", "pmid"),
            ("pmcid", "pmcid"),
            ("library", "call-number"),
            ("ids", "other-ids"),
        ] {
            if field == "doi" && self.option("doi") == Some(false) {
                continue;
            }
            if let Some(s) = self.entry.fields.get(field) {
                self.out.insert(variable, Val::Text(s.clone()));
            }
        }
        let online = matches!(self.entry.kind.as_str(), "online" | "electronic" | "www");
        let url = self.field("url").filter(|_| online || self.option("url") != Some(false));
        let url = url.map(str::to_string).or_else(|| {
            let id = self.field("eprint")?;
            let kind = self.field("eprinttype").or_else(|| self.field("archiveprefix"))?;
            let base = match kind.to_lowercase().as_str() {
                "arxiv" => "https://arxiv.org/abs/",
                "jstor" => "https://www.jstor.org/stable/",
                "pubmed" => "https://www.ncbi.nlm.nih.gov/pubmed/",
                "googlebooks" => "https://books.google.com?id=",
                _ => return None,
            };
            Some(format!("{base}{id}"))
        });
        if let Some(u) = url {
            self.out.insert("url", Val::Text(u));
        }
    }
}

/// The part of a title before a colon outside of formatting.
fn before_colon(x: &Inlines) -> Option<Inlines> {
    let (i, s) = x.iter().enumerate().find_map(|(i, t)| match t {
        Inline::Str(s) => s.split_once(':').map(|(s, _)| (i, s)),
        _ => None,
    })?;
    let mut out = x[..i].to_vec();
    if !s.is_empty() {
        out.push(Inline::Str(s.to_string()));
    }
    Some(out)
}

/// Turns groups in braces to `nocase` spans.
struct Protect;

impl Visitor for Protect {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Span(a, _) = i {
            if a.0.is_empty() && a.1.is_empty() && a.2.is_empty() {
                a.1.push("nocase".into());
            }
        }
    }
}

/// Removes the class where there is no lowercase word that title case would change.
struct Unprotect;

impl Visitor for Unprotect {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Span(a, x) = i {
            let starts_lower = |s: &str| s.split(is_punctuation).any(|w| w.starts_with(is_lower));
            if a.1 == ["nocase"] && !x.iter().any(|i| matches!(i, Inline::Str(s) if starts_lower(s))) {
                a.1.clear();
            }
        }
    }
}
