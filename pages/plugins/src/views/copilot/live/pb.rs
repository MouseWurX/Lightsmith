//! Just enough of the protobuf wire format to read the game's telemetry messages: a field is a tag (field number and
//! wire type) followed by a varint, 4 or 8 fixed bytes, or a length and that many bytes. Unknown fields are skipped,
//! so a game patch that adds fields still reads. Nothing here allocates.

/// One field's value as it sits on the wire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val<'a> {
    Varint(u64),
    Fixed32(u32),
    Fixed64(u64),
    Bytes(&'a [u8]),
}

impl<'a> Val<'a> {
    pub fn as_f32(self) -> Option<f32> {
        match self { Val::Fixed32(b) => Some(f32::from_bits(b)), _ => None }
    }
    pub fn as_u64(self) -> Option<u64> {
        match self { Val::Varint(v) => Some(v), _ => None }
    }
    pub fn as_bool(self) -> Option<bool> { self.as_u64().map(|v| v != 0) }
    pub fn as_bytes(self) -> Option<&'a [u8]> {
        match self { Val::Bytes(b) => Some(b), _ => None }
    }
    pub fn as_str(self) -> Option<&'a str> { self.as_bytes().and_then(|b| std::str::from_utf8(b).ok()) }
}

/// Walks the fields of one message in order. A damaged message ends the walk and sets `broken`.
pub struct Fields<'a> {
    buf: &'a [u8],
    pub broken: bool,
}

pub fn fields(buf: &[u8]) -> Fields<'_> { Fields { buf, broken: false } }

fn varint(buf: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let (&b, rest) = buf.split_first()?;
        *buf = rest;
        v |= u64::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u32, Val<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.buf.is_empty() || self.broken {
            return None;
        }
        let r = (|| {
            let tag = varint(&mut self.buf)?;
            let num = u32::try_from(tag >> 3).ok().filter(|n| *n > 0)?;
            let val = match tag & 7 {
                0 => Val::Varint(varint(&mut self.buf)?),
                1 => {
                    let (b, rest) = self.buf.split_at_checked(8)?;
                    self.buf = rest;
                    Val::Fixed64(u64::from_le_bytes(b.try_into().ok()?))
                }
                2 => {
                    let n = usize::try_from(varint(&mut self.buf)?).ok()?;
                    let (b, rest) = self.buf.split_at_checked(n)?;
                    self.buf = rest;
                    Val::Bytes(b)
                }
                5 => {
                    let (b, rest) = self.buf.split_at_checked(4)?;
                    self.buf = rest;
                    Val::Fixed32(u32::from_le_bytes(b.try_into().ok()?))
                }
                _ => return None, // groups (3, 4) are not used by proto3
            };
            Some((num, val))
        })();
        if r.is_none() {
            self.broken = true;
        }
        r
    }
}

/// A packed `repeated float` (proto3's default for repeated numbers), or one float written unpacked.
pub fn floats(v: Val<'_>) -> Vec<f32> {
    match v {
        Val::Fixed32(b) => vec![f32::from_bits(b)],
        Val::Bytes(b) if b.len() % 4 == 0 => b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        _ => Vec::new(),
    }
}

/// Writing, for tests and the fake game server only.
#[cfg(test)]
pub mod write {
    pub fn varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push((v as u8) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    pub fn uint(out: &mut Vec<u8>, field: u32, v: u64) {
        varint(out, u64::from(field) << 3);
        varint(out, v);
    }
    pub fn float(out: &mut Vec<u8>, field: u32, v: f32) {
        varint(out, (u64::from(field) << 3) | 5);
        out.extend_from_slice(&v.to_le_bytes());
    }
    pub fn bytes(out: &mut Vec<u8>, field: u32, b: &[u8]) {
        varint(out, (u64::from(field) << 3) | 2);
        varint(out, b.len() as u64);
        out.extend_from_slice(b);
    }
    pub fn msg(out: &mut Vec<u8>, field: u32, f: impl FnOnce(&mut Vec<u8>)) {
        let mut inner = Vec::new();
        f(&mut inner);
        bytes(out, field, &inner);
    }
    pub fn floats(out: &mut Vec<u8>, field: u32, v: &[f32]) {
        let b: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        bytes(out, field, &b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wire_type_reads_back_and_unknown_fields_are_skipped() {
        let mut b = Vec::new();
        write::uint(&mut b, 1, 300);
        write::float(&mut b, 2, 0.5);
        b.extend_from_slice(&[(3 << 3) | 1]);
        b.extend_from_slice(&7u64.to_le_bytes());
        write::bytes(&mut b, 4, b"Pisces");
        write::floats(&mut b, 5, &[1.0, 0.25]);
        let got: Vec<_> = fields(&b).collect();
        assert_eq!(got[0], (1, Val::Varint(300)));
        assert_eq!(got[1].1.as_f32(), Some(0.5));
        assert_eq!(got[2], (3, Val::Fixed64(7)));
        assert_eq!(got[3].1.as_str(), Some("Pisces"));
        assert_eq!(floats(got[4].1), vec![1.0, 0.25]);
    }

    #[test]
    fn a_cut_off_message_stops_cleanly() {
        let mut b = Vec::new();
        write::uint(&mut b, 1, 5);
        write::bytes(&mut b, 2, b"abcdef");
        b.truncate(b.len() - 2);
        let mut f = fields(&b);
        assert_eq!(f.next(), Some((1, Val::Varint(5))));
        assert_eq!(f.next(), None);
        assert!(f.broken);
        let mut z = fields(&[0x00, 0x01]);
        assert_eq!(z.next(), None, "field number 0 is never valid");
        assert!(z.broken);
    }
}
