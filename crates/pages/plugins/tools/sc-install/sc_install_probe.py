"""Survey the local Star Citizen install's game database (read-only), to plan readers for items, crafting and missions.

Writes probe.json next to this file: game version, how many records each type has, the folders they live in, a few
sample records (trimmed) for item, blueprint, crafting, mission, contract, star-map, location and planet types, and the
names and sizes of planet and moon surface files (first 2,000; no file contents are copied). Nothing under the game
folder is written.

    python sc_install_probe.py [GAME_FOLDER]   (needs: pip install scdatatools==1.0.4, MIT)
"""
import collections
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sc_install_rows as rows  # noqa: E402

LOOK = re.compile(r"blueprint|craft|mission|contract|resource|mineable|refin|commodity|shop|reward"
                  r"|starmap|objectcontainer|landing|outpost|cave|planet|moon|location|poi|jumppoint|orbit", re.I)
# Planet and moon surface files in Data.p4k (names and sizes only, for the TACCO GPS work).
SURFACE = re.compile(r"planet|moon|terrain|ecosystem|surface", re.I)


def trim(v, depth=0):
    if depth > 6:
        return "..."
    if isinstance(v, dict):
        return {k: trim(x, depth + 1) for k, x in list(v.items())[:40]}
    if isinstance(v, list):
        return [trim(x, depth + 1) for x in v[:6]]
    return v


def main():
    game = rows.GAME
    P4KFile = rows._patch_scdatatools()
    manifest = json.loads((game / "build_manifest.id").read_text())["Data"]
    p4k = P4KFile(str(game / "Data.p4k"))
    dcb_name = next(n for n in p4k.NameToInfo if n.lower().endswith(".dcb"))
    dc = rows.DCB(rows.read_member(p4k, dcb_name))
    types, folders, samples = collections.Counter(), collections.Counter(), {}
    for k in range(len(dc.records)):
        t = dc.rec_type(k)
        types[t] += 1
        fn = dc.rec_file(k)
        folders["/".join(fn.split("/")[:5])] += 1
        if (LOOK.search(t) or LOOK.search(fn)) and len(samples.setdefault(t, [])) < 3:
            try:
                samples[t].append({"name": dc.rec_name(k), "file": fn, "data": trim(dc.rec_dict(k, depth=6))})
            except Exception as e:  # keep surveying past a record the reader cannot read yet
                samples[t].append({"name": dc.rec_name(k), "file": fn, "error": repr(e)})
    surface, surface_bytes = [], 0
    for info in p4k.NameToInfo.values():
        n = info.filename
        if SURFACE.search(n) and n.lower().rsplit(".", 1)[-1] in ("dds", "tif", "png", "raw", "r16", "pak", "socpak", "xml", "json"):
            surface_bytes += info.file_size
            if len(surface) < 2000:
                surface.append([n, info.file_size])
    out = {"surface_files": surface, "surface_bytes": surface_bytes, "version": manifest.get("Version"), "branch": manifest.get("Branch"), "change": manifest.get("RequestedP4ChangeNum"),
           "dcb": dcb_name, "records": len(dc.records), "types": types.most_common(), "folders": folders.most_common(400),
           "samples": samples}
    (HERE / "probe.json").write_text(json.dumps(out, indent=1, default=str))
    print("wrote", HERE / "probe.json", len(dc.records), "records")


if __name__ == "__main__":
    main()
