"""Where the places are: a read-only look at the object containers in the local Star Citizen install, for TACCO GPS.

Output (next to this file): places.json.gz
  socpaks   every object container pack under Data/ObjectContainers/PU (path, size)
  systems   for each pack under .../PU/system/: its files, and every element in its main XML that carries a
            position (tag, name, label, class, pos, rot, and any attribute naming a radius or rotation)
  version   the game build

Object container packs (.socpak) are zips inside Data.p4k; their XML may be CryXmlB (binary), read through
scdatatools. Positions are facts about the game world; nothing is copied but names and numbers. Nothing under the
game folder is written.

    python sc_install_places.py [GAME_FOLDER]   (needs: pip install scdatatools==1.0.4, MIT)
"""
import io
import json
import re
import sys
import time
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import sc_install_rows as rows  # noqa: E402

HERE = Path(__file__).parent
KEEP = re.compile(r"radius|rotation|rotspeed|orbit|daylength|^pos$|^rot$|^name$|^label$|^class$|^entityclass$|guid", re.I)
# Building pieces placed by the base builder (cover, walls, turrets): thousands per planet and no names. Skipped, and
# counted, so the named places (outposts, stations, sites) all fit.
PIECE = re.compile(r"/starchitect/tile/", re.I)


def xml_root(data):
    """An ElementTree root from plain XML or CryXmlB."""
    import xml.etree.ElementTree as ET
    if data[:8] == b"CryXmlB\0":
        try:
            from scdatatools.engine.cryxml import etree_from_cryxml_file
        except ImportError:  # older layout
            from scdatatools.cryxml import etree_from_cryxml_file
        return etree_from_cryxml_file(io.BytesIO(data)).getroot()
    return ET.fromstring(data)


def positioned(root):
    """Every element with a position, less builder pieces; and how many pieces were skipped."""
    out, pieces = [], 0
    for el in root.iter():
        a = el.attrib
        if "pos" not in {k.lower() for k in a}:
            continue
        if PIECE.search(a.get("name", "")):
            pieces += 1
            continue
        out.append({"tag": el.tag, **{k: v for k, v in a.items() if KEEP.search(k)}})
    return out, pieces


def main():
    t0 = time.time()
    game = rows.GAME
    P4KFile = rows._patch_scdatatools()
    manifest = json.loads((game / "build_manifest.id").read_text())["Data"]
    p4k = P4KFile(str(game / "Data.p4k"))
    packs = sorted((n, i.file_size) for n, i in p4k.NameToInfo.items()
                   if n.lower().startswith("data/objectcontainers/pu/") and n.lower().endswith(".socpak"))
    systems, problems = [], []
    for name, size in packs:
        low = name.lower()
        # Every pack under .../pu/: systems and planets, and the outposts, stations and sites placed on them.
        if PIECE.search(low):
            continue
        try:
            raw = rows.read_member(p4k, name)
            z = zipfile.ZipFile(io.BytesIO(raw))
            files = [(i.filename, i.file_size) for i in z.infolist()]
            main_xml = [f for f, _ in files if f.lower().endswith(".xml") and "/" not in f.strip("/")] or \
                       [f for f, _ in files if f.lower().endswith(".xml")]
            els, pieces = positioned(xml_root(z.read(main_xml[0]))) if main_xml else ([], 0)
            systems.append({"pack": name, "size": size, "files": files[:20], "main": main_xml[:1], "elements": els, "pieces_skipped": pieces})
        except Exception as e:  # noqa: BLE001 - one bad pack shouldn't stop the read
            problems.append(f"{name}: {type(e).__name__}: {e}")
    out = {"version": f'{manifest.get("Version")} ({manifest.get("Branch")}, change {manifest.get("RequestedP4ChangeNum")})',
           "socpaks": packs, "systems": systems, "problems": problems[:200], "run_seconds": round(time.time() - t0, 1)}
    import gzip
    with gzip.open(HERE / "places.json.gz", "wt", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False)
    p4k.close()
    print(json.dumps({"packs": len(packs), "system_packs": len(systems), "elements": sum(len(s["elements"]) for s in systems),
                      "problems": len(problems), "run_seconds": out["run_seconds"]}))


if __name__ == "__main__":
    main()
