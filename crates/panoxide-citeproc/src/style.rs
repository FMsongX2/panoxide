// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Style.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! CSL style files.

use crate::locale::*;
use crate::types::*;
use panoxide_bib::lang::Lang;
use panoxide_bib::model::Variable;
use panoxide_bib::unicode::{is_space, read_int};
use roxmltree::Node;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

type Macros = HashMap<String, Vec<Element>>;

fn failure<T>(msg: impl std::fmt::Display) -> ParseResult<T> {
    Err(format!("CiteprocParseError: {msg}"))
}

/// Parses a style. `parent` fetches the text of the parent of a dependent style by URL.
pub fn parse_style<E: From<String>>(text: &str, parent: impl FnOnce(&str) -> Result<String, E>) -> Result<Style, E> {
    let doc = parse_xml(text)?;
    let root = doc.root_element();
    let default_locale = attr(root, "default-locale").and_then(Lang::parse);
    let parent_link = elements_named(root, "info")
        .flat_map(|i| elements_named(i, "link"))
        .find(|l| attr(*l, "rel") == Some("independent-parent"));
    match parent_link {
        None => Ok(parse_root(default_locale, root)?),
        Some(l) => {
            let url = attr(l, "href")
                .ok_or_else(|| "CiteprocXMLError: No href attribute on link to parent style".to_string())?;
            let text = parent(url)?;
            let doc = parse_xml(&text)?;
            Ok(parse_root(default_locale, doc.root_element())?)
        }
    }
}

fn int(n: Node, name: &str) -> Option<i64> {
    attr(n, name).and_then(read_int)
}

fn boolean(n: Node, name: &str) -> Option<bool> {
    match attr(n, name) {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    }
}

fn parse_root(default_locale: Option<Lang>, root: Node) -> ParseResult<Style> {
    let mut macros = Macros::new();
    for m in elements_named(root, "macro") {
        let Some(name) = attr(m, "name") else { return failure("macro element missing name attribute") };
        macros.insert(name.to_string(), parse_elements(m)?);
    }
    let only = |name: &'static str| {
        let mut it = elements_named(root, name);
        match (it.next(), it.next()) {
            (Some(_), Some(_)) => failure(format!("More than one {name} element present")),
            (n, _) => Ok(n),
        }
    };
    let Some(cnode) = only("citation")? else { return failure("No citation element present") };
    let citation = parse_layout(cnode)?;
    let bnode = only("bibliography")?;
    let bibliography = bnode.map(parse_layout).transpose()?;
    let battr = |name: &str| bnode.and_then(|b| attr(b, name));

    let given_name_rule = match attr(cnode, "givenname-disambiguation-rule") {
        Some("all-names") => GivenNameRule::AllNames,
        Some("all-names-with-initials") => GivenNameRule::AllNamesWithInitials,
        Some("primary-name") => GivenNameRule::PrimaryName,
        Some("primary-name-with-initials") => GivenNameRule::PrimaryNameWithInitials,
        _ => GivenNameRule::ByCite,
    };
    let uses_year_suffix_variable = {
        let mut seen = HashSet::new();
        std::iter::once(&citation).chain(&bibliography).any(|l| has_year_suffix(&l.elements, &macros, &mut seen))
    };
    let options = StyleOptions {
        is_note_style: matches!(attr(root, "class"), Some("note") | None),
        default_locale,
        demote_non_dropping_particle: match attr(root, "demote-non-dropping-particle") {
            Some("never") => DemoteNonDroppingParticle::Never,
            Some("sort-only") => DemoteNonDroppingParticle::SortOnly,
            _ => DemoteNonDroppingParticle::DisplayAndSort,
        },
        initialize_with_hyphen: attr(root, "initialize-with-hyphen").is_none_or(|v| v == "true"),
        page_range_format: match attr(root, "page-range-format") {
            Some("chicago" | "chicago-15") => Some(PageRangeFormat::Chicago15),
            Some("chicago-16") => Some(PageRangeFormat::Chicago16),
            Some("expanded") => Some(PageRangeFormat::Expanded),
            Some("minimal") => Some(PageRangeFormat::Minimal),
            Some("minimal-two") => Some(PageRangeFormat::MinimalTwo),
            _ => None,
        },
        disambiguate_add_names: attr(cnode, "disambiguate-add-names") == Some("true"),
        disambiguate_add_given_names: (attr(cnode, "disambiguate-add-givenname") == Some("true"))
            .then_some(given_name_rule),
        disambiguate_add_year_suffix: attr(cnode, "disambiguate-add-year-suffix") == Some("true"),
        near_note_distance: int(root, "near-note-distance"),
        cite_group_delimiter: attr_str(cnode, "cite-group-delimiter")
            .or_else(|| attr(cnode, "collapse").map(|_| ", ".into())),
        line_spacing: battr("line-spacing").and_then(read_int),
        entry_spacing: battr("entry-spacing").and_then(read_int),
        hanging_indent: battr("hanging-indent") == Some("true"),
        second_field_align: matches!(battr("second-field-align"), Some("flush" | "margin")),
        subsequent_author_substitute: battr("subsequent-author-substitute").map(|t| {
            let rule = match battr("subsequent-author-substitute-rule") {
                Some("complete-each") => SubstituteRule::CompleteEach,
                Some("partial-each") => SubstituteRule::PartialEach,
                Some("partial-first") => SubstituteRule::PartialFirst,
                _ => SubstituteRule::CompleteAll,
            };
            (t.to_string(), rule)
        }),
        uses_year_suffix_variable,
        name_format: inheritable_name_format(root, false),
    };
    let locales = elements_named(root, "locale").map(parse_locale_element).collect::<ParseResult<_>>()?;
    Ok(Style { options, citation, bibliography, locales, abbreviations: None, macros })
}

/// Whether the elements, or the macros they call, render the `year-suffix` variable.
fn has_year_suffix<'a>(es: &'a [Element], macros: &'a Macros, seen: &mut HashSet<&'a str>) -> bool {
    es.iter().any(|e| match &e.kind {
        ElementKind::Text(TextType::Variable { var, .. }) => var.is("year-suffix"),
        ElementKind::Text(TextType::Macro(m)) => {
            seen.insert(m) && macros.get(m).is_some_and(|es| has_year_suffix(es, macros, seen))
        }
        ElementKind::Group(es) => has_year_suffix(es, macros, seen),
        ElementKind::Choose(parts) => parts.iter().any(|(_, _, es)| has_year_suffix(es, macros, seen)),
        _ => false,
    })
}

fn parse_elements(n: Node) -> ParseResult<Vec<Element>> {
    elements(n).map(parse_element).collect()
}

fn variable(n: Node) -> Variable {
    Variable::new(attr(n, "variable").unwrap_or(""))
}

fn variables(s: &str) -> impl Iterator<Item = Variable> + '_ {
    s.split(is_space).filter(|w| !w.is_empty()).map(Variable::new)
}

fn parse_element(n: Node) -> ParseResult<Element> {
    let kind = match n.tag_name().name() {
        "date" => ElementKind::Date {
            var: variable(n),
            type_: date_type(n),
            show: match attr(n, "date-parts") {
                Some("year-month-day") => Some(ShowDateParts::YearMonthDay),
                Some("year-month") => Some(ShowDateParts::YearMonth),
                Some("year") => Some(ShowDateParts::Year),
                _ => None,
            },
            parts: date_parts(n),
        },
        "text" => ElementKind::Text(parse_text(n)?),
        "group" => ElementKind::Group(parse_elements(n)?),
        "choose" => {
            let parts = ["if", "else-if", "else"]
                .into_iter()
                .flat_map(|tag| elements_named(n, tag))
                .map(parse_if)
                .collect::<ParseResult<_>>()?;
            return Ok(Element { kind: ElementKind::Choose(parts), formatting: Formatting::default() });
        }
        "number" => {
            if attr(n, "variable").is_none() {
                return failure("number element without required variable attribute");
            }
            ElementKind::Number {
                var: variable(n),
                form: match attr(n, "form") {
                    Some("ordinal") => NumberForm::Ordinal,
                    Some("long-ordinal") => NumberForm::LongOrdinal,
                    Some("roman") => NumberForm::Roman,
                    _ => NumberForm::Numeric,
                },
            }
        }
        "label" => ElementKind::Label { var: variable(n), form: term_form(n), pluralize: pluralize(n) },
        "names" => parse_names(n)?,
        name => return failure(format!("unknown element {name:?}")),
    };
    Ok(Element { kind, formatting: formatting(n) })
}

fn pluralize(n: Node) -> Pluralize {
    match attr(n, "plural") {
        Some("always") => Pluralize::Always,
        Some("never") => Pluralize::Never,
        _ => Pluralize::Contextual,
    }
}

fn parse_text(n: Node) -> ParseResult<TextType> {
    if attr(n, "variable").is_some() {
        return Ok(TextType::Variable { short: attr(n, "form") == Some("short"), var: variable(n) });
    }
    if let Some(m) = attr(n, "macro") {
        return Ok(TextType::Macro(m.to_string()));
    }
    if let Some(t) = attr(n, "term") {
        let number = match attr(n, "plural") {
            Some("true") => Some(TermNumber::Plural),
            Some("false") => Some(TermNumber::Singular),
            _ => None,
        };
        return Ok(TextType::Term(Rc::new(Term { number, ..Term::new(t, term_form(n)) })));
    }
    match attr(n, "value") {
        Some(v) => Ok(TextType::Value(v.to_string())),
        None => failure("text element lacks needed attribute"),
    }
}

fn parse_if(n: Node) -> ParseResult<(Match, Vec<Condition>, Vec<Element>)> {
    let match_ = match attr(n, "match") {
        Some("any") => Match::Any,
        Some("none") => Match::None,
        _ => Match::All,
    };
    let mut conds = Vec::new();
    if attr(n, "disambiguate") == Some("true") {
        conds.push(Condition::WouldDisambiguate);
    }
    type Constructor = fn(Variable) -> Condition;
    let constructors: [(&str, Constructor); 3] = [
        ("is-numeric", Condition::IsNumeric),
        ("is-uncertain-date", Condition::IsUncertainDate),
        ("locator", Condition::HasLocatorType),
    ];
    for (name, f) in constructors {
        conds.extend(variables(attr(n, name).unwrap_or("")).map(f));
    }
    conds.extend(variables(attr(n, "position").unwrap_or("")).filter_map(|p| {
        Some(Condition::HasPosition(match p.key() {
            "first" => Position::First,
            "ibid" => Position::Ibid,
            "ibid-with-locator" => Position::IbidWithLocator,
            "subsequent" => Position::Subsequent,
            "near-note" => Position::NearNote,
            _ => return None,
        }))
    }));
    if let Some(t) = attr(n, "type") {
        let types = t.split(is_space).filter(|w| !w.is_empty()).map(Into::into).collect();
        conds.push(Condition::HasType(types));
    }
    conds.extend(variables(attr(n, "variable").unwrap_or("")).map(Condition::HasVariable));
    Ok((match_, conds, parse_elements(n)?))
}

fn parse_names(n: Node) -> ParseResult<ElementKind> {
    let mut f = NamesFormat::default();
    let mut substitute = Vec::new();
    for c in elements(n) {
        match c.tag_name().name() {
            "label" => {
                f.label = Some((term_form(c), pluralize(c), formatting(c)));
                f.label_before_name = f.name.is_none();
            }
            "substitute" => substitute = parse_elements(c)?,
            "et-al" => f.et_al = Some((attr(c, "term").unwrap_or("et-al").into(), formatting(c))),
            "name" => f.name = Some((parse_name(c), formatting(c))),
            name => return failure(format!("element {name:?} not a valid child of names")),
        }
    }
    let vars = variables(attr(n, "variable").unwrap_or("")).collect();
    Ok(ElementKind::Names { vars, format: Rc::new(f), substitute })
}

fn parse_name(n: Node) -> NameFormat {
    let part = |name| elements_named(n, "name-part").find(|p| attr(*p, "name") == Some(name)).map(formatting);
    NameFormat {
        given_formatting: part("given"),
        family_formatting: part("family"),
        delimiter: attr_str(n, "delimiter"),
        form: name_form(attr(n, "form")),
        ..inheritable_name_format(n, false)
    }
}

fn name_form(v: Option<&str>) -> Option<NameForm> {
    match v {
        Some("short") => Some(NameForm::Short),
        Some("count") => Some(NameForm::Count),
        Some("long") => Some(NameForm::Long),
        _ => None,
    }
}

/// Name options that `style`, `citation`, `bibliography` and sort keys pass on.
/// Sort keys use `names-*` for the `et-al-*` options.
fn inheritable_name_format(n: Node, sort_key: bool) -> NameFormat {
    let precedes = |a| match attr(n, a) {
        Some("after-inverted-name") => Some(DelimiterPrecedes::AfterInvertedName),
        Some("always") => Some(DelimiterPrecedes::Always),
        Some("never") => Some(DelimiterPrecedes::Never),
        Some("contextual") => Some(DelimiterPrecedes::Contextual),
        _ => None,
    };
    let et_al = |a: &'static str, key: &'static str| {
        let renamed = if sort_key { attr(n, key) } else { None };
        renamed.or_else(|| attr(n, a))
    };
    NameFormat {
        given_formatting: None,
        family_formatting: None,
        and_style: match attr(n, "and") {
            Some("text") => Some(TermForm::Long),
            Some("symbol") => Some(TermForm::Symbol),
            _ => None,
        },
        delimiter: attr_str(n, "name-delimiter").or_else(|| attr_str(n, "names-delimiter")),
        delimiter_precedes_et_al: precedes("delimiter-precedes-et-al"),
        delimiter_precedes_last: precedes("delimiter-precedes-last"),
        et_al_min: et_al("et-al-min", "names-min").and_then(read_int),
        et_al_use_first: et_al("et-al-use-first", "names-use-first").and_then(read_int),
        et_al_subsequent_use_first: et_al("et-al-subsequent-use-first", "names-subsequent-use-first")
            .and_then(read_int),
        et_al_subsequent_min: et_al("et-al-subsequent-min", "names-subsequent-min").and_then(read_int),
        et_al_use_last: match et_al("et-al-use-last", "names-use-last") {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
        form: name_form(attr(n, "name-form")),
        initialize: boolean(n, "initialize"),
        initialize_with: attr_str(n, "initialize-with"),
        as_sort_order: match attr(n, "name-as-sort-order") {
            Some("all") => Some(NameAsSortOrder::All),
            Some("first") => Some(NameAsSortOrder::First),
            _ => None,
        },
        sort_separator: attr_str(n, "sort-separator"),
    }
}

fn parse_layout(n: Node) -> ParseResult<Layout> {
    let name = n.tag_name().name();
    let mut layouts = elements_named(n, "layout");
    let Some(layout) = layouts.next() else { return failure(format!("No layout element present in {name}")) };
    if layouts.next().is_some() {
        return failure(format!("Multiple layout elements present in {name}"));
    }
    let fmt = formatting(layout);
    let sort_keys = elements_named(n, "sort")
        .flat_map(|s| elements_named(s, "key"))
        .map(|k| {
            let descending = attr(k, "sort") == Some("descending");
            match attr(k, "macro") {
                Some(m) => SortKeySpec::Macro(descending, Box::new(inheritable_name_format(k, true)), m.to_string()),
                None => SortKeySpec::Variable(descending, variable(k)),
            }
        })
        .collect();
    Ok(Layout {
        collapse: match attr(n, "collapse") {
            Some("citation-number") => Some(Collapsing::CitationNumber),
            Some("year") => Some(Collapsing::Year),
            Some("year-suffix") => Some(Collapsing::YearSuffix),
            Some("year-suffix-ranged") => Some(Collapsing::YearSuffixRanged),
            _ => None,
        },
        year_suffix_delimiter: attr_str(n, "year-suffix-delimiter")
            .or_else(|| attr_str(n, "cite-group-delimiter"))
            .or_else(|| fmt.delimiter.clone()),
        after_collapse_delimiter: attr_str(n, "after-collapse-delimiter").or_else(|| fmt.delimiter.clone()),
        name_format: inheritable_name_format(n, false),
        elements: parse_elements(layout)?,
        formatting: Formatting { affixes_inside: true, ..fmt },
        sort_keys,
    })
}
