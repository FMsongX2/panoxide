//! Values, content and their conversions.
//!
//! Ported from typst-hs 0.12 (module `Typst.Types`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::func::Func;
use super::pretty::{punctuate, Doc};
use super::regex::Re;
use super::syntax::{Ident, Pos};
use indexmap::IndexMap;
use num_rational::BigRational;
use num_traits::{FromPrimitive, One, ToPrimitive, Zero};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Evaluation failure.
#[derive(Debug, Clone)]
pub enum Fault {
    /// An error in the document.
    Doc(String),
    /// A file could not be read.
    Io(String),
    /// Something panoxide does not support.
    /// A file missing in the sandbox.
    Resource(String),
    Unsupported(String),
}

pub type Res<T> = Result<T, Fault>;

pub fn fail<T>(msg: impl Into<String>) -> Res<T> {
    Err(Fault::Doc(msg.into()))
}

pub type Map = BTreeMap<Ident, Val>;
pub type Dict = IndexMap<Ident, Val>;
pub type Cs = Rc<Vec<Content>>;

#[derive(Debug, Clone)]
pub enum Val {
    None,
    Auto,
    Bool(bool),
    Int(i128),
    Float(f64),
    Ratio(Rc<BigRational>),
    Length(Rc<Length>),
    Alignment(Option<Horiz>, Option<Vert>),
    /// In degrees.
    Angle(f64),
    Fraction(f64),
    Color(Rc<Color>),
    Stroke(Rc<Stroke>),
    Symbol(Rc<Symbol>),
    Str(Rc<str>),
    Regex(Rc<Re>),
    /// Days since 1970-01-01 and seconds since midnight.
    DateTime(Option<i64>, Option<i64>),
    Content(Cs),
    Array(Rc<Vec<Val>>),
    Dict(Rc<Dict>),
    TermItem(Cs, Cs),
    Direction(&'static str),
    Func(Rc<Func>),
    Args(Rc<Args>),
    Label(Rc<str>),
    Counter(Rc<Counter>),
    Selector(Rc<Selector>),
    Module(Ident, Rc<Map>),
    Styles,
    Version(Rc<Vec<i128>>),
    Bytes(Rc<Vec<u8>>),
    Path(Rc<str>),
    Type(Type),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum Type {
    None,
    Auto,
    Bool,
    Int,
    Float,
    Ratio,
    Length,
    Alignment,
    Angle,
    Fraction,
    Color,
    Stroke,
    Symbol,
    Str,
    Regex,
    DateTime,
    Content,
    Array,
    Dict,
    TermItem,
    Direction,
    Function,
    Arguments,
    Module,
    Selector,
    Styles,
    Label,
    Counter,
    Location,
    Version,
    Bytes,
    Path,
    Type,
    Any,
}

impl Type {
    pub fn name(self) -> &'static str {
        match self {
            Type::None => "none",
            Type::Auto => "auto",
            Type::Bool => "boolean",
            Type::Int => "int",
            Type::Float => "float",
            Type::Ratio => "ratio",
            Type::Length => "length",
            Type::Alignment => "alignment",
            Type::Angle => "angle",
            Type::Fraction => "fraction",
            Type::Color => "color",
            Type::Stroke => "stroke",
            Type::Symbol => "symbol",
            Type::Str => "string",
            Type::Regex => "regex",
            Type::DateTime => "datetime",
            Type::Content => "content",
            Type::Array => "array",
            Type::Dict => "dictionary",
            Type::TermItem => "termitem",
            Type::Direction => "direction",
            Type::Function => "function",
            Type::Arguments => "arguments",
            Type::Module => "module",
            Type::Selector => "selector",
            Type::Styles => "styles",
            Type::Label => "label",
            Type::Counter => "counter",
            Type::Location => "location",
            Type::Version => "version",
            Type::Bytes => "bytes",
            Type::Path => "path",
            Type::Type => "type",
            Type::Any => "any",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Txt(Rc<str>),
    Lab(Rc<str>),
    Elt(Rc<Elt>),
}

#[derive(Debug, Clone)]
pub struct Elt {
    pub name: Ident,
    /// Where the element was created, if known.
    pub pos: Option<Pos>,
    pub fields: Map,
}

impl PartialEq for Elt {
    fn eq(&self, other: &Elt) -> bool {
        self.name == other.name && self.fields == other.fields
    }
}

impl Elt {
    pub fn get(&self, field: &str) -> Option<&Val> {
        self.fields.get(field)
    }
}

pub fn elt(name: &str, fields: impl IntoIterator<Item = (&'static str, Val)>) -> Content {
    let fields = fields.into_iter().map(|(k, v)| (Ident::from(k), v)).collect();
    Content::Elt(Rc::new(Elt { name: name.into(), pos: None, fields }))
}

pub fn txt(s: &str) -> Content {
    Content::Txt(s.into())
}

#[derive(Debug, Clone, Default)]
pub struct Args {
    pub pos: Vec<Val>,
    pub named: Dict,
}

impl Args {
    pub fn positional(pos: Vec<Val>) -> Args {
        Args { pos, named: Dict::new() }
    }

    /// Positional argument `n` (1-based), `none` when missing.
    pub fn nth(&self, n: usize) -> Val {
        self.pos.get(n - 1).cloned().unwrap_or(Val::None)
    }

    pub fn named(&self, k: &str) -> Option<&Val> {
        self.named.get(k)
    }

    /// Arguments of `self` completed or overridden by those of `other`.
    pub fn merge(&self, other: &Args) -> Args {
        let mut pos = self.pos.clone();
        if let (Some(last), Some(first)) = (pos.last(), other.pos.first()) {
            let t = first.ty();
            if t == last.ty() && matches!(t, Type::Alignment | Type::Length | Type::Angle | Type::Color) {
                pos.pop();
            }
        }
        pos.extend(other.pos.iter().cloned());
        Args { pos, named: dict_union_right(&self.named, &other.named) }
    }
}

/// Union preferring the values and the positions of `b`.
pub fn dict_union_right(a: &Dict, b: &Dict) -> Dict {
    let mut out: Dict = a.iter().filter(|(k, _)| !b.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    out.extend(b.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Selector {
    Element(Ident, Vec<(Ident, Val)>),
    Str(Rc<str>),
    Regex(Rc<Re>),
    Label(Rc<str>),
    Or(Rc<Selector>, Rc<Selector>),
    And(Rc<Selector>, Rc<Selector>),
    Before(Rc<Selector>, Rc<Selector>),
    After(Rc<Selector>, Rc<Selector>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Counter {
    Custom(Rc<str>),
    Label(Rc<str>),
    Selector(Selector),
    Page,
}

impl Counter {
    /// Whether both denote the same counter; unlike `==`, this compares functions by name.
    pub fn same(&self, other: &Counter) -> bool {
        match (self, other) {
            (Counter::Selector(Selector::Element(a, f)), Counter::Selector(Selector::Element(b, g))) => {
                a == b
                    && f.len() == g.len()
                    && f.iter().zip(g).all(|((k, v), (l, w))| k == l && order(v, w).is_eq())
            }
            _ => self == other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub default: Rc<str>,
    pub accent: bool,
    pub variants: Vec<(BTreeSet<Rc<str>>, Rc<str>)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LUnit {
    Em,
    Pt,
    In,
    Cm,
    Mm,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Length {
    Exact(f64, LUnit),
    Ratio(BigRational),
    Sum(Box<Length>, Box<Length>),
}

fn to_pts(x: f64, u: LUnit) -> Option<f64> {
    match u {
        LUnit::Pt => Some(x),
        LUnit::Em => None,
        LUnit::In => Some(x * 72.0),
        LUnit::Cm => Some(x * 28.35),
        LUnit::Mm => Some(x * 283.5),
    }
}

impl Length {
    pub fn add(&self, other: &Length) -> Length {
        use Length::*;
        match (self, other) {
            (Exact(x, xu), Exact(y, yu)) => {
                if *x == 0.0 {
                    return other.clone();
                }
                if *y == 0.0 {
                    return self.clone();
                }
                if xu == yu {
                    return Exact(x + y, *xu);
                }
                if let (Some(a), Some(b)) = (to_pts(*x, *xu), to_pts(*y, *yu)) {
                    return Exact(a + b, LUnit::Pt);
                }
            }
            (Ratio(x), Ratio(y)) => return Ratio(x + y),
            (Ratio(_), Exact(y, _)) if *y == 0.0 => return self.clone(),
            (Exact(x, _), Ratio(_)) if *x == 0.0 => return other.clone(),
            (Ratio(x), Exact(..)) if x.is_zero() => return other.clone(),
            (Exact(..), Ratio(y)) if y.is_zero() => return self.clone(),
            _ => {}
        }
        Sum(Box::new(self.clone()), Box::new(other.clone()))
    }

    pub fn times(&self, f: f64) -> Option<Length> {
        Some(match self {
            Length::Exact(x, u) => Length::Exact(f * x, *u),
            Length::Ratio(r) => Length::Ratio(BigRational::from_float(f)? * r),
            Length::Sum(a, b) => Length::Sum(Box::new(a.times(f)?), Box::new(b.times(f)?)),
        })
    }

    pub fn negate(&self) -> Length {
        match self {
            Length::Exact(x, u) => Length::Exact(-x, *u),
            Length::Ratio(r) => Length::Ratio(-r),
            Length::Sum(a, b) => Length::Sum(Box::new(a.negate()), Box::new(b.negate())),
        }
    }

    fn compare(&self, other: &Length) -> Option<Ordering> {
        use Length::*;
        match (self, other) {
            (Exact(x, xu), Exact(y, yu)) if xu == yu => Some(cmp_f64(*x, *y)),
            (Exact(x, xu), Exact(y, yu)) => Some(cmp_f64(to_pts(*x, *xu)?, to_pts(*y, *yu)?)),
            (Ratio(x), Ratio(y)) => Some(x.cmp(y)),
            (Sum(x1, y1), Sum(x2, y2)) => match x1.compare(x2)? {
                Ordering::Equal => y1.compare(y2),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn render(&self, parens: bool) -> String {
        match self {
            Length::Sum(a, b) => {
                let s = format!("{} + {}", a.render(true), b.render(true));
                if parens {
                    format!("({s})")
                } else {
                    s
                }
            }
            Length::Exact(x, u) => {
                let unit = match u {
                    LUnit::Em => "em",
                    LUnit::Pt => "pt",
                    LUnit::In => "in",
                    LUnit::Cm => "cm",
                    LUnit::Mm => "mm",
                };
                format!("{}{unit}", show_f64(*x))
            }
            Length::Ratio(r) => to_percent(r),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Horiz {
    Start,
    End,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Vert {
    Top,
    Horizon,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub enum Color {
    Rgb([BigRational; 4]),
    Cmyk([BigRational; 4]),
    Luma(BigRational),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stroke {
    pub paint: Option<Rc<Color>>,
    pub thickness: Option<Rc<Length>>,
    pub cap: Option<Rc<str>>,
    pub join: Option<Rc<str>>,
    pub miter_limit: Option<f64>,
}

impl Stroke {
    /// Fields set in `b` win over those of `self`.
    fn merge(&self, b: &Stroke) -> Stroke {
        Stroke {
            paint: b.paint.clone().or_else(|| self.paint.clone()),
            thickness: b.thickness.clone().or_else(|| self.thickness.clone()),
            cap: b.cap.clone().or_else(|| self.cap.clone()),
            join: b.join.clone().or_else(|| self.join.clone()),
            miter_limit: b.miter_limit.or(self.miter_limit),
        }
    }
}

pub fn cmp_f64(a: f64, b: f64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a == b {
        Ordering::Equal
    } else {
        Ordering::Greater
    }
}

pub fn rational(n: f64) -> Res<BigRational> {
    match BigRational::from_float(n) {
        Some(r) => Ok(r),
        None => fail("number is not finite"),
    }
}

fn int_ratio(n: i128) -> BigRational {
    BigRational::from_i128(n).unwrap_or_else(BigRational::zero)
}

pub fn ratio_f64(r: &BigRational) -> f64 {
    r.to_f64().unwrap_or(f64::NAN)
}

/// Structural equality; functions are never equal.
impl PartialEq for Val {
    fn eq(&self, other: &Val) -> bool {
        use Val::*;
        match (self, other) {
            (None, None) | (Auto, Auto) | (Styles, Styles) => true,
            (Bool(a), Bool(b)) => a == b,
            (Int(a), Int(b)) => a == b,
            (Float(a), Float(b)) | (Angle(a), Angle(b)) | (Fraction(a), Fraction(b)) => a == b,
            (Ratio(a), Ratio(b)) => a == b,
            (Length(a), Length(b)) => a == b,
            (Alignment(a, b), Alignment(c, d)) => a == c && b == d,
            (Color(a), Color(b)) => a == b,
            (Stroke(a), Stroke(b)) => a == b,
            (Symbol(a), Symbol(b)) => a == b,
            (Str(a), Str(b)) | (Label(a), Label(b)) | (Path(a), Path(b)) => a == b,
            (Regex(a), Regex(b)) => a == b,
            (DateTime(a, b), DateTime(c, d)) => a == c && b == d,
            (Content(a), Content(b)) => a == b,
            (Array(a), Array(b)) => a == b,
            (Dict(a), Dict(b)) => dict_eq(a, b),
            (TermItem(a, b), TermItem(c, d)) => a == c && b == d,
            (Direction(a), Direction(b)) => a == b,
            (Args(a), Args(b)) => a.pos == b.pos && dict_eq(&a.named, &b.named),
            (Counter(a), Counter(b)) => a == b,
            (Selector(a), Selector(b)) => a == b,
            (Module(a, m), Module(b, n)) => a == b && m == n,
            (Version(a), Version(b)) => a == b,
            (Bytes(a), Bytes(b)) => a == b,
            (Type(a), Type(b)) => a == b,
            _ => false,
        }
    }
}

fn dict_eq(a: &Dict, b: &Dict) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|((k, v), (l, w))| k == l && v == w)
}

/// Total order used for sorting; incomparable values count as equal.
pub fn order(a: &Val, b: &Val) -> Ordering {
    compare(a, b).unwrap_or(Ordering::Equal)
}

pub fn compare(a: &Val, b: &Val) -> Option<Ordering> {
    use Val::*;
    let lift = |x: &Val, y: &Val| compare(x, y).unwrap_or(Ordering::Less);
    Some(match (a, b) {
        (None, None) | (Auto, Auto) => Ordering::Equal,
        (Bool(a), Bool(b)) => a.cmp(b),
        (Int(a), Int(b)) => a.cmp(b),
        (Float(a), Float(b)) => cmp_f64(*a, *b),
        (Int(a), Float(b)) => cmp_f64(*a as f64, *b),
        (Float(a), Int(b)) => cmp_f64(*a, *b as f64),
        (Ratio(a), Ratio(b)) => a.cmp(b),
        (Ratio(a), Length(l)) if matches!(**l, self::Length::Ratio(_)) => match &**l {
            self::Length::Ratio(b) => (**a).cmp(b),
            _ => return Option::None,
        },
        (Length(l), Ratio(b)) if matches!(**l, self::Length::Ratio(_)) => match &**l {
            self::Length::Ratio(a) => a.cmp(b),
            _ => return Option::None,
        },
        (Ratio(a), x) => return compare(&Float(ratio_f64(a)), x),
        (x, Ratio(b)) => return compare(x, &Float(ratio_f64(b))),
        (Length(a), Length(b)) => return a.compare(b),
        (Angle(a), Angle(b)) | (Fraction(a), Fraction(b)) => cmp_f64(*a, *b),
        (Color(a), Color(b)) => return a.partial_cmp(b),
        (Stroke(a), Stroke(b)) => return (a == b).then_some(Ordering::Equal),
        (Symbol(a), Symbol(b)) => a.default.cmp(&b.default),
        (Str(a), Str(b)) | (Path(a), Path(b)) => a.cmp(b),
        (Content(a), Content(b)) => compare_content(a, b),
        (Array(a), Array(b)) => {
            for (x, y) in a.iter().zip(b.iter()) {
                match lift(x, y) {
                    Ordering::Equal => {}
                    o => return Some(o),
                }
            }
            a.len().cmp(&b.len())
        }
        (Dict(a), Dict(b)) => {
            let sorted = |d: &self::Dict| -> Map { d.iter().map(|(k, v)| (k.clone(), v.clone())).collect() };
            compare_maps(&sorted(a), &sorted(b), lift)
        }
        (Func(a), Func(b)) => match (&a.name, &b.name) {
            (Some(a), Some(b)) => a.cmp(b),
            _ => return Option::None,
        },
        (Type(a), Type(b)) => (*a as u8).cmp(&(*b as u8)),
        (Type(self::Type::Int), Str(s)) | (Str(s), Type(self::Type::Int)) if &**s == "integer" => Ordering::Equal,
        (Type(t), Str(s)) => t.name().cmp(s),
        (Str(s), Type(t)) => (**s).cmp(t.name()),
        (Version(a), Version(b)) => {
            let n = a.len().max(b.len());
            let at = |v: &Vec<i128>, i: usize| v.get(i).copied().unwrap_or(0);
            (0..n).map(|i| at(a, i).cmp(&at(b, i))).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
        }
        _ => return Option::None,
    })
}

fn compare_maps(a: &Map, b: &Map, cmp: impl Fn(&Val, &Val) -> Ordering) -> Ordering {
    for ((k, v), (l, w)) in a.iter().zip(b.iter()) {
        let o = k.cmp(l).then_with(|| cmp(v, w));
        if o.is_ne() {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

fn compare_content(a: &[Content], b: &[Content]) -> Ordering {
    use Content::*;
    let rank = |c: &Content| match c {
        Txt(_) => 0,
        Lab(_) => 1,
        Elt(_) => 2,
    };
    for (x, y) in a.iter().zip(b) {
        let o = match (x, y) {
            (Txt(a), Txt(b)) | (Lab(a), Lab(b)) => a.cmp(b),
            (Elt(a), Elt(b)) => a.name.cmp(&b.name).then_with(|| compare_maps(&a.fields, &b.fields, order)),
            _ => rank(x).cmp(&rank(y)),
        };
        if o.is_ne() {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

/// Stable merge sort that tolerates inconsistent orders.
pub fn sort_by<T: Clone>(v: &[T], cmp: &impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    if v.len() < 2 {
        return v.to_vec();
    }
    let (a, b) = v.split_at(v.len() / 2);
    let (a, b) = (sort_by(a, cmp), sort_by(b, cmp));
    let mut out = Vec::with_capacity(v.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if cmp(&a[i], &b[j]).is_gt() {
            out.push(b[j].clone());
            j += 1;
        } else {
            out.push(a[i].clone());
            i += 1;
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    out
}

// ---- constructors and conversions ----

impl From<&str> for Val {
    fn from(s: &str) -> Val {
        Val::Str(s.into())
    }
}

impl Val {
    pub fn content(cs: Vec<Content>) -> Val {
        Val::Content(Rc::new(cs))
    }
    pub fn array(vs: Vec<Val>) -> Val {
        Val::Array(Rc::new(vs))
    }
    pub fn ratio(r: BigRational) -> Val {
        Val::Ratio(Rc::new(r))
    }
    pub fn length(l: Length) -> Val {
        Val::Length(Rc::new(l))
    }
    pub fn string(s: String) -> Val {
        Val::Str(s.into())
    }

    pub fn ty(&self) -> Type {
        match self {
            Val::None => Type::None,
            Val::Auto => Type::Auto,
            Val::Bool(_) => Type::Bool,
            Val::Int(_) => Type::Int,
            Val::Float(_) => Type::Float,
            Val::Ratio(_) => Type::Ratio,
            Val::Length(_) => Type::Length,
            Val::Alignment(..) => Type::Alignment,
            Val::Angle(_) => Type::Angle,
            Val::Fraction(_) => Type::Fraction,
            Val::Color(_) => Type::Color,
            Val::Stroke(_) => Type::Stroke,
            Val::Symbol(_) => Type::Symbol,
            Val::Str(_) => Type::Str,
            Val::Regex(_) => Type::Regex,
            Val::DateTime(..) => Type::DateTime,
            Val::Content(_) => Type::Content,
            Val::Array(_) => Type::Array,
            Val::Dict(_) => Type::Dict,
            Val::TermItem(..) => Type::TermItem,
            Val::Direction(_) => Type::Direction,
            Val::Func(_) => Type::Function,
            Val::Args(_) => Type::Arguments,
            Val::Label(_) => Type::Label,
            Val::Counter(_) => Type::Counter,
            Val::Selector(_) => Type::Selector,
            Val::Module(..) => Type::Module,
            Val::Styles => Type::Styles,
            Val::Version(_) => Type::Version,
            Val::Bytes(_) => Type::Bytes,
            Val::Path(_) => Type::Path,
            Val::Type(_) => Type::Type,
        }
    }

    pub fn has_type(&self, t: Type) -> bool {
        match (t, self) {
            (Type::Any, _) => true,
            (Type::Location, Val::Dict(d)) => ["page", "x", "y"].iter().all(|k| d.contains_key(*k)),
            _ => t == self.ty(),
        }
    }

    fn mismatch<T>(&self, what: &str) -> Res<T> {
        fail(format!("Cannot convert {} to {what}", repr(self)))
    }

    pub fn to_content(&self) -> Cs {
        match self {
            Val::Content(cs) => cs.clone(),
            Val::None => Rc::new(Vec::new()),
            Val::Str(s) => Rc::new(vec![Content::Txt(s.clone())]),
            Val::Label(l) => Rc::new(vec![Content::Lab(l.clone())]),
            v => Rc::new(vec![Content::Txt(repr(v).into())]),
        }
    }

    pub fn to_text(&self) -> Res<Rc<str>> {
        fn go(cs: &[Content], out: &mut String) -> Res<()> {
            for c in cs {
                match c {
                    Content::Txt(t) => out.push_str(t),
                    Content::Elt(e) if &*e.name == "text" => match e.get("body") {
                        Some(v) => out.push_str(&v.to_text()?),
                        None => return fail("text element has no body"),
                    },
                    _ => return fail("not a text element"),
                }
            }
            Ok(())
        }
        match self {
            Val::Content(cs) => {
                let mut s = String::new();
                go(cs, &mut s)?;
                Ok(s.into())
            }
            Val::Str(s) => Ok(s.clone()),
            _ => fail("not a string or content value"),
        }
    }

    pub fn to_int(&self) -> Res<i128> {
        match self {
            Val::Int(i) => Ok(*i),
            Val::Float(x) => float_to_int(x.floor()),
            Val::Ratio(r) => match r.floor().to_integer().to_i128() {
                Some(i) => Ok(i),
                None => overflow(),
            },
            Val::Bool(b) => Ok(*b as i128),
            Val::Str(s) => match read_int(s) {
                Some(i) => Ok(i),
                None => self.mismatch("integer"),
            },
            _ => self.mismatch("integer"),
        }
    }

    pub fn to_isize(&self) -> Res<isize> {
        isize::try_from(self.to_int()?).or_else(|_| overflow())
    }

    pub fn to_f64(&self) -> Res<f64> {
        match self {
            Val::Int(i) => Ok(*i as f64),
            Val::Float(x) => Ok(*x),
            Val::Ratio(r) => Ok(ratio_f64(r)),
            Val::Str(s) => match read_f64(s) {
                Some(x) => Ok(x),
                None => self.mismatch("double"),
            },
            _ => self.mismatch("double"),
        }
    }

    pub fn to_ratio(&self) -> Res<BigRational> {
        match self {
            Val::Ratio(r) => Ok((**r).clone()),
            Val::Int(i) => Ok(int_ratio(*i)),
            _ => self.mismatch("rational"),
        }
    }

    pub fn to_bool(&self) -> Res<bool> {
        match self {
            Val::Bool(b) => Ok(*b),
            _ => self.mismatch("boolean"),
        }
    }

    pub fn to_func(&self) -> Res<Rc<Func>> {
        match self {
            Val::Func(f) => Ok(f.clone()),
            _ => fail(format!("{} is not a function", repr(self))),
        }
    }

    pub fn to_regex(&self) -> Res<Rc<Re>> {
        match self {
            Val::Str(s) => Ok(Rc::new(Re::literal(s)?)),
            Val::Regex(r) => Ok(r.clone()),
            _ => fail("not a string or regex"),
        }
    }

    pub fn to_counter(&self) -> Res<Counter> {
        match self {
            Val::Str(t) => Ok(Counter::Custom(t.clone())),
            Val::Label(t) => Ok(Counter::Label(t.clone())),
            Val::Func(f) => match &f.name {
                Some(n) if &**n == "page" => Ok(Counter::Page),
                Some(n) => Ok(Counter::Selector(Selector::Element(n.clone(), Vec::new()))),
                None => fail("function is not a counter"),
            },
            Val::Selector(s) => Ok(Counter::Selector((**s).clone())),
            _ => fail(format!("{} is not a counter", repr(self))),
        }
    }
}

pub fn overflow<T>() -> Res<T> {
    Err(Fault::Unsupported("typst integer out of range".into()))
}

pub fn float_to_int(x: f64) -> Res<i128> {
    if x.abs() < 1e38 {
        Ok(x as i128)
    } else {
        overflow()
    }
}

fn read_sign(s: &str) -> (bool, &str) {
    let s = s.trim();
    match s.strip_prefix('-') {
        Some(r) => (true, r.trim_start()),
        None => (false, s),
    }
}

fn read_int(s: &str) -> Option<i128> {
    let (neg, s) = read_sign(s);
    let lower = s.to_ascii_lowercase();
    let n = if let Some(h) = lower.strip_prefix("0x") {
        i128::from_str_radix(h, 16).ok()?
    } else if let Some(o) = lower.strip_prefix("0o") {
        i128::from_str_radix(o, 8).ok()?
    } else if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()?
    } else {
        return None;
    };
    Some(if neg { -n } else { n })
}

fn read_f64(s: &str) -> Option<f64> {
    if let Some(i) = read_int(s) {
        return Some(i as f64);
    }
    let (neg, s) = read_sign(s);
    let x = match s {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        _ => {
            let mantissa = s.split(['e', 'E']).next()?;
            let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, "0"));
            if [int, frac].iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
                return None;
            }
            s.parse().ok()?
        }
    };
    Some(if neg { -x } else { x })
}

// ---- arithmetic ----

pub fn join(a: Val, b: Val) -> Val {
    use Val::*;
    match (a, b) {
        (None, v) | (v, None) => v,
        (a, Symbol(s)) => join(a, Str(s.default.clone())),
        (Str(a), Str(b)) => Val::string([&*a, &*b].concat()),
        (Content(mut a), Str(b)) => {
            Rc::make_mut(&mut a).push(self::Content::Txt(b));
            Content(a)
        }
        (Array(mut a), Array(b)) => {
            Rc::make_mut(&mut a).extend(b.iter().cloned());
            Array(a)
        }
        (Content(mut a), b) => {
            Rc::make_mut(&mut a).extend(b.to_content().iter().cloned());
            Content(a)
        }
        (a, b) => Val::content(a.to_content().iter().chain(b.to_content().iter()).cloned().collect()),
    }
}

pub fn negate(v: &Val) -> Option<Val> {
    Some(match v {
        Val::Int(i) => Val::Int(i.checked_neg()?),
        Val::Float(x) => Val::Float(-x),
        Val::Length(l) => Val::length(l.negate()),
        Val::Angle(x) => Val::Angle(-x),
        Val::Fraction(x) => Val::Fraction(-x),
        Val::Ratio(r) => Val::ratio(-(**r).clone()),
        _ => return None,
    })
}

pub fn plus(a: &Val, b: &Val) -> Option<Val> {
    use Val::*;
    let stroke = |c: &Rc<self::Color>, l: &Rc<self::Length>| {
        Stroke(Rc::new(self::Stroke { paint: Some(c.clone()), thickness: Some(l.clone()), ..Default::default() }))
    };
    let paint = |c: &Rc<self::Color>| self::Stroke { paint: Some(c.clone()), ..Default::default() };
    let thick = |l: &Rc<self::Length>| self::Stroke { thickness: Some(l.clone()), ..Default::default() };
    Some(match (a, b) {
        (None, x) | (x, None) => x.clone(),
        (Int(a), Int(b)) => Int(a.checked_add(*b)?),
        (Ratio(a), Ratio(b)) => Val::ratio(&**a + &**b),
        (Float(a), Float(b)) => Float(a + b),
        (Int(a), Float(b)) => Float(*a as f64 + b),
        (Float(a), Int(b)) => Float(a + *b as f64),
        (Int(a), Ratio(b)) | (Ratio(b), Int(a)) => Val::ratio(int_ratio(*a) + &**b),
        (Float(a), Ratio(b)) => Float(a + ratio_f64(b)),
        (Ratio(a), Float(b)) => Float(ratio_f64(a) + b),
        (Str(a), Str(b)) => Val::string([&**a, &**b].concat()),
        (Content(a), Content(b)) => Val::content(a.iter().chain(b.iter()).cloned().collect()),
        (Str(_), Content(_)) | (Content(_), Str(_)) => join(a.clone(), b.clone()),
        (Str(a), Symbol(b)) => Val::string([&**a, &*b.default].concat()),
        (Symbol(a), Str(b)) => Val::string([&*a.default, &**b].concat()),
        (Length(a), Length(b)) => Val::length(a.add(b)),
        (Length(a), Ratio(b)) | (Ratio(b), Length(a)) => {
            Val::length(a.add(&self::Length::Ratio((**b).clone())))
        }
        (Angle(a), Angle(b)) => Angle(a + b),
        (Fraction(a), Fraction(b)) => Fraction(a + b),
        (Array(a), Array(b)) => Val::array(a.iter().chain(b.iter()).cloned().collect()),
        (Dict(a), Dict(b)) => Dict(Rc::new(dict_union_right(a, b))),
        (Color(c), Length(l)) | (Length(l), Color(c)) => stroke(c, l),
        (Stroke(s), Color(c)) => Stroke(Rc::new(s.merge(&paint(c)))),
        (Stroke(s), Length(l)) => Stroke(Rc::new(s.merge(&thick(l)))),
        (Stroke(a), Stroke(b)) => Stroke(Rc::new(a.merge(b))),
        (Color(c), Stroke(s)) => Stroke(Rc::new(paint(c).merge(s))),
        (Length(l), Stroke(s)) => Stroke(Rc::new(thick(l).merge(s))),
        _ => return Option::None,
    })
}

pub fn minus(a: &Val, b: &Val) -> Option<Val> {
    if matches!((a, b), (Val::Color(_) | Val::Stroke(_), Val::Length(_))) {
        return None;
    }
    plus(a, &negate(b)?)
}

/// `None` when the operands do not fit; `Some(Err)` when the result is too big.
pub fn times(a: &Val, b: &Val) -> Option<Val> {
    use Val::*;
    let count = |i: i128| usize::try_from(i).ok();
    Some(match (a, b) {
        (Int(a), Int(b)) => Int(a.checked_mul(*b)?),
        (Float(a), Float(b)) => Float(a * b),
        (Int(a), Float(b)) | (Float(b), Int(a)) => Float(*a as f64 * b),
        (Int(i), Array(v)) | (Array(v), Int(i)) => {
            let n = count((*i).max(0))?;
            let mut out = Vec::with_capacity(v.len().checked_mul(n)?.min(1 << 20));
            (0..n).for_each(|_| out.extend(v.iter().cloned()));
            Val::array(out)
        }
        (Int(i), Str(s)) | (Str(s), Int(i)) => Val::string(s.repeat(count(*i)?)),
        (Int(i), Content(c)) | (Content(c), Int(i)) => {
            let n = count(*i)?;
            Val::content((0..n).flat_map(|_| c.iter().cloned()).collect())
        }
        (Int(i), Length(l)) | (Length(l), Int(i)) => Val::length(l.times(*i as f64)?),
        (Ratio(r), Length(l)) | (Length(l), Ratio(r)) => Val::length(l.times(ratio_f64(r))?),
        (Float(f), Length(l)) | (Length(l), Float(f)) => Val::length(l.times(*f)?),
        (Int(i), Angle(x)) | (Angle(x), Int(i)) => Angle(*i as f64 * x),
        (Float(f), Angle(x)) | (Angle(x), Float(f)) => Angle(f * x),
        (Int(i), Fraction(x)) | (Fraction(x), Int(i)) => Fraction(*i as f64 * x),
        (Float(f), Fraction(x)) | (Fraction(x), Float(f)) => Fraction(f * x),
        (Fraction(a), Fraction(b)) => Fraction(a * b),
        (Ratio(a), Ratio(b)) => Val::ratio(&**a * &**b),
        (Int(i), Ratio(r)) | (Ratio(r), Int(i)) => Val::ratio(int_ratio(*i) * &**r),
        (Float(f), Ratio(r)) | (Ratio(r), Float(f)) => Val::ratio(BigRational::from_float(*f)? * &**r),
        _ => return Option::None,
    })
}

pub fn divide(a: &Val, b: &Val) -> Option<Val> {
    use Val::*;
    let ratio = |a: &BigRational, b: BigRational| (!b.is_zero()).then(|| Val::ratio(a / b));
    Some(match (a, b) {
        (Int(_), Int(0)) => return Option::None,
        (Int(a), Int(b)) if a.checked_rem(*b) == Some(0) => Int(a.checked_div(*b)?),
        (Int(a), Int(b)) => Float(*a as f64 / *b as f64),
        (Float(a), Float(b)) => Float(a * (1.0 / b)),
        (Int(a), Float(b)) => Float(*a as f64 / b),
        (Float(a), Int(b)) => Float(a / *b as f64),
        // typst-hs repeats the length instead of dividing it.
        (Length(l), Int(i)) if (0..=100_000).contains(i) => {
            let mut sum = self::Length::Exact(0.0, LUnit::Pt);
            for _ in 0..*i {
                sum = l.add(&sum);
            }
            Val::length(sum)
        }
        (Length(l), Float(f)) => Val::length(l.times(1.0 / f)?),
        (Angle(x), Int(i)) => Angle(*i as f64 / x),
        (Int(i), Fraction(f)) | (Fraction(f), Int(i)) => Fraction(*i as f64 / f),
        (Fraction(a), Fraction(b)) => Fraction(a / b),
        (Length(a), Length(b)) if a == b => Int(1),
        (Length(a), Length(b)) => match (&**a, &**b) {
            (self::Length::Exact(x, xu), self::Length::Exact(y, yu)) if xu == yu => Float(x / y),
            (self::Length::Exact(x, xu), self::Length::Exact(y, yu)) => Float(to_pts(*x, *xu)? / to_pts(*y, *yu)?),
            _ => return divide_ratio_length(a, &Length(b.clone())),
        },
        (Length(a), x) => return divide_ratio_length(a, x),
        (Ratio(a), Length(b)) => match &**b {
            self::Length::Ratio(b) => ratio(a, b.clone())?,
            _ => return Option::None,
        },
        (Angle(a), Angle(b)) => Float(a / b),
        (Ratio(a), Ratio(b)) => ratio(a, (**b).clone())?,
        (Ratio(a), Int(i)) => ratio(a, int_ratio(*i))?,
        (Ratio(a), Float(f)) => ratio(a, BigRational::from_float(*f)?)?,
        _ => return Option::None,
    })
}

fn divide_ratio_length(a: &Length, b: &Val) -> Option<Val> {
    let Length::Ratio(r) = a else { return None };
    match divide(&Val::ratio(r.clone()), b)? {
        Val::Ratio(r) => Some(Val::length(Length::Ratio((*r).clone()))),
        _ => None,
    }
}

// ---- representation ----

/// Shows a double the way Haskell's `show` does.
pub fn show_f64(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sci = format!("{:e}", x.abs());
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    if (-1..7).contains(&exp) {
        if exp < 0 {
            return format!("{sign}0.{digits}");
        }
        let n = exp as usize + 1;
        if digits.len() <= n {
            return format!("{sign}{digits}{}.0", "0".repeat(n - digits.len()));
        }
        return format!("{sign}{}.{}", &digits[..n], &digits[n..]);
    }
    let frac = if digits.len() > 1 { &digits[1..] } else { "0" };
    format!("{sign}{}.{frac}e{exp}", &digits[..1])
}

fn to_percent(r: &BigRational) -> String {
    format!("{}%", (r * int_ratio(100)).floor().to_integer())
}

fn quoted(s: &str) -> Doc {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    Doc::hcat(vec![Doc::text("\""), Doc::text(out), Doc::text("\"")])
}

fn field(k: &str, v: Doc) -> Doc {
    Doc::hcat(vec![Doc::text(k), Doc::text(": "), v])
}

fn pretty_content(cs: &[Content]) -> Doc {
    fn one(c: &Content) -> Doc {
        match c {
            Content::Txt(t) => Doc::hcat(vec![Doc::text("["), Doc::Text(t.clone()), Doc::text("]")]),
            Content::Lab(l) => Doc::hcat(vec![Doc::text("<"), Doc::Text(l.clone()), Doc::text(">")]),
            Content::Elt(e) => Doc::hcat(vec![
                Doc::Text(e.name.clone()),
                Doc::enclose(
                    "(",
                    Doc::cat(punctuate(", ", e.fields.iter().map(|(k, v)| field(k, pretty(v))).collect())),
                    ")",
                ),
            ]),
        }
    }
    if let [c] = cs {
        return one(c);
    }
    Doc::hcat(vec![
        Doc::text("{"),
        Doc::text(" "),
        Doc::cat(punctuate(", ", cs.iter().map(one).collect())),
        Doc::text(" "),
        Doc::text("}"),
    ])
}

fn pretty_color(c: &Color) -> Doc {
    let (name, parts): (&str, &[BigRational]) = match c {
        Color::Rgb(p) => ("rgb", p),
        Color::Cmyk(p) => ("cmyk", p),
        Color::Luma(p) => ("luma", std::slice::from_ref(p)),
    };
    Doc::text(format!("{name}({})", parts.iter().map(to_percent).collect::<Vec<_>>().join(",")))
}

fn pretty(v: &Val) -> Doc {
    match v {
        Val::Content(cs) => pretty_content(cs),
        Val::Str(s) => quoted(s),
        Val::Regex(r) => Doc::text(format!("/{}/", r.source)),
        Val::DateTime(d, t) => {
            let date = d.map(super::datetime::iso_date);
            let time = t.map(|t| format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60));
            Doc::text([date, time].into_iter().flatten().collect::<Vec<_>>().join(" "))
        }
        Val::Auto => Doc::text("auto"),
        Val::None => Doc::text("none"),
        Val::Bool(b) => Doc::text(if *b { "true" } else { "false" }),
        Val::Float(x) => Doc::text(show_f64(*x)),
        Val::Ratio(r) => Doc::text(to_percent(r)),
        Val::Int(i) => Doc::text(i.to_string()),
        Val::Angle(x) => Doc::text(format!("{}deg", show_f64(*x))),
        Val::Length(l) => Doc::text(l.render(false)),
        Val::Alignment(x, y) => {
            let x = x.map(|x| format!("{x:?}").to_lowercase());
            let y = y.map(|y| format!("{y:?}").to_lowercase());
            Doc::text(match (x, y) {
                (Some(x), Some(y)) => format!("Axes({x}, {y})"),
                (x, y) => x.or(y).unwrap_or_default(),
            })
        }
        Val::Fraction(x) => Doc::text(format!("{}fr", show_f64(*x))),
        Val::Array(vs) => Doc::enclose("(", Doc::cat(punctuate(", ", vs.iter().map(pretty).collect())), ")"),
        Val::TermItem(t, d) => pretty(&Val::array(vec![Val::Content(t.clone()), Val::Content(d.clone())])),
        Val::Dict(d) => Doc::enclose("(", pretty_fields(d), ")"),
        Val::Direction(d) => Doc::text(*d),
        Val::Func(_) | Val::Counter(_) | Val::Selector(_) | Val::Styles => Doc::Empty,
        Val::Label(l) => Doc::text(format!("<{l}>")),
        Val::Stroke(s) => pretty_stroke(s),
        Val::Color(c) => pretty_color(c),
        Val::Module(m, _) => {
            Doc::hcat(vec![Doc::text("<module "), Doc::Text(m.clone()), Doc::text(">")])
        }
        Val::Args(a) => {
            let mut parts = Vec::new();
            if !a.named.is_empty() {
                parts.push(pretty_fields(&a.named));
            }
            if !a.pos.is_empty() {
                parts.push(Doc::cat(punctuate(", ", a.pos.iter().map(pretty).collect())));
            }
            Doc::enclose("(", Doc::sep(punctuate(",", parts)), ")")
        }
        Val::Symbol(s) => Doc::Text(s.default.clone()),
        Val::Version(v) => Doc::text(v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(".")),
        Val::Bytes(b) => Doc::text(format!("bytes({})", b.len())),
        Val::Path(p) => Doc::hcat(vec![Doc::text("path("), quoted(p), Doc::text(")")]),
        Val::Type(t) => Doc::text(t.name()),
    }
}

fn pretty_fields(d: &Dict) -> Doc {
    Doc::sep(punctuate(",", d.iter().map(|(k, v)| field(k, pretty(v))).collect()))
}

fn pretty_stroke(s: &Stroke) -> Doc {
    if s.cap.is_none() && s.join.is_none() && s.miter_limit.is_none() {
        return match (&s.paint, &s.thickness) {
            (Some(p), Some(t)) => {
                Doc::hcat(vec![Doc::text(t.render(false)), Doc::text(" + "), pretty_color(p)])
            }
            (Some(p), None) => pretty_color(p),
            (None, Some(t)) => Doc::text(t.render(false)),
            (None, None) => Doc::text("1pt + black"),
        };
    }
    let fields = [
        ("paint", s.paint.as_ref().map(|p| pretty_color(p))),
        ("thickness", s.thickness.as_ref().map(|t| Doc::text(t.render(false)))),
        ("cap", s.cap.as_ref().map(|c| quoted(c))),
        ("join", s.join.as_ref().map(|c| quoted(c))),
        ("miter-limit", s.miter_limit.map(|x| Doc::text(show_f64(x)))),
    ];
    let fields = fields.into_iter().filter_map(|(k, v)| Some(field(k, v?))).collect();
    Doc::enclose("(", Doc::hcat(punctuate(", ", fields)), ")")
}

pub fn repr(v: &Val) -> String {
    match v {
        Val::Int(i) => i.to_string(),
        v => pretty(v).render(60, 30),
    }
}

pub fn one() -> BigRational {
    BigRational::one()
}
