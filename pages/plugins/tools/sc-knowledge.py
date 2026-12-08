#!/usr/bin/env python3
"""Writes TACCO's ship facts (catalog/star-citizen/knowledge/ships.jsonl) from the Star Citizen Wiki API.

Facts reach a model only through Lightsmith's lookup (brain/src/knowledge.rs), never through training. Each fact is
one JSON line written in our own words from the API's numbers, with the game patch it is true for and its source.

    python3 sc-knowledge.py --live OUT.jsonl            fetch api.star-citizen.wiki now (needs the internet)
    python3 sc-knowledge.py --rows ROWS.json PATCH OUT.jsonl  use rows saved earlier (the ROW order below)

Run it again after each game patch. Only the standard library is used.

Credit: data from the Star Citizen Wiki API (https://api.star-citizen.wiki), which reads it from the game's files.
Star Citizen is a trademark of Cloud Imperium Rights LLC; this is an unofficial fan tool.
"""

import json
import sys
import urllib.request

API = "https://api.star-citizen.wiki/api/v2/vehicles"
SOURCE = "https://api.star-citizen.wiki"
LICENCE = "Numbers from the Star Citizen Wiki API (game data); wording by Lightsmith"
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
    return [r for _, r in rows.values()], patch


def num(x):
    if x is None:
        return None
    return f"{x:,.0f}" if float(x).is_integer() else f"{x:,.2f}".rstrip("0").rstrip(".")


def fact(row, patch):
    """One row in plain sentences, or None for entries a player can't have (reward copies, unreleased)."""
    v = dict(zip(ROW, row))
    if v["status"] is None:
        return None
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
    if v["status"] != "flight-ready":
        lines.append(f"Status: {v['status']}, not yet flyable.")
    slug = "".join(c if c.isalnum() else "-" for c in v["class_name"].lower()).strip("-")
    return {"id": f"ship-{slug}", "topic": "ships", "title": f"{name} ({maker})",
            "text": " ".join(lines), "patch": patch, "source": SOURCE, "licence": LICENCE}


def main(argv):
    if len(argv) == 3 and argv[1] == "--live":
        rows, patch = fetch_live()
        out = argv[2]
    elif len(argv) == 5 and argv[1] == "--rows":
        rows, patch, out = json.load(open(argv[2], encoding="utf-8")), argv[3], argv[4]
    else:
        print(__doc__.split("\n\n")[2], file=sys.stderr)
        return 2
    patch = patch.split("-")[0]  # "4.10.3-LIVE.13165946" -> "4.10.3"
    facts = [f for f in (fact(r, patch) for r in rows) if f]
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
