#!/usr/bin/env python3
"""Writes TACCO's ship facts (catalog/star-citizen/knowledge/ships.jsonl) from the Star Citizen Wiki API.

Facts reach a model only through Lightsmith's lookup (brain/src/knowledge.rs), never through training. Each fact is
one JSON line written in our own words from the API's numbers, with the game patch it is true for and its source.

    python3 sc-knowledge.py --live OUT.jsonl            fetch api.star-citizen.wiki now (needs the internet)
    python3 sc-knowledge.py --rows ROWS.json PATCH OUT.jsonl  use rows saved earlier (the ROW order below)
    python3 sc-knowledge.py --save-rows OUT_ROWS.json        fetch the wiki and keep its rows and patch, for --merge
    python3 sc-knowledge.py --merge WIKI_ROWS.json WIKI_PATCH INSTALL_DIR OUT.jsonl
        wiki rows checked against the game install (sc-install/sc_install_rows.py's rows.json and meta.json in
        INSTALL_DIR): where the install is a newer patch and differs on a number it reads reliably (crew, cargo,
        speeds, fuel), the install's number is used and the fact carries the install's patch; ships only in the
        install (new in that patch) are added from it alone and say so.

Every fact carries "patch" (the game patch it is true for), "source" and "date" (the day its numbers were read).

Run it again after each game patch. Only the standard library is used.

Credit: data from the Star Citizen Wiki API (https://api.star-citizen.wiki), which reads it from the game's files.
Star Citizen is a trademark of Cloud Imperium Rights LLC; this is an unofficial fan tool.
"""

import datetime
import json
import re
import sys
import time
from pathlib import Path
import urllib.request

API = "https://api.star-citizen.wiki/api/v2/vehicles"
SOURCE = "https://api.star-citizen.wiki"
LICENCE = "Numbers from the Star Citizen Wiki API (game data); wording by Lightsmith"
INSTALL_SOURCE = "game files (Data.p4k), read by pages/plugins/tools/sc-install"
INSTALL_LICENCE = "Numbers read from the player's own Star Citizen install; wording by Lightsmith"
# Fields the install reader gets right (checked against the wiki on 4.10, docs/handoffs/knowledge-star-citizen.md).
# Shields, hull and size are counted differently by the reader, so the wiki's numbers stay for those.
TRUSTED = ["crew_min", "cargo", "scm", "max", "quantum_fuel", "hydrogen"]
# One saved row: the fields in this order.
ROW = ["class_name", "name", "maker", "career", "role", "size", "crew_min", "crew_max", "cargo", "scm", "max",
       "quantum_fuel", "hydrogen", "shield", "hull", "length", "beam", "height", "pilot_dps", "kind", "status"]


def row_of(d):
    """One API vehicle as a saved row."""
    r = lambda x: None if x is None else (round(x, 2) if isinstance(x, (int, float)) and not isinstance(x, bool) else x)
    g = lambda *path: _dig(d, path)
    return [d.get("class_name"), d.get("name"), g("manufacturer", "name"), d.get("career"), d.get("role"),
            g("size", "en_EN"), g("crew", "min"), g("crew", "max"), r(d.get("cargo_capacity")), r(g("speed", "scm")),
            r(g("speed", "max")), r(g("quantum", "quantum_fuel_capacity")), r(g("fuel", "capacity")),
            r(d.get("shield_hp")), r(d.get("health")), r(g("sizes", "length")), r(g("sizes", "beam")),
            r(g("sizes", "height")), r(g("weaponry", "pilot_dps")), 1 if d.get("is_spaceship") else 2,
            g("production_status", "en_EN")]


def _dig(d, path):
    for k in path:
        if not isinstance(d, dict):
            return None
        d = d.get(k)
    return d


def fetch_live():
    """Every vehicle, one entry per name (the plain class name over display and variant copies), and the patch."""
    rows, patch, page = {}, "", 1
    while True:
        req = urllib.request.Request(f"{API}?page[size]=50&page[number]={page}", headers={"User-Agent": "lightsmith-knowledge"})
        with urllib.request.urlopen(req, timeout=60) as r:
            body = json.load(r)
        for d in body["data"]:
            if not (d.get("is_spaceship") or d.get("is_vehicle")):
                continue
            patch = patch or (d.get("version") or "")
            rank = (100 if "Display" in (d.get("class_name") or "") else 0) + len(d.get("class_name") or "")
            if d["name"] not in rows or rank < rows[d["name"]][0]:
                rows[d["name"]] = (rank, row_of(d))
        if page >= body["meta"]["last_page"]:
            break
        page += 1
        time.sleep(20)  # polite to the wiki: one page every 20 seconds
    return [r for _, r in rows.values()], patch


def num(x):
    if x is None:
        return None
    return f"{x:,.0f}" if float(x).is_integer() else f"{x:,.2f}".rstrip("0").rstrip(".")


def fact(row, patch, date="", source=SOURCE, licence=LICENCE, note=""):
    """One row in plain sentences, or None for entries a player can't have (reward copies, unreleased)."""
    v = dict(zip(ROW, row))
    if v["status"] is None:
        return None
    from_install = v["status"] == "game files"
    name, maker = v["name"], v["maker"] or "an unknown maker"
    kind = "ship" if v["kind"] == 1 else "ground vehicle"
    size = v["size"] if v["size"] not in (None, "undefined", "vehicle") else ""
    what = " ".join(x for x in [size.lower(), (v["role"] or "").lower(), kind] if x)
    lines = [f"The {name} is a {what} made by {maker}."]
    if v["career"]:
        lines.append(f"Career: {v['career']}.")
    lo, hi = sorted(x for x in [v["crew_min"] or 1, v["crew_max"] or v["crew_min"] or 1])
    lines.append((f"Full crew: {lo}." if lo == hi else f"Full crew: {lo} to {hi}.") + " A single pilot can fly it.")
    lines.append(f"Cargo: {num(v['cargo'])} SCU." if v["cargo"] else "No cargo grid.")
    if v["scm"]:
        lines.append(f"Speed: {num(v['scm'])} m/s in SCM, {num(v['max'])} m/s at most.")
    if v["kind"] == 1:
        if v["quantum_fuel"]:
            lines.append(f"Quantum fuel: {num(v['quantum_fuel'])} SCU.")
        else:
            lines.append("No quantum drive of its own.")
        if v["hydrogen"]:
            lines.append(f"Hydrogen fuel: {num(v['hydrogen'])} SCU.")
    if v["shield"]:
        lines.append(f"Shields: {num(v['shield'])} HP.")
    if v["hull"]:
        lines.append(f"Hull: {num(v['hull'])} HP.")
    if v["length"]:
        lines.append(f"Size: {num(v['length'])} m long, {num(v['beam'])} m wide, {num(v['height'])} m high.")
    if v["pilot_dps"]:
        lines.append(f"Pilot guns, stock: about {num(round(v['pilot_dps']))} damage a second.")
    if note:
        lines.append(note)
    if from_install:
        lines.append(f"New in patch {patch}; read from the game's files and not yet checked against the wiki.")
    elif v["status"] != "flight-ready":
        lines.append(f"Status: {v['status']}, not yet flyable.")
    slug = "".join(c if c.isalnum() else "-" for c in v["class_name"].lower()).strip("-")
    return {"id": f"ship-{slug}", "topic": "ships", "title": f"{name} ({maker})",
            "text": " ".join(lines), "patch": patch, "source": source, "date": date, "licence": licence}


def short_patch(p):
    """"4.10.3-LIVE.13165946" -> "4.10.3"; "5.0.0 (sc-alpha-5.0.0, change 13468618)" -> "5.0.0"."""
    return (p or "").split("-")[0].split(" ")[0]


def newer(a, b):
    """Whether patch a is later than patch b ("5.0.0" > "4.10.3")."""
    key = lambda p: [int(x) if x.isdigit() else 0 for x in short_patch(p).split(".")]
    return key(a) > key(b)


# The short maker names the game puts in front of a ship's name ("Anvil F8A Lightning"); the wiki leaves them out.
MAKER_WORDS = {"aegis", "anvil", "aopoa", "argo", "banu", "c.o.", "crusader", "drake", "esperia", "gatac", "greycat",
               "kruger", "misc", "mirai", "origin", "rsi", "tumbril", "vanduul", "consolidated"}


def plain_name(name):
    """ "Anvil F8A Lightning" -> "F8A Lightning"; a name without a maker word stays as it is."""
    words = (name or "").split()
    return " ".join(words[1:]) if len(words) > 1 and words[0].casefold() in MAKER_WORDS else (name or "")


def differs(a, b):
    if a in (None, 0) or b in (None, 0):
        return False
    return abs(a - b) > 0.01 * max(abs(a), abs(b))


def merge(wiki_rows, wiki_patch, wiki_date, inst_rows, inst_meta):
    """Facts from wiki rows checked against install rows. Returns (facts, report lines)."""
    version = inst_meta.get("game_version", "")
    branch = re.search(r"sc-alpha-([0-9.]+)", version)  # "5.0.205.33738 (sc-alpha-5.0.0, ...)" -> the patch, 5.0.0
    inst_patch = branch.group(1) if branch else short_patch(version)
    inst_date = (inst_meta.get("date") or "")[:10]
    by_class = {(r[0] or "").casefold(): r for r in inst_rows}
    wiki_names = {(r[1] or "").casefold() for r in wiki_rows}
    take = newer(inst_patch, wiki_patch)
    facts, report = [], [f"wiki {wiki_patch}, install {inst_patch}; install numbers used: {take}"]
    for w in wiki_rows:
        i = by_class.pop((w[0] or "").casefold(), None)
        row, patch, date, src, note = list(w), short_patch(wiki_patch), wiki_date, SOURCE, ""
        if i is not None:
            changed = [f for f in TRUSTED if differs(w[ROW.index(f)], i[ROW.index(f)])]
            if changed:
                report.append(f"{w[1]}: " + ", ".join(f"{f} wiki {w[ROW.index(f)]} install {i[ROW.index(f)]}" for f in changed))
            if take:
                # Crew, cargo, speeds and fuel are checked against (or taken from) the newer game files; shields,
                # hull and size stay the wiki's, and the fact says which patch those are from.
                for f in changed:
                    row[ROW.index(f)] = i[ROW.index(f)]
                patch, date = inst_patch, inst_date
                what = f"{', '.join(changed)} from" if changed else "crew, cargo, speeds and fuel checked against"
                src = f"{SOURCE} ({short_patch(wiki_patch)}); {what} {INSTALL_SOURCE} ({inst_patch})"
                if any(row[ROW.index(k)] for k in ("shield", "hull", "length", "pilot_dps")):
                    note = f"Shields, hull, size and gun damage are from patch {short_patch(wiki_patch)} and not yet confirmed for {inst_patch}."
        f = fact(row, patch, date, src, note=note)
        if f:
            facts.append(f)
    if take:
        seen = set()
        # Shortest class first, so a base ship wins over its liveries and event copies of the same name.
        for i in sorted(by_class.values(), key=lambda r: len(r[0] or "")):
            name = plain_name(i[1])
            if not name or name.casefold() in wiki_names or name.casefold() in seen:
                continue  # a variant the wiki (or an earlier row) already has under its plain name
            seen.add(name.casefold())
            row = list(i)
            row[ROW.index("name")] = name
            row[ROW.index("status")] = "game files"
            for f in ("shield", "hull", "length", "beam", "height", "size"):
                row[ROW.index(f)] = None  # the reader doesn't count these right yet (size is a number there)
            f = fact(row, inst_patch, inst_date, INSTALL_SOURCE, INSTALL_LICENCE)
            if f:
                facts.append(f)
                report.append(f"new in the install: {i[1]} ({i[0]})")
    return facts, report


def main(argv):
    if len(argv) == 3 and argv[1] == "--live":
        rows, patch = fetch_live()
        out = argv[2]
    elif len(argv) == 5 and argv[1] == "--rows":
        rows, patch, out = json.load(open(argv[2], encoding="utf-8")), argv[3], argv[4]
    elif len(argv) == 3 and argv[1] == "--save-rows":
        rows, patch = fetch_live()
        with open(argv[2], "w", encoding="utf-8") as fh:
            json.dump({"patch": patch, "date": today(), "rows": rows}, fh, ensure_ascii=False)
        print(f"{len(rows)} rows, patch {patch}, written to {argv[2]}")
        return 0
    elif len(argv) == 6 and argv[1] == "--merge":
        wiki = json.load(open(argv[2], encoding="utf-8"))
        wiki_date = wiki.get("date", "") if isinstance(wiki, dict) else ""
        wiki = wiki["rows"] if isinstance(wiki, dict) else wiki
        d = Path(argv[4])
        inst = json.load(open(d / "rows.json", encoding="utf-8"))
        meta = json.load(open(d / "meta.json", encoding="utf-8"))
        facts, report = merge(wiki, argv[3], wiki_date or today(), inst, meta)
        for line in report:
            print(line)
        return write(facts, argv[5], short_patch(argv[3]))
    else:
        print(__doc__.split("\n\n")[2], file=sys.stderr)
        return 2
    patch = short_patch(patch)
    facts = [f for f in (fact(r, patch, today()) for r in rows) if f]
    return write(facts, out, patch)


def today():
    return datetime.date.today().isoformat()


def write(facts, out, patch):
    facts.sort(key=lambda f: f["id"])
    seen = set()
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        for f in facts:
            if f["id"] in seen:
                continue
            seen.add(f["id"])
            fh.write(json.dumps(f, ensure_ascii=False) + "\n")
    print(f"{len(seen)} facts, patch {patch}, written to {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
