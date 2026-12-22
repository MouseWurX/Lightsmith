"""Compare install rows.json (sc_install_rows.py) with Star Citizen Wiki API vehicles (wiki.json).
Match by class_name (case-insensitive). A field matches when both are empty/zero or equal within 1%."""
import json, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
# (label, install field, wiki path)
FIELDS = [
    ("cargo", "cargo_scu", ("cargo_capacity",)),
    ("scm", "scm_speed", ("speed", "scm")),
    ("max", "max_speed", ("speed", "max")),
    ("quantum fuel", "quantum_fuel", ("quantum", "quantum_fuel_capacity")),
    ("hydrogen", "hydrogen_fuel", ("fuel", "capacity")),
    ("shields", "shield_hp", ("shield_hp",)),
    ("hull", "hull_hp", ("health",)),
    ("crew min", "crew_min", ("crew", "min")),
    ("length", "length", ("sizes", "length")),
]


def dig(rec, path):
    for k in path:
        if not isinstance(rec, dict):
            return None
        rec = rec.get(k)
    return rec


def num(v):
    try:
        return float(v)
    except (TypeError, ValueError):
        return None


def same(a, b):
    a, b = num(a), num(b)
    if not a and not b:          # both empty or zero
        return True
    if a is None or b is None:
        return False
    return abs(a - b) <= 0.01 * max(abs(a), abs(b))


def main():
    meta = json.loads((HERE / "meta.json").read_text(encoding="utf-8"))
    cols = meta["fields"]
    rows = [dict(zip(cols, r)) for r in json.loads((HERE / "rows.json").read_text(encoding="utf-8"))]
    wiki = json.loads((HERE / "wiki.json").read_text(encoding="utf-8"))

    inst = {r["class_name"].lower(): r for r in rows}
    wk = {w["class_name"].lower(): w for w in wiki if w.get("class_name")}
    both = sorted(inst.keys() & wk.keys())
    inst_only = sorted(inst[k]["class_name"] for k in inst.keys() - wk.keys())
    wiki_only = sorted(wk[k]["class_name"] for k in wk.keys() - inst.keys())
    versions = sorted({str(w.get("version")) for w in wiki})

    out = [
        "install: " + meta.get("game_version", "?"),
        "wiki:    " + ", ".join(versions),
        f"install rows {len(rows)}, wiki records {len(wiki)}, matched {len(both)}",
        f"install-only {len(inst_only)}, wiki-only {len(wiki_only)}",
        "",
    ]
    summary = []
    for label, f, path in FIELDS:
        bad = []
        for k in both:
            a, b = inst[k][f], dig(wk[k], path)
            if not same(a, b):
                bad.append((inst[k]["class_name"], a, b))
        ok = len(both) - len(bad)
        summary.append(f"{label:13s} {ok:4d}/{len(both)}  {100.0 * ok / max(1, len(both)):5.1f}%")
        out.append(f"== {label}: {ok}/{len(both)} match")
        for c, a, b in bad[:10]:
            out.append(f"   {c:45s} install={a!s:12s} wiki={b}")
        out.append("")
    out[5:5] = ["per field:"] + summary + [""]
    out.append(f"install-only ({len(inst_only)}): " + ", ".join(inst_only))
    out.append("")
    out.append(f"wiki-only ({len(wiki_only)}): " + ", ".join(wiki_only))
    (HERE / "compare.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
    print("\n".join(out[:5 + len(summary) + 2]))


if __name__ == "__main__":
    sys.exit(main())
