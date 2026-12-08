"""Minimal read-only reader for Star Citizen DataCore (Game2.dcb) version 8.

scdatatools 1.0.4 only understands DataCore v5 and older p4k layouts; this file
reads the v8 layout (separate text/blob string tables, 36-byte records).
"""
import struct

# data type ids
BOOL, I8, I16, I32, I64, U8, U16, U32, U64, STR, F32, F64, LOC, GUID, ENUM = (
    0x1, 0x2, 0x3, 0x4, 0x5, 0x6, 0x7, 0x8, 0x9, 0xA, 0xB, 0xC, 0xD, 0xE, 0xF)
CLASS, STRONG, WEAK, REF = 0x10, 0x110, 0x210, 0x310

SIZES = {BOOL: 1, I8: 1, I16: 2, I32: 4, I64: 8, U8: 1, U16: 2, U32: 4, U64: 8,
         STR: 4, F32: 4, F64: 8, LOC: 4, GUID: 16, ENUM: 4, STRONG: 8, WEAK: 8, REF: 20}
FMT = {BOOL: "?", I8: "b", I16: "h", I32: "i", I64: "q", U8: "B", U16: "H", U32: "I",
       U64: "Q", F32: "f", F64: "d"}
NONE = 0xFFFFFFFF


class DCB:
    def __init__(self, data: bytes):
        self.d = d = data
        h = struct.unpack_from("<30I", d, 0)
        if h[1] != 8:
            raise ValueError(f"DataCore version {h[1]} (this reader handles 8)")
        self.version = h[1]
        (sc, pc, ec, mc, rc, b, i8, i16, i32, i64, u8, u16, u32, u64, f, dbl, guid, s,
         loc, en, sp, wp, ref, eon, tl, bl) = h[4:30]
        o = 120
        self.structs = [struct.unpack_from("<IIHHI", d, o + k * 16) for k in range(sc)]; o += sc * 16
        self.props = [struct.unpack_from("<IHHHH", d, o + k * 12) for k in range(pc)]; o += pc * 12
        self.enums = [struct.unpack_from("<IHH", d, o + k * 8) for k in range(ec)]; o += ec * 8
        self.maps = [struct.unpack_from("<II", d, o + k * 8) for k in range(mc)]; o += mc * 8
        self.records = []
        for k in range(rc):
            name, fn, tag, si, g, ii, ss = struct.unpack_from("<4I16sHH", d, o + k * 36)
            self.records.append((name, fn, si, g, ii))
        o += rc * 36
        self.arr = {}
        for t, n in ((BOOL, b), (I8, i8), (I16, i16), (I32, i32), (I64, i64), (U8, u8), (U16, u16),
                     (U32, u32), (U64, u64), (F32, f), (F64, dbl), (GUID, guid), (STR, s), (LOC, loc),
                     (ENUM, en), (STRONG, sp), (WEAK, wp), (REF, ref), ("eon", eon)):
            size = 4 if t == "eon" else SIZES[t]
            self.arr[t] = (o, n)
            o += size * n
        self.text, self.blob = o, o + tl
        o += tl + bl
        self._size = {}
        self.block = {}
        for cnt, si in self.maps:
            self.block.setdefault(si, (o, cnt))
            o += cnt * self.struct_size(si)
        if o != len(d):
            raise ValueError(f"DataCore layout mismatch: parsed {o} of {len(d)} bytes")
        self.by_guid = {r[3]: k for k, r in enumerate(self.records)}

    # strings
    def _cstr(self, base, off):
        e = self.d.index(b"\0", base + off)
        return self.d[base + off:e].decode("utf-8", "replace")

    def tstr(self, off):
        return self._cstr(self.text, off)

    def bstr(self, off):
        return self._cstr(self.blob, off)

    def struct_name(self, si):
        return self.bstr(self.structs[si][0])

    def struct_props(self, si):
        name, parent, cnt, first, _ = self.structs[si]
        base = [] if parent == NONE else self.struct_props(parent)
        return base + list(range(first, first + cnt))

    def struct_size(self, si):
        if si not in self._size:
            n = 0
            for p in self.struct_props(si):
                _, psi, dt, conv, _ = self.props[p]
                if conv != 0:
                    n += 8
                elif dt == CLASS:
                    n += self.struct_size(psi)
                else:
                    n += SIZES[dt]
            self._size[si] = n
        return self._size[si]

    def inst_offset(self, si, ii):
        start, cnt = self.block[si]
        if ii >= cnt:
            raise IndexError
        return start + ii * self.struct_size(si)

    # records
    def rec_name(self, k):
        return self.bstr(self.records[k][0])

    def rec_file(self, k):
        return self.tstr(self.records[k][1])

    def rec_type(self, k):
        return self.struct_name(self.records[k][2])

    def rec_dict(self, k, depth=12):
        _, _, si, _, ii = self.records[k]
        return self.read(si, self.inst_offset(si, ii), depth)

    # values
    def _scalar(self, dt, o, psi, depth):
        d = self.d
        if dt in FMT:
            return struct.unpack_from("<" + FMT[dt], d, o)[0]
        if dt in (STR, LOC, ENUM):
            return self.tstr(struct.unpack_from("<I", d, o)[0])
        if dt == GUID:
            return d[o:o + 16].hex()
        if dt == STRONG:
            si, ii = struct.unpack_from("<II", d, o)
            if si == NONE or ii == NONE:
                return None
            return self.read(si, self.inst_offset(si, ii), depth - 1)
        if dt == WEAK:
            si, ii = struct.unpack_from("<II", d, o)
            return None if si == NONE else {"__weak": self.struct_name(si)}
        if dt == REF:
            g = d[o + 4:o + 20]
            k = self.by_guid.get(g)
            return None if k is None else {"__ref": self.rec_name(k), "__file": self.rec_file(k), "__rec": k}
        raise TypeError(dt)

    def read(self, si, o, depth=12):
        out = {"__type": self.struct_name(si)}
        if depth <= 0:
            return out
        d = self.d
        for p in self.struct_props(si):
            pname, psi, dt, conv, _ = self.props[p]
            name = self.bstr(pname)
            if conv == 0:
                if dt == CLASS:
                    out[name] = self.read(psi, o, depth - 1)
                    o += self.struct_size(psi)
                else:
                    out[name] = self._scalar(dt, o, psi, depth)
                    o += SIZES[dt]
            else:
                cnt, first = struct.unpack_from("<II", d, o)
                o += 8
                items = []
                if dt == CLASS:
                    for i in range(cnt):
                        items.append(self.read(psi, self.inst_offset(psi, first + i), depth - 1))
                else:
                    base, _ = self.arr[dt]
                    sz = SIZES[dt]
                    for i in range(cnt):
                        items.append(self._scalar(dt, base + (first + i) * sz, psi, depth))
                out[name] = items
        return out
