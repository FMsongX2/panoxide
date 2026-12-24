//! Commands that stand for a fixed text, accents and localized words. The
//! tables were collected by observing the output of the reference binary.

use panoxide_core::translations::Term;
use unicode_normalization::UnicodeNormalization;

/// Command names without the backslash and their text, sorted by name.
#[rustfmt::skip]
const SYMBOLS: &[(&str, &str)] = &[
    ("#", "#"),
    ("$", "$"),
    ("%", "%"),
    ("&", "&"),
    (",", "\u{2006}"),
    ("-", "\u{AD}"),
    ("AA", "Å"),
    ("AE", "Æ"),
    ("L", "Ł"),
    ("LaTeX", "LaTeX"),
    ("NoValue", "-NoValue-"),
    ("O", "Ø"),
    ("OE", "Œ"),
    ("P", "¶"),
    ("S", "§"),
    ("TeX", "TeX"),
    ("_", "_"),
    ("aa", "å"),
    ("adddot", "."),
    ("ae", "æ"),
    ("backslash", "\\"),
    ("bar", "|"),
    ("bshyp", "\\\u{AD}"),
    ("colonhyp", ":\u{AD}"),
    ("copyright", "©"),
    ("dothyp", ".\u{AD}"),
    ("dots", "…"),
    ("euro", "€"),
    ("faCheck", "✓"),
    ("faClose", "✗"),
    ("flq", "‹"),
    ("flqq", "«"),
    ("frq", "›"),
    ("frqq", "»"),
    ("fshyp", "/\u{AD}"),
    ("glq", "‚"),
    ("glqq", "„"),
    ("grq", "‘"),
    ("grqq", "“"),
    ("guillemetleft", "«"),
    ("guillemetright", "»"),
    ("guillemotleft", "«"),
    ("guillemotright", "»"),
    ("guilsinglleft", "‹"),
    ("guilsinglright", "›"),
    ("hyp", "-"),
    ("hyphen", "-"),
    ("i", "ı"),
    ("j", "ȷ"),
    ("l", "ł"),
    ("ldots", "…"),
    ("lq", "‘"),
    ("mdots", "…"),
    ("o", "ø"),
    ("oe", "œ"),
    ("pounds", "£"),
    ("qed", "\u{A0}◻"),
    ("quotedblbase", "„"),
    ("quotesinglbase", ","),
    ("rq", "’"),
    ("sep", ","),
    ("sim", "~"),
    ("slash", "/"),
    ("ss", "ß"),
    ("textasciicircum", "^"),
    ("textasciitilde", "~"),
    ("textbackslash", "\\"),
    ("textbaht", "฿"),
    ("textbigcircle", "○"),
    ("textblank", "␢"),
    ("textbrokenbar", "¦"),
    ("textbullet", "•"),
    ("textcentoldstyle", "¢"),
    ("textcopyright", "©"),
    ("textdagger", "†"),
    ("textdegree", "°"),
    ("textdollar", "$"),
    ("textdong", "₫"),
    ("textgreater", ">"),
    ("textless", "<"),
    ("textlira", "₤"),
    ("textmu", "μ"),
    ("textmusicalnote", "♪"),
    ("textonehalf", "½"),
    ("textonequarter", "¼"),
    ("textparagraph", "¶"),
    ("textpertenthousand", "‱"),
    ("textpeso", "₱"),
    ("textquotedbl", "\""),
    ("textquotedblleft", "“"),
    ("textquotedblright", "”"),
    ("textquoteleft", "‘"),
    ("textquoteright", "’"),
    ("textquotesingle", "'"),
    ("textregistered", "®"),
    ("textsection", "§"),
    ("textsterling", "£"),
    ("textthreequarters", "¾"),
    ("textthreesuperior", "³"),
    ("texttwosuperior", "²"),
    ("textyen", "¥"),
    ("vdots", "⋮"),
    ("{", "{"),
    ("}", "}"),
];

/// Font size switches and glue, kept only as raw TeX.
pub(crate) const SIZE_COMMANDS: &[&str] = &[
    "tiny",
    "scriptsize",
    "footnotesize",
    "small",
    "normalsize",
    "large",
    "Large",
    "LARGE",
    "huge",
    "Huge",
    "hfil",
    "hfill",
    "hfilneg",
    "vfil",
    "vfill",
    "vfilneg",
];

/// Commands without arguments and effect.
pub(crate) const IGNORED: &[&str] = &["/", "@", "BooleanTrue", "BooleanFalse", "addabbrvspace"];

pub(crate) fn symbol(name: &str) -> Option<&'static str> {
    SYMBOLS.binary_search_by_key(&name, |s| s.0).ok().map(|i| SYMBOLS[i].1)
}

/// The localized word printed by commands such as `\figurename`.
pub(crate) fn term(name: &str) -> Option<Term> {
    if !name.ends_with("name") {
        return None;
    }
    Some(match name {
        "abstractname" => Term::Abstract,
        "bibname" => Term::Bibliography,
        "ccname" => Term::Cc,
        "chaptername" => Term::Chapter,
        "contentsname" => Term::Contents,
        "enclname" => Term::Encl,
        "figurename" => Term::Figure,
        "glossaryname" => Term::Glossary,
        "headtoname" => Term::To,
        "indexname" => Term::Index,
        "listfigurename" => Term::ListOfFigures,
        "listtablename" => Term::ListOfTables,
        "lstlistingname" => Term::Listing,
        "pagename" => Term::Page,
        "partname" => Term::Part,
        "prefacename" => Term::Preface,
        "proofname" => Term::Proof,
        "refname" => Term::References,
        "seealsoname" => Term::SeeAlso,
        "seename" => Term::See,
        "tablename" => Term::Table,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Accent {
    mark: char,
    /// What the command prints without a letter.
    pub alone: &'static str,
}

pub(crate) fn accent(name: &str) -> Option<Accent> {
    let mark = match name {
        "'" => '\u{0301}',
        "`" => '\u{0300}',
        "^" => '\u{0302}',
        "\"" => '\u{0308}',
        "~" => '\u{0303}',
        "=" => '\u{0304}',
        "." => '\u{0307}',
        "|" => '\u{030D}',
        "c" => '\u{0327}',
        "f" => '\u{0311}',
        "t" => '\u{0361}',
        "d" => '\u{0323}',
        "b" => '\u{0331}',
        "v" => '\u{030C}',
        "H" => '\u{030B}',
        "r" => '\u{030A}',
        "u" => '\u{0306}',
        "k" => '\u{0328}',
        "h" => '\u{0309}',
        "G" => '\u{030F}',
        "U" => '\u{030E}',
        "newtie" => '\u{0311}',
        "textcircled" => '\u{20DD}',
        "textogonekcentered" => '\u{0328}',
        _ => return None,
    };
    let alone = match name {
        "'" => "'",
        "`" => "`",
        "^" => "^",
        "~" => "~",
        _ => combining(mark),
    };
    Some(Accent { mark, alone })
}

fn combining(c: char) -> &'static str {
    const MARKS: &str = "\u{0308}\u{0304}\u{0307}\u{030D}\u{0327}\u{0311}\u{0361}\u{0323}\u{0331}\u{030C}\
        \u{030B}\u{030A}\u{0306}\u{0328}\u{0309}\u{030F}\u{030E}\u{20DD}";
    let i = MARKS.find(c).unwrap_or(0);
    &MARKS[i..i + c.len_utf8()]
}

/// Puts the accent on the first character.
pub(crate) fn compose(s: &str, accent: &Accent) -> String {
    let mut it = s.chars();
    let Some(first) = it.next() else { return accent.alone.to_string() };
    let mut out: String = [first, accent.mark].into_iter().nfc().collect();
    out.push_str(it.as_str());
    out
}

/// Roman numeral, in capitals.
pub(crate) fn roman(mut n: u32) -> Option<String> {
    if n == 0 || n >= 4000 {
        return None;
    }
    const DIGITS: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for (v, d) in DIGITS {
        while n >= *v {
            s.push_str(d);
            n -= v;
        }
    }
    Some(s)
}
