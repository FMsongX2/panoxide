//! Expression tree shared by all math readers and writers of this crate.

/// TeX atom class of a [`Exp::Sym`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// Ordinary symbol (∞, ∂, !, ...).
    Ord,
    /// Large operator (∑, ∫, ...).
    Op,
    /// Binary operator (+, ×, ...).
    Bin,
    /// Relation (=, ≤, →, ...).
    Rel,
    Open,
    Close,
    Punct,
    /// Accent or other mark attached with [`Exp::Limits`].
    Accent,
    /// Stretchy mark above its base (the bar of `\overline`, `\overbrace`).
    Over,
    /// Stretchy mark below its base.
    Under,
}

/// Font style. Unicode math alphabets are represented as style + plain letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    Normal,
    /// `\boldsymbol`, `\textbf`
    Bold,
    /// `\mathbf`
    BoldRoman,
    Italic,
    BoldItalic,
    Mono,
    Sans,
    SansBold,
    SansItalic,
    SansBoldItalic,
    DoubleStruck,
    Script,
    BoldScript,
    Fraktur,
    BoldFraktur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FracKind {
    /// `\frac`
    Normal,
    /// `\dfrac`
    Display,
    /// `\tfrac`
    Text,
    /// Without a fraction bar (inside `\binom`, `\atop`).
    NoBar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Strike {
    Forward,
    Back,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// One item of the body of an [`Exp::Fenced`].
#[derive(Debug, Clone, PartialEq)]
pub enum Fence {
    Exp(Exp),
    /// `\middle` delimiter.
    Middle(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Exp {
    /// Digits, possibly with a decimal point.
    Num(String),
    /// Variable: one letter or a longer identifier.
    Ident(String),
    /// Named operator such as `sin`, `lim` or `\operatorname{foo}`.
    Func(String),
    Sym(Class, String),
    /// Horizontal space in em; may be negative.
    Space(f64),
    Text(Style, String),
    Styled(Style, Vec<Exp>),
    Group(Vec<Exp>),
    /// `\left ... \right`; empty strings are missing delimiters.
    Fenced {
        open: String,
        close: String,
        body: Vec<Fence>,
    },
    Frac(FracKind, Box<Exp>, Box<Exp>),
    Sqrt(Box<Exp>),
    /// Index, radicand.
    Root(Box<Exp>, Box<Exp>),
    /// Subscript and/or superscript.
    Scripts {
        base: Box<Exp>,
        sub: Option<Box<Exp>>,
        sup: Option<Box<Exp>>,
    },
    /// Material below and/or above the base: limits, accents, braces, `\overset`.
    Limits {
        /// Limits that move to script position in inline math (`\sum`, `\lim`).
        movable: bool,
        base: Box<Exp>,
        under: Option<Box<Exp>>,
        over: Option<Box<Exp>>,
    },
    Phantom(Box<Exp>),
    Boxed(Box<Exp>),
    Cancel(Strike, Box<Exp>),
    /// `\big`, `\Big`, ...: size relative to the normal one (1.2, 1.8, 2.4, 3.0).
    Scaled(f64, Box<Exp>),
    /// Column alignments and rows of cells.
    Array(Vec<Align>, Vec<Vec<Vec<Exp>>>),
}

impl Exp {
    /// A single expression as is, several ones wrapped in a [`Exp::Group`].
    pub fn from_vec(mut v: Vec<Exp>) -> Exp {
        if v.len() == 1 {
            v.pop().unwrap()
        } else {
            Exp::Group(v)
        }
    }
}

/// Whether the columns are right and left aligned in turn, as in `aligned`.
pub(crate) fn alternates(aligns: &[Align]) -> bool {
    !aligns.is_empty() && aligns.chunks(2).all(|p| p == [Align::Right, Align::Left])
}
