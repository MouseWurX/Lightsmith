"""Read ship and ground-vehicle stats from the local Star Citizen install (read-only).

Output (next to this file):
  rows.json  list of lists:
    class_name, name, maker, career, role, size, crew_min, crew_max, cargo_scu,
    scm_speed, max_speed, quantum_fuel, hydrogen_fuel, shield_hp, hull_hp,
    length, beam, height, pilot_dps, kind (1 ship, 2 ground vehicle), status
  meta.json  game version, scdatatools version, record count, date, field notes

Opens Data.p4k with scdatatools 1.0.4 (two small patches for the 4.x archive
layout) and reads Game2.dcb with dcb_v8.py, since scdatatools cannot parse
DataCore v8. Nothing under the game folder is written.

    python sc_install_rows.py [GAME_FOLDER]   (needs: pip install scdatatools==1.0.4, MIT)
"""
import datetime
import io
import json
import math
import re
import struct
import sys
import time
import zipfile
from importlib.metadata import version as pkg_version
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from dcb_v8 import DCB  # noqa: E402

# The game folder: the first argument, else the launcher's default place.
GAME = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(r"C:\Program Files\Roberts Space Industries\StarCitizen\LIVE")
FIELDS = ["class_name", "name", "maker", "career", "role", "size", "crew_min", "crew_max", "cargo_scu",
          "scm_speed", "max_speed", "quantum_fuel", "hydrogen_fuel", "shield_hp", "hull_hp",
          "length", "beam", "height", "pilot_dps", "kind", "status"]
SKIP = re.compile(r"(^|_)(ai|template|test|unmanned|display|ea|tutorial|fake|dummy|nointerior|wreck|derelict"
                  r"|hijacked|boarded|collector|showdown|swarm|piano|indestructible|invulnerable|static"
                  r"|prop|hangar|plaything|mission|cinematic|eaobjective|aimodule|teach|temp|tier|shipshowdown"
                  r"|boarding|crewless|drug|nocrimesagainst|gamemaster|pu)(_|$)|^(eaobjective|orbital_sentry|probe_)", re.I)


# ---- scdatatools patches for the 4.x Data.p4k (read-only) ----
def _patch_scdatatools():
    from scdatatools import p4k as _p4k
    orig = zipfile._EndRecData

    def end_rec(fp):
        e = orig(fp)
        # 4.x p4k carries a 16-byte CIG comment that throws off the zip64 "concat" offset
        if e and e[zipfile._ECD_SIGNATURE] == zipfile.stringEndArchive64:
            e[zipfile._ECD_LOCATION] = (e[zipfile._ECD_SIZE] + e[zipfile._ECD_OFFSET]
                                        + zipfile.sizeEndCentDir64 + zipfile.sizeEndCentDir64Locator)
        return e

    def decode_extra(self):
        # only the leading zip64 field is standard; the rest is CIG data
        self.is_encrypted = len(self.extra) >= 168 and self.extra[168] > 0x00
        if len(self.extra) >= 4:
            tp, ln = struct.unpack("<HH", self.extra[0:4])
            if tp == 0x0001 and ln >= 8:
                n = min(ln, 24) // 8
                counts = struct.unpack("<" + "Q" * n, self.extra[4:4 + 8 * n])
                idx = 0
                if self.file_size in (0xFFFFFFFFFFFFFFFF, 0xFFFFFFFF):
                    self.file_size = counts[idx]; idx += 1
                if self.compress_size == 0xFFFFFFFF:
                    self.compress_size = counts[idx]; idx += 1
                if self.header_offset == 0xFFFFFFFF:
                    self.header_offset = counts[idx]; idx += 1

    zipfile._EndRecData = end_rec
    _p4k.P4KInfo._decodeExtra = decode_extra
    return _p4k.P4KFile


def read_member(p4k, name):
    info = p4k.NameToInfoLower.get(name.replace("\\", "/").casefold())
    if info is None:
        return None
    with p4k.open(info) as f:
        return f.read()


def load_localization(p4k):
    raw = read_member(p4k, "Data/Localization/english/global.ini")
    loc = {}
    if raw is None:
        return loc
    for line in raw.decode("utf-8-sig", "replace").splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            k = k.strip().split(",")[0]  # keys may carry ",P" style suffixes
            loc[k.casefold()] = v.strip()
    return loc


# ---- helpers ----
def comps(d):
    return {c["__type"]: c for c in (d or {}).get("Components", []) or [] if c}


def scu_of(unit):
    if not isinstance(unit, dict):
        return None
    if "standardCargoUnits" in unit:
        return unit["standardCargoUnits"]
    if "centiSCU" in unit:
        return unit["centiSCU"] / 100.0
    if "microSCU" in unit:
        return unit["microSCU"] / 1e6
    return None


def grid_scu(dims):
    if not dims:
        return 0
    return math.floor(dims["x"] / 1.25 + 1e-6) * math.floor(dims["y"] / 1.25 + 1e-6) * math.floor(dims["z"] / 1.25 + 1e-6)


class Reader:
    def __init__(self, dc, loc):
        self.dc, self.loc = dc, loc
        self.ent = {}
        for k in range(len(dc.records)):
            n = dc.rec_name(k)
            if n.startswith("EntityClassDefinition."):
                self.ent[n.split(".", 1)[1].casefold()] = k
        self._cache = {}

    def text(self, key):
        if not key or not isinstance(key, str):
            return None
        if not key.startswith("@"):
            return key or None
        v = self.loc.get(key[1:].casefold())
        return v if v and v.strip() and not v.startswith("@") else None

    def entity(self, k):
        if k not in self._cache:
            self._cache[k] = self.dc.rec_dict(k, depth=9)
        return self._cache[k]

    def walk_loadout(self, entries, depth, out):
        for e in entries or []:
            if not e:
                continue
            cls = e.get("entityClassName") or ""
            k = self.ent.get(cls.casefold()) if cls else (e.get("entityClassReference") or {}).get("__rec")
            sub = (e.get("loadout") or {}).get("entries")
            if k is not None:
                d = self.entity(k)
                c = comps(d)
                ad = (c.get("SAttachableComponentParams") or {}).get("AttachDef") or {}
                out.append((ad.get("Type"), c))
                if sub is None:
                    sub = ((c.get("SEntityComponentDefaultLoadoutParams") or {}).get("loadout") or {}).get("entries")
            if depth < 7 and sub:
                self.walk_loadout(sub, depth + 1, out)

    def maker(self, ref):
        if not ref or "__rec" not in ref:
            return None
        m = self.dc.rec_dict(ref["__rec"], depth=4)
        name = self.text(((m.get("Localization") or {}).get("Name")))
        return name or m.get("Code") or None

    def hull_hp(self, p4k, vdef):
        # sum of damageMax over every vehicle Part (not item ports) in the implementation xml
        if not vdef:
            return None
        raw = read_member(p4k, "Data/" + vdef)
        if raw is None:
            return None
        from scdatatools.engine.cryxml import etree_from_cryxml_string
        import xml.etree.ElementTree as ET
        try:
            root = etree_from_cryxml_string(raw) if raw[:8] == b"CryXmlB\0" else ET.fromstring(raw)
        except Exception:
            return None
        parts = root.find("Parts")
        if parts is None:
            return None
        total = 0.0
        for part in parts.iter("Part"):
            v = part.get("damageMax")
            if v is None or part.get("class") == "ItemPort":
                continue
            try:
                total += float(v)
            except ValueError:
                pass
        return round(total, 1) if total > 0 else None

    def row(self, k, kind, p4k):
        d = self.entity(k)
        c = comps(d)
        vc = c.get("VehicleComponentParams")
        if not vc:
            return None
        ad = (c.get("SAttachableComponentParams") or {}).get("AttachDef") or {}
        cls = self.dc.rec_name(k).split(".", 1)[1]
        name = self.text(vc.get("vehicleName")) or self.text((ad.get("Localization") or {}).get("Name"))
        items = []
        self.walk_loadout(((c.get("SEntityComponentDefaultLoadoutParams") or {}).get("loadout") or {}).get("entries"), 0, items)

        scm = mx = None
        shield = 0.0
        hyd = qf = 0.0
        cargo = 0
        n_fc = n_sh = n_h = n_q = n_cg = 0
        for t, ic in items:
            if t == "FlightController" and "IFCSParams" in ic and n_fc == 0:
                n_fc += 1
                scm = ic["IFCSParams"].get("scmSpeed")
                mx = ic["IFCSParams"].get("maxSpeed")
            elif t == "Shield" and "SCItemShieldGeneratorParams" in ic:
                n_sh += 1
                shield += ic["SCItemShieldGeneratorParams"].get("MaxShieldHealth") or 0
            elif t in ("FuelTank", "QuantumFuelTank") and "ResourceContainer" in ic:
                v = scu_of(ic["ResourceContainer"].get("capacity"))
                if v is not None:
                    if t == "FuelTank":
                        hyd += v; n_h += 1
                    else:
                        qf += v; n_q += 1
            elif t == "CargoGrid" and "SCItemInventoryContainerComponentParams" in ic:
                ref = ic["SCItemInventoryContainerComponentParams"].get("containerParams")
                if ref and "__rec" in ref:
                    inv = self.dc.rec_dict(ref["__rec"], depth=3)
                    cargo += grid_scu(inv.get("interiorDimensions"))
                    n_cg += 1
        bb = vc.get("maxBoundingBoxSize") or {}
        def dim(a):
            v = bb.get(a)
            return round(v, 2) if isinstance(v, (int, float)) and v > 0 else None
        crew = vc.get("crewSize")
        return [
            cls,
            name,
            self.maker(vc.get("manufacturer") or ad.get("Manufacturer")),
            self.text(vc.get("vehicleCareer")),
            self.text(vc.get("vehicleRole")),
            ad.get("Size") if isinstance(ad.get("Size"), int) and ad.get("Size") > 0 else None,
            crew if isinstance(crew, int) and crew > 0 else None,
            None,                                   # crew_max: no reliable single field
            cargo if n_cg else (0 if kind else None),
            scm if scm else None,
            mx if mx else None,
            round(qf, 3) if n_q else None,
            round(hyd, 3) if n_h else None,
            round(shield, 1) if n_sh else None,
            self.hull_hp(p4k, vc.get("vehicleDefinition")),
            dim("y"), dim("x"), dim("z"),
            None,                                   # pilot_dps: not computed
            kind,
            None,                                   # status: not in game files
        ]


def main():
    t0 = time.time()
    P4KFile = _patch_scdatatools()
    manifest = json.loads((GAME / "build_manifest.id").read_text())["Data"]
    game_version = f'{manifest.get("Version")} ({manifest.get("Branch")}, change {manifest.get("RequestedP4ChangeNum")})'
    p4k = P4KFile(str(GAME / "Data.p4k"))
    dcb_name = next(n for n in p4k.NameToInfo if n.lower().endswith(".dcb"))
    dc = DCB(read_member(p4k, dcb_name))
    loc = load_localization(p4k)
    rd = Reader(dc, loc)

    rows, skipped = [], []
    for k in range(len(dc.records)):
        if dc.rec_type(k) != "EntityClassDefinition":
            continue
        fn = dc.rec_file(k)
        if fn.startswith("libs/foundry/records/entities/spaceships/"):
            kind = 1
        elif fn.startswith("libs/foundry/records/entities/groundvehicles/"):
            kind = 2
        else:
            continue
        cls = dc.rec_name(k).split(".", 1)[1]
        if SKIP.search(cls) or "template" in fn.lower() or "/ai/" in fn.lower():
            skipped.append(cls)
            continue
        r = rd.row(k, kind, p4k)
        if r is None or r[1] is None:
            skipped.append(cls)
            continue
        rows.append(r)
    rows.sort(key=lambda r: r[0].casefold())

    (HERE / "rows.json").write_text(json.dumps(rows, ensure_ascii=False, indent=0), encoding="utf-8")
    nulls = {f: sum(1 for r in rows if r[i] is None) for i, f in enumerate(FIELDS)}
    meta = {
        "game_version": game_version,
        "game_build_date": manifest.get("BuildDateStamp"),
        "datacore": f"{dcb_name} v{dc.version}",
        "scdatatools_version": pkg_version("scdatatools"),
        "python": sys.version.split()[0],
        "record_count": len(rows),
        "skipped_count": len(skipped),
        "date": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
        "run_seconds": round(time.time() - t0, 1),
        "fields": FIELDS,
        "null_counts": nulls,
        "notes": {
            "cargo_scu": "sum over default-loadout CargoGrid items, floor(dim/1.25 m) per axis",
            "scm_speed/max_speed": "IFCSParams scmSpeed/maxSpeed of the default flight controller, m/s",
            "hydrogen_fuel/quantum_fuel": "sum of default fuel-tank ResourceContainer capacity, in SCU",
            "shield_hp": "sum of MaxShieldHealth over default shield generators",
            "hull_hp": "sum of damageMax over all non-ItemPort Parts in the vehicle implementation xml (base xml, variant Modifications not applied)",
            "length/beam/height": "VehicleComponentParams.maxBoundingBoxSize y/x/z, metres",
            "crew_min": "VehicleComponentParams.crewSize",
            "null by design": "crew_max, pilot_dps, status",
        },
    }
    (HERE / "meta.json").write_text(json.dumps(meta, indent=1), encoding="utf-8")
    (HERE / "skipped.txt").write_text("\n".join(sorted(skipped, key=str.casefold)), encoding="utf-8")
    p4k.close()
    print(json.dumps({k: meta[k] for k in ("game_version", "scdatatools_version", "record_count", "skipped_count", "run_seconds")}))
    print("null counts:", json.dumps(nulls))
    want = ["AEGS_Gladius", "CRUS_Starlifter_C2", "KRIG_P52_Merlin", "DRAK_Cutlass_Black", "AEGS_Idris_M"]
    by = {r[0].casefold(): r for r in rows}
    for w in want:
        print(json.dumps(by.get(w.casefold()) or [w, "not found"], ensure_ascii=False))


if __name__ == "__main__":
    main()

