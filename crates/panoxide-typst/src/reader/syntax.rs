//! Syntax tree of typst markup, math and code.
//!
//! Ported from typst-hs 0.12 (module `Typst.Syntax`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use std::rc::Rc;

pub type Ident = Rc<str>;
pub type Ms = Rc<[Markup]>;

/// Where a piece of code is written.
#[derive(Debug, Clone, PartialEq)]
pub struct Pos {
    pub file: Rc<str>,
    pub line: u32,
    pub column: u32,
}

impl std::fmt::Display for Pos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.file.is_empty() {
            write!(f, "{:?} ", self.file)?;
        }
        write!(f, "(line {}, column {})", self.line, self.column)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Markup {
    Space,
    SoftBreak,
    HardBreak,
    ParBreak,
    Text(Rc<str>),
    Nbsp,
    Shy,
    EmDash,
    EnDash,
    Ellipsis,
    Quote(char),
    Ref(Rc<str>, Rc<Expr>),
    /// `true` for displayed equations.
    Equation(bool, Ms),
    Strong(Ms),
    Emph(Ms),
    RawInline(Rc<str>),
    RawBlock(Rc<str>, Rc<str>),
    Heading(i64, Ms),
    Url(Rc<str>),
    BulletListItem(Ms),
    EnumListItem(Option<i64>, Ms),
    DescListItem(Ms, Ms),
    Code(Pos, Rc<Expr>),
    Comment,
    MAlignPoint,
    MFrac(Rc<Markup>, Rc<Markup>),
    /// Bottom, top, base.
    MAttach(Option<Rc<Markup>>, Option<Rc<Markup>>, Rc<Markup>),
    /// Opening and closing delimiter, contents.
    MGroup(Option<char>, Option<char>, Ms),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    KeyVal(Ident, Expr),
    Normal(Expr),
    Array(Vec<Vec<Markup>>),
    Spread(Expr),
    Block(Ms),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Default(Ident, Expr),
    Normal(Ident),
    Destructuring(Vec<BindPart>),
    Sink(Option<Ident>),
    Skip,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bind {
    Basic(Option<Ident>),
    Destructuring(Vec<BindPart>),
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum BindPart {
    Simple(Bind),
    WithKey(Ident, Bind),
    Sink(Option<Ident>),
    ExprSink(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Pt,
    Mm,
    Cm,
    In,
    Deg,
    Rad,
    Em,
    Fr,
    Percent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    String(Rc<str>),
    Boolean(bool),
    Float(f64),
    Int(i128),
    Numeric(f64, Unit),
    None,
    Auto,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Spreadable<T> {
    Spr(Expr),
    Reg(T),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Times,
    Divided,
    Plus,
    Minus,
    Equals,
    NotEquals,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    In,
    NotIn,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::enum_variant_names)]
pub enum Expr {
    Literal(Literal),
    Negated(Rc<Expr>),
    Binary(BinOp, Rc<Expr>, Rc<Expr>),
    Not(Rc<Expr>),
    Assign(Rc<Expr>, Rc<Expr>),
    Ident(Ident),
    FuncCall(Rc<Expr>, Rc<[Arg]>),
    FuncExpr(Rc<[Param]>, Rc<Expr>),
    Context(Rc<Expr>),
    FieldAccess(Ident, Rc<Expr>),
    Array(Rc<[Spreadable<Expr>]>),
    Dict(Rc<[Spreadable<(Expr, Expr)>]>),
    Binding(Rc<Bind>),
    Let(Rc<Bind>, Rc<Expr>),
    LetFunc(Ident, Rc<[Param]>, Rc<Expr>),
    Set(Rc<Expr>, Rc<[Arg]>),
    Show(Option<Rc<Expr>>, Rc<Expr>),
    If(Rc<[(Expr, Expr)]>),
    While(Rc<Expr>, Rc<Expr>),
    For(Rc<Bind>, Rc<Expr>, Rc<Expr>),
    Content(Ms),
    CodeBlock(Rc<[Expr]>),
    Import(Rc<Expr>, Rc<Imports>),
    Include(Rc<Expr>),
    Return(Option<Rc<Expr>>),
    Label(Rc<str>),
    Break,
    Continue,
    Underscore,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Imports {
    All,
    Some(Vec<(Ident, Option<Ident>)>),
    None(Option<Ident>),
}
