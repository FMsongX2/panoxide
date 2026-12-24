// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Element and Citeproc.Locale.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! CSL locale files.

use crate::types::*;
use panoxide_bib::case::TextCase;
use panoxide_bib::lang::Lang;
use panoxide_bib::output::*;
use panoxide_bib::unicode::is_space;
use roxmltree::Node;
use std::rc::Rc;

pub type ParseResult<T> = Result<T, String>;

/// Parses XML, reporting errors like the processor does.
pub fn parse_xml(text: &str) -> ParseResult<roxmltree::Document<'_>> {
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}').trim_start(), opts)
        .map_err(|e| format!("CiteprocXMLError: {e}"))
}

/// Attribute by name, whatever its namespace.
pub fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

pub fn attr_str(n: Node, name: &str) -> Option<Str> {
    attr(n, name).map(Into::into)
}

pub fn elements<'a, 'i: 'a>(n: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(|c| c.is_element())
}

pub fn elements_named<'a, 'i: 'a>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    elements(n).filter(move |c| c.tag_name().name() == name)
}

fn text_content(n: Node) -> String {
    n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect()
}

pub fn formatting(n: Node) -> Formatting {
    Formatting {
        lang: None,
        font_style: match attr(n, "font-style") {
            Some("italic") => Some(FontStyle::Italic),
            Some("oblique") => Some(FontStyle::Oblique),
            Some("normal") => Some(FontStyle::Normal),
            _ => None,
        },
        font_variant: match attr(n, "font-variant") {
            Some("small-caps") => Some(FontVariant::SmallCaps),
            Some("normal") => Some(FontVariant::Normal),
            _ => None,
        },
        font_weight: match attr(n, "font-weight") {
            Some("bold") => Some(FontWeight::Bold),
            Some("light") => Some(FontWeight::Light),
            Some("normal") => Some(FontWeight::Normal),
            _ => None,
        },
        text_decoration: match attr(n, "text-decoration") {
            Some("underline") => Some(TextDecoration::Underline),
            Some("none") => Some(TextDecoration::None),
            _ => None,
        },
        vertical_align: match attr(n, "vertical-align") {
            Some("sup") => Some(VerticalAlign::Sup),
            Some("sub") => Some(VerticalAlign::Sub),
            Some("baseline") => Some(VerticalAlign::Baseline),
            _ => None,
        },
        prefix: attr_str(n, "prefix"),
        suffix: attr_str(n, "suffix"),
        display: match attr(n, "display") {
            Some("block") => Some(Display::Block),
            Some("left-margin") => Some(Display::LeftMargin),
            Some("right-inline") => Some(Display::RightInline),
            Some("indent") => Some(Display::Indent),
            _ => None,
        },
        text_case: match attr(n, "text-case") {
            Some("lowercase") => Some(TextCase::Lowercase),
            Some("uppercase") => Some(TextCase::Uppercase),
            Some("capitalize-first") => Some(TextCase::CapitalizeFirst),
            Some("capitalize-all") => Some(TextCase::CapitalizeAll),
            Some("sentence") => Some(TextCase::SentenceCase),
            Some("title") => Some(TextCase::TitleCase),
            _ => None,
        },
        delimiter: attr_str(n, "delimiter"),
        strip_periods: attr(n, "strip-periods") == Some("true"),
        quotes: attr(n, "quotes") == Some("true"),
        affixes_inside: false,
    }
}

pub fn term_form(n: Node) -> TermForm {
    match attr(n, "form") {
        Some("short") => TermForm::Short,
        Some("verb") => TermForm::Verb,
        Some("verb-short") => TermForm::VerbShort,
        Some("symbol") => TermForm::Symbol,
        _ => TermForm::Long,
    }
}

/// Parses a `cs:locale` element.
pub fn parse_locale_element(n: Node) -> ParseResult<Locale> {
    let language = match attr(n, "lang") {
        Some(l) => Some(Lang::parse(l).ok_or_else(|| format!("CiteprocParseError: invalid language {l}"))?),
        None => None,
    };
    let mut loc = Locale { language, ..Default::default() };
    for opts in elements_named(n, "style-options") {
        let flag = |name| attr(opts, name).map(|v| v == "true");
        loc.punctuation_in_quote = loc.punctuation_in_quote.or(flag("punctuation-in-quote"));
        loc.limit_day_ordinals_to_day_1 = loc.limit_day_ordinals_to_day_1.or(flag("limit-day-ordinals-to-day-1"));
    }
    for d in elements_named(n, "date") {
        loc.dates.entry(date_type(d)).or_insert_with(|| (date_parts(d), formatting(d)));
    }
    for t in elements_named(n, "terms").flat_map(|t| elements_named(t, "term")) {
        parse_term(&mut loc, t)?;
    }
    Ok(loc)
}

fn parse_term(loc: &mut Locale, n: Node) -> ParseResult<()> {
    let name: Str = attr_str(n, "name").ok_or("CiteprocParseError: Text node has no name attribute")?;
    // Whitespace alone defines an empty term, but it is significant around other text.
    let unless_blank = |t: String| if t.chars().all(is_space) { String::new() } else { t };
    let sub = |tag| unless_blank(elements_named(n, tag).map(text_content).collect());
    let single = sub("single");
    let gender = |a| match attr(n, a) {
        Some("masculine") => Some(TermGender::Masculine),
        Some("feminine") => Some(TermGender::Feminine),
        _ => None,
    };
    let term = Term {
        name: name.clone(),
        form: term_form(n),
        number: None,
        gender: gender("gender"),
        gender_form: gender("gender-form"),
        match_: match attr(n, "match") {
            Some("last-digit") => Some(TermMatch::LastDigit),
            Some("last-two-digits") => Some(TermMatch::LastTwoDigits),
            Some("whole-number") => Some(TermMatch::WholeNumber),
            _ => None,
        },
    };
    // Later definitions come first.
    let list = loc.terms.entry(name).or_default();
    if single.is_empty() {
        list.insert(0, (Rc::new(term), unless_blank(text_content(n)).into()));
    } else {
        let plural = Term { number: Some(TermNumber::Plural), ..term.clone() };
        list.insert(0, (Rc::new(plural), sub("multiple").into()));
        list.insert(0, (Rc::new(Term { number: Some(TermNumber::Singular), ..term }), single.into()));
    }
    Ok(())
}

pub fn date_type(n: Node) -> DateType {
    match attr(n, "form") {
        Some("numeric") => DateType::LocalizedNumeric,
        Some("text") => DateType::LocalizedText,
        _ => DateType::NonLocalized,
    }
}

pub fn date_parts(n: Node) -> Vec<DatePart> {
    elements_named(n, "date-part")
        .map(|p| {
            let name = match attr(p, "name") {
                Some("day") => DatePartName::Day,
                Some("month") => DatePartName::Month,
                _ => DatePartName::Year,
            };
            DatePart {
                name,
                form: match attr(p, "form") {
                    Some("numeric") => DatePartForm::Numeric,
                    Some("numeric-leading-zeros") => DatePartForm::NumericLeadingZeros,
                    Some("ordinal") => DatePartForm::Ordinal,
                    Some("long") => DatePartForm::Long,
                    Some("short") => DatePartForm::Short,
                    _ if name == DatePartName::Day => DatePartForm::Numeric,
                    _ => DatePartForm::Long,
                },
                range_delimiter: attr(p, "range-delimiter").unwrap_or("–").into(),
                formatting: formatting(p),
            }
        })
        .collect()
}

const PRIMARY_DIALECTS: &[(&str, Option<&str>)] = &[
    ("af", Some("ZA")),
    ("ar", None),
    ("bg", Some("BG")),
    ("ca", Some("AD")),
    ("cs", Some("CZ")),
    ("cy", Some("GB")),
    ("da", Some("DK")),
    ("de", Some("DE")),
    ("el", Some("GR")),
    ("en", Some("US")),
    ("es", Some("ES")),
    ("et", Some("EE")),
    ("eu", None),
    ("fa", Some("IR")),
    ("fi", Some("FI")),
    ("fr", Some("FR")),
    ("he", Some("IL")),
    ("hr", Some("HR")),
    ("hu", Some("HU")),
    ("id", Some("ID")),
    ("is", Some("IS")),
    ("it", Some("IT")),
    ("ja", Some("JP")),
    ("km", Some("KH")),
    ("ko", Some("KR")),
    ("la", None),
    ("lt", Some("LT")),
    ("lv", Some("LV")),
    ("mn", Some("MN")),
    ("nb", Some("NO")),
    ("nl", Some("NL")),
    ("nn", Some("NO")),
    ("pl", Some("PL")),
    ("pt", Some("PT")),
    ("ro", Some("RO")),
    ("ru", Some("RU")),
    ("sk", Some("SK")),
    ("sl", Some("SI")),
    ("sr", Some("RS")),
    ("sv", Some("SE")),
    ("th", Some("TH")),
    ("tr", Some("TR")),
    ("uk", Some("UA")),
    ("vi", Some("VN")),
    ("zh", Some("CN")),
];

/// The main dialect of a language, e.g. `lt-LT` for `lt`.
pub fn primary_dialect(lang: &Lang) -> Option<Lang> {
    let (_, region) = PRIMARY_DIALECTS.iter().find(|(l, _)| *l == lang.language)?;
    Some(Lang { region: region.map(Into::into), ..lang.clone() })
}

/// Locale for a language, falling back to its main dialect.
pub fn get_locale(lang: &Lang) -> Option<Locale> {
    let find = |l: &Lang| {
        let code = match &l.region {
            Some(r) => format!("{}-{r}", l.language),
            None => l.language.clone(),
        };
        let i = LOCALES.binary_search_by(|(name, _)| (*name).cmp(code.as_str())).ok()?;
        Some(LOCALES[i].1)
    };
    let text = find(lang).or_else(|| find(&primary_dialect(lang)?))?;
    let doc = parse_xml(text).ok()?;
    parse_locale_element(doc.root_element()).ok()
}

/// Merges the locale definitions of a style with those for the language.
pub fn merge_locales(lang: Option<&Lang>, style: &Style) -> Locale {
    let us = Lang::new("en", Some("US"));
    let lang = lang.or(style.options.default_locale.as_ref()).unwrap_or(&us);
    let primary = primary_dialect(lang);
    let mut out = Locale::default();
    let mut add = |f: &dyn Fn(Option<&Lang>) -> bool| {
        style.locales.iter().filter(|l| f(l.language.as_ref())).for_each(|l| out.merge(l));
    };
    add(&|l| l == Some(lang));
    if primary.as_ref() != Some(lang) {
        add(&|l| l == primary.as_ref());
    }
    add(&|l| l.is_some_and(|l| l.region.is_none() && l.language == lang.language));
    add(&|l| l.is_none());
    if let Some(d) = get_locale(lang).or_else(|| get_locale(&us)) {
        out.merge(&d);
    }
    out
}

/// Locale files by language code, sorted.
const LOCALES: &[(&str, &str)] = &[
    ("af-ZA", include_str!("../data/locales/af-ZA.xml")),
    ("ar", include_str!("../data/locales/ar.xml")),
    ("bal-PK", include_str!("../data/locales/bal-PK.xml")),
    ("bg-BG", include_str!("../data/locales/bg-BG.xml")),
    ("brh-PK", include_str!("../data/locales/brh-PK.xml")),
    ("ca-AD", include_str!("../data/locales/ca-AD.xml")),
    ("cs-CZ", include_str!("../data/locales/cs-CZ.xml")),
    ("cy-GB", include_str!("../data/locales/cy-GB.xml")),
    ("da-DK", include_str!("../data/locales/da-DK.xml")),
    ("de-AT", include_str!("../data/locales/de-AT.xml")),
    ("de-CH", include_str!("../data/locales/de-CH.xml")),
    ("de-DE", include_str!("../data/locales/de-DE.xml")),
    ("el-GR", include_str!("../data/locales/el-GR.xml")),
    ("en-GB", include_str!("../data/locales/en-GB.xml")),
    ("en-US", include_str!("../data/locales/en-US.xml")),
    ("es-CL", include_str!("../data/locales/es-CL.xml")),
    ("es-ES", include_str!("../data/locales/es-ES.xml")),
    ("es-MX", include_str!("../data/locales/es-MX.xml")),
    ("et-EE", include_str!("../data/locales/et-EE.xml")),
    ("eu", include_str!("../data/locales/eu.xml")),
    ("fa-IR", include_str!("../data/locales/fa-IR.xml")),
    ("fi-FI", include_str!("../data/locales/fi-FI.xml")),
    ("fr-CA", include_str!("../data/locales/fr-CA.xml")),
    ("fr-FR", include_str!("../data/locales/fr-FR.xml")),
    ("gl-ES", include_str!("../data/locales/gl-ES.xml")),
    ("he-IL", include_str!("../data/locales/he-IL.xml")),
    ("hi-IN", include_str!("../data/locales/hi-IN.xml")),
    ("hr-HR", include_str!("../data/locales/hr-HR.xml")),
    ("hu-HU", include_str!("../data/locales/hu-HU.xml")),
    ("id-ID", include_str!("../data/locales/id-ID.xml")),
    ("is-IS", include_str!("../data/locales/is-IS.xml")),
    ("it-IT", include_str!("../data/locales/it-IT.xml")),
    ("ja-JP", include_str!("../data/locales/ja-JP.xml")),
    ("km-KH", include_str!("../data/locales/km-KH.xml")),
    ("ko-KR", include_str!("../data/locales/ko-KR.xml")),
    ("la", include_str!("../data/locales/la.xml")),
    ("lij-IT", include_str!("../data/locales/lij-IT.xml")),
    ("lt-LT", include_str!("../data/locales/lt-LT.xml")),
    ("lv-LV", include_str!("../data/locales/lv-LV.xml")),
    ("mn-MN", include_str!("../data/locales/mn-MN.xml")),
    ("ms-MY", include_str!("../data/locales/ms-MY.xml")),
    ("nb-NO", include_str!("../data/locales/nb-NO.xml")),
    ("nl-NL", include_str!("../data/locales/nl-NL.xml")),
    ("nn-NO", include_str!("../data/locales/nn-NO.xml")),
    ("pa-PK", include_str!("../data/locales/pa-PK.xml")),
    ("pl-PL", include_str!("../data/locales/pl-PL.xml")),
    ("pt-BR", include_str!("../data/locales/pt-BR.xml")),
    ("pt-PT", include_str!("../data/locales/pt-PT.xml")),
    ("ro-RO", include_str!("../data/locales/ro-RO.xml")),
    ("ru-RU", include_str!("../data/locales/ru-RU.xml")),
    ("sk-SK", include_str!("../data/locales/sk-SK.xml")),
    ("sl-SI", include_str!("../data/locales/sl-SI.xml")),
    ("sr-RS", include_str!("../data/locales/sr-RS.xml")),
    ("sv-SE", include_str!("../data/locales/sv-SE.xml")),
    ("th-TH", include_str!("../data/locales/th-TH.xml")),
    ("tr-TR", include_str!("../data/locales/tr-TR.xml")),
    ("uk-UA", include_str!("../data/locales/uk-UA.xml")),
    ("vi-VN", include_str!("../data/locales/vi-VN.xml")),
    ("zh-CN", include_str!("../data/locales/zh-CN.xml")),
    ("zh-TW", include_str!("../data/locales/zh-TW.xml")),
];
