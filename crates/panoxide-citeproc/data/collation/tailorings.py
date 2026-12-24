#!/usr/bin/env python3
"""Collects the collation rules of CLDR into tailorings.txt.

Usage: tailorings.py DIR
DIR holds LANG.xml files from https://github.com/unicode-org/cldr, release 38,
common/collation/ (cu, nso, tn and vo: seed/collation/).
Each output line is a language tag, a tab and the rules.
"""
import re
import sys
import xml.etree.ElementTree as ET

LANGS = """af as az be bn ca cs cu cy da dsb ee eo es et fa fil fo gu ha haw he hi hr hu hy
ig is kk kl kn kok lkt ln lt lv mk ml mr mt nb nn nso om or pa pl ro sa se si sk sl sq sr sv ta te th tn to
tr uk ur vi vo wae wo yo""".split()
VARIANTS = [
    ("de-AT-u-co-phonebk", "de_AT", "phonebook"),
    ("de-u-co-phonebk", "de", "phonebook"),
    ("es-u-co-trad", "es", "traditional"),
    ("fi", "fi", "traditional"),
    ("fi-u-co-phonebk", "fi", "standard"),
    ("si-u-co-dict", "si", "dictionary"),
    ("sv-u-co-reformed", "sv", "reformed"),
    ("zh", "zh", "private-pinyin"),
]


def rules(lang, kind):
    root = ET.parse(f"{sys.argv[1]}/{lang}.xml").getroot()
    found = {c.get("type"): "".join(c.itertext()) for c in root.iter("collation")}
    if kind not in found and kind == "standard":
        kind = root.findtext("collations/defaultCollation", "standard")
    text = re.sub(r"(?m)#.*$", "", found.get(kind, ""))
    text = re.sub(r"\[(reorder|normalization|caseLevel|caseFirst|backwards|alternate)[^\]]*\]", "", text)
    text = re.sub(r"\[import ([a-z]+)(-u-co-[a-z-]+)?\]", lambda m: rules(m[1], "standard"), text)
    return " ".join(text.replace("\u200e", "").split())


# The Haskell package that pandoc uses was generated from an older version.
OLDER = {
    "da": [("<<ä<<<Ä", "<<ä<<<Ä<<ę<<<Ę"), ("<<ő<<<Ő<å", "<<ő<<<Ő<<œ<<<Œ<å"), (" &oe<<œ<<<Œ", ""), ("&th<<<þ &TH<<<Þ", "&[before 3]th<<<þ<<<Þ")],
    "de-AT-u-co-phonebk": [(" &ss<ß<<<ẞ", "")],
    "de-u-co-phonebk": [(f"&{v}E<<{u.lower()}<<<{u}", f"&{v}<<{u.lower()}/E<<<{u}/E") for v, u in ("AÄ", "OÖ", "UÜ")],
    "fi": [(" &T<<þ/h<<<Þ/h", ""), ("<<ű<<<Ű", ""), ("<<ő<<<Ő<<õ<<<Õ<<œ<<<Œ", "")],
    "hu": [(f"<<<{x}", f"={x}") for x in re.findall(r"(?<=<)[^\s<]+/", rules("hu", "standard"))],
    "lv": [(" &I<<y<<<Y", "")],
    "th": [("&\u0e45\u0e4d<<<\u0e4d\u0e45", "&\u0e4d\u0e45<<<\u0e45\u0e4d")],
    "zh": [(" &[before 2]i<<", "<<ê<<<Ê &[before 2]i<<")],
}

with open("tailorings.txt", "w", encoding="utf-8") as out:
    table = [(l, l, "standard") for l in LANGS] + VARIANTS
    # From CLDR 1.9.1.
    out.write("ar\t&\u062a<<\u0629<<<\ufe94<<<\ufe93 &\u064a<<\u0649")
    out.write("<<<\ufbe8<<<\ufbe9<<<\ufef0<<<\ufeef<<<\ufc90<<<\ufc5d\n")
    for tag, lang, kind in sorted(table):
        r = rules(lang, kind)
        for old, new in OLDER.get(tag, []):
            r = r.replace(old, new)
        if r:
            out.write(f"{tag}\t{r}\n")
        else:
            print("no rules for", tag, file=sys.stderr)
