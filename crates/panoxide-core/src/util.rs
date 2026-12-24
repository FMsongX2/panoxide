//! Helpers shared by readers and writers.

use crate::builder::{append_inlines, push_inline};
use crate::chars::{is_connector, is_identifier_char, is_space, push_lowercase};
use crate::emoji::replace_with_aliases;
use crate::ext::{self, Extensions};
use panoxide_ast::*;

/// Plain text of inlines, like pandoc's `stringify`.
pub fn stringify(inl: &[Inline]) -> String {
    let mut s = String::new();
    stringify_into(inl, &mut s);
    s
}

fn stringify_into(inl: &[Inline], s: &mut String) {
    for i in inl {
        match i {
            Inline::Str(t) | Inline::Code(_, t) | Inline::Math(_, t) => s.push_str(t),
            Inline::Space | Inline::SoftBreak => s.push(' '),
            Inline::LineBreak => s.push(' '),
            Inline::Quoted(QuoteType::SingleQuote, v) => {
                s.push('\u{2018}');
                stringify_into(v, s);
                s.push('\u{2019}');
            }
            Inline::Quoted(QuoteType::DoubleQuote, v) => {
                s.push('\u{201C}');
                stringify_into(v, s);
                s.push('\u{201D}');
            }
            Inline::Emph(v)
            | Inline::Underline(v)
            | Inline::Strong(v)
            | Inline::Strikeout(v)
            | Inline::Superscript(v)
            | Inline::Subscript(v)
            | Inline::SmallCaps(v)
            | Inline::Cite(_, v)
            | Inline::Link(_, v, _)
            | Inline::Image(_, v, _)
            | Inline::Span(_, v) => stringify_into(v, s),
            Inline::RawInline(f, t) if f == "html" && t.starts_with("<br") => s.push(' '),
            Inline::RawInline(..) | Inline::Note(_) => {}
        }
    }
}

/// Plain text of blocks, separating blocks with newlines.
pub fn stringify_blocks(bs: &[Block]) -> String {
    let mut parts = Vec::new();
    for b in bs {
        match b {
            Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => parts.push(stringify(i)),
            Block::CodeBlock(_, t) => parts.push(t.clone()),
            Block::LineBlock(ls) => parts.push(ls.iter().map(|l| stringify(l)).collect::<Vec<_>>().join("\n")),
            Block::BlockQuote(x) | Block::Div(_, x) | Block::Figure(_, _, x) => parts.push(stringify_blocks(x)),
            Block::OrderedList(_, items) | Block::BulletList(items) => {
                parts.extend(items.iter().map(|it| stringify_blocks(it)))
            }
            Block::DefinitionList(items) => {
                for (t, ds) in items {
                    parts.push(stringify(t));
                    parts.extend(ds.iter().map(|d| stringify_blocks(d)));
                }
            }
            _ => {}
        }
    }
    parts.join("\n")
}

/// Flattens blocks to inlines, putting `sep` between them; blocks inside other
/// blocks are separated by line breaks. Used where a format allows only
/// inlines, such as captions.
pub fn blocks_to_inlines(blocks: &[Block], sep: &[Inline]) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            append_inlines(&mut out, sep.to_vec());
        }
        block_to_inlines(b, &mut out);
    }
    out
}

fn block_to_inlines(b: &Block, out: &mut Vec<Inline>) {
    let nested = |bs: &[Block], out: &mut Vec<Inline>| append_inlines(out, blocks_to_inlines(bs, &[Inline::LineBreak]));
    match b {
        Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => append_inlines(out, i.clone()),
        Block::LineBlock(lines) => {
            append_inlines(out, lines.join(&Inline::LineBreak));
        }
        Block::CodeBlock(attr, s) => push_inline(out, Inline::Code(attr.clone(), s.clone())),
        Block::RawBlock(f, s) => push_inline(out, Inline::RawInline(f.clone(), s.clone())),
        Block::BlockQuote(bs) | Block::Div(_, bs) | Block::Figure(_, _, bs) => nested(bs, out),
        Block::OrderedList(_, items) | Block::BulletList(items) => items.iter().for_each(|it| nested(it, out)),
        Block::DefinitionList(items) => {
            for (term, defs) in items {
                append_inlines(out, term.clone());
                push_inline(out, Inline::Str(":".into()));
                push_inline(out, Inline::Space);
                defs.iter().for_each(|d| nested(d, out));
            }
        }
        Block::HorizontalRule => {}
        Block::Table(_, _, _, head, bodies, foot) => {
            let rows = head.1.iter().chain(bodies.iter().flat_map(|b| b.2.iter().chain(&b.3))).chain(&foot.1);
            for (i, Row(_, cells)) in rows.enumerate() {
                if i > 0 {
                    push_inline(out, Inline::LineBreak);
                }
                cells.iter().for_each(|c| nested(&c.4, out));
            }
        }
    }
}

/// Plain text of a metadata value.
pub fn stringify_meta(m: &MetaValue) -> String {
    match m {
        MetaValue::MetaString(s) => s.clone(),
        MetaValue::MetaBool(b) => if *b { "true" } else { "false" }.into(),
        MetaValue::MetaInlines(i) => stringify(i),
        MetaValue::MetaBlocks(b) => stringify_blocks(b),
        MetaValue::MetaList(l) => l.iter().map(stringify_meta).collect::<Vec<_>>().join(""),
        MetaValue::MetaMap(_) => String::new(),
    }
}

/// Code point ranges that `char::is_alphanumeric` accepts through the
/// Other_Alphabetic property although their category is a mark or symbol.
const OTHER_ALPHABETIC: &[(u32, u32)] = &[
    (0x345, 0x36F),
    (0x5B0, 0x5C7),
    (0x610, 0x61A),
    (0x64B, 0x65F),
    (0x670, 0x670),
    (0x6D6, 0x6E4),
    (0x6E7, 0x6ED),
    (0x711, 0x711),
    (0x730, 0x73F),
    (0x7A6, 0x7B0),
    (0x816, 0x817),
    (0x81B, 0x823),
    (0x825, 0x827),
    (0x829, 0x82C),
    (0x897, 0x897),
    (0x8D4, 0x903),
    (0x93A, 0x93B),
    (0x93E, 0x94F),
    (0x955, 0x957),
    (0x962, 0x963),
    (0x981, 0x983),
    (0x9BE, 0x9CC),
    (0x9D7, 0x9D7),
    (0x9E2, 0x9E3),
    (0xA01, 0xA03),
    (0xA3E, 0xA51),
    (0xA70, 0xA71),
    (0xA75, 0xA83),
    (0xABE, 0xACC),
    (0xAE2, 0xAE3),
    (0xAFA, 0xB03),
    (0xB3E, 0xB57),
    (0xB62, 0xB63),
    (0xB82, 0xB82),
    (0xBBE, 0xBCC),
    (0xBD7, 0xBD7),
    (0xC00, 0xC04),
    (0xC3E, 0xC56),
    (0xC62, 0xC63),
    (0xC81, 0xC83),
    (0xCBE, 0xCD6),
    (0xCE2, 0xCE3),
    (0xCF3, 0xD03),
    (0xD3E, 0xD4C),
    (0xD57, 0xD57),
    (0xD62, 0xD63),
    (0xD81, 0xD83),
    (0xDCF, 0xDDF),
    (0xDF2, 0xDF3),
    (0xE31, 0xE31),
    (0xE34, 0xE3A),
    (0xE4D, 0xE4D),
    (0xEB1, 0xEB1),
    (0xEB4, 0xEBC),
    (0xECD, 0xECD),
    (0xF71, 0xF83),
    (0xF8D, 0xFBC),
    (0x102B, 0x103E),
    (0x1056, 0x1059),
    (0x105E, 0x1060),
    (0x1062, 0x1064),
    (0x1067, 0x106D),
    (0x1071, 0x1074),
    (0x1082, 0x108D),
    (0x108F, 0x108F),
    (0x109A, 0x109D),
    (0x1712, 0x1713),
    (0x1732, 0x1733),
    (0x1752, 0x1753),
    (0x1772, 0x1773),
    (0x17B6, 0x17C8),
    (0x1885, 0x1886),
    (0x18A9, 0x18A9),
    (0x1920, 0x1938),
    (0x1A17, 0x1A1B),
    (0x1A55, 0x1A74),
    (0x1ABF, 0x1B04),
    (0x1B35, 0x1B43),
    (0x1B80, 0x1B82),
    (0x1BA1, 0x1BAD),
    (0x1BE7, 0x1BF1),
    (0x1C24, 0x1C36),
    (0x1DD3, 0x1DF4),
    (0x24B6, 0x24E9),
    (0x2DE0, 0x2DFF),
    (0xA674, 0xA67B),
    (0xA69E, 0xA69F),
    (0xA802, 0xA802),
    (0xA80B, 0xA80B),
    (0xA823, 0xA827),
    (0xA880, 0xA881),
    (0xA8B4, 0xA8C5),
    (0xA8FF, 0xA8FF),
    (0xA926, 0xA92A),
    (0xA947, 0xA952),
    (0xA980, 0xA983),
    (0xA9B4, 0xA9BF),
    (0xA9E5, 0xA9E5),
    (0xAA29, 0xAA36),
    (0xAA43, 0xAA43),
    (0xAA4C, 0xAA4D),
    (0xAA7B, 0xAA7D),
    (0xAAB0, 0xAAB0),
    (0xAAB2, 0xAAB4),
    (0xAAB7, 0xAAB8),
    (0xAABE, 0xAABE),
    (0xAAEB, 0xAAEF),
    (0xAAF5, 0xAAF5),
    (0xABE3, 0xABEA),
    (0xFB1E, 0xFB1E),
    (0x10376, 0x1037A),
    (0x10A01, 0x10A0F),
    (0x10D24, 0x10D27),
    (0x10D69, 0x10D69),
    (0x10EAB, 0x10EAC),
    (0x10EFA, 0x10EFC),
    (0x11000, 0x11002),
    (0x11038, 0x11045),
    (0x11073, 0x11074),
    (0x11080, 0x11082),
    (0x110B0, 0x110C2),
    (0x11100, 0x11102),
    (0x11127, 0x11132),
    (0x11145, 0x11146),
    (0x11180, 0x11182),
    (0x111B3, 0x111BF),
    (0x111CE, 0x111CF),
    (0x1122C, 0x1123E),
    (0x11241, 0x11241),
    (0x112DF, 0x112E8),
    (0x11300, 0x11303),
    (0x1133E, 0x1134C),
    (0x11357, 0x11357),
    (0x11362, 0x11363),
    (0x113B8, 0x113CD),
    (0x11435, 0x11445),
    (0x114B0, 0x114C1),
    (0x115AF, 0x115BE),
    (0x115DC, 0x115DD),
    (0x11630, 0x11640),
    (0x116AB, 0x116B5),
    (0x1171D, 0x1172A),
    (0x1182C, 0x11838),
    (0x11930, 0x1193C),
    (0x11940, 0x11940),
    (0x11942, 0x11942),
    (0x119D1, 0x119DF),
    (0x119E4, 0x119E4),
    (0x11A01, 0x11A0A),
    (0x11A35, 0x11A39),
    (0x11A3B, 0x11A3E),
    (0x11A51, 0x11A5B),
    (0x11A8A, 0x11A97),
    (0x11B60, 0x11B67),
    (0x11C2F, 0x11C3E),
    (0x11C92, 0x11CB6),
    (0x11D31, 0x11D43),
    (0x11D47, 0x11D47),
    (0x11D8A, 0x11D96),
    (0x11EF3, 0x11F01),
    (0x11F03, 0x11F03),
    (0x11F34, 0x11F40),
    (0x1611E, 0x1612E),
    (0x16F4F, 0x16F4F),
    (0x16F51, 0x16F92),
    (0x16FF0, 0x16FF1),
    (0x1BC9E, 0x1BC9E),
    (0x1E000, 0x1E02A),
    (0x1E08F, 0x1E08F),
    (0x1E6E3, 0x1E6E3),
    (0x1E6E6, 0x1E6E6),
    (0x1E6EE, 0x1E6EF),
    (0x1E6F5, 0x1E6F5),
    (0x1E947, 0x1E947),
    (0x1F130, 0x1F189),
];

/// Whether `c` is in a letter or number category (`L*` or `N*`), which is what
/// pandoc means by alphanumeric.
pub fn is_alnum(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    let u = c as u32;
    c.is_alphanumeric()
        && OTHER_ALPHABETIC
            .binary_search_by(|&(a, b)| match () {
                _ if b < u => std::cmp::Ordering::Less,
                _ if a > u => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            })
            .is_err()
}

/// Whether `c` is in a letter category (`L*`).
pub fn is_alpha(c: char) -> bool {
    let letter_number = matches!(
        c as u32,
        0x16EE..=0x16F0 | 0x2160..=0x2182 | 0x2185..=0x2188 | 0x3007 | 0x3021..=0x3029 | 0x3038..=0x303A | 0xA6E6..=0xA6EF | 0x10140..=0x10174 | 0x10341 | 0x1034A | 0x103D1..=0x103D5 | 0x12400..=0x1246E | 0x16FF4..=0x16FF6
    );
    c.is_alphabetic() && !letter_number && is_alnum(c)
}

/// Formats a number with a fixed count of decimals. Halves in the shortest
/// decimal form of the number are rounded to the even digit, so 0.175 with two
/// decimals is 0.18 although the binary number is below that.
pub fn fixed_decimals(n: f64, places: usize) -> String {
    let shortest = n.abs().to_string();
    let (whole, decimals) = shortest.split_once('.').unwrap_or((&shortest, ""));
    if decimals.len() != places + 1 || !decimals.ends_with('5') {
        return format!("{n:.places$}");
    }
    let kept = decimals[..places].bytes().next_back().or(whole.bytes().next_back()).unwrap_or(b'0');
    // Another digit moves the number away from the half.
    let digits = if kept % 2 == 1 { format!("{shortest}1") } else { shortest[..shortest.len() - 1].to_string() };
    let n = digits.parse().map_or(n, |m: f64| m.copysign(n));
    format!("{n:.places$}")
}

/// Identifier for a heading per the `auto_identifiers` rules in the pandoc manual:
/// remove formatting, links and footnotes; remove all characters except
/// alphanumerics, `_`, `-` and `.`; replace spaces and newlines with hyphens;
/// lowercase; remove everything up to the first letter; use `section` if empty.
/// With `ascii`, emoji are replaced by their names first.
pub fn auto_identifier(inl: &[Inline], ascii: bool) -> String {
    let mut id = String::new();
    // Runs of whitespace count as one space and are dropped at the end.
    let mut space = false;
    for c in identifier_text(inl, ascii).chars() {
        if is_alnum(c) || c == '_' || c == '-' || c == '.' {
            if std::mem::take(&mut space) {
                id.push('-');
            }
            id.push(c);
        } else if is_space(c) {
            space = true;
        }
    }
    let id = if ascii { to_ascii_identifier(&id) } else { id };
    match id.trim_start_matches(|c: char| !is_alpha(c)) {
        "" => "section".into(),
        id => id.into(),
    }
}

/// Identifier per GitHub's rules (`gfm_auto_identifiers`): replace emoji by
/// their names, lowercase, remove punctuation other than `-` and `_`, replace
/// each space with `-`; `section` if nothing is left.
pub fn gfm_identifier(inl: &[Inline], ascii: bool) -> String {
    let mut id = String::new();
    for c in identifier_text(inl, true).chars() {
        if c == '-' || is_identifier_char(c) || is_connector(c) {
            id.push(c);
        } else if is_space(c) {
            id.push('-');
        }
    }
    let id = if ascii { to_ascii_identifier(&id) } else { id };
    if id.is_empty() {
        "section".into()
    } else {
        id
    }
}

/// Identifier that most readers give to a heading without one: nothing unless
/// `auto_identifiers` is enabled, whatever the other identifier extensions say.
/// It still has to be made unique with [`UsedIdentifiers::unique`](crate::identifiers::UsedIdentifiers::unique).
pub fn heading_identifier(inl: &[Inline], exts: Extensions) -> Option<String> {
    let ascii = exts.has(ext::ASCII_IDENTIFIERS);
    exts.has(ext::AUTO_IDENTIFIERS).then(|| {
        if exts.has(ext::GFM_AUTO_IDENTIFIERS) {
            gfm_identifier(inl, ascii)
        } else {
            auto_identifier(inl, ascii)
        }
    })
}

/// Lowercase text of a heading without notes. With `emoji_names`, emoji in
/// text (but not in code or math) are replaced by their names.
fn identifier_text(inl: &[Inline], emoji_names: bool) -> String {
    struct Names;
    impl crate::walk::Visitor for Names {
        fn inline(&mut self, i: &mut Inline) {
            match i {
                Inline::Str(s) if !s.is_ascii() => *s = replace_with_aliases(s),
                Inline::Span(Attr(id, classes, kvs), _)
                    if id.is_empty()
                        && classes.as_slice() == ["emoji"]
                        && kvs.len() == 1
                        && kvs[0].0 == "data-emoji" =>
                {
                    *i = Inline::Str(std::mem::take(&mut kvs[0].1));
                }
                _ => {}
            }
        }
    }
    let text = if emoji_names {
        let mut inl = inl.to_vec();
        crate::walk::Visitor::inlines(&mut Names, &mut inl);
        stringify(&inl)
    } else {
        stringify(inl)
    };
    let mut lower = String::with_capacity(text.len());
    text.chars().for_each(|c| push_lowercase(c, &mut lower));
    lower
}

/// Drops diacritics (by canonical decomposition) and removes other non-ASCII characters.
pub fn to_ascii_identifier(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfd().map(|c| if c == 'ı' { 'i' } else { c }).filter(char::is_ascii).collect()
}

/// Escapes text for XML/HTML content.
pub fn escape_xml(s: &str, escape_quotes: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if escape_quotes => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Declarations of a `style` attribute with surrounding whitespace removed.
/// A property without a colon or value makes the whole attribute invalid;
/// anything after a second colon in a declaration is ignored.
pub fn css_declarations(style: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = style;
    while !rest.is_empty() && !rest.starts_with(':') {
        let Some((key, after)) = rest.split_once(':') else { return Vec::new() };
        let end = after.find([':', ';']).unwrap_or(after.len());
        if end == 0 {
            return Vec::new();
        }
        out.push((key.trim(), after[..end].trim()));
        match after[end..].strip_prefix(';') {
            Some(next) => rest = next.trim_start(),
            None => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_css() {
        assert_eq!(css_declarations(" a : b ;\nc:d; "), [("a", "b"), ("c", "d")]);
        assert_eq!(css_declarations("a:b;;c:d"), [("a", "b"), (";c", "d")]);
        assert_eq!(css_declarations("a:b:c;d:e"), [("a", "b")]);
        for invalid in ["a", "a:b;c", "a:b; ;", "a:;b:c"] {
            assert!(css_declarations(invalid).is_empty(), "{invalid}");
        }
    }

    fn s(t: &str) -> Vec<Inline> {
        let mut v = Vec::new();
        for (i, w) in t.split(' ').enumerate() {
            if i > 0 {
                v.push(Inline::Space);
            }
            v.push(Inline::Str(w.into()));
        }
        v
    }

    #[test]
    fn identifiers_follow_manual_examples() {
        assert_eq!(auto_identifier(&s("Heading identifiers in HTML"), false), "heading-identifiers-in-html");
        assert_eq!(auto_identifier(&s("Maître d'hôtel"), false), "maître-dhôtel");
        assert_eq!(auto_identifier(&s("Dogs?--in my house?"), false), "dogs--in-my-house");
        assert_eq!(auto_identifier(&s("3. Applications"), false), "applications");
        assert_eq!(auto_identifier(&s("33"), false), "section");
        assert_eq!(auto_identifier(&s("Maître d'hôtel"), true), "maitre-dhotel");
    }

    #[test]
    fn identifiers_name_emoji_except_plain_ones() {
        let all = |t: &str| {
            let t = s(t);
            [auto_identifier(&t, false), auto_identifier(&t, true), gfm_identifier(&t, false), gfm_identifier(&t, true)]
        };
        assert_eq!(all("😀 x"), ["x", "grinning-x", "grinning-x", "grinning-x"]);
        // Skin tones are dropped; flags and joined sequences have names of their own.
        assert_eq!(all("a 👍🏽 é."), ["a-é.", "a-1-e.", "a-1-é", "a-1-e"]);
        assert_eq!(
            all("🇰🇷 👨‍👩‍👧"),
            ["section", "kr-family_man_woman_girl", "kr-family_man_woman_girl", "kr-family_man_woman_girl"]
        );
        // A heart without the emoji presentation selector is no emoji.
        assert_eq!(all("❤ ❤️"), ["section", "heart", "-heart", "-heart"]);
        assert_eq!(all("a\u{301}‿b"), ["ab", "ab", "a\u{301}‿b", "ab"]);
        assert_eq!(all("!"), ["section"; 4]);
        let emoji = Attr("".into(), vec!["emoji".into()], vec![("data-emoji".into(), "thumbsup".into())]);
        let span = [Inline::Span(emoji, s("👍")), Inline::Code(Attr::empty(), "👍c".into())];
        assert_eq!(gfm_identifier(&span, false), "thumbsupc");
        assert_eq!(auto_identifier(&span, false), "c");
    }

    #[test]
    fn heading_identifiers_need_auto_identifiers() {
        let exts = Extensions::empty().with(ext::GFM_AUTO_IDENTIFIERS);
        assert_eq!(heading_identifier(&s("1.2"), exts), None);
        assert_eq!(heading_identifier(&s("1.2"), exts.with(ext::AUTO_IDENTIFIERS)).as_deref(), Some("12"));
    }

    #[test]
    fn decimal_halves_round_to_even() {
        assert_eq!(fixed_decimals(0.175, 2), "0.18");
        assert_eq!(fixed_decimals(0.125, 2), "0.12");
        assert_eq!(fixed_decimals(-2.5, 0), "-2");
        assert_eq!(fixed_decimals(0.1749, 2), "0.17");
        assert_eq!(fixed_decimals(3.0, 2), "3.00");
    }
}
