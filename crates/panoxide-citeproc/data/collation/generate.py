#!/usr/bin/env python3
"""Packs the Default Unicode Collation Element Table into ducet.bin.

Usage: generate.py allkeys.txt
Input: https://www.unicode.org/Public/UCA/13.0.0/allkeys.txt
Layout: three big-endian u32 counts (single code points, contractions, elements), then
the tables described in src/collate.rs.
"""
import re
import sys

singles, contractions, elements, offsets = [], [], [], {}
for line in open(sys.argv[1], encoding="utf-8"):
    m = re.match(r"([0-9A-F ]+?)\s*;\s*((?:\[[.*][0-9A-F.]+\])+)", line)
    if not m:
        continue
    cps = [int(c, 16) for c in m[1].split()]
    ces = tuple(
        (int(p, 16), int(s, 16), int(t, 16) | (0x80 if v == "*" else 0))
        for v, p, s, t in re.findall(r"\[([.*])([0-9A-F]+)\.([0-9A-F]+)\.([0-9A-F]+)\]", m[2])
    )
    if ces not in offsets:
        offsets[ces] = len(elements)
        elements.extend(ces)
    ref = offsets[ces].to_bytes(2, "big") + bytes([len(ces)])
    key = b"".join(c.to_bytes(3, "big") for c in cps)
    if len(cps) == 1:
        singles.append(key + ref)
    else:
        assert len(cps) <= 3
        contractions.append(key.ljust(9, b"\0") + ref)

with open("ducet.bin", "wb") as f:
    for table in (singles, contractions, elements):
        f.write(len(table).to_bytes(4, "big"))
    f.write(b"".join(sorted(singles)) + b"".join(sorted(contractions)))
    for p, s, t in elements:
        f.write(p.to_bytes(2, "big") + s.to_bytes(2, "big") + bytes([t]))
