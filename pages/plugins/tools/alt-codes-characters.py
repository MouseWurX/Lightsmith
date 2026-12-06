#!/usr/bin/env python3
"""Writes the Alt Codes plugin's page file (catalog/alt-codes/pages/alt-codes.json): the characters the picker lists,
with their Unicode names, from Python's own Unicode database. Run from pages/plugins:

    python3 tools/alt-codes-characters.py

Then run lightsmith-make-catalog. The picker is a lookup list (names are facts, kept as data). Any code can still be
typed by number; this list is only what search shows. Blocks whose characters draw as colour pictures (emoji) are left
out, since the app uses none.
"""
import json, os, unicodedata

BLOCKS = [
    ("Latin-1 punctuation and symbols", 0x00A1, 0x00BF),
    ("Latin letters", 0x00C0, 0x017F),
    ("Greek", 0x0391, 0x03C9),
    ("Punctuation", 0x2010, 0x205E),
    ("Superscripts and subscripts", 0x2070, 0x209C),
    ("Currency", 0x20A0, 0x20C0),
    ("Letterlike symbols", 0x2100, 0x214F),
    ("Number forms", 0x2150, 0x218B),
    ("Arrows", 0x2190, 0x21FF),
    ("Mathematical operators", 0x2200, 0x22FF),
    ("Technical", 0x2300, 0x2318),
    ("Box drawing", 0x2500, 0x257F),
    ("Block elements", 0x2580, 0x259F),
    ("Geometric shapes", 0x25A0, 0x25FC),
]
# Arrows and shapes that draw as emoji on most systems.
EMOJI = {0x2194, 0x2195, 0x2196, 0x2197, 0x2198, 0x2199, 0x21A9, 0x21AA, 0x25AA, 0x25AB, 0x25B6, 0x25C0, 0x25FB, 0x25FC, 0x2122, 0x2139, 0x00A9, 0x00AE}
# The first row of the picker: what people reach for most.
COMMON = [0x2014, 0x2013, 0x2026, 0x00B0, 0x00B1, 0x00D7, 0x00F7, 0x2248, 0x2260, 0x2264, 0x2265, 0x221E, 0x221A, 0x00B5,
          0x00B2, 0x00B3, 0x00BD, 0x00BC, 0x00BE, 0x2190, 0x2192, 0x2191, 0x2193, 0x2022, 0x00B7, 0x201C, 0x201D, 0x2018,
          0x2019, 0x00AB, 0x00BB, 0x20AC, 0x00A3, 0x00A5, 0x00A2, 0x00A7, 0x00B6, 0x2020, 0x2021, 0x00BF, 0x00A1, 0x00A0]


def name(c):
    n = unicodedata.name(chr(c), "")
    return n[:1] + n[1:].lower() if n else ""


chars = []
for group, lo, hi in BLOCKS:
    for c in range(lo, hi + 1):
        if c in EMOJI or unicodedata.category(chr(c)) in ("Cn", "Co", "Cs", "Cc"):
            continue
        n = name(c)
        if n:
            chars.append([f"{c:04X}", n, group])

page = {
    "id": "alt-codes",
    "title": "Alt Codes",
    "icon": "pen",
    "view": "alt-codes",
    "data": {"common": [f"{c:04X}" for c in COMMON], "characters": chars,
             "source": f"Unicode {unicodedata.unidata_version} character names"},
}
out = os.path.join(os.path.dirname(__file__), "..", "catalog", "alt-codes", "pages", "alt-codes.json")
with open(out, "w", encoding="utf-8", newline="\n") as f:
    json.dump(page, f, ensure_ascii=False, separators=(",", ":"))
    f.write("\n")
print(f"{len(chars)} characters, {os.path.getsize(out)} bytes")
