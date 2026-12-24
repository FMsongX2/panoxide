// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Types.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Types describing CSL styles, locales and citations.

use panoxide_bib::case::TextCase;
use panoxide_bib::lang::Lang;
use panoxide_bib::model::{Reference, Variable};
use panoxide_bib::output::*;
use std::collections::HashMap;
use std::rc::Rc;

pub type Str = Rc<str>;

/// Effects on the output beyond what a style can specify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CiteprocOptions {
    /// Link citations to bibliography entries.
    pub link_citations: bool,
    /// Link DOIs, PMCIDs, PMIDs, URLs and otherwise titles in the bibliography.
    pub link_bibliography: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CitationItemType {
    AuthorOnly,
    SuppressAuthor,
    NormalCite,
}

/// One work within a citation.
#[derive(Debug, Clone, PartialEq)]
pub struct CitationItem<O> {
    pub id: Str,
    pub label: Option<String>,
    pub locator: Option<String>,
    pub type_: CitationItemType,
    pub prefix: Option<O>,
    pub suffix: Option<O>,
    pub data: Option<Reference<O>>,
}

impl<O> CitationItem<O> {
    pub fn new(id: &str) -> Self {
        CitationItem {
            id: id.into(),
            label: None,
            locator: None,
            type_: CitationItemType::NormalCite,
            prefix: None,
            suffix: None,
            data: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Citation<O> {
    pub id: Option<String>,
    /// Forget earlier citations before processing this one.
    pub reset_position: bool,
    pub note_number: Option<i64>,
    pub prefix: Option<O>,
    pub suffix: Option<O>,
    pub items: Vec<CitationItem<O>>,
}

impl<O> Citation<O> {
    pub fn new(items: Vec<CitationItem<O>>) -> Self {
        Citation { id: None, reset_position: false, note_number: None, prefix: None, suffix: None, items }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    All,
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    HasVariable(Variable),
    HasType(Vec<String>),
    IsUncertainDate(Variable),
    IsNumeric(Variable),
    HasLocatorType(Variable),
    HasPosition(Position),
    WouldDisambiguate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    First,
    IbidWithLocator,
    Ibid,
    NearNote,
    Subsequent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateType {
    LocalizedNumeric,
    LocalizedText,
    NonLocalized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowDateParts {
    YearMonthDay,
    YearMonth,
    Year,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DatePartName {
    Year,
    Month,
    Day,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatePartForm {
    Numeric,
    NumericLeadingZeros,
    Ordinal,
    Long,
    Short,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DatePart {
    pub name: DatePartName,
    pub form: DatePartForm,
    pub range_delimiter: Str,
    pub formatting: Formatting,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextType {
    Variable { short: bool, var: Variable },
    Macro(String),
    Term(Rc<Term>),
    Value(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberForm {
    Numeric,
    Ordinal,
    LongOrdinal,
    Roman,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pluralize {
    Contextual,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NamesFormat {
    pub label: Option<(TermForm, Pluralize, Formatting)>,
    pub et_al: Option<(Str, Formatting)>,
    pub name: Option<(NameFormat, Formatting)>,
    pub label_before_name: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelimiterPrecedes {
    Contextual,
    AfterInvertedName,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameForm {
    Long,
    Short,
    Count,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameAsSortOrder {
    First,
    All,
}

/// Options of `cs:name`; `None` means not set at this level.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NameFormat {
    pub given_formatting: Option<Formatting>,
    pub family_formatting: Option<Formatting>,
    pub and_style: Option<TermForm>,
    pub delimiter: Option<Str>,
    pub delimiter_precedes_et_al: Option<DelimiterPrecedes>,
    pub delimiter_precedes_last: Option<DelimiterPrecedes>,
    pub et_al_min: Option<i64>,
    pub et_al_use_first: Option<i64>,
    pub et_al_subsequent_use_first: Option<i64>,
    pub et_al_subsequent_min: Option<i64>,
    pub et_al_use_last: Option<bool>,
    pub form: Option<NameForm>,
    pub initialize: Option<bool>,
    pub initialize_with: Option<Str>,
    pub as_sort_order: Option<NameAsSortOrder>,
    pub sort_separator: Option<Str>,
}

impl NameFormat {
    /// Fills unset options from `b`.
    pub fn or(&self, b: &NameFormat) -> NameFormat {
        macro_rules! pick {
            ($($f:ident),*) => { NameFormat { $($f: self.$f.clone().or_else(|| b.$f.clone())),* } };
        }
        pick!(
            given_formatting,
            family_formatting,
            and_style,
            delimiter,
            delimiter_precedes_et_al,
            delimiter_precedes_last,
            et_al_min,
            et_al_use_first,
            et_al_subsequent_use_first,
            et_al_subsequent_min,
            et_al_use_last,
            form,
            initialize,
            initialize_with,
            as_sort_order,
            sort_separator
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ElementKind {
    Text(TextType),
    Date { var: Variable, type_: DateType, show: Option<ShowDateParts>, parts: Vec<DatePart> },
    Number { var: Variable, form: NumberForm },
    Names { vars: Vec<Variable>, format: Rc<NamesFormat>, substitute: Vec<Element> },
    Label { var: Variable, form: TermForm, pluralize: Pluralize },
    Group(Vec<Element>),
    Choose(Vec<(Match, Vec<Condition>, Vec<Element>)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub kind: ElementKind,
    pub formatting: Formatting,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Formatting {
    pub lang: Option<Rc<Lang>>,
    pub font_style: Option<FontStyle>,
    pub font_variant: Option<FontVariant>,
    pub font_weight: Option<FontWeight>,
    pub text_decoration: Option<TextDecoration>,
    pub vertical_align: Option<VerticalAlign>,
    pub prefix: Option<Str>,
    pub suffix: Option<Str>,
    pub display: Option<Display>,
    pub text_case: Option<TextCase>,
    pub delimiter: Option<Str>,
    pub strip_periods: bool,
    pub quotes: bool,
    /// Put affixes inside the other formatting.
    pub affixes_inside: bool,
}

impl Formatting {
    /// Fills unset options from `b`.
    pub fn or(&self, b: &Formatting) -> Formatting {
        Formatting {
            lang: self.lang.clone().or_else(|| b.lang.clone()),
            font_style: self.font_style.or(b.font_style),
            font_variant: self.font_variant.or(b.font_variant),
            font_weight: self.font_weight.or(b.font_weight),
            text_decoration: self.text_decoration.or(b.text_decoration),
            vertical_align: self.vertical_align.or(b.vertical_align),
            prefix: self.prefix.clone().or_else(|| b.prefix.clone()),
            suffix: self.suffix.clone().or_else(|| b.suffix.clone()),
            display: self.display.or(b.display),
            text_case: self.text_case.or(b.text_case),
            delimiter: self.delimiter.clone().or_else(|| b.delimiter.clone()),
            strip_periods: self.strip_periods || b.strip_periods,
            quotes: self.quotes || b.quotes,
            affixes_inside: self.affixes_inside || b.affixes_inside,
        }
    }
    pub fn is_default(&self) -> bool {
        *self == Formatting::default()
    }
    pub fn delimited(d: impl Into<Str>) -> Self {
        Formatting { delimiter: Some(d.into()), ..Default::default() }
    }
    pub fn prefixed(p: impl Into<Str>) -> Self {
        Formatting { prefix: Some(p.into()), ..Default::default() }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SortKeySpec {
    Variable(bool, Variable),
    Macro(bool, Box<NameFormat>, String),
}

impl SortKeySpec {
    pub fn descending(&self) -> bool {
        match self {
            SortKeySpec::Variable(d, _) | SortKeySpec::Macro(d, ..) => *d,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub collapse: Option<Collapsing>,
    pub year_suffix_delimiter: Option<Str>,
    pub after_collapse_delimiter: Option<Str>,
    pub name_format: NameFormat,
    pub formatting: Formatting,
    pub elements: Vec<Element>,
    pub sort_keys: Vec<SortKeySpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collapsing {
    CitationNumber,
    Year,
    YearSuffix,
    YearSuffixRanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GivenNameRule {
    AllNames,
    AllNamesWithInitials,
    PrimaryName,
    PrimaryNameWithInitials,
    ByCite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoteNonDroppingParticle {
    DisplayAndSort,
    SortOnly,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubstituteRule {
    CompleteAll,
    CompleteEach,
    PartialEach,
    PartialFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageRangeFormat {
    Chicago15,
    Chicago16,
    Expanded,
    Minimal,
    MinimalTwo,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StyleOptions {
    pub is_note_style: bool,
    pub default_locale: Option<Lang>,
    pub demote_non_dropping_particle: DemoteNonDroppingParticle,
    pub initialize_with_hyphen: bool,
    pub page_range_format: Option<PageRangeFormat>,
    pub disambiguate_add_names: bool,
    pub disambiguate_add_given_names: Option<GivenNameRule>,
    pub disambiguate_add_year_suffix: bool,
    pub near_note_distance: Option<i64>,
    pub cite_group_delimiter: Option<Str>,
    pub line_spacing: Option<i64>,
    pub entry_spacing: Option<i64>,
    pub hanging_indent: bool,
    pub second_field_align: bool,
    pub subsequent_author_substitute: Option<(String, SubstituteRule)>,
    pub uses_year_suffix_variable: bool,
    pub name_format: NameFormat,
}

/// Abbreviations by variable and (case-insensitive) content.
pub type Abbreviations = HashMap<String, HashMap<String, String>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub options: StyleOptions,
    pub citation: Layout,
    pub bibliography: Option<Layout>,
    pub locales: Vec<Locale>,
    pub abbreviations: Option<Abbreviations>,
    pub macros: HashMap<String, Vec<Element>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermForm {
    Long,
    Short,
    Verb,
    VerbShort,
    Symbol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermNumber {
    Singular,
    Plural,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermGender {
    Masculine,
    Feminine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermMatch {
    LastDigit,
    LastTwoDigits,
    WholeNumber,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub name: Str,
    pub form: TermForm,
    pub number: Option<TermNumber>,
    pub gender: Option<TermGender>,
    pub gender_form: Option<TermGender>,
    pub match_: Option<TermMatch>,
}

impl Term {
    pub fn new(name: impl Into<Str>, form: TermForm) -> Self {
        Term { name: name.into(), form, number: None, gender: None, gender_form: None, match_: None }
    }
    /// Same name and form; the other attributes match when unset on either side.
    pub fn matches(&self, o: &Term) -> bool {
        fn ok<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
            a.is_none() || b.is_none() || a == b
        }
        self.name == o.name
            && self.form == o.form
            && ok(self.number, o.number)
            && ok(self.gender, o.gender)
            && ok(self.gender_form, o.gender_form)
            && ok(self.match_, o.match_)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Locale {
    pub language: Option<Lang>,
    pub punctuation_in_quote: Option<bool>,
    pub limit_day_ordinals_to_day_1: Option<bool>,
    pub dates: HashMap<DateType, (Vec<DatePart>, Formatting)>,
    pub terms: HashMap<Str, Vec<(Rc<Term>, Str)>>,
}

impl Locale {
    /// Adds the definitions of `other`, which have lower precedence.
    pub fn merge(&mut self, other: &Locale) {
        if self.language.is_none() {
            self.language.clone_from(&other.language);
        }
        self.punctuation_in_quote = self.punctuation_in_quote.or(other.punctuation_in_quote);
        self.limit_day_ordinals_to_day_1 = self.limit_day_ordinals_to_day_1.or(other.limit_day_ordinals_to_day_1);
        for (k, v) in &other.dates {
            self.dates.entry(*k).or_insert_with(|| v.clone());
        }
        for (k, v) in &other.terms {
            self.terms.entry(k.clone()).or_default().extend(v.iter().cloned());
        }
    }

    pub fn quotes(&self) -> Quotes {
        let get = |name: &str, default: String| {
            self.terms.get(name).and_then(|v| v.first()).map_or(default, |(_, t)| t.to_string())
        };
        let d = Quotes::default();
        Quotes {
            outer: (get("open-quote", d.outer.0), get("close-quote", d.outer.1)),
            inner: (get("open-inner-quote", d.inner.0), get("close-inner-quote", d.inner.1)),
        }
    }
}
