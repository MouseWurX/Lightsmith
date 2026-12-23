//! Reads one file out of a zip: StarStrings' release zip, or the game's own Data.p4k, which is a zip64 archive with
//! the game's own twists. Read-only, one file at a time, nothing unpacked to disk.
//!
//! What Data.p4k does differently from a plain zip, as the open-source scdatatools project reads it (MIT; our Python
//! reader in crates/pages/plugins/tools/sc-install/ uses it with the same two fixes for 4.x):
//! - files are compressed with zstd (method 100) as well as stored (0) and deflate (8);
//! - local headers may start "PK\x03\x14" instead of "PK\x03\x04";
//! - the end record carries a 16-byte comment, so the zip64 end record is found from its locator, not by arithmetic;
//! - the extra field holds the zip64 sizes first and then the game's own data; byte 168 of it, when set, marks an
//!   encrypted file. Encrypted files are refused, never decrypted.
//!
//! Unproven in our lab, as we have yet to test on a real Data.p4k: the tests build small archives with the same
//! layout.
use std::io::{BufReader, Read, Seek, SeekFrom};

/// Largest file taken out (the game's English text is about 11 MB).
pub const MAX_FILE: u64 = 128 * 1024 * 1024;
/// Largest central directory read (Data.p4k lists about a million files).
const MAX_DIR: u64 = 1024 * 1024 * 1024;

fn u16le(b: &[u8], at: usize) -> u16 { u16::from_le_bytes([b[at], b[at + 1]]) }
fn u32le(b: &[u8], at: usize) -> u32 { u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) }
fn u64le(b: &[u8], at: usize) -> u64 { u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) }

/// Where the central directory is, and how many entries it lists.
fn directory<R: Read + Seek>(f: &mut R) -> Result<(u64, u64), String> {
    let len = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let tail = len.min(66_000 + 22);
    f.seek(SeekFrom::Start(len - tail)).map_err(|e| e.to_string())?;
    let mut b = vec![0u8; tail as usize];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    let at = (0..b.len().saturating_sub(21)).rev().find(|&i| b[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or("not a zip archive")?;
    let (mut offset, mut size) = (u32le(&b, at + 16) as u64, u32le(&b, at + 12) as u64);
    // zip64: the locator sits just before the end record and says where the zip64 end record is.
    if at >= 20 && b[at - 20..at - 16] == [0x50, 0x4b, 0x06, 0x07] {
        let rec = u64le(&b, at - 20 + 8);
        f.seek(SeekFrom::Start(rec)).map_err(|e| e.to_string())?;
        let mut r = [0u8; 56];
        f.read_exact(&mut r).map_err(|e| e.to_string())?;
        if r[..4] != [0x50, 0x4b, 0x06, 0x06] { return Err("the zip64 end record is missing".into()); }
        size = u64le(&r, 40);
        offset = u64le(&r, 48);
    }
    if size > MAX_DIR || offset.checked_add(size).is_none_or(|e| e > len) { return Err("the archive's list of files is damaged".into()); }
    Ok((offset, size))
}

/// The file at `name` (matched without regard to case or slash direction), or Ok(None) if the archive has no such file.
pub fn read<R: Read + Seek>(f: &mut R, name: &str) -> Result<Option<Vec<u8>>, String> {
    let want = name.replace('\\', "/").to_ascii_lowercase();
    let (offset, size) = directory(f)?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut r = BufReader::with_capacity(1 << 20, f.by_ref().take(size));
    let mut head = [0u8; 46];
    let found = loop {
        if r.read_exact(&mut head).is_err() { break None; }
        if head[..4] != [0x50, 0x4b, 0x01, 0x02] { return Err("the archive's list of files is damaged".into()); }
        let (n, e, c) = (u16le(&head, 28) as usize, u16le(&head, 30) as usize, u16le(&head, 32) as usize);
        let mut rest = vec![0u8; n + e + c];
        r.read_exact(&mut rest).map_err(|_| "the archive's list of files is cut short")?;
        let entry_name = String::from_utf8_lossy(&rest[..n]).replace('\\', "/").to_ascii_lowercase();
        if entry_name != want { continue; }
        let extra = &rest[n..n + e];
        let (mut csize, mut usize, mut at) = (u32le(&head, 20) as u64, u32le(&head, 24) as u64, u32le(&head, 42) as u64);
        // The zip64 field comes first; only the values marked 0xFFFFFFFF in the header are in it, in this order.
        if extra.len() >= 4 && u16le(extra, 0) == 1 {
            let ln = u16le(extra, 2) as usize;
            let mut vals = extra[4..(4 + ln).min(extra.len())].chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()));
            if usize == 0xFFFF_FFFF { usize = vals.next().unwrap_or(usize); }
            if csize == 0xFFFF_FFFF { csize = vals.next().unwrap_or(csize); }
            if at == 0xFFFF_FFFF { at = vals.next().unwrap_or(at); }
        }
        if extra.len() > 168 && extra[168] > 0 { return Err(format!("{name} is encrypted in the archive, so it can't be read")); }
        break Some((u16le(&head, 10), csize, usize, at));
    };
    drop(r);
    let Some((method, csize, usize, at)) = found else { return Ok(None) };
    if usize > MAX_FILE || csize > MAX_FILE { return Err(format!("{name} is bigger than expected")); }
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut lh = [0u8; 30];
    f.read_exact(&mut lh).map_err(|e| e.to_string())?;
    if lh[..3] != [0x50, 0x4b, 0x03] || !matches!(lh[3], 0x04 | 0x14) { return Err(format!("{name}'s entry in the archive is damaged")); }
    f.seek(SeekFrom::Current(u16le(&lh, 26) as i64 + u16le(&lh, 28) as i64)).map_err(|e| e.to_string())?;
    let mut comp = vec![0u8; csize as usize];
    f.read_exact(&mut comp).map_err(|_| format!("{name} is cut short in the archive"))?;
    let out = match method {
        0 => comp,
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(&comp, usize.max(1) as usize).map_err(|_| format!("{name} is damaged in the archive"))?,
        100 => {
            let mut d = ruzstd::decoding::StreamingDecoder::new(&comp[..]).map_err(|e| format!("{name}: zstd: {e}"))?;
            let mut v = Vec::with_capacity(usize as usize);
            d.by_ref().take(MAX_FILE + 1).read_to_end(&mut v).map_err(|e| format!("{name}: zstd: {e}"))?;
            v
        }
        m => return Err(format!("{name} uses a kind of compression this can't read ({m})")),
    };
    if out.len() as u64 != usize { return Err(format!("{name} came out a different size than the archive says")); }
    Ok(Some(out))
}

/// Builds small archives for tests: plain zips, and ones laid out like Data.p4k.
#[cfg(test)]
pub mod build {
    pub struct File<'a> { pub name: &'a str, pub body: &'a [u8], pub method: u16, pub encrypted: bool }

    /// An archive holding `files`. `p4k` lays it out the game's way: zip64 sizes, the extra block of the game's own
    /// data, "PK\x03\x14" local headers and a 16-byte comment on the end record.
    pub fn archive(files: &[File], p4k: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for f in files {
            let comp = match f.method {
                0 => f.body.to_vec(),
                8 => miniz_oxide::deflate::compress_to_vec(f.body, 6),
                100 => ruzstd::encoding::compress_to_vec(f.body, ruzstd::encoding::CompressionLevel::Fastest),
                _ => unreachable!(),
            };
            let at = out.len() as u64;
            let mut extra = Vec::new();
            if p4k {
                extra.extend_from_slice(&1u16.to_le_bytes());
                extra.extend_from_slice(&24u16.to_le_bytes());
                for v in [f.body.len() as u64, comp.len() as u64, at] { extra.extend_from_slice(&v.to_le_bytes()); }
                extra.resize(200, 0);
                if f.encrypted { extra[168] = 1; }
            }
            let (cs, us, off) = if p4k { (0xFFFF_FFFFu32, 0xFFFF_FFFFu32, 0xFFFF_FFFFu32) } else { (comp.len() as u32, f.body.len() as u32, at as u32) };
            out.extend_from_slice(&[0x50, 0x4b, 0x03, if p4k { 0x14 } else { 0x04 }]);
            out.extend_from_slice(&[20, 0, 0, 0]);
            out.extend_from_slice(&f.method.to_le_bytes());
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&cs.to_le_bytes());
            out.extend_from_slice(&us.to_le_bytes());
            out.extend_from_slice(&(f.name.len() as u16).to_le_bytes());
            out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            out.extend_from_slice(f.name.as_bytes());
            out.extend_from_slice(&extra);
            out.extend_from_slice(&comp);
            dir.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
            dir.extend_from_slice(&f.method.to_le_bytes());
            dir.extend_from_slice(&[0; 8]);
            dir.extend_from_slice(&cs.to_le_bytes());
            dir.extend_from_slice(&us.to_le_bytes());
            dir.extend_from_slice(&(f.name.len() as u16).to_le_bytes());
            dir.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            dir.extend_from_slice(&[0; 10]);
            dir.extend_from_slice(&off.to_le_bytes());
            dir.extend_from_slice(f.name.as_bytes());
            dir.extend_from_slice(&extra);
        }
        let dir_at = out.len() as u64;
        out.extend_from_slice(&dir);
        let n = files.len() as u64;
        if p4k {
            let rec = out.len() as u64;
            out.extend_from_slice(&[0x50, 0x4b, 0x06, 0x06]);
            out.extend_from_slice(&44u64.to_le_bytes());
            out.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for v in [n, n, dir.len() as u64, dir_at] { out.extend_from_slice(&v.to_le_bytes()); }
            out.extend_from_slice(&[0x50, 0x4b, 0x06, 0x07, 0, 0, 0, 0]);
            out.extend_from_slice(&rec.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
        }
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        let (n16, size32, at32) = if p4k { (0xFFFFu16, 0xFFFF_FFFFu32, 0xFFFF_FFFFu32) } else { (n as u16, dir.len() as u32, dir_at as u32) };
        out.extend_from_slice(&n16.to_le_bytes());
        out.extend_from_slice(&n16.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&at32.to_le_bytes());
        let comment: &[u8] = if p4k { b"CIG-comment-16b!" } else { b"" };
        out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
        out.extend_from_slice(comment);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::build::{archive, File};
    use super::read;
    use std::io::Cursor;

    const TEXT: &[u8] = b"\xEF\xBB\xBFkey_one=Hello\r\nkey_two=World\r\n";

    #[test]
    fn plain_zip_stored_and_deflate() {
        let z = archive(&[File { name: "readme.md", body: b"Build: x", method: 0, encrypted: false }, File { name: "Data/Localization/english/global.ini", body: TEXT, method: 8, encrypted: false }], false);
        let mut c = Cursor::new(z);
        assert_eq!(read(&mut c, "data\\localization\\english\\global.ini").unwrap().unwrap(), TEXT);
        assert_eq!(read(&mut c, "readme.md").unwrap().unwrap(), b"Build: x");
        assert_eq!(read(&mut c, "missing.txt").unwrap(), None);
    }

    #[test]
    fn game_archive_layout_with_zstd() {
        let z = archive(&[File { name: "Data/Other.xml", body: b"<x/>", method: 0, encrypted: false }, File { name: "Data/Localization/english/global.ini", body: TEXT, method: 100, encrypted: false }], true);
        let mut c = Cursor::new(z);
        assert_eq!(read(&mut c, "Data/Localization/english/global.ini").unwrap().unwrap(), TEXT);
    }

    #[test]
    fn encrypted_and_damaged_files_are_refused() {
        let z = archive(&[File { name: "Data/Localization/english/global.ini", body: TEXT, method: 100, encrypted: true }], true);
        assert!(read(&mut Cursor::new(z), "Data/Localization/english/global.ini").unwrap_err().contains("encrypted"));
        assert!(read(&mut Cursor::new(b"not a zip at all".to_vec()), "x").is_err());
        let mut z = archive(&[File { name: "a.txt", body: TEXT, method: 8, encrypted: false }], false);
        let n = z.len();
        z.truncate(n - 30);
        assert!(read(&mut Cursor::new(z), "a.txt").is_err());
    }
}
