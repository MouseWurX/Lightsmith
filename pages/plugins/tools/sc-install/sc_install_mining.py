"""Read mining scan facts from the local Star Citizen install (read-only).

Writes mining.json next to this file:
  game_version, datacore, struct_names  (DataCore types whose names mention mining or signatures, with counts)
  elements    every MineableElement-like record, flattened to name -> scalar fields
  rocks       for each mineable entity (rock, deposit), its signature and mineable components
  rs          ore name -> radar signature found for it, when the layout gives one

TACCO's RS decode needs the radar signature (RS) of one rock of each ore. StarStrings lists them in its mining.ini;
this reads them from the game's own files so the two can be checked against each other after each patch.

    python sc_install_mining.py [GAME_FOLDER]   (needs: pip install scdatatools==1.0.4, MIT)
"""
import json
import re
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sc_install_rows as rows  # noqa: E402  (same p4k patches and reader)
from dcb_v8 import DCB  # noqa: E402

MINE = re.compile(r"mineable|mining|signature|radar", re.I)


def flat(d, prefix="", out=None, depth=0):
    """Nested record -> {"a.b.c": scalar}, lists of scalars kept, at most 6 deep."""
    out = {} if out is None else out
    if depth > 6:
        return out
    if isinstance(d, dict):
        for k, v in d.items():
            if k == "__type":
                continue
            flat(v, f"{prefix}.{k}" if prefix else k, out, depth + 1)
    elif isinstance(d, list):
        if all(not isinstance(x, (dict, list)) for x in d):
            out[prefix] = d
        else:
            for i, x in enumerate(d[:12]):
                flat(x, f"{prefix}[{i}]", out, depth + 1)
    else:
        out[prefix] = d
    return out


def main():
    t0 = time.time()
    game = rows.GAME
    P4KFile = rows._patch_scdatatools()
    manifest = json.loads((game / "build_manifest.id").read_text())["Data"]
    version = f'{manifest.get("Version")} ({manifest.get("Branch")}, change {manifest.get("RequestedP4ChangeNum")})'
    p4k = P4KFile(str(game / "Data.p4k"))
    dcb_name = next(n for n in p4k.NameToInfo if n.lower().endswith(".dcb"))
    dc = DCB(rows.read_member(p4k, dcb_name))
    loc = rows.load_localization(p4k)

    def text(key):
        if isinstance(key, str) and key.startswith("@"):
            return loc.get(key[1:].casefold(), loc.get(key[1:], key))
        return key

    counts = {}
    for k in range(len(dc.records)):
        t = dc.rec_type(k)
        if MINE.search(t):
            counts[t] = counts.get(t, 0) + 1

    elements, rocks, rs = [], [], {}
    for k in range(len(dc.records)):
        t = dc.rec_type(k)
        name, fn = dc.rec_name(k), dc.rec_file(k)
        if t.startswith("Mineable") and "element" in t.lower():
            f = flat(dc.rec_dict(k, depth=6))
            elements.append({"record": name, "file": fn, "type": t,
                             "fields": {a: (text(b) if isinstance(b, str) else b) for a, b in f.items()}})
        elif t == "EntityClassDefinition" and re.search(r"mineable|asteroid|/rocks?/|deposit", fn, re.I):
            d = dc.rec_dict(k, depth=8)
            keep = [c for c in d.get("Components", []) if isinstance(c, dict) and MINE.search(c.get("__type", ""))]
            if keep:
                rocks.append({"record": name, "file": fn,
                              "components": [{"type": c["__type"], "fields": flat(c)} for c in keep]})
    # An ore's RS: a field named like "signature" or "radar" on its element record, when the layout has one.
    for e in elements:
        ore = next((v for a, v in e["fields"].items() if isinstance(v, str) and a.lower().endswith("name")), e["record"])
        for a, v in e["fields"].items():
            if isinstance(v, (int, float)) and re.search(r"signature|radar", a, re.I) and v:
                rs.setdefault(str(ore), {})[a] = v

    out = {"game_version": version, "game_build_date": manifest.get("BuildDateStamp"),
           "datacore": f"{dcb_name} v{dc.version}", "struct_names": dict(sorted(counts.items())),
           "elements": elements, "rocks": rocks[:400], "rocks_total": len(rocks), "rs": rs,
           "run_seconds": round(time.time() - t0, 1)}
    (HERE / "mining.json").write_text(json.dumps(out, ensure_ascii=False, indent=1), encoding="utf-8")
    p4k.close()
    print(json.dumps({k: out[k] for k in ("game_version", "datacore", "rocks_total", "run_seconds")}))
    print("elements:", len(elements), "ores with RS:", len(rs))


if __name__ == "__main__":
    main()
