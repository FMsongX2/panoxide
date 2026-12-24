//! YAML parsing with the semantics pandoc gets from libyaml and the Haskell
//! `yaml` package.
//!
//! The conversion of events to values is ported from yaml 0.11.11.2,
//! `Data.Yaml.Internal`. Copyright 2008, Michael Snoyman. BSD-2-Clause, see
//! `licenses/yaml.txt`.

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::fmt;
use std::mem::MaybeUninit;
use std::ptr::addr_of_mut;
use unsafe_libyaml as unsafe_sys;

/// Collections nested deeper than this are rejected.
const MAX_DEPTH: usize = 1000;
/// Upper bound on the nodes copied by expanding aliases.
const MAX_ALIAS_NODES: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Yaml {
    Null,
    Bool(bool),
    /// A number in pandoc's rendering: integers in the `i64` range as plain
    /// digits (`1.0` and `1e3` become `1` and `1000`), others as `1.5` or `1.0e-3`.
    Num(String),
    Str(String),
    Seq(Vec<Yaml>),
    /// Entries in source order; keys are unique (the last duplicate wins).
    Map(Vec<(String, Yaml)>),
}

impl Yaml {
    /// The value of `key` when this is a mapping.
    pub fn get(&self, key: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn size(&self) -> usize {
        match self {
            Yaml::Seq(v) => 1 + v.iter().map(Yaml::size).sum::<usize>(),
            Yaml::Map(m) => 1 + m.iter().map(|(_, v)| v.size()).sum::<usize>(),
            _ => 1,
        }
    }
}

/// A successfully parsed document.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub value: Yaml,
    /// Paths of duplicate keys (`.a[0].b`) in the order pandoc warns about them.
    pub duplicate_keys: Vec<String>,
}

/// A YAML error; `Display` gives pandoc's wording.
#[derive(Debug, Clone, PartialEq)]
pub struct YamlError(pub String);

impl fmt::Display for YamlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for YamlError {}

/// Parses a single YAML document. Empty input is [`Yaml::Null`].
pub fn parse(src: &str) -> Result<Parsed, YamlError> {
    let mut p = Composer {
        parser: Parser::new(src),
        anchors: HashMap::new(),
        alias_nodes: 0,
        path: Vec::new(),
        duplicates: Vec::new(),
    };
    let value = p.stream()?;
    p.duplicates.reverse();
    Ok(Parsed { value, duplicate_keys: p.duplicates })
}

enum Event {
    StreamStart,
    StreamEnd,
    DocumentStart,
    DocumentEnd,
    Alias(String),
    Scalar { anchor: Option<String>, string: bool, value: String },
    SeqStart(Option<String>),
    SeqEnd,
    MapStart(Option<String>),
    MapEnd,
}

/// Owns a libyaml parser together with the input it points to.
struct Parser<'a> {
    sys: Box<MaybeUninit<unsafe_sys::yaml_parser_t>>,
    _input: std::marker::PhantomData<&'a str>,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        let mut sys = Box::new(MaybeUninit::uninit());
        // SAFETY: the parser is boxed, so its address is stable, and it is
        // initialized here before any other use; `src` outlives it.
        unsafe {
            let p = sys.as_mut_ptr();
            assert!(unsafe_sys::yaml_parser_initialize(p).ok, "libyaml initialization");
            unsafe_sys::yaml_parser_set_encoding(p, unsafe_sys::YAML_UTF8_ENCODING);
            unsafe_sys::yaml_parser_set_input_string(p, src.as_ptr(), src.len() as u64);
        }
        Parser { sys, _input: std::marker::PhantomData }
    }

    fn next(&mut self) -> Result<Event, YamlError> {
        // SAFETY: the parser is initialized; the event is initialized by a
        // successful `yaml_parser_parse` and deleted once its data is copied.
        unsafe {
            let p = self.sys.as_mut_ptr();
            let mut event = MaybeUninit::<unsafe_sys::yaml_event_t>::uninit();
            let e = event.as_mut_ptr();
            if unsafe_sys::yaml_parser_parse(p, e).fail {
                return Err(self.error());
            }
            let ev = &*e;
            let out = match ev.type_ {
                unsafe_sys::YAML_STREAM_START_EVENT => Event::StreamStart,
                unsafe_sys::YAML_DOCUMENT_START_EVENT => Event::DocumentStart,
                unsafe_sys::YAML_DOCUMENT_END_EVENT => Event::DocumentEnd,
                unsafe_sys::YAML_ALIAS_EVENT => Event::Alias(text(ev.data.alias.anchor).unwrap_or_default()),
                unsafe_sys::YAML_SCALAR_EVENT => {
                    let s = &ev.data.scalar;
                    let bytes = std::slice::from_raw_parts(s.value, s.length as usize);
                    let tagged = !s.tag.is_null()
                        && CStr::from_ptr(s.tag.cast()).to_bytes() == b"tag:yaml.org,2002:str";
                    let plain = matches!(
                        s.style,
                        unsafe_sys::YAML_PLAIN_SCALAR_STYLE | unsafe_sys::YAML_LITERAL_SCALAR_STYLE | unsafe_sys::YAML_ANY_SCALAR_STYLE
                    );
                    Event::Scalar {
                        anchor: text(s.anchor),
                        string: tagged || !plain,
                        value: String::from_utf8_lossy(bytes).into_owned(),
                    }
                }
                unsafe_sys::YAML_SEQUENCE_START_EVENT => Event::SeqStart(text(ev.data.sequence_start.anchor)),
                unsafe_sys::YAML_SEQUENCE_END_EVENT => Event::SeqEnd,
                unsafe_sys::YAML_MAPPING_START_EVENT => Event::MapStart(text(ev.data.mapping_start.anchor)),
                unsafe_sys::YAML_MAPPING_END_EVENT => Event::MapEnd,
                _ => Event::StreamEnd,
            };
            unsafe_sys::yaml_event_delete(e);
            Ok(out)
        }
    }

    fn error(&self) -> YamlError {
        // SAFETY: the parser is initialized and its message pointers are
        // either null or static C strings.
        unsafe {
            let p = &*self.sys.as_ptr();
            let problem = text(p.problem.cast()).unwrap_or_default();
            let context = text(p.context.cast()).unwrap_or_default();
            let mark = p.problem_mark;
            let sep = if context.is_empty() { ":\n".to_string() } else { format!(",\n{context}:\n") };
            YamlError(format!(
                "YAML parse exception at line {}, column {}{sep}{problem}",
                mark.line, mark.column
            ))
        }
    }
}

impl Drop for Parser<'_> {
    fn drop(&mut self) {
        // SAFETY: initialized in `new` and never deleted elsewhere.
        unsafe { unsafe_sys::yaml_parser_delete(addr_of_mut!(*self.sys.as_mut_ptr())) }
    }
}

/// Copies a C string; `None` for a null pointer.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string.
unsafe fn text(p: *const u8) -> Option<String> {
    (!p.is_null()).then(|| CStr::from_ptr(p.cast()).to_string_lossy().into_owned())
}

enum Step {
    Key(String),
    Index(usize),
}

struct Composer<'a> {
    parser: Parser<'a>,
    anchors: HashMap<String, Yaml>,
    alias_nodes: usize,
    path: Vec<Step>,
    duplicates: Vec<String>,
}

impl Composer<'_> {
    fn stream(&mut self) -> Result<Yaml, YamlError> {
        let mut docs = 0;
        let mut first = Yaml::Null;
        loop {
            match self.parser.next()? {
                Event::StreamStart | Event::DocumentEnd => {}
                Event::DocumentStart => {
                    let event = self.parser.next()?;
                    let value = self.value(event)?;
                    if docs == 0 {
                        first = value;
                    }
                    docs += 1;
                }
                _ => break,
            }
        }
        if docs > 1 {
            return Err(YamlError("Multiple YAML documents encountered".into()));
        }
        Ok(first)
    }

    fn value(&mut self, event: Event) -> Result<Yaml, YamlError> {
        if self.path.len() > MAX_DEPTH {
            return Err(YamlError("YAML collections are nested too deeply".into()));
        }
        let (anchor, value) = match event {
            Event::Scalar { anchor, string, value } => {
                (anchor, if string { Yaml::Str(value) } else { plain_scalar(value) })
            }
            Event::SeqStart(anchor) => (anchor, self.sequence()?),
            Event::MapStart(anchor) => (anchor, self.mapping()?),
            Event::Alias(name) => return self.alias(&name),
            _ => return Err(YamlError("Unexpected event".into())),
        };
        if let Some(name) = anchor {
            self.anchors.insert(name, value.clone());
        }
        Ok(value)
    }

    fn alias(&mut self, name: &str) -> Result<Yaml, YamlError> {
        let value =
            self.anchors.get(name).ok_or_else(|| YamlError(format!("Unknown alias `{name}`")))?;
        self.alias_nodes += value.size();
        if self.alias_nodes > MAX_ALIAS_NODES {
            return Err(YamlError("YAML aliases expand to too many nodes".into()));
        }
        Ok(value.clone())
    }

    fn sequence(&mut self) -> Result<Yaml, YamlError> {
        let mut items = Vec::new();
        loop {
            match self.parser.next()? {
                Event::SeqEnd => return Ok(Yaml::Seq(items)),
                event => {
                    self.path.push(Step::Index(items.len()));
                    items.push(self.value(event)?);
                    self.path.pop();
                }
            }
        }
    }

    fn mapping(&mut self) -> Result<Yaml, YamlError> {
        let mut map: Vec<(String, Yaml)> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        // Keys that came from a `<<` merge and may be overridden silently.
        let mut merged: HashSet<String> = HashSet::new();
        loop {
            let key = match self.parser.next()? {
                Event::MapEnd => return Ok(Yaml::Map(map)),
                Event::Scalar { anchor, string, value } => {
                    if let Some(name) = anchor {
                        let v = if string { Yaml::Str(value.clone()) } else { plain_scalar(value.clone()) };
                        self.anchors.insert(name, v);
                    }
                    value
                }
                Event::Alias(name) => match self.alias(&name)? {
                    Yaml::Str(s) => s,
                    other => {
                        return Err(YamlError(format!(
                            "Non-string key alias:\n  Anchor name: {name}\n  Value: {}\n",
                            show_value(&other)
                        )))
                    }
                },
                _ => {
                    let path = format_path(self.path.iter().rev());
                    return Err(YamlError(format!("Error in ${path}: Non-string keys are not supported")));
                }
            };
            self.path.push(Step::Key(key.clone()));
            let event = self.parser.next()?;
            let value = self.value(event)?;
            let sources = match value {
                Yaml::Map(m) if key == "<<" => vec![m],
                Yaml::Seq(items) if key == "<<" => items
                    .into_iter()
                    .filter_map(|i| if let Yaml::Map(m) = i { Some(m) } else { None })
                    .collect(),
                value => {
                    match index.get(&key) {
                        Some(&i) => {
                            if !merged.remove(&key) {
                                self.duplicates.push(format_path(self.path.iter()));
                            }
                            map[i].1 = value;
                        }
                        None => {
                            index.insert(key.clone(), map.len());
                            map.push((key, value));
                        }
                    }
                    self.path.pop();
                    continue;
                }
            };
            merged.clear();
            for (k, v) in sources.into_iter().flatten() {
                if !index.contains_key(&k) {
                    index.insert(k.clone(), map.len());
                    merged.insert(k.clone());
                    map.push((k, v));
                }
            }
            self.path.pop();
        }
    }
}

/// Renders a path like aeson's `formatRelativePath`.
fn format_path<'a>(steps: impl Iterator<Item = &'a Step>) -> String {
    let mut out = String::new();
    for step in steps {
        match step {
            Step::Index(i) => out.push_str(&format!("[{i}]")),
            Step::Key(k) => {
                let mut cs = k.chars();
                let identifier = cs.next().is_some_and(char::is_alphabetic)
                    && cs.all(|c| c.is_alphanumeric() || c == '_');
                if identifier {
                    out.push('.');
                    out.push_str(k);
                } else {
                    out.push_str("['");
                    out.push_str(&k.replace('\\', "\\\\").replace('\'', "\\'"));
                    out.push_str("']");
                }
            }
        }
    }
    out
}

fn show_value(v: &Yaml) -> String {
    match v {
        Yaml::Null => "Null".into(),
        Yaml::Bool(true) => "Bool True".into(),
        Yaml::Bool(false) => "Bool False".into(),
        Yaml::Num(n) if n.contains('.') => format!("Number {n}"),
        Yaml::Num(n) => format!("Number {n}.0"),
        Yaml::Str(s) => format!("String {s:?}"),
        Yaml::Seq(items) => {
            format!("Array [{}]", items.iter().map(show_value).collect::<Vec<_>>().join(","))
        }
        Yaml::Map(m) => {
            let items: Vec<_> = m.iter().map(|(k, v)| format!("({k:?},{})", show_value(v))).collect();
            format!("Object (fromList [{}])", items.join(","))
        }
    }
}

/// Resolves an unquoted scalar.
fn plain_scalar(s: String) -> Yaml {
    match s.as_str() {
        "null" | "Null" | "NULL" | "~" | "" => Yaml::Null,
        "y" | "Y" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" | "true" | "True" | "TRUE" => Yaml::Bool(true),
        "n" | "N" | "no" | "No" | "NO" | "off" | "Off" | "OFF" | "false" | "False" | "FALSE" => {
            Yaml::Bool(false)
        }
        _ => match number(&s) {
            Some(n) => Yaml::Num(n),
            None => Yaml::Str(s),
        },
    }
}

/// Parses a number and renders it canonically.
fn number(s: &str) -> Option<String> {
    for (prefix, radix) in [("0x", 16), ("0o", 8)] {
        if let Some(digits) = s.strip_prefix(prefix) {
            if !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)) {
                return Some(render_number(false, &to_decimal(digits, radix), 0));
            }
        }
    }
    let (negative, rest) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let digits_end = |t: &str| t.bytes().position(|b| !b.is_ascii_digit()).unwrap_or(t.len());
    let int_len = digits_end(rest);
    if int_len == 0 {
        return None;
    }
    let mut digits = rest[..int_len].to_string();
    let mut rest = &rest[int_len..];
    let mut exponent = 0i64;
    if let Some(frac) = rest.strip_prefix('.') {
        let n = digits_end(frac);
        digits.push_str(&frac[..n]);
        exponent = -(n as i64);
        rest = &frac[n..];
    }
    if let Some(e) = rest.strip_prefix(['e', 'E']) {
        let (sign, e) = match e.as_bytes().first()? {
            b'-' => (-1, &e[1..]),
            b'+' => (1, &e[1..]),
            _ => (1, e),
        };
        if e.is_empty() || digits_end(e) != e.len() {
            return None;
        }
        exponent = exponent.saturating_add(sign * e.parse::<i64>().unwrap_or(i64::MAX / 2));
        rest = "";
    }
    rest.is_empty().then(|| render_number(negative, &digits, exponent))
}

fn to_decimal(digits: &str, radix: u32) -> String {
    // Little-endian base-10^9 limbs.
    let mut limbs: Vec<u64> = vec![0];
    for d in digits.chars().filter_map(|c| c.to_digit(radix)) {
        let mut carry = u64::from(d);
        for limb in limbs.iter_mut() {
            let v = *limb * u64::from(radix) + carry;
            *limb = v % 1_000_000_000;
            carry = v / 1_000_000_000;
        }
        if carry > 0 {
            limbs.push(carry);
        }
    }
    let mut out = limbs.pop().unwrap_or(0).to_string();
    for limb in limbs.iter().rev() {
        out.push_str(&format!("{limb:09}"));
    }
    out
}

/// Renders `digits * 10^exponent`: `i64` integers plainly, everything else
/// like Haskell's `show` for `Scientific`.
fn render_number(negative: bool, digits: &str, exponent: i64) -> String {
    let digits = digits.trim_start_matches('0');
    let significant = digits.trim_end_matches('0');
    if significant.is_empty() {
        return "0".into();
    }
    let exponent = exponent.saturating_add((digits.len() - significant.len()) as i64);
    let sign = if negative { "-" } else { "" };
    if (0..=18).contains(&exponent) && significant.len() as i64 + exponent <= 19 {
        let text = format!("{sign}{significant}{}", "0".repeat(exponent as usize));
        if text.parse::<i64>().is_ok() {
            return text;
        }
    }
    // The value is 0.SIGNIFICANT * 10^point.
    let point = (significant.len() as i64).saturating_add(exponent);
    match point {
        0 => format!("{sign}0.{significant}"),
        1..=7 if (point as usize) < significant.len() => {
            let (int, frac) = significant.split_at(point as usize);
            format!("{sign}{int}.{frac}")
        }
        _ => {
            let (int, frac) = significant.split_at(1);
            let frac = if frac.is_empty() { "0" } else { frac };
            format!("{sign}{int}.{frac}e{}", point - 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(s: &str) -> String {
        match parse(s).unwrap().value {
            Yaml::Num(n) => n,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn numbers_render_like_pandoc() {
        for (src, want) in [
            ("1.0", "1"),
            ("1.50", "1.5"),
            ("1e3", "1000"),
            ("0x1F", "31"),
            ("0o17", "15"),
            ("017", "17"),
            ("1e-3", "1.0e-3"),
            ("-0.0", "0"),
            ("0.1", "0.1"),
            ("9999999.5", "9999999.5"),
            ("10000000.5", "1.00000005e7"),
            ("9223372036854775807", "9223372036854775807"),
            ("9223372036854775808", "9.223372036854775808e18"),
            ("-9223372036854775808", "-9223372036854775808"),
            ("0xffffffffffffffffff", "4.722366482869645213695e21"),
            ("1e99999999999999999999", "1.0e4611686018427387903"),
        ] {
            assert_eq!(num(src), want, "{src}");
        }
        assert_eq!(parse(".5").unwrap().value, Yaml::Str(".5".into()));
        assert_eq!(parse("1_000").unwrap().value, Yaml::Str("1_000".into()));
    }

    #[test]
    fn merges_anchors_and_duplicates() {
        let p = parse("x: &d {a: 1, b: 2}\ny:\n  <<: *d\n  b: 3\nz:\n- q r: 1\n  q r: 2\n").unwrap();
        let y = p.value.get("y").unwrap();
        assert_eq!(y.get("a"), Some(&Yaml::Num("1".into())));
        assert_eq!(y.get("b"), Some(&Yaml::Num("3".into())));
        assert_eq!(p.duplicate_keys, [".z[0]['q r']"]);
    }

    #[test]
    fn errors_use_pandoc_wording() {
        let e = |s: &str| parse(s).unwrap_err().to_string();
        assert_eq!(
            e("a: b: c"),
            "YAML parse exception at line 0, column 4:\nmapping values are not allowed in this context"
        );
        assert_eq!(e("a: *b"), "Unknown alias `b`");
        assert_eq!(e("a:\n- [1]: 2"), "Error in $[0].a: Non-string keys are not supported");
        assert_eq!(e("a\n---\nb"), "Multiple YAML documents encountered");
        assert!(e(&"[".repeat(100_000)).contains("deeply"));
        let laughs: String = (1..60).map(|i| format!("a{i}: &a{i} [*a{0}, *a{0}]\n", i - 1)).collect();
        assert!(e(&format!("a0: &a0 [x]\n{laughs}")).contains("too many nodes"));
    }
}
