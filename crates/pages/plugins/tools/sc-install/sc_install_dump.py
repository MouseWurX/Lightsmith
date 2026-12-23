"""Copy the game-data records TACCO's facts are built from out of the local Star Citizen install (read-only).

Writes dump/<folder>.jsonl.gz next to this file, one record a line ({"name", "file", "data"}), for the record folders
in FOLDERS (items, ammunition, ships and vehicles, characters and creatures, crafting, missions, contracts,
mining, star map, shops, factions and reputation), plus
dump/global.ini.gz (the English names) and dump/meta.json (game version, counts). Records only, never textures,
models or sounds. Nothing under the game folder is written. The dump stays on this computer and in the project's own
files; it is read to write facts, never published.

    python sc_install_dump.py [GAME_FOLDER]   (needs: pip install scdatatools==1.0.4, MIT)
"""
import collections
import gzip
import json
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sc_install_rows as rows  # noqa: E402

ROOT = "libs/foundry/records/"
FOLDERS = ["entities/scitem", "entities/mineable", "entities/commodities", "crafting", "missionbroker", "missiondata",
           "missiongiver", "missiontype", "contracts", "harvestable", "mining", "resourcetypedatabase", "starmap",
           "starmapamenitytypes", "scitemmanufacturer", "factions", "reputation", "loadoutkits", "ammoparams",
           "entities/spaceships", "entities/groundvehicles", "entities/entityspawners", "actor/actors", "character",
           "creatures", "aiprofile", "instancedinterior", "damage", "inventorycontainers"]
SKIP = ("scitemmanufacturer/paintcolorlogos", "missionbroker/testmissions")


def folder_of(fn):
    if not fn.startswith(ROOT) or any(fn.startswith(ROOT + s) for s in SKIP):
        return None
    rest = fn[len(ROOT):]
    best = None
    for f in FOLDERS:
        if rest.startswith(f + "/") or rest.startswith(f + ".") or rest == f:
            best = f if best is None or len(f) > len(best) else best
    return best


def main():
    t0 = time.time()
    game = rows.GAME
    P4KFile = rows._patch_scdatatools()
    manifest = json.loads((game / "build_manifest.id").read_text())["Data"]
    p4k = P4KFile(str(game / "Data.p4k"))
    dcb_name = next(n for n in p4k.NameToInfo if n.lower().endswith(".dcb"))
    dc = rows.DCB(rows.read_member(p4k, dcb_name))
    out = HERE / "dump"
    out.mkdir(exist_ok=True)
    files, counts, errors = {}, collections.Counter(), collections.Counter()
    try:
        for k in range(len(dc.records)):
            fn = dc.rec_file(k)
            f = folder_of(fn)
            if f is None:
                continue
            try:
                line = {"name": dc.rec_name(k), "type": dc.rec_type(k), "file": fn, "data": dc.rec_dict(k, depth=14)}
            except Exception as e:  # keep going past a record the reader cannot read yet
                errors[f] += 1
                line = {"name": dc.rec_name(k), "type": dc.rec_type(k), "file": fn, "error": repr(e)}
            if f not in files:
                files[f] = gzip.open(out / (f.replace("/", "-") + ".jsonl.gz"), "wt", encoding="utf-8")
            files[f].write(json.dumps(line, default=str, ensure_ascii=False) + "\n")
            counts[f] += 1
    finally:
        for h in files.values():
            h.close()
    ini = rows.read_member(p4k, "Data/Localization/english/global.ini")
    if ini:
        with gzip.open(out / "global.ini.gz", "wb") as h:
            h.write(ini)
    meta = {"version": manifest.get("Version"), "branch": manifest.get("Branch"), "change": manifest.get("RequestedP4ChangeNum"),
            "date": time.strftime("%Y-%m-%d"), "counts": counts, "errors": errors, "seconds": round(time.time() - t0)}
    (out / "meta.json").write_text(json.dumps(meta, indent=1))
    print(json.dumps(meta))


if __name__ == "__main__":
    main()
