//! Functions and element constructors.
//!
//! Ported from typst-hs 0.12 (modules `Typst.Util`, `Typst.Module.Standard`
//! and `Typst.Module.Math`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::eval::{Env, Scopes};
use super::syntax::{Expr, Ident, Param, Pos};
use super::value::{Args, Content, Elt, Map, Res, Type, Val};
use std::rc::Rc;

pub type Native = fn(&mut Env, &Args) -> Res<Val>;

#[derive(Debug, Clone)]
pub struct Func {
    /// Set for element functions.
    pub name: Option<Ident>,
    pub scope: Rc<Map>,
    pub kind: Kind,
}

#[derive(Clone)]
pub enum Kind {
    Element(&'static ElementSpec),
    /// `mat`, whose rows need special treatment.
    Matrix,
    Native(Native),
    Closure(Rc<Closure>),
    /// A method of a value; the expression is updated by mutating methods.
    Method(Val, Ident, Rc<Expr>),
    /// `with`: preset arguments.
    With(Rc<Func>, Rc<Args>),
    /// Concatenates its arguments as content.
    Concat,
}

impl std::fmt::Debug for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<function>")
    }
}

pub struct Closure {
    pub name: Option<Ident>,
    pub params: Rc<[Param]>,
    pub body: Rc<Expr>,
    pub scopes: Scopes,
}

pub fn func(kind: Kind) -> Val {
    Val::Func(Rc::new(Func { name: None, scope: Rc::default(), kind }))
}

pub fn native(f: Native) -> Val {
    func(Kind::Native(f))
}

pub fn native_with_scope(f: Native, scope: Map) -> Val {
    Val::Func(Rc::new(Func { name: None, scope: Rc::new(scope), kind: Kind::Native(f) }))
}

/// Accepted types of a positional parameter.
pub enum Spec {
    One(&'static [Type]),
    Many(&'static [Type]),
}

pub struct ElementSpec {
    /// Qualified name.
    pub name: &'static str,
    pub params: &'static [(&'static str, Spec)],
}

fn accepts(types: &[Type], v: &Val) -> bool {
    let single = |t: Type| {
        v.has_type(t)
            || matches!(
                (t, v),
                (Type::Content, Val::Str(_) | Val::Symbol(_))
                    | (Type::Str, Val::Content(_) | Val::Path(_))
                    | (Type::TermItem, Val::Array(_))
            )
    };
    match types {
        [t] => single(*t),
        ts if matches!(v, Val::Path(_)) => ts.iter().any(|t| single(*t)),
        ts => ts.iter().any(|t| v.has_type(*t)),
    }
}

fn convert(types: &[Type], v: &Val) -> Val {
    if let Val::Path(p) = v {
        return if types.contains(&Type::Str) { Val::Str(p.clone()) } else { v.clone() };
    }
    match (types, v) {
        ([Type::Content], v) => Val::Content(v.to_content()),
        ([Type::TermItem], Val::Array(a)) => match a.as_slice() {
            [Val::Content(t), Val::Content(d)] => Val::TermItem(t.clone(), d.clone()),
            [Val::Content(t)] => Val::TermItem(t.clone(), Rc::default()),
            _ => Val::TermItem(Rc::default(), Rc::default()),
        },
        ([Type::TermItem], _) => Val::TermItem(Rc::default(), Rc::default()),
        _ => v.clone(),
    }
}

/// Assigns positional arguments to the fields of an element.
fn fields(params: &[(&'static str, Spec)], args: &Args) -> Map {
    let mut named: Map = args.named.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut pos: Vec<&Val> = args.pos.iter().collect();
    for (name, spec) in params {
        match spec {
            Spec::Many(ts) => {
                let n = pos.iter().take_while(|v| accepts(ts, v)).count();
                let vs = pos.drain(..n).map(|v| convert(ts, v)).collect();
                named.insert((*name).into(), Val::array(vs));
            }
            Spec::One(ts) => {
                if let Some(i) = pos.iter().position(|v| accepts(ts, v)) {
                    named.insert((*name).into(), convert(ts, pos.remove(i)));
                }
            }
        }
    }
    named
}

pub fn build_element(spec: &ElementSpec, args: &Args, pos: &Pos) -> Val {
    let elt = Elt { name: spec.name.into(), pos: Some(pos.clone()), fields: fields(spec.params, args) };
    Val::content(vec![Content::Elt(Rc::new(elt))])
}

pub fn build_matrix(args: &Args, pos: &Pos) -> Val {
    let n = args.pos.iter().take_while(|v| matches!(v, Val::Array(_))).count();
    let mut rows = args.pos[..n].to_vec();
    if n < args.pos.len() {
        rows.push(Val::array(args.pos[n..].to_vec()));
    }
    let mut fields = fields(&[], args);
    fields.insert("rows".into(), Val::array(rows));
    Val::content(vec![Content::Elt(Rc::new(Elt { name: "math.mat".into(), pos: Some(pos.clone()), fields }))])
}

macro_rules! elements {
    ($($name:literal => [$($kind:ident $field:literal : $($ty:ident)|+),* $(,)?]),* $(,)?) => {
        &[$(ElementSpec { name: $name, params: &[$(($field, Spec::$kind(&[$(Type::$ty),+]))),*] }),*]
    };
}

pub static MATH_ELEMENTS: &[ElementSpec] = elements![
    "math.frac" => [One "num": Content, One "denom": Content],
    "math.accent" => [One "base": Content, One "accent": Content | Str | Symbol],
    "math.attach" => [One "base": Content],
    "math.class" => [One "class": Str, One "body": Content],
    "math.scripts" => [One "body": Content],
    "math.limits" => [One "body": Content],
    "math.binom" => [One "upper": Content, One "lower": Content],
    "math.cancel" => [One "body": Content],
    "math.equation" => [One "body": Content],
    "math.root" => [One "index": None | Content | Int | Ratio, One "radicand": Content],
    "math.display" => [One "content": Content],
    "math.inline" => [One "content": Content],
    "math.script" => [One "content": Content],
    "math.sscript" => [One "content": Content],
    "math.sqrt" => [One "radicand": Content],
    "math.cases" => [Many "children": Content],
    "math.lr" => [Many "body": Content],
    "math.mid" => [One "body": Content],
    "math.abs" => [One "body": Content],
    "math.norm" => [One "body": Content],
    "math.floor" => [One "body": Content],
    "math.ceil" => [One "body": Content],
    "math.round" => [One "body": Content],
    "math.serif" => [One "body": Content],
    "math.sans" => [One "body": Content],
    "math.frak" => [One "body": Content],
    "math.mono" => [One "body": Content],
    "math.bb" => [One "body": Content],
    "math.cal" => [One "body": Content],
    "math.upright" => [One "body": Content],
    "math.italic" => [One "body": Content],
    "math.bold" => [One "body": Content],
    "math.op" => [One "text": Any],
    "math.underline" => [One "body": Content],
    "math.overline" => [One "body": Content],
    "math.underparen" => [One "body": Content],
    "math.undershell" => [One "body": Content],
    "math.overparen" => [One "body": Content],
    "math.overshell" => [One "body": Content],
    "math.stretch" => [One "body": Content],
    "math.underbrace" => [One "body": Content, One "annotation": None | Content],
    "math.overbrace" => [One "body": Content, One "annotation": None | Content],
    "math.underbracket" => [One "body": Content, One "annotation": None | Content],
    "math.overbracket" => [One "body": Content, One "annotation": None | Content],
    "math.vec" => [Many "children": Content],
    "math.alignpoint" => [],
];

/// Elements of the standard module; dotted names live in the scope of their parent.
pub static STANDARD_ELEMENTS: &[ElementSpec] = elements![
    "text" => [One "color": Color, One "size": Length, One "body": Content | Str | Symbol],
    "emph" => [One "body": Content],
    "linebreak" => [],
    "strong" => [One "body": Content],
    "sub" => [One "body": Content],
    "super" => [One "body": Content],
    "strike" => [One "body": Content],
    "smallcaps" => [One "body": Content],
    "underline" => [One "body": Content],
    "overline" => [One "body": Content],
    "highlight" => [One "body": Content],
    "raw" => [One "text": Str],
    "smartquote" => [],
    "align" => [One "alignment": Alignment, One "body": Content],
    "skew" => [One "body": Content],
    "block" => [One "body": Content],
    "box" => [One "body": Content],
    "colbreak" => [],
    "columns" => [One "count": Int, One "body": Content],
    "h" => [One "amount": Length | Ratio | Fraction],
    "v" => [One "amount": Length | Ratio | Fraction],
    "hide" => [One "body": Content],
    "enum" => [Many "children": Content],
    "enum.item" => [One "number": Int | None, One "body": Content],
    "list" => [Many "children": Content],
    "list.item" => [One "body": Content],
    "move" => [One "body": Content],
    "pad" => [One "rest": Length | Ratio | None, One "body": Content],
    "page" => [One "body": Content],
    "pagebreak" => [],
    "par" => [One "body": Content],
    "parbreak" => [],
    "place" => [One "alignment": Alignment | None, One "body": Content],
    "repeat" => [One "body": Content],
    "rotate" => [One "angle": Angle, One "body": Content],
    "scale" => [One "factor": Ratio | None, One "body": Content],
    "stack" => [Many "children": Length | Ratio | Fraction | Content],
    "table" => [Many "children": Content],
    "table.cell" => [One "body": Content],
    "table.hline" => [],
    "table.vline" => [],
    "table.header" => [Many "children": Content],
    "table.footer" => [Many "children": Content],
    "grid" => [Many "children": Content],
    "grid.cell" => [One "body": Content],
    "grid.hline" => [],
    "grid.vline" => [],
    "grid.header" => [Many "children": Content],
    "grid.footer" => [Many "children": Content],
    "terms" => [Many "children": TermItem],
    "terms.item" => [One "term": Content, One "description": Content],
    "circle" => [One "body": Content | None],
    "curve" => [Many "components": Content],
    "curve.move" => [One "start": Array],
    "curve.line" => [One "end": Array],
    "curve.quad" => [One "control": Array | Auto | None, One "end": Array],
    "curve.cubic" => [One "control-start": Array | Auto | None, One "control-end": Array | None, One "end": Array],
    "curve.close" => [],
    "ellipse" => [One "body": Content | None],
    "image" => [One "source": Str | Bytes],
    "line" => [],
    "polygon" => [Many "vertices": Array],
    "rect" => [One "body": Content | None],
    "square" => [One "body": Content | None],
    "bibliography" => [One "sources": Str | Array | Bytes],
    "cite" => [One "key": Label],
    "document" => [One "body": Content],
    "title" => [One "body": Content],
    "figure" => [One "body": Content],
    "figure.caption" => [One "body": Content],
    "heading" => [One "body": Content],
    "divider" => [],
    "quote" => [One "body": Content],
    "layout" => [One "func": Function],
    "link" => [One "dest": Str | Label | Dict | Location, One "body": Content],
    "locate" => [One "func": Function],
    "numbering" => [One "numbering": Str | Function, Many "numbers": Int],
    "outline" => [],
    "outline.entry" => [
        One "level": Int,
        One "element": Content,
        One "body": Content,
        One "fill": Content | None,
        One "page": Content,
    ],
    "query" => [One "target": Label | Function, One "location": Location],
    "metadata" => [One "value": Any],
    "ref" => [One "target": Label],
    "state" => [One "key": Str, One "init": Any],
    "footnote" => [One "body": Content],
    "footnote.entry" => [One "note": Content],
];

macro_rules! html_elements {
    ([$($tag:literal)*] [$($void:literal)*]) => {
        elements![
            "html.elem" => [One "tag": Str, One "body": Content | None],
            "html.frame" => [One "body": Content],
            $($tag => [One "body": Content | None],)*
            $($void => []),*
        ]
    };
}

pub static HTML_ELEMENTS: &[ElementSpec] = html_elements!(
    ["html.a" "html.abbr" "html.address" "html.article" "html.aside" "html.audio" "html.b" "html.bdi"
     "html.bdo" "html.blockquote" "html.body" "html.button" "html.canvas" "html.caption" "html.cite"
     "html.code" "html.colgroup" "html.data" "html.datalist" "html.dd" "html.del" "html.details"
     "html.dfn" "html.dialog" "html.div" "html.dl" "html.dt" "html.em" "html.fieldset" "html.figcaption"
     "html.figure" "html.footer" "html.form" "html.h1" "html.h2" "html.h3" "html.h4" "html.h5" "html.h6"
     "html.head" "html.header" "html.hgroup" "html.html" "html.i" "html.iframe" "html.ins" "html.kbd"
     "html.label" "html.legend" "html.li" "html.main" "html.map" "html.mark" "html.menu" "html.meter"
     "html.nav" "html.noscript" "html.object" "html.ol" "html.optgroup" "html.option" "html.output"
     "html.p" "html.picture" "html.pre" "html.progress" "html.q" "html.rp" "html.rt" "html.ruby" "html.s"
     "html.samp" "html.script" "html.search" "html.section" "html.select" "html.slot" "html.small"
     "html.span" "html.strong" "html.style" "html.sub" "html.summary" "html.sup" "html.table"
     "html.tbody" "html.td" "html.template" "html.textarea" "html.tfoot" "html.th" "html.thead"
     "html.time" "html.title" "html.tr" "html.u" "html.ul" "html.var" "html.video"]
    ["html.area" "html.base" "html.br" "html.col" "html.embed" "html.hr" "html.img" "html.input" "html.link"
     "html.meta" "html.source" "html.track" "html.wbr"]
);

pub fn element(spec: &'static ElementSpec, scope: Map) -> Val {
    Val::Func(Rc::new(Func { name: Some(spec.name.into()), scope: Rc::new(scope), kind: Kind::Element(spec) }))
}
