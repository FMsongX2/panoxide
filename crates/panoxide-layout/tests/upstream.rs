//! Test cases from doclayout 0.6.1 (`test/test.hs`).
//! Copyright (C) 2010-2019 John MacFarlane. License: BSD-3-Clause.

use panoxide_layout::*;

fn t(s: &str) -> Doc {
    literal(s)
}

#[test]
fn rendering() {
    let table = |a: &str, b: &str, c: &str| {
        rblock(4, t(a)) + lblock(3, t(" | ")) + cblock(4, t(b)) + lblock(3, t(" | ")) + lblock(4, t(c))
    };
    let words = |ws: &[&str]| hsep(ws.iter().map(|w| t(w)));
    let cases: Vec<(&str, Option<usize>, Doc, &str)> = vec![
        ("nesting should not wrap", Some(10), nest(3, t("abcdefghi")), "   abcdefghi"),
        ("x $$ cr", None, t("x").above(cr()), "x\n"),
        ("wrapping", Some(10), words(&["hello", "there", "this", "is", "a", "test"]), "hello\nthere this\nis a test"),
        (
            "simple box wrapping",
            Some(50),
            lblock(3, t("aa")) + lblock(3, t("bb")) + lblock(3, words(&["aa", "bbbb"])),
            "aa bb aa\n      bbb\n      b",
        ),
        (
            "prefixed with multi paragraphs",
            Some(80),
            prefixed("> ", words(&["foo", "bar"]) + cr() + "baz" + blankline() + words(&["bim", "bam"])),
            "> foo bar\n> baz\n>\n> bim bam",
        ),
        ("nest", None, nest(4, t("aa\n\nbb\ncc")), "    aa\n\n    bb\n    cc"),
        (
            "hang",
            None,
            hang(4, t("  - "), t("aa\n\nbb\ncc").chomp() + cr()) + hang(4, t("  - "), t("dd\n").chomp() + cr()),
            "  - aa\n\n    bb\n    cc\n  - dd\n",
        ),
        ("align with box", None, t("aa") + lblock(2, t("bb").above(t("cc"))) + "dd", "aabb\n  ccdd"),
        ("centered box", None, t("aa") + cblock(4, t("bb").above(t("cc"))), "aa bb\n   cc"),
        ("blanks at beginning", None, blanklines(2) + "aa", "\naa"),
        ("blanks at end with multiple", None, t("aa") + cr() + blanklines(2) + blanklines(0), "aa\n"),
        (
            "blanks at end with nesting",
            None,
            nest(2, nest(3, t("aa") + blankline()) + cr() + blanklines(2)) + blanklines(2),
            "     aa\n",
        ),
        ("blanks around cr", None, t("aa") + blankline() + cr() + blankline() + "bb", "aa\n\nbb"),
        (
            "strange wrap case",
            Some(8),
            vcat([hang(2, t("- "), (t("aaaaa") + space() + "bbb").chomp()), hang(2, t("- "), t("aoeu"))]),
            "- aaaaa\n  bbb\n- aoeu",
        ),
        ("chomp 1", None, (t("aa") + space() + blankline()).chomp() + "bb", "aabb"),
        ("chomp with nesting", None, nest(3, t("aa") + blankline()).chomp(), "   aa"),
        (
            "chomp with box at end",
            None,
            t("aa") + cr() + (lblock(2, t("aa") + blankline()) + blankline()).chomp(),
            "aa\naa",
        ),
        (
            "table",
            None,
            table("aa", "bb", "cc").above(table("----", "----", "----")).above(table("dd", "ee", "ff")),
            "  aa |  bb  | cc\n---- | ---- | ----\n  dd |  ee  | ff",
        ),
        ("components", Some(10), t("aa") + space() + "bbbbb" + "ccccc", "aa\nbbbbbccccc"),
        (
            "nested wrapped text",
            Some(10),
            nest(5, words(&["hi", "there", "my", "friend"])) + cr(),
            "     hi\n     there\n     my\n     friend\n",
        ),
        ("aligned wrapped text", None, cblock(7, words(&["hi", "there"])), "  hi\n there"),
        (
            "afterBreak",
            Some(2),
            t("hi") + space() + after_break("!") + after_break("?") + "x" + after_break("?"),
            "hi\n!x",
        ),
        (
            "breaks and nest",
            Some(5),
            t("[") + nest(1, t("aaaaaaaaa").above(t("bbbbbbb"))) + "]",
            "[aaaaaaaaa\n bbbbbbb]",
        ),
        ("vcat adds no final newline", None, vcat([t("aa"), t("bb")]) + "cc", "aa\nbbcc"),
        ("nestle", None, blanklines(2).above(t("aa")).above(blanklines(2) + cr()).nestle(), "aa\n"),
        ("prefix with box", None, prefixed("> ", cblock(4, t("aa").above(t("bb")))), ">  aa\n>  bb"),
        (
            "beforeNonBlank",
            None,
            (before_non_blank(t("!!")) + " ab").above(before_non_blank(t("!!")) + "a b"),
            " ab\n!!a b",
        ),
        (
            "vfill",
            None,
            vfill("|") + cblock(5, vcat([t("a"), t("bbb"), t("ccccc")])) + lblock(3, t("dd")) + vfill("+"),
            "|  a  dd +\n| bbb    +\n|ccccc   +",
        ),
        (
            "vfill 2",
            None,
            vfill("| ")
                + cblock(5, t("a").above(t("bbb")))
                + vfill(" | ")
                + lblock(2, vcat([t("dd"), t("ee"), t("ff")]))
                + vfill(" |"),
            "|   a   | dd |\n|  bbb  | ee |\n|       | ff |",
        ),
        ("newline after cr", None, t("a") + cr() + "\nb" + cr() + "c", "a\n\nb\nc"),
        ("nowrap in style", Some(4), nowrap(bold(t("aa") + space() + "bb")), "aa bb"),
        ("nowrap around prefixed", Some(4), nowrap(prefixed("> ", t("aa") + space() + "bb")), "> aa bb"),
        (
            "breaking within styled text",
            Some(5),
            t("hi").beside(fg(Color::Blue, words(&["mom", "and", "dad"]))),
            "hi\nmom\nand\ndad",
        ),
    ];
    for (name, width, doc, expected) in cases {
        assert_eq!(doc.render(width), expected, "{name}");
    }
}

#[test]
fn widths() {
    for (s, n) in [
        ("This is going to be too long anyway", 35),
        ("Circle\u{25EF}Circle", 13),
        ("*a", 2),
        ("*\u{FE0F}\u{20E3}a", 3),
        ("\u{231A}", 2),
        ("\u{A9}\u{FE0F}", 2),
        ("\u{A9}", 1),
        ("\u{1F170}\u{FE0F}\u{1F1E6}\u{1F1E8}", 4),
        ("\u{1F590}\u{1F3FF}", 2),
        ("1\u{1F3FF}", 3),
        ("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", 2),
    ] {
        assert_eq!(real_length(s), n, "{s:?}");
    }
}
