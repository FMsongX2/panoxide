//! KDE syntax definition files, parsed into a form the tokenizer can run.

use crate::regex::Regex;
use crate::registry::{self, Failure, FlatRule};
use crate::TokenType;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The head of a definition file: what is needed to find it.
#[derive(Debug, Clone, Default)]
pub struct Header {
    /// File name reduced to lowercase letters and digits.
    pub short: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub hidden: bool,
}

#[derive(Debug)]
pub struct Definition {
    pub header: Header,
    pub contexts: Vec<Context>,
    by_name: HashMap<String, usize>,
    lists: HashMap<String, List>,
}

#[derive(Debug, Default)]
struct List {
    items: Vec<String>,
    /// `<include>` entries: other lists, possibly `list##Language`.
    includes: Vec<String>,
    exact: OnceLock<Result<HashSet<String>, Failure>>,
    folded: OnceLock<Result<HashSet<String>, Failure>>,
}

#[derive(Debug)]
pub struct Context {
    pub name: String,
    pub style: TokenType,
    pub rules: Vec<Rule>,
    pub line_end: Switch,
    pub line_empty: Switch,
    pub fallthrough: Switch,
    /// `rules` with every `IncludeRules` expanded.
    pub(crate) flat: OnceLock<Result<Vec<FlatRule>, Failure>>,
}

/// A context reference such as `#pop#pop!Comment##Python` or `First!Second`.
#[derive(Debug, Default)]
pub struct Switch {
    pub pops: usize,
    pub pushes: Vec<Target>,
}

#[derive(Debug)]
pub struct Target {
    pub context: String,
    /// `None` for the definition the reference occurs in.
    pub language: Option<String>,
    pub(crate) resolved: OnceLock<Result<(&'static Definition, usize), Failure>>,
}

#[derive(Debug)]
pub struct Rule {
    pub kind: RuleKind,
    pub style: TokenType,
    pub switch: Switch,
    pub look_ahead: bool,
    pub first_non_space: bool,
    pub column: Option<usize>,
    /// `includeAttrib` of `IncludeRules`.
    pub include_attribute: bool,
    pub children: Vec<Rule>,
}

#[derive(Debug)]
pub enum RuleKind {
    DetectChar(char),
    /// `DetectChar` with `dynamic`: a digit stands for that capture.
    DetectCaptured(char),
    Detect2Chars {
        chars: (char, char),
        dynamic: bool,
    },
    AnyChar(String),
    RangeDetect(char, char),
    StringDetect {
        text: String,
        insensitive: bool,
        dynamic: bool,
    },
    WordDetect {
        text: String,
        insensitive: bool,
        delimiters: Delimiters,
    },
    RegExpr(Box<RegexRule>),
    Keyword {
        list: String,
        insensitive: bool,
        delimiters: Delimiters,
    },
    Int(Delimiters),
    Float(Delimiters),
    HlCOct(Delimiters),
    HlCHex(Delimiters),
    HlCStringChar,
    HlCChar,
    LineContinue(char),
    DetectSpaces,
    DetectIdentifier,
    IncludeRules(Target),
    /// Lacks a required attribute; never matches.
    Never,
}

#[derive(Debug)]
pub struct RegexRule {
    pub pattern: String,
    /// The pattern began with `^`: only column 0 matches.
    pub anchored: bool,
    insensitive: bool,
    minimal: bool,
    pub dynamic: bool,
    compiled: OnceLock<Result<Regex, String>>,
}

impl RegexRule {
    pub fn regex(&self) -> Result<&Regex, String> {
        self.compiled
            .get_or_init(|| {
                Regex::new(&self.pattern, self.insensitive, self.minimal, self.dynamic).map_err(|at| {
                    format!("Error compiling regex {}: Failed reading: parse error at byte position {at}", self.pattern)
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// The characters that separate words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delimiters {
    ascii: u128,
    other: String,
}

impl Default for Delimiters {
    fn default() -> Self {
        let mut d = Delimiters { ascii: 0, other: String::new() };
        d.add(" \n\t.():!+,-<=>%&*/;?[]^{|}~\\");
        d
    }
}

impl Delimiters {
    pub fn contains(&self, c: char) -> bool {
        if c.is_ascii() {
            self.ascii >> (c as u32) & 1 == 1
        } else {
            self.other.contains(c)
        }
    }

    fn add(&mut self, chars: &str) {
        for c in chars.chars() {
            if c.is_ascii() {
                self.ascii |= 1 << c as u32;
            } else {
                self.other.push(c);
            }
        }
    }

    fn remove(&mut self, chars: &str) {
        for c in chars.chars() {
            if c.is_ascii() {
                self.ascii &= !(1 << c as u32);
            } else {
                self.other.retain(|x| x != c);
            }
        }
    }

    fn adjusted(&self, a: &Attrs) -> Delimiters {
        let mut d = self.clone();
        d.add(a.get("additionalDeliminator").unwrap_or_default());
        d.remove(a.get("weakDeliminator").unwrap_or_default());
        d
    }
}

impl Definition {
    pub fn context(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return (!self.contexts.is_empty()).then_some(0);
        }
        self.by_name.get(name).copied()
    }

    /// The words of a keyword list, lowercased when `folded`.
    pub fn words(&'static self, list: &str, folded: bool) -> Result<&'static HashSet<String>, Failure> {
        let unresolved = || Failure::Invalid(format!("Keyword with unresolved list {list:?}"));
        let l = self.lists.get(list).ok_or_else(unresolved)?;
        let cell = if folded { &l.folded } else { &l.exact };
        cell.get_or_init(|| {
            let mut words = HashSet::new();
            self.collect(list, &mut Vec::new(), &mut |w| {
                words.insert(if folded { w.to_lowercase() } else { w.to_owned() });
            })?;
            Ok(words)
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    fn collect(
        &'static self,
        list: &str,
        seen: &mut Vec<(String, String)>,
        f: &mut dyn FnMut(&str),
    ) -> Result<(), Failure> {
        let key = (self.header.name.clone(), list.to_owned());
        if seen.contains(&key) {
            return Ok(());
        }
        seen.push(key);
        let Some(l) = self.lists.get(list) else { return Ok(()) };
        l.items.iter().for_each(|i| f(i));
        // Only lists of other languages are followed, as in pandoc.
        for (name, lang) in l.includes.iter().filter_map(|i| i.split_once("##")) {
            registry::check_installed(lang)?;
            if let Some(d) = registry::by_name(lang) {
                d.collect(name, seen, f)?;
            }
        }
        Ok(())
    }
}

pub(crate) struct Attrs(Vec<(String, String)>);

impl Attrs {
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub(crate) fn set(&mut self, name: &str, value: &str) {
        match self.0.iter_mut().find(|(k, _)| k == name) {
            Some(a) => a.1 = value.to_owned(),
            None => self.0.push((name.to_owned(), value.to_owned())),
        }
    }

    fn flag(&self, name: &str) -> bool {
        self.get(name).is_some_and(is_true)
    }

    fn char(&self, name: &str) -> Option<char> {
        self.get(name).and_then(only_char)
    }
}

fn is_true(s: &str) -> bool {
    s == "1" || s.eq_ignore_ascii_case("true")
}

fn only_char(s: &str) -> Option<char> {
    let mut it = s.chars();
    it.next().filter(|_| it.next().is_none())
}

/// Element tree of the parts of the file that matter.
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attrs: Attrs,
    text: String,
    pub(crate) children: Vec<Element>,
}

struct Xml<'a> {
    reader: Reader<&'a [u8]>,
    entities: HashMap<String, String>,
}

impl Xml<'_> {
    fn error(&self, e: impl std::fmt::Display) -> String {
        format!("{e} at byte {}", self.reader.buffer_position())
    }

    fn expand(&self, raw: &str, depth: usize) -> Result<String, String> {
        if !raw.contains('&') {
            return Ok(raw.to_owned());
        }
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(i) = rest.find('&') {
            out.push_str(&rest[..i]);
            rest = &rest[i + 1..];
            let end = rest.find(';').ok_or("unterminated entity reference")?;
            let name = &rest[..end];
            rest = &rest[end + 1..];
            match name {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ => {
                    if let Some(num) = name.strip_prefix('#') {
                        let code = match num.strip_prefix(['x', 'X']) {
                            Some(h) => u32::from_str_radix(h, 16),
                            None => num.parse(),
                        };
                        out.push(code.ok().and_then(char::from_u32).ok_or("invalid character reference")?);
                    } else {
                        let value = self.entities.get(name).ok_or_else(|| format!("undefined entity &{name};"))?;
                        if depth > 20 || out.len() > 1 << 22 {
                            return Err("entity expansion too deep".into());
                        }
                        out.push_str(&self.expand(value, depth + 1)?);
                    }
                }
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    fn doctype(&mut self, text: &str) {
        let mut rest = text;
        while let Some(i) = rest.find('<') {
            rest = &rest[i..];
            if let Some(r) = rest.strip_prefix("<!--") {
                rest = r.find("-->").map_or("", |e| &r[e + 3..]);
                continue;
            }
            let Some(r) = rest.strip_prefix("<!ENTITY") else {
                rest = &rest[1..];
                continue;
            };
            let r = r.trim_start();
            let Some(sp) = r.find(char::is_whitespace) else { return };
            let (name, r) = r.split_at(sp);
            let r = r.trim_start();
            let Some(quote) = r.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                rest = r;
                continue;
            };
            let Some(end) = r[1..].find(quote) else { return };
            self.entities.entry(name.to_owned()).or_insert_with(|| r[1..=end].to_owned());
            rest = &r[end + 2..];
        }
    }

    fn attrs(&self, e: &BytesStart) -> Result<Attrs, String> {
        let mut v = Vec::new();
        for a in e.attributes() {
            let a = a.map_err(|x| self.error(x))?;
            let key = a.key.as_ref().to_owned();
            let value = self.expand(&a.value, 0)?;
            // Attribute-value normalization.
            let value = if value.contains(['\n', '\r']) { value.replace(['\n', '\r'], " ") } else { value };
            v.push((key, value));
        }
        Ok(Attrs(v))
    }

    fn element(&self, e: &BytesStart) -> Result<Element, String> {
        Ok(Element {
            name: e.name().as_ref().to_owned(),
            attrs: self.attrs(e)?,
            text: String::new(),
            children: Vec::new(),
        })
    }

    /// Parses up to the root element's end; with `header_only`, up to its start.
    fn document(&mut self, header_only: bool) -> Result<Element, String> {
        let mut stack: Vec<Element> = Vec::new();
        loop {
            let ev = self.reader.read_event().map_err(|e| self.error(e))?;
            let done = match ev {
                Event::DocType(t) => {
                    self.doctype(&t);
                    None
                }
                Event::Start(e) => {
                    let el = self.element(&e)?;
                    if header_only {
                        return Ok(el);
                    }
                    if stack.len() > 100 {
                        return Err(self.error("elements nested too deeply"));
                    }
                    stack.push(el);
                    None
                }
                Event::Empty(e) => Some(self.element(&e)?),
                Event::End(_) => stack.pop(),
                Event::Text(t) => {
                    if let Some(top) = stack.last_mut() {
                        top.text.push_str(&t);
                    }
                    None
                }
                Event::CData(t) => {
                    if let Some(top) = stack.last_mut() {
                        top.text.push_str(&t);
                    }
                    None
                }
                Event::GeneralRef(r) => {
                    let name = format!("&{};", &*r);
                    let text = self.expand(&name, 0)?;
                    if let Some(top) = stack.last_mut() {
                        top.text.push_str(&text);
                    }
                    None
                }
                Event::Eof => return Err(self.error("unexpected end of file")),
                _ => None,
            };
            if let Some(el) = done {
                match stack.last_mut() {
                    Some(top) => top.children.push(el),
                    None => return Ok(el),
                }
            }
        }
    }
}

fn open(xml: &str) -> Xml<'_> {
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    reader.config_mut().expand_empty_elements = false;
    Xml { reader, entities: HashMap::new() }
}

/// `sql-mysql.xml` → `sqlmysql`.
pub fn short_name(file: &str) -> String {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
    stem.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn header(a: &Attrs, file: &str) -> Header {
    let extensions = a.get("extensions").unwrap_or_default();
    Header {
        short: short_name(file),
        name: a.get("name").unwrap_or_default().to_owned(),
        extensions: extensions.split(';').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
        hidden: a.flag("hidden"),
    }
}

/// Reads only the `<language>` element.
pub fn parse_header(xml: &str, file: &str) -> Result<Header, String> {
    Ok(header(&open(xml).document(true)?.attrs, file))
}

/// Parses a definition file; `adjusted` applies pandoc's changes to it.
pub fn parse(xml: &str, file: &str, adjusted: bool) -> Result<Definition, String> {
    let root = open(xml).document(false)?;
    if root.name != "language" {
        return Err(format!("Unexpected root element {}", root.name));
    }
    let header = header(&root.attrs, file);
    let mut highlighting = None;
    let mut keywords = Attrs(Vec::new());
    for c in root.children {
        match c.name.as_str() {
            "highlighting" => highlighting = Some(c),
            "general" => {
                if let Some(k) = c.children.into_iter().find(|k| k.name == "keywords") {
                    keywords = k.attrs;
                }
            }
            _ => {}
        }
    }
    let mut highlighting = highlighting.ok_or("No highlighting element")?;
    if adjusted {
        crate::adjust::adjust(&header.short, &mut highlighting);
    }
    let mut lists = HashMap::new();
    let mut styles = HashMap::new();
    let mut contexts = Vec::new();
    for c in highlighting.children {
        match c.name.as_str() {
            "list" => {
                let mut l = List::default();
                for i in &c.children {
                    let text = i.text.trim().to_owned();
                    match i.name.as_str() {
                        "item" => l.items.push(text),
                        "include" => l.includes.push(text),
                        _ => {}
                    }
                }
                lists.insert(c.attrs.get("name").unwrap_or_default().to_owned(), l);
            }
            "contexts" => contexts = c.children,
            "itemDatas" => {
                for i in c.children {
                    let style = style_token(i.attrs.get("defStyleNum").unwrap_or_default());
                    styles.insert(i.attrs.get("name").unwrap_or_default().to_owned(), style);
                }
            }
            _ => {}
        }
    }
    let insensitive = keywords.get("casesensitive").is_some_and(|v| !is_true(v));
    let builder = Builder { styles, insensitive, delimiters: Delimiters::default().adjusted(&keywords) };
    let contexts = contexts
        .into_iter()
        .filter(|c| c.name == "context")
        .map(|c| builder.context(&c))
        .collect::<Result<Vec<_>, _>>()?;
    let mut by_name = HashMap::new();
    for (i, c) in contexts.iter().enumerate() {
        by_name.insert(c.name.clone(), i);
    }
    Ok(Definition { header, contexts, by_name, lists })
}

struct Builder {
    styles: HashMap<String, TokenType>,
    insensitive: bool,
    delimiters: Delimiters,
}

impl Builder {
    fn context(&self, c: &Element) -> Result<Context, String> {
        let style = self.style(c.attrs.get("attribute")).unwrap_or(TokenType::Normal);
        let switch = |name: &str| switch(c.attrs.get(name).unwrap_or_default());
        Ok(Context {
            name: c.attrs.get("name").unwrap_or_default().to_owned(),
            style,
            rules: c.children.iter().map(|r| self.rule(r, style)).collect::<Result<_, _>>()?,
            line_end: switch("lineEndContext"),
            line_empty: switch("lineEmptyContext"),
            fallthrough: switch("fallthroughContext"),
            flat: OnceLock::new(),
        })
    }

    fn style(&self, name: Option<&str>) -> Option<TokenType> {
        // An empty attribute counts as absent, an undeclared one as plain text.
        name.filter(|n| !n.is_empty()).map(|n| self.styles.get(n).copied().unwrap_or(TokenType::Normal))
    }

    fn rule(&self, r: &Element, context_style: TokenType) -> Result<Rule, String> {
        let a = &r.attrs;
        let delimiters = || self.delimiters.adjusted(a);
        let dynamic = a.flag("dynamic");
        let insensitive = a.flag("insensitive");
        let text = || a.get("String").unwrap_or_default().to_owned();
        let kind = match r.name.as_str() {
            "DetectChar" => match a.char("char") {
                Some(c) if dynamic => RuleKind::DetectCaptured(c),
                Some(c) => RuleKind::DetectChar(c),
                None => RuleKind::Never,
            },
            "Detect2Chars" => match (a.char("char"), a.char("char1")) {
                (Some(x), Some(y)) => RuleKind::Detect2Chars { chars: (x, y), dynamic },
                _ => RuleKind::Never,
            },
            "RangeDetect" => match (a.char("char"), a.char("char1")) {
                (Some(x), Some(y)) => RuleKind::RangeDetect(x, y),
                _ => RuleKind::Never,
            },
            "AnyChar" => RuleKind::AnyChar(text()),
            "StringDetect" => RuleKind::StringDetect { text: text(), insensitive, dynamic },
            "WordDetect" => RuleKind::WordDetect { text: text(), insensitive, delimiters: delimiters() },
            "RegExpr" => {
                let s = a.get("String").unwrap_or_default();
                let anchored = s.starts_with('^');
                RuleKind::RegExpr(Box::new(RegexRule {
                    pattern: s.strip_prefix('^').unwrap_or(s).to_owned(),
                    anchored,
                    insensitive,
                    minimal: a.flag("minimal"),
                    dynamic,
                    compiled: OnceLock::new(),
                }))
            }
            "keyword" => RuleKind::Keyword {
                list: text(),
                insensitive: a.get("insensitive").map_or(self.insensitive, is_true),
                delimiters: delimiters(),
            },
            "Int" => RuleKind::Int(delimiters()),
            "Float" => RuleKind::Float(delimiters()),
            "HlCOct" => RuleKind::HlCOct(delimiters()),
            "HlCHex" => RuleKind::HlCHex(delimiters()),
            "HlCStringChar" => RuleKind::HlCStringChar,
            "HlCChar" => RuleKind::HlCChar,
            "LineContinue" => RuleKind::LineContinue(a.char("char").unwrap_or('\\')),
            "DetectSpaces" => RuleKind::DetectSpaces,
            "DetectIdentifier" => RuleKind::DetectIdentifier,
            "IncludeRules" => RuleKind::IncludeRules(target(a.get("context").unwrap_or_default())),
            other => return Err(format!("Unknown element {other}")),
        };
        Ok(Rule {
            kind,
            style: self.style(a.get("attribute")).unwrap_or(context_style),
            switch: switch(a.get("context").unwrap_or_default()),
            look_ahead: a.flag("lookAhead"),
            first_non_space: a.flag("firstNonSpace"),
            column: a.get("column").and_then(|c| c.trim().parse().ok()),
            include_attribute: a.flag("includeAttrib"),
            children: r.children.iter().map(|c| self.rule(c, context_style)).collect::<Result<_, _>>()?,
        })
    }
}

fn target(s: &str) -> Target {
    let (context, language) = match s.split_once("##") {
        Some((c, l)) => (c, Some(l.to_owned())),
        None => (s, None),
    };
    Target { context: context.to_owned(), language, resolved: OnceLock::new() }
}

fn switch(s: &str) -> Switch {
    let mut out = Switch::default();
    let mut rest = s;
    while let Some(r) = rest.strip_prefix("#pop") {
        out.pops += 1;
        rest = r;
    }
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    out.pushes = rest.split('!').filter(|c| !c.is_empty() && !c.starts_with("#stay")).map(target).collect();
    out
}

fn style_token(name: &str) -> TokenType {
    use TokenType::*;
    match name {
        "dsKeyword" => Keyword,
        "dsDataType" => DataType,
        "dsDecVal" => DecVal,
        "dsBaseN" => BaseN,
        "dsFloat" => Float,
        "dsConstant" => Constant,
        "dsChar" => Char,
        "dsSpecialChar" => SpecialChar,
        "dsString" => String,
        "dsVerbatimString" => VerbatimString,
        "dsSpecialString" => SpecialString,
        "dsImport" => Import,
        "dsComment" => Comment,
        "dsDocumentation" => Documentation,
        "dsAnnotation" => Annotation,
        "dsCommentVar" => CommentVar,
        "dsOthers" => Other,
        "dsFunction" => Function,
        "dsVariable" => Variable,
        "dsControlFlow" => ControlFlow,
        "dsOperator" => Operator,
        "dsBuiltIn" => BuiltIn,
        "dsExtension" => Extension,
        "dsPreprocessor" => Preprocessor,
        "dsAttribute" => Attribute,
        "dsRegionMarker" => RegionMarker,
        "dsInformation" => Information,
        "dsWarning" => Warning,
        "dsAlert" => Alert,
        "dsError" => Error,
        _ => Normal,
    }
}
